//! Roteador axum: guarda de autenticação, API do agente e telas HTML (maud).

use crate::alertas::{self, Notificador, NotificadorLog};
use crate::dados::{self, ErroIngest, Rodar};
use crate::{agenda, auth, config::Config, db::Db, estilo::CSS, svg, tempo};
use axum::{
    Form, Router,
    handler::Handler,
    body::Bytes,
    extract::{DefaultBodyLimit, Path, Query, Request, State, rejection::BytesRejection},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use chrono::{DateTime, Utc};
use chrono_tz::America::Sao_Paulo;
use maud::{DOCTYPE, Markup, PreEscaped, html};
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

/// Teto do corpo aceito (o agente manda lotes de até 3 MB).
pub const LIMITE_CORPO: usize = 4 * 1024 * 1024;
/// Corpo do login: só uma senha.
pub const LIMITE_LOGIN: usize = 4 * 1024;

pub struct Estado {
    pub cfg: Result<Config, String>,
    pub db: Db,
    pub notificador: Arc<dyn Notificador>,
}

impl Estado {
    pub fn novo(cfg: Result<Config, String>) -> Arc<Estado> {
        Self::com_notificador(cfg, Arc::new(NotificadorLog))
    }
    pub fn com_notificador(cfg: Result<Config, String>, notificador: Arc<dyn Notificador>) -> Arc<Estado> {
        let url = cfg.as_ref().map(|c| c.database_url.clone()).unwrap_or_default();
        Arc::new(Estado { cfg, db: Db::new(&url), notificador })
    }
    fn cfg(&self) -> &Config {
        self.cfg.as_ref().expect("guarda garante config")
    }
}

type S = State<Arc<Estado>>;

pub fn router(estado: Arc<Estado>) -> Router {
    Router::new()
        .route("/", get(inicio))
        .route("/login", get(login_form).post(login_enviar.layer(DefaultBodyLimit::max(LIMITE_LOGIN))))
        .route("/sair", post(sair))
        .route("/fluxos/{slug}", get(fluxo_pagina))
        .route("/fluxos/{slug}/pausar", post(pausar))
        .route("/fluxos/{slug}/rodar", get(rodar_confirma).post(rodar))
        .route("/fluxos/{slug}/notas", post(notas))
        .route("/execucoes/{id}", get(execucao_pagina))
        .route("/analises", get(analises))
        .route("/comandos", get(comandos_pagina))
        .route("/api/ingest", post(api_ingest))
        .route("/api/agente/estado", get(api_estado))
        .route("/api/agente/comandos/{id}/confirmar", post(api_confirmar))
        // O cron do Vercel chama por GET; POST fica para chamada manual. Ambos exigem o CRON_SECRET.
        .route("/api/tarefas/verificar", get(api_verificar).post(api_verificar))
        .fallback(nao_encontrado)
        .layer(DefaultBodyLimit::max(LIMITE_CORPO))
        .layer(middleware::from_fn_with_state(estado.clone(), guarda))
        .with_state(estado)
}

// ---------- guarda ----------

fn texto(status: StatusCode, msg: &str) -> Response {
    (status, [(header::CONTENT_TYPE, "text/plain; charset=utf-8")], msg.to_string()).into_response()
}

fn json_erro(status: StatusCode, msg: &str) -> Response {
    (status, axum::Json(json!({ "erro": msg }))).into_response()
}

/// Id curto para ligar a mensagem do usuário à linha do log do servidor.
fn id_correlacao() -> String {
    use sha2::{Digest, Sha256};
    use std::sync::atomic::{AtomicU64, Ordering};
    static CONTADOR: AtomicU64 = AtomicU64::new(0);
    let n = CONTADOR.fetch_add(1, Ordering::Relaxed);
    let t = Utc::now().timestamp_nanos_opt().unwrap_or_default();
    hex::encode(&Sha256::digest(format!("{t}|{n}|{}", std::process::id()).as_bytes())[..4])
}

/// Registra a causa no log do servidor e devolve o id de correlação.
fn registrar_erro(detalhe: &str) -> String {
    let id = id_correlacao();
    eprintln!("erro interno {id}: {detalhe}");
    id
}

/// 500 em JSON, sem expor a causa.
fn json_erro_interno(detalhe: &str) -> Response {
    let id = registrar_erro(detalhe);
    (StatusCode::INTERNAL_SERVER_ERROR, axum::Json(json!({ "erro": "erro interno", "id": id }))).into_response()
}

/// A requisição veio da própria página do painel? (`Sec-Fetch-Site` ou `Origin` igual ao `Host`.)
fn mesma_origem(h: &HeaderMap) -> bool {
    let texto = |n| h.get(n).and_then(|v| v.to_str().ok());
    if let Some(site) = texto("sec-fetch-site") {
        return site == "same-origin";
    }
    let (Some(origem), Some(host)) = (texto("origin"), texto("host")) else {
        return false;
    };
    origem.split_once("://").is_some_and(|(_, autoridade)| autoridade.eq_ignore_ascii_case(host))
}

/// IP do cliente para o limite de tentativas (o Vercel sobrescreve `x-forwarded-for`).
fn ip_cliente(h: &HeaderMap) -> String {
    let v = |n| h.get(n).and_then(|v| v.to_str().ok());
    let ip = v("x-real-ip").or_else(|| v("x-forwarded-for").and_then(|x| x.split(',').next())).unwrap_or("desconhecido");
    ip.trim().chars().take(64).collect()
}

pub const CSP: &str = "default-src 'self'; style-src 'unsafe-inline'; img-src 'self' data:; form-action 'self'";

async fn guarda(State(st): S, req: Request, next: Next) -> Response {
    let mut r = guarda_interna(st, req, next).await;
    let h = r.headers_mut();
    h.insert("x-frame-options", HeaderValue::from_static("DENY"));
    h.insert("content-security-policy", HeaderValue::from_static(CSP));
    h.insert("referrer-policy", HeaderValue::from_static("no-referrer"));
    h.insert("x-content-type-options", HeaderValue::from_static("nosniff"));
    r
}

async fn guarda_interna(st: Arc<Estado>, req: Request, next: Next) -> Response {
    let cfg = match &st.cfg {
        Ok(c) => c,
        Err(m) => return texto(StatusCode::INTERNAL_SERVER_ERROR, &format!("Tower mal configurada: {m}")),
    };
    let caminho = req.uri().path().to_string();
    let h = req.headers();
    let bearer = h.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer ")).map(str::trim);
    if caminho.starts_with("/api/tarefas/") {
        // Rota do cron: só o CRON_SECRET vale (o token do agente não).
        let Some(segredo) = &cfg.cron_secret else {
            return json_erro(StatusCode::SERVICE_UNAVAILABLE, "CRON_SECRET não configurado");
        };
        if !bearer.is_some_and(|t| auth::iguais(t, segredo)) {
            return json_erro(StatusCode::UNAUTHORIZED, "token inválido");
        }
    } else if caminho.starts_with("/api/") {
        if !bearer.is_some_and(|t| auth::iguais(t, &cfg.token)) {
            return json_erro(StatusCode::UNAUTHORIZED, "token inválido");
        }
    } else {
        if caminho != "/login" && caminho != "/sair" {
            let id = h
                .get(header::COOKIE)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| auth::ler_cookie(v, auth::COOKIE))
                .and_then(|v| auth::verificar(&cfg.segredo, &v).map(str::to_string));
            let ok = match id {
                None => false,
                Some(id) => {
                    let cli = match st.db.client().await {
                        Ok(c) => c,
                        Err(m) => return erro_banco(m),
                    };
                    match dados::sessao_valida(&cli, &id).await {
                        Ok(v) => v,
                        Err(m) => return erro_banco(m),
                    }
                }
            };
            if !ok {
                return Redirect::to("/login").into_response();
            }
        }
        // Ações do painel (POST) só valem quando partem do próprio painel (CSRF).
        if caminho != "/login" && !matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS) && !mesma_origem(h) {
            return texto(StatusCode::FORBIDDEN, "origem não permitida");
        }
    }
    next.run(req).await
}

// ---------- apresentação ----------

/// Codifica um segmento de URL (tudo fora de A-Z a-z 0-9 - . _ ~ vira %XX).
pub fn url_seg(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
    }
    o
}

fn fmt_dur(d: Option<f64>) -> String {
    d.map(svg::formatar_dur).unwrap_or_else(|| "-".into())
}

/// `<time>` com o tempo relativo e a data exata no `title`.
fn quando(d: DateTime<Utc>, agora: DateTime<Utc>) -> Markup {
    html! { time datetime=(d.to_rfc3339()) title=(tempo::exato(d)) { (tempo::relativo(d, agora)) } }
}

fn quando_opt(d: Option<DateTime<Utc>>, agora: DateTime<Utc>) -> Markup {
    match d {
        Some(d) => quando(d, agora),
        None => html! { "-" },
    }
}

/// Ícone de 12x12 que acompanha a cor: o estado nunca depende só do matiz.
fn icone(estado: &str) -> Markup {
    let formas = match estado {
        "sucesso" => r#"<circle cx="6" cy="6" r="5"/><path d="M3.6 6.2l1.7 1.7 3.1-3.5"/>"#,
        "falha" => r#"<rect x="1" y="1" width="10" height="10" rx="2.5"/><path d="M4.2 4.2l3.6 3.6M7.8 4.2L4.2 7.8"/>"#,
        "rodando" => r#"<circle cx="6" cy="6" r="5"/><path d="M4.8 3.8L8.2 6 4.8 8.2z"/>"#,
        "pulada" => r#"<circle cx="6" cy="6" r="5"/><path d="M3.7 6h4.6"/>"#,
        "atrasado" => r#"<circle cx="6" cy="6" r="5"/><path d="M6 3.2V6l2 1.3"/>"#,
        "pausado" => r#"<circle cx="6" cy="6" r="5"/><path d="M4.6 3.9v4.2M7.4 3.9v4.2"/>"#,
        "pendente" => r#"<circle cx="6" cy="6" r="5"/><path d="M3.4 6h.01M6 6h.01M8.6 6h.01"/>"#,
        _ => r#"<circle cx="6" cy="6" r="5" stroke-dasharray="2 2"/>"#,
    };
    html! {
        svg class="ic" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" {
            (PreEscaped(formas))
        }
    }
}

fn rotulo_status(s: &str) -> &'static str {
    match s {
        "sucesso" => "Sucesso",
        "falha" => "Falha",
        "rodando" => "Rodando",
        "pulada" => "Pulada",
        "atrasado" => "Atrasado",
        "pausado" => "Pausado",
        "pendente" => "Pendente",
        _ => "Sem execuções",
    }
}

fn pilula(estado: &str) -> Markup {
    html! { span class=(format!("pilula p-{estado}")) { (icone(estado)) (rotulo_status(estado)) } }
}

fn pilula_status(st: Option<&str>) -> Markup {
    pilula(st.unwrap_or("vazio"))
}

/// Ícones de 24x24 da navegação (traço, herdam a cor do texto).
fn icone_nav(nome: &str) -> Markup {
    let formas = match nome {
        "geral" => r#"<rect x="3" y="3" width="7.5" height="7.5" rx="1.8"/><rect x="13.5" y="3" width="7.5" height="7.5" rx="1.8"/><rect x="3" y="13.5" width="7.5" height="7.5" rx="1.8"/><rect x="13.5" y="13.5" width="7.5" height="7.5" rx="1.8"/>"#,
        "analises" => r#"<path d="M4 20V10M10 20V4M16 20v-7M22 20H2"/>"#,
        "comandos" => r#"<rect x="3" y="4" width="18" height="16" rx="2.5"/><path d="M7.5 9.5l3 2.5-3 2.5M13 15h4"/>"#,
        _ => r#"<path d="M14 4h4a2 2 0 012 2v12a2 2 0 01-2 2h-4M10 16l-4-4 4-4M6 12h10"/>"#,
    };
    html! {
        svg class="ic" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" {
            (PreEscaped(formas))
        }
    }
}

const LOGO: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 3.5v17M8.5 20.5h7M8.5 9.5L12 3.5l3.5 6M6.5 16L12 9l5.5 7"/></svg>"#;

const FAVICON: &str = "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 32 32'%3E%3Crect width='32' height='32' rx='8' fill='%233358d4'/%3E%3Cpath d='M16 6v20M11.5 26h9M11.5 13L16 6l4.5 7M9 21l7-9 7 9' fill='none' stroke='white' stroke-width='2.4' stroke-linecap='round' stroke-linejoin='round'/%3E%3C/svg%3E";

fn cabeca(titulo: &str) -> Markup {
    html! {
        meta charset="utf-8";
        meta name="viewport" content="width=device-width, initial-scale=1";
        meta name="color-scheme" content="light dark";
        link rel="icon" href=(FAVICON);
        title { (titulo) " - Tower" }
        style { (PreEscaped(CSS)) }
    }
}

fn pagina(titulo: &str, ativo: &str, corpo: Markup) -> Markup {
    let item = |href: &str, icone: &str, nome: &str| {
        html! {
            @if ativo == href {
                a class="nav" href=(href) aria-current="page" { (icone_nav(icone)) (nome) }
            } @else {
                a class="nav" href=(href) { (icone_nav(icone)) (nome) }
            }
        }
    };
    html! {
        (DOCTYPE)
        html lang="pt-BR" {
            head { (cabeca(titulo)) }
            body {
                a class="pular" href="#conteudo" { "Ir para o conteúdo" }
                aside class="lateral" {
                    a class="marca" href="/" aria-label="Tower, visão geral" { span class="logo" { (PreEscaped(LOGO)) } "Tower" }
                    nav aria-label="Principal" {
                        (item("/", "geral", "Visão geral")) (item("/analises", "analises", "Análises")) (item("/comandos", "comandos", "Comandos"))
                    }
                    form class="sair" method="post" action="/sair" { button type="submit" { (icone_nav("sair")) "Sair" } }
                }
                main id="conteudo" class="conteudo" { (corpo) }
            }
        }
    }
}

fn svg_html(s: String) -> Markup {
    PreEscaped(s)
}

/// Bloco de gráfico: rola só por dentro quando a tela é estreita.
fn grafico(s: String) -> Markup {
    html! { div class="rolagem" tabindex="0" role="group" aria-label="Gráfico (role para ver tudo)" { (svg_html(s)) } }
}

fn legenda(itens: &[(&str, &str)]) -> Markup {
    html! { ul class="legenda" { @for (classe, nome) in itens { li { i class=(classe) {} (nome) } } } }
}

fn pagina_erro(status: StatusCode, msg: &str) -> Response {
    let corpo = html! {
        div class="cab" { h1 { (status.as_u16()) } p { (msg) } }
        p { a class="botao" href="/" { "Voltar à visão geral" } }
    };
    (status, pagina("Erro", "", corpo)).into_response()
}

/// Falha de banco ou conexão: a causa vai para o log; a tela mostra só o id de correlação.
fn erro_banco(msg: String) -> Response {
    let id = registrar_erro(&msg);
    pagina_erro(StatusCode::INTERNAL_SERVER_ERROR, &format!("Algo deu errado do nosso lado. Se persistir, informe o código {id}."))
}

async fn nao_encontrado() -> Response {
    pagina_erro(StatusCode::NOT_FOUND, "Página não encontrada.")
}

macro_rules! cli {
    ($st:expr) => {
        match $st.db.client().await {
            Ok(c) => c,
            Err(m) => return erro_banco(m),
        }
    };
}

macro_rules! tenta {
    ($e:expr) => {
        match $e {
            Ok(v) => v,
            Err(m) => return erro_banco(m),
        }
    };
}

// ---------- login ----------

#[derive(Deserialize)]
struct LoginForm {
    senha: String,
}

fn tela_login(erro: Option<&str>) -> Markup {
    html! {
        (DOCTYPE)
        html lang="pt-BR" {
            head { (cabeca("Entrar")) }
            body {
                main class="login" {
                    div class="painel" {
                        div class="marca" { span class="logo" { (PreEscaped(LOGO)) } "Tower" }
                        p class="mudo" { "Painel das automações. Entre com a senha." }
                        @if let Some(m) = erro { p class="aviso" role="alert" { (m) } }
                        form method="post" action="/login" {
                            p { label for="senha" { "Senha" } }
                            p { input type="password" id="senha" name="senha" autocomplete="current-password" autofocus required; }
                            button class="primario" type="submit" { "Entrar" }
                        }
                    }
                }
            }
        }
    }
}

async fn login_form() -> Markup {
    tela_login(None)
}

async fn login_enviar(State(st): S, headers: HeaderMap, Form(f): Form<LoginForm>) -> Response {
    let cfg = st.cfg();
    let ip = ip_cliente(&headers);
    let cli = cli!(st);
    match dados::login_bloqueado(&cli, &ip).await {
        Ok(false) => {}
        Ok(true) => {
            let msg = format!("Muitas tentativas. Aguarde {} minutos e tente de novo.", dados::LOGIN_JANELA_MIN);
            return (StatusCode::TOO_MANY_REQUESTS, [(header::RETRY_AFTER, "900")], tela_login(Some(&msg))).into_response();
        }
        Err(m) => return erro_banco(m),
    }
    if !auth::iguais(&f.senha, &cfg.senha) {
        tenta!(dados::registrar_falha_login(&cli, &ip).await);
        // Solta a conexão antes de dormir: o atraso não pode esgotar o pool.
        drop(cli);
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        return (StatusCode::UNAUTHORIZED, tela_login(Some("Senha incorreta."))).into_response();
    }
    let id = tenta!(dados::criar_sessao(&cli, auth::VALIDADE_S).await);
    let valor = auth::assinar(&cfg.segredo, &id);
    let cookie = format!(
        "{}={valor}; Path=/; Max-Age={}; HttpOnly; SameSite=Lax{}",
        auth::COOKIE,
        auth::VALIDADE_S,
        if cfg.cookie_secure { "; Secure" } else { "" }
    );
    let mut r = Redirect::to("/").into_response();
    r.headers_mut().insert(header::SET_COOKIE, HeaderValue::from_str(&cookie).expect("cookie ascii"));
    r
}

/// Revoga a sessão no banco e apaga o cookie.
async fn sair(State(st): S, headers: HeaderMap) -> Response {
    let cfg = st.cfg();
    let id = headers
        .get(header::COOKIE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| auth::ler_cookie(v, auth::COOKIE))
        .and_then(|v| auth::verificar(&cfg.segredo, &v).map(str::to_string));
    if let Some(id) = id {
        let cli = cli!(st);
        tenta!(dados::revogar_sessao(&cli, &id).await);
    }
    let cookie = format!(
        "{}=; Path=/; Max-Age=0; HttpOnly; SameSite=Lax{}",
        auth::COOKIE,
        if cfg.cookie_secure { "; Secure" } else { "" }
    );
    let mut r = Redirect::to("/login").into_response();
    r.headers_mut().insert(header::SET_COOKIE, HeaderValue::from_str(&cookie).expect("cookie ascii"));
    r
}

// ---------- visão geral ----------

fn plural(n: usize, um: &str, varios: &str) -> String {
    format!("{n} {}", if n == 1 { um } else { varios })
}

/// Frase do topo da visão geral.
pub fn frase_resumo(falhas_24h: usize, atrasados: usize, longos: usize) -> String {
    let mut p = Vec::new();
    if falhas_24h > 0 {
        p.push(format!("{} nas últimas 24 h", plural(falhas_24h, "falha", "falhas")));
    }
    if atrasados > 0 {
        p.push(plural(atrasados, "atrasado", "atrasados"));
    }
    if longos > 0 {
        p.push(format!("{longos} rodando além do normal"));
    }
    if p.is_empty() { "Tudo em dia".into() } else { p.join(", ") }
}

fn faixa(r: &dados::ResumoFluxo) -> Markup {
    html! {
        div class="faixa" role="group" aria-label="Últimas 14 execuções" {
            @if r.faixa.is_empty() {
                span class="vazia" { "Nenhuma execução ainda" }
            }
            @for (id, st) in &r.faixa {
                a class=(format!("f-{st}")) href=(format!("/execucoes/{id}")) title=(format!("#{id}: {}", rotulo_status(st).to_lowercase()))
                  aria-label=(format!("Execução {id}: {}", rotulo_status(st).to_lowercase())) {}
            }
        }
    }
}

/// Motivos de atenção de um fluxo: (estado, detalhe).
fn motivos(r: &dados::ResumoFluxo, agora: DateTime<Utc>) -> Vec<(&'static str, String)> {
    let mut m = Vec::new();
    if r.ultimo_status.as_deref() == Some("falha") {
        let q = r.ultimo_inicio.map(|d| tempo::relativo(d, agora)).unwrap_or_default();
        m.push(("falha", format!("a última execução falhou {q}")));
    }
    if atrasado(r, agora) {
        let esp = agenda::anterior(&r.fluxo.agenda, agora).map(|d| tempo::relativo(d, agora)).unwrap_or_default();
        m.push(("atrasado", format!("esperada {esp} e nada chegou desde então")));
    }
    if r.rodando_alem_do_normal(agora) {
        let t = r.ultimo_inicio.map(|d| fmt_dur(Some((agora - d).num_seconds() as f64))).unwrap_or_default();
        let normal = r.p90.map(|p| format!(" (normal: até {})", svg::formatar_dur(p))).unwrap_or_default();
        m.push(("rodando", format!("rodando há {t}{normal}")));
    }
    m
}

fn atrasado(r: &dados::ResumoFluxo, agora: DateTime<Utc>) -> bool {
    agenda::atrasado(&r.fluxo.agenda, r.ultima_atividade(), r.fluxo.criado_em, r.fluxo.pausado, agora)
}

fn cartao(r: &dados::ResumoFluxo, agora: DateTime<Utc>) -> Markup {
    let f = &r.fluxo;
    let atras = atrasado(r, agora);
    let problema = atras || r.ultimo_status.as_deref() == Some("falha");
    let prox = if f.pausado { None } else { agenda::proxima(&f.agenda, agora) };
    html! {
        article class=(if problema { "cartao problema" } else { "cartao" }) {
            div class="topo" {
                h3 { a href=(format!("/fluxos/{}", url_seg(&f.slug))) { (f.nome) } }
                div class="pilulas" {
                    (pilula_status(r.ultimo_status.as_deref()))
                    @if atras { (pilula("atrasado")) }
                    @if f.pausado { (pilula("pausado")) }
                }
            }
            @if !f.descricao.trim().is_empty() { p class="desc" { (f.descricao) } }
            @if !f.agenda.trim().is_empty() {
                p class="agenda" title=(format!("cron: {}", f.agenda)) { (icone("atrasado")) (agenda::descrever(&f.agenda)) }
            }
            dl class="meta" {
                div { dt { "Última" } dd { (quando_opt(r.ultima_atividade(), agora)) } }
                div { dt { "Próxima" } dd { (quando_opt(prox, agora)) } }
                div { dt { "Duração" } dd { (fmt_dur(r.ultima_duracao)) } }
            }
            (faixa(r))
        }
    }
}

async fn inicio(State(st): S) -> Response {
    let cli = cli!(st);
    let resumos = tenta!(dados::resumos(&cli).await);
    let k = tenta!(dados::kpis(&cli).await);
    let agora = Utc::now();
    let n_atrasados = resumos.iter().filter(|r| atrasado(r, agora)).count();
    let n_longos = resumos.iter().filter(|r| r.rodando_alem_do_normal(agora)).count();
    let n_pausados = resumos.iter().filter(|r| r.fluxo.pausado).count();
    let mut grupos: Vec<(String, Vec<&dados::ResumoFluxo>)> = Vec::new();
    for r in &resumos {
        match grupos.last_mut() {
            Some((p, v)) if *p == r.fluxo.projeto => v.push(r),
            _ => grupos.push((r.fluxo.projeto.clone(), vec![r])),
        }
    }
    let atencao: Vec<(&dados::ResumoFluxo, Vec<(&'static str, String)>)> =
        resumos.iter().map(|r| (r, motivos(r, agora))).filter(|(_, m)| !m.is_empty()).collect();
    let frase = frase_resumo(k.falhas_24h as usize, n_atrasados, n_longos);
    let ok = atencao.is_empty() && k.falhas_24h == 0;
    let taxa = k.taxa_7d.map(|t| format!("{t:.0}%")).unwrap_or_else(|| "-".into());
    let hora = agora.with_timezone(&Sao_Paulo).format("%H:%M");
    let corpo = html! {
        div class="resumo" {
            div class=(format!("selo-grande {}", if ok { "p-sucesso" } else if n_atrasados > 0 && k.falhas_24h == 0 { "p-atrasado" } else { "p-falha" })) {
                (icone(if ok { "sucesso" } else if n_atrasados > 0 && k.falhas_24h == 0 { "atrasado" } else { "falha" }))
            }
            div {
                h1 { (frase) }
                p { (plural(resumos.len(), "automação", "automações")) " monitoradas, atualizado às " (hora) ". " a href="/" { "Atualizar" } }
            }
        }
        @if !atencao.is_empty() {
            section class="atencao" aria-labelledby="h-atencao" {
                h2 id="h-atencao" { "Precisa de atenção" }
                ul {
                    @for (r, ms) in &atencao {
                        li {
                            a href=(format!("/fluxos/{}", url_seg(&r.fluxo.slug))) { (r.fluxo.nome) }
                            @for (estado, _) in ms { (pilula(estado)) }
                            span class="mudo" { (ms.iter().map(|(_, t)| t.as_str()).collect::<Vec<_>>().join("; ")) }
                        }
                    }
                }
            }
        }
        div class="kpis" {
            div class="kpi" { b { (k.execucoes_24h) } span { "execuções em 24 h" } }
            div class="kpi" { b { (taxa) } span { "sucesso em 7 dias" } }
            div class="kpi" { b { (k.falhas_24h) } span { "falhas em 24 h" } }
            div class="kpi" { b { (n_atrasados) } span { "atrasadas" } }
            div class="kpi" { b { (n_pausados) } span { "pausadas" } }
        }
        @for (proj, fl) in &grupos {
            section class="grupo" {
                h2 { (if proj.is_empty() { "Sem projeto" } else { proj.as_str() }) small { (plural(fl.len(), "automação", "automações")) } }
                div class="cartoes" { @for r in fl { (cartao(r, agora)) } }
            }
        }
        @if resumos.is_empty() {
            div class="painel vazio-estado" {
                b { "Nenhuma automação recebida ainda" }
                "Assim que o agente local rodar o primeiro sincronizar, elas aparecem aqui."
            }
        }
    };
    pagina("Visão geral", "/", corpo).into_response()
}

// ---------- detalhe do fluxo ----------

#[derive(Deserialize)]
struct ConsultaFluxo {
    pagina: Option<i64>,
    aviso: Option<String>,
}

fn texto_aviso(c: &str) -> Option<&'static str> {
    match c {
        "rodar_ok" => Some("Comando \"rodar agora\" enfileirado; o agente executa no próximo minuto."),
        "rodar_ja" => Some("Já existe um comando pendente para este fluxo."),
        "pausa" => Some("Estado de pausa alterado; o agente aplica no próximo ciclo."),
        "notas" => Some("Notas salvas."),
        _ => None,
    }
}

async fn fluxo_pagina(State(st): S, Path(slug): Path<String>, Query(q): Query<ConsultaFluxo>) -> Response {
    let cli = cli!(st);
    let Some(f) = tenta!(dados::fluxo(&cli, &slug).await) else {
        return pagina_erro(StatusCode::NOT_FOUND, "Fluxo não encontrado.");
    };
    let pag = q.pagina.unwrap_or(1).clamp(1, dados::MAX_PAGINA);
    let (execs, total) = tenta!(dados::execucoes_do_fluxo(&cli, &slug, pag).await);
    let ult = tenta!(dados::ultimas_30(&cli, &slug).await);
    let por_dia = tenta!(dados::por_dia(&cli, Some(&slug)).await);
    let pendente = tenta!(dados::comando_pendente(&cli, &slug).await);
    let num = tenta!(dados::numeros_30d(&cli, &slug).await);
    let agora = Utc::now();
    let dias: Vec<(String, Option<f64>)> = dados::ultimos_30_dias(agora)
        .into_iter()
        .map(|d| {
            let s = *por_dia.get(&(d, "sucesso".into())).unwrap_or(&0);
            let x = *por_dia.get(&(d, "falha".into())).unwrap_or(&0);
            (d.format("%d/%m").to_string(), (s + x > 0).then(|| s as f64 * 100.0 / (s + x) as f64))
        })
        .collect();
    let barras: Vec<svg::Barra> = ult
        .iter()
        .map(|x| svg::Barra { valor: x.duracao.unwrap_or(0.0), status: x.status.clone(), rotulo: tempo::curto(x.inicio) })
        .collect();
    let paginas = (total + dados::POR_PAGINA - 1) / dados::POR_PAGINA;
    let base = format!("/fluxos/{}", url_seg(&f.slug));
    let ultimo = ult.last();
    let atras = agenda::atrasado(&f.agenda, ultimo.map(|u| u.inicio).max(f.ultimo_batimento), f.criado_em, f.pausado, agora);
    let prox = if f.pausado { None } else { agenda::proxima(&f.agenda, agora) };
    let taxa = num.taxa().map(|t| format!("{t:.0}%")).unwrap_or_else(|| "-".into());
    let corpo = html! {
        a class="voltar" href="/" { "← Visão geral" }
        @if let Some(a) = q.aviso.as_deref().and_then(texto_aviso) { p class="aviso" role="status" { (a) } }
        div class="painel" {
            div class="cab" style="margin-bottom:0" {
                p class="mudo" style="font-size:14px" { (if f.projeto.is_empty() { "Sem projeto" } else { f.projeto.as_str() }) }
                h1 { (f.nome) }
            }
            div class="pilulas" style="margin-top:10px" {
                (pilula_status(ultimo.map(|u| u.status.as_str())))
                @if atras { (pilula("atrasado")) }
                @if f.pausado { (pilula("pausado")) }
                @if pendente { (pilula("pendente")) span class="mudo" { "comando aguardando o agente" } }
            }
            @if !f.descricao.trim().is_empty() { p class="descricao" { (f.descricao) } }
            dl class="ficha" {
                @if !f.agenda.trim().is_empty() {
                    dt { "Agenda" } dd { (agenda::descrever(&f.agenda)) " " code title="Expressão cron, fuso America/Sao_Paulo" { (f.agenda) } }
                    @if !f.pausado { dt { "Próxima" } dd { @if let Some(p) = prox { (quando(p, agora)) " (" (tempo::curto(p)) ")" } @else { "-" } } }
                }
                @if !f.comando.is_empty() { dt { "Comando" } dd { code { (f.comando) } } }
                @if !f.log_glob.is_empty() { dt { "Logs" } dd { code { (f.log_glob) } } }
                @if f.ultimo_batimento.is_some() { dt { "Último batimento" } dd { (quando_opt(f.ultimo_batimento, agora)) } }
            }
            div class="acoes" {
                form method="post" action=(format!("{base}/pausar")) {
                    input type="hidden" name="pausado" value=(if f.pausado { "false" } else { "true" });
                    button type="submit" { (if f.pausado { "Retomar" } else { "Pausar" }) }
                }
                @if pendente {
                    button class="primario" type="button" disabled { "Rodar agora" }
                } @else {
                    a class="botao primario" href=(format!("{base}/rodar")) { "Rodar agora" }
                }
            }
        }
        h2 style="margin:22px 0 10px" { "Últimos 30 dias" }
        div class="nums" {
            div class="kpi" { b { (taxa) } span { "taxa de sucesso (" (num.sucesso) " de " (num.sucesso + num.falha) ")" } }
            div class="kpi" { b { (fmt_dur(num.mediana)) } span { "duração mediana" } }
            div class="kpi" { b { (fmt_dur(num.p90)) } span { "duração p90 (9 em 10 terminam antes)" } }
            div class="kpi" {
                b { @if let Some((id, d)) = num.ultima_falha { a href=(format!("/execucoes/{id}")) { (quando(d, agora)) } } @else { "Nenhuma" } }
                span { "última falha" }
            }
        }
        @if total == 0 {
            div class="painel vazio-estado" {
                b { "Ainda sem execuções" }
                "O agente local envia as execuções a cada minuto"
                @if let Some(p) = prox { ". A próxima está prevista para " (tempo::curto(p)) "." } @else { "." }
            }
        } @else {
            div class="painel" {
                h2 { "Duração das últimas 30 execuções" }
                p { "Cada barra é uma execução, da mais antiga à mais recente; a altura é o tempo que levou." }
                (grafico(svg::barras_duracao(&barras)))
                (legenda(&[("s-sucesso", "Sucesso"), ("s-falha", "Falha"), ("s-rodando", "Rodando"), ("s-pulada", "Pulada")]))
            }
            div class="painel" {
                h2 { "Taxa de sucesso por dia" }
                p { "Sucessos sobre sucessos mais falhas, em cada dia. Dia sem execução aparece como um traço cinza." }
                (grafico(svg::barras_percentual(&dias)))
                (legenda(&[("s-sucesso", "90% ou mais"), ("s-rodando", "60% a 89%"), ("s-falha", "abaixo de 60%"), ("s-pulada", "sem execução")]))
            }
        }
        h2 id="execucoes" style="margin:22px 0 10px" { "Execuções" }
        div class="painel tab" {
            table class="tabela" {
                thead { tr { th { "Execução" } th { "Início" } th { "Duração" } th { "Status" } th class="num" { "Saída" } } }
                tbody {
                    @for x in &execs {
                        tr {
                            td data-r="Execução" { a href=(format!("/execucoes/{}", x.id)) { "#" (x.id) } }
                            td data-r="Início" { (quando(x.inicio, agora)) " " span class="mudo" { "(" (tempo::curto(x.inicio)) ")" } }
                            td data-r="Duração" { (fmt_dur(x.duracao)) }
                            td data-r="Status" { (pilula_status(Some(&x.status))) }
                            td class="num" data-r="Saída" { (x.codigo_saida.map(|c| c.to_string()).unwrap_or_else(|| "-".into())) }
                        }
                    }
                    @if execs.is_empty() { tr { td colspan="5" data-r="" class="mudo" { "Sem execuções." } } }
                }
            }
        }
        @if paginas > 1 {
            div class="pag" {
                span class="mudo" { "Página " (pag) " de " (paginas) }
                @if pag > 1 { a href=(format!("{base}?pagina={}#execucoes", pag - 1)) { "anterior" } }
                @if pag < paginas { a href=(format!("{base}?pagina={}#execucoes", pag + 1)) { "próxima" } }
            }
        }
        h2 style="margin:22px 0 10px" { "Notas" }
        form method="post" action=(format!("{base}/notas")) {
            label for="notas" class="mudo" style="font-weight:400" { "Anotações suas sobre esta automação (não vão para o agente)." }
            textarea id="notas" name="notas" { (f.notas) }
            p { button type="submit" { "Salvar notas" } }
        }
    };
    pagina(&f.nome, "", corpo).into_response()
}

fn volta(slug: &str, aviso: &str) -> Response {
    Redirect::to(&format!("/fluxos/{}?aviso={aviso}", url_seg(slug))).into_response()
}

#[derive(Deserialize)]
struct PausaForm {
    pausado: bool,
}

async fn pausar(State(st): S, Path(slug): Path<String>, Form(f): Form<PausaForm>) -> Response {
    let cli = cli!(st);
    if !tenta!(dados::definir_pausa(&cli, &slug, f.pausado).await) {
        return pagina_erro(StatusCode::NOT_FOUND, "Fluxo não encontrado.");
    }
    volta(&slug, "pausa")
}

/// Página de confirmação antes do POST que enfileira o comando.
async fn rodar_confirma(State(st): S, Path(slug): Path<String>) -> Response {
    let cli = cli!(st);
    let Some(f) = tenta!(dados::fluxo(&cli, &slug).await) else {
        return pagina_erro(StatusCode::NOT_FOUND, "Fluxo não encontrado.");
    };
    let pendente = tenta!(dados::comando_pendente(&cli, &slug).await);
    let base = format!("/fluxos/{}", url_seg(&f.slug));
    let corpo = html! {
        a class="voltar" href=(base.clone()) { "← " (f.nome) }
        div class="painel confirma" {
            div class="cab" { h1 { "Rodar \"" (f.nome) "\" agora?" } }
            p { "O Tower enfileira o pedido e o agente local executa o comando abaixo no próximo minuto, fora do horário da agenda. Execuções em andamento não são interrompidas." }
            @if !f.comando.is_empty() { p { code { (f.comando) } } }
            @if f.pausado { p class="aviso" { "Esta automação está pausada: o agente vai recusar o pedido até ela ser retomada." } }
            @if pendente { p class="aviso" { "Já existe um pedido aguardando o agente." } }
            div class="acoes" {
                form method="post" action=(format!("{base}/rodar")) { button class="primario" type="submit" disabled[pendente] { "Rodar agora" } }
                a class="botao" href=(base) { "Cancelar" }
            }
        }
    };
    pagina(&format!("Rodar {}", f.nome), "", corpo).into_response()
}

async fn rodar(State(st): S, Path(slug): Path<String>) -> Response {
    let cli = cli!(st);
    match tenta!(dados::rodar_agora(&cli, &slug).await) {
        Rodar::Criado => volta(&slug, "rodar_ok"),
        Rodar::JaPendente => volta(&slug, "rodar_ja"),
        Rodar::SemFluxo => pagina_erro(StatusCode::NOT_FOUND, "Fluxo não encontrado."),
    }
}

#[derive(Deserialize)]
struct NotasForm {
    notas: String,
}

async fn notas(State(st): S, Path(slug): Path<String>, Form(f): Form<NotasForm>) -> Response {
    let cli = cli!(st);
    if !tenta!(dados::salvar_notas(&cli, &slug, &f.notas).await) {
        return pagina_erro(StatusCode::NOT_FOUND, "Fluxo não encontrado.");
    }
    volta(&slug, "notas")
}

// ---------- execução e log ----------

/// Linha que merece destaque no log: erro, traceback, falha ou EXIT diferente de 0.
pub fn linha_com_erro(l: &str) -> bool {
    let m = l.to_lowercase();
    if m.contains("erro") || m.contains("traceback") || m.contains("falh") {
        return true;
    }
    l.match_indices("EXIT=").any(|(i, _)| l[i + 5..].chars().next().is_some_and(|c| ('1'..='9').contains(&c)))
}

async fn execucao_pagina(State(st): S, Path(id): Path<i64>) -> Response {
    let cli = cli!(st);
    let Some(x) = tenta!(dados::execucao(&cli, id).await) else {
        return pagina_erro(StatusCode::NOT_FOUND, "Execução não encontrada.");
    };
    let agora = Utc::now();
    let linhas: Vec<&str> = x.log_final.lines().collect();
    let primeiro_erro = linhas.iter().position(|l| linha_com_erro(l));
    let n_erros = linhas.iter().filter(|l| linha_com_erro(l)).count();
    let corpo = html! {
        a class="voltar" href=(format!("/fluxos/{}", url_seg(&x.fluxo))) { "← " (x.fluxo_nome) }
        div class="painel" {
            div class="cab" style="margin-bottom:0" { h1 { "Execução #" (x.id) } }
            div class="pilulas" style="margin-top:10px" { (pilula_status(Some(&x.status))) }
            dl class="ficha" {
                dt { "Fluxo" } dd { a href=(format!("/fluxos/{}", url_seg(&x.fluxo))) { (x.fluxo_nome) } }
                dt { "Início" } dd { (quando(x.inicio, agora)) " " span class="mudo" { "(" (tempo::exato(x.inicio)) ")" } }
                dt { "Fim" } dd { @if let Some(f) = x.fim { (quando(f, agora)) " " span class="mudo" { "(" (tempo::exato(f)) ")" } } @else { "-" } }
                dt { "Duração" } dd { (fmt_dur(x.duracao)) }
                dt { "Código de saída" } dd { (x.codigo_saida.map(|c| c.to_string()).unwrap_or_else(|| "-".into())) }
                @if !x.arquivo.is_empty() { dt { "Arquivo" } dd { code { (x.arquivo) } } }
                dt { "Chave" } dd { code { (x.chave) } }
            }
        }
        h2 style="margin:22px 0 10px" { "Log final" }
        @if linhas.is_empty() {
            div class="painel vazio-estado" { b { "Log vazio" } "O agente não encontrou linhas para esta execução." }
        } @else {
            div class="logbar" {
                span class="mudo" { (plural(linhas.len(), "linha", "linhas")) " (as últimas 200 do arquivo)" @if n_erros > 0 { ", " (plural(n_erros, "destacada", "destacadas")) } }
                nav aria-label="Atalhos do log" {
                    @if let Some(i) = primeiro_erro { a href=(format!("#l{}", i + 1)) { "ir ao primeiro erro" } }
                    a href=(format!("#l{}", linhas.len())) { "ir ao fim" }
                }
            }
            ol class="log" tabindex="0" aria-label="Log da execução" {
                @for (i, l) in linhas.iter().enumerate() {
                    li id=(format!("l{}", i + 1)) class=(if linha_com_erro(l) { "erro" } else { "" }) { (l) }
                }
            }
        }
    };
    pagina(&format!("Execução {}", x.id), "", corpo).into_response()
}

// ---------- análises ----------

/// Barras horizontais em HTML/CSS: largura em %, valor sempre visível à direita.
fn barras_html(itens: &[(String, f64, String)], max: f64, rotulo: &str) -> Markup {
    let max = if max > 0.0 { max } else { itens.iter().map(|i| i.1).fold(1.0_f64, f64::max) };
    html! {
        @if itens.is_empty() {
            p class="mudo" { "Sem dados no período." }
        } @else {
            ul class="hbarras" aria-label=(rotulo) {
                @for (nome, v, texto) in itens {
                    li {
                        span class="hn" title=(nome) { (nome) }
                        span class="ht" { span class="hb" style=(format!("width:{:.1}%", (v / max * 100.0).clamp(0.8, 100.0))) {} }
                        span class="hv" { (texto) }
                    }
                }
            }
        }
    }
}

async fn analises(State(st): S) -> Response {
    let cli = cli!(st);
    let projetos = tenta!(dados::taxa_por_projeto(&cli).await);
    let ranking = tenta!(dados::ranking_falhas(&cli).await);
    let por_dia = tenta!(dados::por_dia(&cli, None).await);
    let medias = tenta!(dados::duracao_media(&cli).await);
    let calor = tenta!(dados::calor_falhas(&cli).await);
    let taxa: Vec<(String, f64)> = projetos
        .iter()
        .filter(|p| p.sucesso + p.falha > 0)
        .map(|p| (if p.projeto.is_empty() { "(sem projeto)".to_string() } else { p.projeto.clone() }, p.sucesso as f64 * 100.0 / (p.sucesso + p.falha) as f64))
        .collect();
    let dias: Vec<svg::DiaStatus> = dados::ultimos_30_dias(Utc::now())
        .into_iter()
        .map(|d| {
            let n = |s: &str| *por_dia.get(&(d, s.to_string())).unwrap_or(&0);
            svg::DiaStatus { dia: d.format("%d/%m").to_string(), sucesso: n("sucesso"), falha: n("falha"), rodando: n("rodando"), pulada: n("pulada") }
        })
        .collect();
    let falhas: Vec<(String, f64)> = ranking.into_iter().map(|(f, n)| (f, n as f64)).collect();
    let corpo = html! {
        div class="cab" { h1 { "Análises" } p { "Os últimos 30 dias de todas as automações, para ver tendências e onde mexer primeiro." } }
        div class="painel" {
            h2 { "Taxa de sucesso por projeto" }
            p { "Sucessos sobre sucessos mais falhas. Execuções puladas e em andamento não entram na conta." }
            (barras_html(&taxa.iter().map(|(n, v)| (n.clone(), *v, format!("{v:.0}%"))).collect::<Vec<_>>(), 100.0, "Taxa de sucesso por projeto"))
        }
        div class="painel" {
            h2 { "Quem mais falha" }
            p { "Número de execuções com falha por automação (até 15), da que mais falhou para a que menos." }
            (barras_html(&falhas.iter().map(|(n, v)| (n.clone(), *v, format!("{v:.0}"))).collect::<Vec<_>>(), 0.0, "Falhas por fluxo"))
        }
        div class="painel" {
            h2 { "Execuções por dia" }
            p { "Quantas execuções rodaram em cada dia, separadas pelo resultado." }
            (grafico(svg::barras_empilhadas(&dias)))
            (legenda(&[("s-sucesso", "Sucesso"), ("s-falha", "Falha"), ("s-rodando", "Rodando"), ("s-pulada", "Pulada")]))
        }
        div class="painel" {
            h2 { "Duração média por automação" }
            p { "Tempo médio das execuções que terminaram, das mais longas para as mais curtas (até 20)." }
            (barras_html(&medias.iter().map(|(n, s)| (n.clone(), *s, crate::tempo::duracao_curta(*s))).collect::<Vec<_>>(), 0.0, "Duração média por fluxo"))
        }
        div class="painel" {
            h2 { "Quando as falhas acontecem" }
            p { "Falhas por dia da semana e hora (horário de São Paulo). Quanto mais intensa a célula, mais falhas; o número aparece dentro." }
            (grafico(svg::mapa_calor(&calor)))
        }
    };
    pagina("Análises", "/analises", corpo).into_response()
}

// ---------- comandos ----------

fn rotulo_acao(a: &str) -> &str {
    if a == "rodar_agora" { "Rodar agora" } else { a }
}

async fn comandos_pagina(State(st): S) -> Response {
    let cli = cli!(st);
    let cs = tenta!(dados::comandos(&cli).await);
    let agora = Utc::now();
    let corpo = html! {
        div class="cab" { h1 { "Comandos" } p { "Pedidos feitos pelo painel (como \"Rodar agora\") e o que o agente local fez com cada um. Os últimos 200." } }
        div class="painel tab" {
            table class="tabela" {
                thead { tr { th { "#" } th { "Automação" } th { "Ação" } th { "Pedido" } th { "Estado" } th { "Resultado" } th { "Detalhe" } } }
                tbody {
                    @for c in &cs {
                        tr {
                            td data-r="#" { (c.id) }
                            td data-r="Automação" { a href=(format!("/fluxos/{}", url_seg(&c.fluxo))) { (c.fluxo) } }
                            td data-r="Ação" { (rotulo_acao(&c.acao)) }
                            td data-r="Pedido" { (quando(c.criado_em, agora)) }
                            td data-r="Estado" { @if c.entregue_em.is_some() { "Entregue " (quando_opt(c.entregue_em, agora)) } @else { (pilula("pendente")) } }
                            td data-r="Resultado" { @match c.ok { Some(true) => (pilula("sucesso")), Some(false) => (pilula("falha")), None => "-" } }
                            td data-r="Detalhe" { (c.detalhe.as_deref().filter(|d| !d.is_empty()).unwrap_or("-")) " " span class="mudo" { "(" (c.criado_por) ")" } }
                        }
                    }
                    @if cs.is_empty() { tr { td colspan="7" data-r="" class="mudo" { "Nenhum comando ainda. Eles aparecem quando alguém usa \"Rodar agora\" numa automação." } } }
                }
            }
        }
    };
    pagina("Comandos", "/comandos", corpo).into_response()
}

// ---------- API do agente ----------

fn corpo_ou_erro(c: Result<Bytes, BytesRejection>) -> Result<Bytes, Box<Response>> {
    c.map_err(|r| {
        let status = r.status();
        if status == StatusCode::PAYLOAD_TOO_LARGE {
            Box::new(json_erro(status, &format!("corpo maior que {} MB", LIMITE_CORPO / 1024 / 1024)))
        } else {
            Box::new(json_erro(status, "corpo ilegível"))
        }
    })
}

async fn api_ingest(State(st): S, corpo: Result<Bytes, BytesRejection>) -> Response {
    let corpo = match corpo_ou_erro(corpo) {
        Ok(c) => c,
        Err(r) => return *r,
    };
    let p: dados::Ingest = match serde_json::from_slice(&corpo) {
        Ok(p) => p,
        Err(e) => return json_erro(StatusCode::BAD_REQUEST, &format!("JSON inválido: {e}")),
    };
    let mut cli = match st.db.client().await {
        Ok(c) => c,
        Err(m) => return json_erro_interno(&m),
    };
    match dados::ingerir(&mut cli, &p).await {
        Ok(r) => axum::Json(json!({ "fluxos": r.fluxos, "execucoes": r.execucoes, "batimentos": r.batimentos, "ignoradas": r.ignoradas }))
            .into_response(),
        Err(ErroIngest::Invalido(m)) => json_erro(StatusCode::BAD_REQUEST, &m),
        Err(ErroIngest::Banco(m)) => json_erro_interno(&m),
    }
}

async fn api_estado(State(st): S) -> Response {
    let cli = match st.db.client().await {
        Ok(c) => c,
        Err(m) => return json_erro_interno(&m),
    };
    match dados::estado_agente(&cli).await {
        Ok((pausados, comandos)) => {
            let cs: Vec<_> = comandos
                .iter()
                .map(|c| json!({ "id": c.id, "fluxo": c.fluxo, "acao": c.acao, "criado_em": c.criado_em.with_timezone(&Sao_Paulo).to_rfc3339(), "expira_em": c.expira_em.with_timezone(&Sao_Paulo).to_rfc3339() }))
                .collect();
            axum::Json(json!({ "pausados": pausados, "comandos": cs })).into_response()
        }
        Err(m) => json_erro_interno(&m),
    }
}

#[derive(Deserialize)]
struct Confirmacao {
    ok: bool,
    #[serde(default)]
    detalhe: String,
}

async fn api_confirmar(State(st): S, Path(id): Path<i64>, corpo: Result<Bytes, BytesRejection>) -> Response {
    let corpo = match corpo_ou_erro(corpo) {
        Ok(c) => c,
        Err(r) => return *r,
    };
    let c: Confirmacao = match serde_json::from_slice(&corpo) {
        Ok(c) => c,
        Err(e) => return json_erro(StatusCode::BAD_REQUEST, &format!("JSON inválido: {e}")),
    };
    let cli = match st.db.client().await {
        Ok(c) => c,
        Err(m) => return json_erro_interno(&m),
    };
    match dados::confirmar(&cli, id, c.ok, &c.detalhe).await {
        Ok(true) => axum::Json(json!({ "id": id })).into_response(),
        Ok(false) => json_erro(StatusCode::NOT_FOUND, "comando inexistente"),
        Err(m) => json_erro_interno(&m),
    }
}

/// Verificação agendada (cron): abre/resolve alertas de atraso, expira comandos e aplica a retenção.
async fn api_verificar(State(st): S) -> Response {
    let mut cli = match st.db.client().await {
        Ok(c) => c,
        Err(m) => return json_erro_interno(&m),
    };
    match alertas::verificar(&mut cli, Utc::now(), st.cfg().retencao_dias, st.notificador.as_ref()).await {
        Ok(r) => axum::Json(json!({
            "atrasados": r.atrasados, "abertos": r.abertos, "resolvidos": r.resolvidos,
            "comandos_expirados": r.comandos_expirados, "execucoes_apagadas": r.execucoes_apagadas,
        }))
        .into_response(),
        Err(m) => json_erro_interno(&m),
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn frase_do_topo() {
        assert_eq!(frase_resumo(0, 0, 0), "Tudo em dia");
        assert_eq!(frase_resumo(2, 1, 0), "2 falhas nas últimas 24 h, 1 atrasado");
        assert_eq!(frase_resumo(1, 3, 1), "1 falha nas últimas 24 h, 3 atrasados, 1 rodando além do normal");
    }

    #[test]
    fn destaca_erros_do_log() {
        for l in ["deu erro aqui", "ERROR: x", "Traceback (most recent call last):", "== EXIT=1 2026-11-30", "== EXIT=127", "3 falhas", "Falha na etapa"] {
            assert!(linha_com_erro(l), "{l}");
        }
        for l in ["tudo certo", "== EXIT=0 2026-11-30", "== 2026-11-30 DIARIO iniciado", ""] {
            assert!(!linha_com_erro(l), "{l}");
        }
    }
}
