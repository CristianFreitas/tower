//! Roteador axum: guarda de autenticação, API do agente e telas HTML (maud).

use crate::alertas::{self, Notificador};
use crate::conciliacao;
use crate::ferramentas::github;
use crate::mcp;
use crate::dados::{self, ErroIngest, Org, Papel, Rodar};
use crate::{agenda, auth, config::Config, db::{Bootstrap, Db}, estilo::CSS, svg, tempo};
use axum::{
    Form, Router,
    handler::Handler,
    body::Bytes,
    extract::{DefaultBodyLimit, FromRequestParts, Path, Query, Request, State, rejection::BytesRejection},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header, request::Parts},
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
/// Corpo do `POST /mcp`: uma chamada JSON-RPC pequena.
pub const LIMITE_MCP: usize = 64 * 1024;

/// Relógio do painel; os testes injetam um para vencer a janela de um lote sem esperar.
pub type Relogio = Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>;

pub struct Estado {
    pub cfg: Result<Config, String>,
    pub db: Db,
    pub notificador: Arc<dyn Notificador>,
    pub relogio: Relogio,
    /// Cliente de leitura do GitHub (base oficial; os testes apontam para um servidor falso).
    pub github: github::Cliente,
}

impl Estado {
    pub fn novo(cfg: Result<Config, String>) -> Arc<Estado> {
        Self::com_notificador(cfg, alertas::notificador_do_env())
    }
    pub fn com_notificador(cfg: Result<Config, String>, notificador: Arc<dyn Notificador>) -> Arc<Estado> {
        Self::completo(cfg, notificador, Arc::new(Utc::now))
    }
    pub fn completo(cfg: Result<Config, String>, notificador: Arc<dyn Notificador>, relogio: Relogio) -> Arc<Estado> {
        let (url, boot) = match &cfg {
            Ok(c) => (c.database_url.clone(), Some(Bootstrap { email: c.admin_email.clone(), senha: c.senha.clone(), token: c.token.clone() })),
            Err(_) => (String::new(), None),
        };
        Arc::new(Estado { cfg, db: Db::com_bootstrap(&url, boot), notificador, relogio, github: github::Cliente::oficial() })
    }
    /// Só para testes: troca a base do GitHub (servidor falso local).
    pub fn com_github(cfg: Result<Config, String>, base: &str) -> Arc<Estado> {
        let mut e = Self::novo(cfg);
        Arc::get_mut(&mut e).expect("estado recém-criado").github = github::Cliente::com_base(base);
        e
    }
    fn chave_cofre(&self) -> Option<&[u8; 32]> {
        self.cfg.as_ref().ok().and_then(|c| c.chave_cofre.as_ref())
    }
    fn cfg(&self) -> &Config {
        self.cfg.as_ref().expect("guarda garante config")
    }
    fn agora(&self) -> DateTime<Utc> {
        (self.relogio)()
    }
}

type S = State<Arc<Estado>>;

pub fn router(estado: Arc<Estado>) -> Router {
    Router::new()
        .route("/", get(inicio))
        .route("/login", get(login_form).post(login_enviar.layer(DefaultBodyLimit::max(LIMITE_LOGIN))))
        .route("/sair", post(sair))
        .route("/org/trocar", post(trocar_org))
        .route("/config/tokens", get(tokens_pagina).post(token_criar))
        .route("/config/tokens/{id}/revogar", post(token_revogar))
        .route("/config/membros", get(membros_pagina).post(membro_convidar))
        .route("/config/membros/{id}/papel", post(membro_papel))
        .route("/config/membros/{id}/remover", post(membro_remover))
        .route("/auditoria", get(auditoria_pagina))
        .route("/fluxos/{slug}", get(fluxo_pagina))
        .route("/fluxos/{slug}/pausar", post(pausar))
        .route("/fluxos/{slug}/rodar", get(rodar_confirma).post(rodar))
        .route("/fluxos/{slug}/notas", post(notas))
        .route("/execucoes/{id}", get(execucao_pagina))
        .route("/analises", get(analises))
        .route("/comandos", get(comandos_pagina))
        .route("/incidentes", get(incidentes_pagina))
        .route("/incidentes/{id}", get(incidente_pagina))
        .route("/incidentes/{id}/encerrar", post(incidente_encerrar))
        .route("/conexoes", get(conexoes::lista))
        .route("/conexoes/nova/github", get(conexoes::nova_form).post(conexoes::nova_criar))
        .route("/conexoes/nova/github/{id}/repos", get(conexoes::repos_form).post(conexoes::repos_salvar))
        .route("/conexoes/nova/github/{id}/testar", get(conexoes::testar_form).post(conexoes::testar))
        .route("/conexoes/{id}", get(conexoes::detalhe))
        .route("/conexoes/{id}/girar", post(conexoes::girar))
        .route("/conexoes/{id}/revogar", post(conexoes::revogar))
        .route("/mcp", post(mcp_post.layer(DefaultBodyLimit::max(LIMITE_MCP))))
        .route("/api/ingest", post(api_ingest))
        .route("/api/lotes", post(api_lote))
        .route("/api/confirmacoes", post(api_confirmacao))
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
    let Some(origem) = texto("origin") else {
        return false;
    };
    // Atrás do Vercel o `Host` pode ser o interno; o domínio público vem em `x-forwarded-host`.
    let hosts = [texto("host"), texto("x-forwarded-host")];
    origem.split_once("://").is_some_and(|(_, autoridade)| hosts.iter().flatten().any(|h| autoridade.eq_ignore_ascii_case(h.trim())))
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

/// Escopo que a rota da API exige do token (`None`: qualquer token válido).
fn escopo_da_rota(caminho: &str) -> Option<&'static str> {
    match caminho {
        "/api/ingest" | "/api/lotes" | "/api/confirmacoes" => Some("ingest"),
        "/api/agente/estado" | "/mcp" => Some("leitura"),
        c if c.starts_with("/api/agente/comandos/") => Some("comandos"),
        _ => None,
    }
}

/// Sessão do painel já resolvida pela guarda (usuário, organização ativa e papel).
#[derive(Clone)]
pub struct Painel {
    sessao_id: String,
    info: Arc<dados::SessaoInfo>,
}

impl Painel {
    pub fn org(&self) -> Org {
        self.info.org
    }
    fn usuario(&self) -> i64 {
        self.info.usuario_id
    }
}

/// Token da API já resolvido pela guarda (organização do token).
#[derive(Clone)]
pub struct Api {
    token_id: i64,
    org: Org,
}

impl FromRequestParts<Arc<Estado>> for Painel {
    type Rejection = Response;
    async fn from_request_parts(parts: &mut Parts, _: &Arc<Estado>) -> Result<Self, Response> {
        parts.extensions.get::<Painel>().cloned().ok_or_else(|| Redirect::to("/login").into_response())
    }
}

impl FromRequestParts<Arc<Estado>> for Api {
    type Rejection = Response;
    async fn from_request_parts(parts: &mut Parts, _: &Arc<Estado>) -> Result<Self, Response> {
        parts.extensions.get::<Api>().cloned().ok_or_else(|| json_erro(StatusCode::UNAUTHORIZED, "token inválido"))
    }
}

/// A organização vem sempre da sessão (painel) ou do token (API), nunca do pedido.
impl FromRequestParts<Arc<Estado>> for Org {
    type Rejection = Response;
    async fn from_request_parts(parts: &mut Parts, _: &Arc<Estado>) -> Result<Self, Response> {
        if let Some(p) = parts.extensions.get::<Painel>() {
            return Ok(p.org());
        }
        parts.extensions.get::<Api>().map(|a| a.org).ok_or_else(|| json_erro(StatusCode::UNAUTHORIZED, "sem organização"))
    }
}

fn negado() -> Response {
    pagina_erro(StatusCode::FORBIDDEN, "Seu papel nesta organização não permite esta ação.")
}

macro_rules! exigir {
    ($p:expr, $papel:expr) => {
        if $p.info.papel < $papel {
            return negado();
        }
    };
}

fn cookie_sessao_id(cfg: &Config, h: &HeaderMap) -> Option<String> {
    h.get(header::COOKIE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| auth::ler_cookie(v, auth::COOKIE))
        .and_then(|v| auth::verificar(&cfg.segredo, &v).map(str::to_string))
}

async fn guarda_interna(st: Arc<Estado>, mut req: Request, next: Next) -> Response {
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
    } else if caminho.starts_with("/api/") || caminho == "/mcp" {
        let Some(t) = bearer.filter(|t| !t.is_empty()) else {
            return json_erro(StatusCode::UNAUTHORIZED, "token inválido");
        };
        let cli = match st.db.client().await {
            Ok(c) => c,
            Err(m) => return json_erro_interno(&m),
        };
        // Revogado, vencido ou desconhecido: o mesmo 401.
        let acesso = match dados::token_por_hash(&cli, &auth::hash_token(t)).await {
            Ok(Some(a)) => a,
            Ok(None) => return json_erro(StatusCode::UNAUTHORIZED, "token inválido"),
            Err(m) => return json_erro_interno(&m),
        };
        if let Some(esc) = escopo_da_rota(&caminho)
            && !acesso.escopos.iter().any(|e| e == esc)
        {
            return json_erro(StatusCode::FORBIDDEN, &format!("o token não tem o escopo {esc}"));
        }
        drop(cli);
        req.extensions_mut().insert(Api { token_id: acesso.id, org: acesso.org });
    } else {
        if caminho != "/login" && caminho != "/sair" {
            let info = match cookie_sessao_id(cfg, h) {
                None => None,
                Some(id) => {
                    let cli = match st.db.client().await {
                        Ok(c) => c,
                        Err(m) => return erro_banco(m),
                    };
                    match dados::sessao_info(&cli, &id).await {
                        Ok(v) => v.map(|i| Painel { sessao_id: id, info: Arc::new(i) }),
                        Err(m) => return erro_banco(m),
                    }
                }
            };
            let Some(painel) = info else {
                return Redirect::to("/login").into_response();
            };
            req.extensions_mut().insert(painel);
        }
        // Ações do painel (POST) só valem quando partem do próprio painel (CSRF).
        let h = req.headers();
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
        "chave" => r#"<circle cx="8" cy="15" r="4"/><path d="M11 12l9-9M16 7l3 3M14 9l2 2"/>"#,
        "pessoas" => r#"<circle cx="9" cy="8" r="3.5"/><path d="M2.5 20c0-3.6 2.9-6 6.5-6s6.5 2.4 6.5 6M16 4.8a3.5 3.5 0 010 6.4M18 14.4c2 .8 3.5 2.6 3.5 5.6"/>"#,
        "lista" => r#"<path d="M8 6h13M8 12h13M8 18h13M3.5 6h.01M3.5 12h.01M3.5 18h.01"/>"#,
        "conexoes" => r#"<path d="M9 3v5M15 3v5M6 8h12v3a6 6 0 01-12 0zM12 17v4"/>"#,
        "alerta" => r#"<path d="M12 3.5l9.5 16.5h-19zM12 10v4.5M12 17.2h.01"/>"#,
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

fn pagina(ctx: Option<&Painel>, titulo: &str, ativo: &str, corpo: Markup) -> Markup {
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
                    @if let Some(c) = ctx {
                        div class="orgbox" {
                            b { (c.info.org_nome) }
                            span class="mudo" { (c.info.email) " · " (c.info.papel.texto()) }
                            @if c.info.orgs.len() > 1 {
                                form method="post" action="/org/trocar" {
                                    label class="so-leitor" for="org_id" { "Trocar de organização" }
                                    select id="org_id" name="org_id" {
                                        @for (id, nome) in &c.info.orgs { option value=(id) selected[*id == c.info.org.0] { (nome) } }
                                    }
                                    button type="submit" { "Trocar" }
                                }
                            }
                        }
                    }
                    nav aria-label="Principal" {
                        (item("/", "geral", "Visão geral")) (item("/analises", "analises", "Análises")) (item("/incidentes", "alerta", "Incidentes")) (item("/comandos", "comandos", "Comandos"))
                        @if ctx.is_some_and(|c| c.info.papel == Papel::Dono) {
                            (item("/conexoes", "conexoes", "Conexões")) (item("/config/tokens", "chave", "Tokens")) (item("/config/membros", "pessoas", "Membros")) (item("/auditoria", "lista", "Auditoria"))
                        }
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
    (status, pagina(None, "Erro", "", corpo)).into_response()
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

mod conexoes;

// ---------- login ----------

#[derive(Deserialize)]
struct LoginForm {
    #[serde(default)]
    email: String,
    #[serde(default)]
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
                        p class="mudo" { "Painel das automações. Entre com seu e-mail e sua senha." }
                        @if let Some(m) = erro { p class="aviso" role="alert" { (m) } }
                        form method="post" action="/login" {
                            p { label for="email" { "E-mail" } }
                            p { input type="email" id="email" name="email" autocomplete="username" autofocus required; }
                            p { label for="senha" { "Senha" } }
                            p { input type="password" id="senha" name="senha" autocomplete="current-password" required; }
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
    let email = dados::normalizar_email(&f.email);
    let usuario = tenta!(dados::usuario_por_email(&cli, &email).await);
    // Com e-mail desconhecido o argon2 roda do mesmo jeito: o tempo não revela quem tem conta.
    let hash = usuario.as_ref().map(|u| u.senha_hash.clone()).unwrap_or_else(|| auth::hash_falso().to_string());
    let senha = f.senha.clone();
    let certa = tokio::task::spawn_blocking(move || auth::conferir_senha(&hash, &senha)).await.unwrap_or(false) && usuario.is_some();
    let orgs = match &usuario {
        Some(u) => tenta!(dados::orgs_do_usuario(&cli, u.id).await),
        None => Vec::new(),
    };
    let (Some(u), true, false) = (&usuario, certa, orgs.is_empty()) else {
        tenta!(dados::registrar_falha_login(&cli, &ip).await);
        // Falha de quem existe fica na auditoria de cada organização dele (e-mail desconhecido só conta no limite por IP).
        if let Some(u) = &usuario {
            for (org, _, _) in &orgs {
                tenta!(dados::auditar(&cli, Org(*org), Some(u.id), None, "login_falho", &email, json!({ "ip": ip })).await);
            }
        }
        // Solta a conexão antes de dormir: o atraso não pode esgotar o pool.
        drop(cli);
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        return (StatusCode::UNAUTHORIZED, tela_login(Some("E-mail ou senha incorretos."))).into_response();
    };
    let org = Org(orgs[0].0);
    let id = tenta!(dados::criar_sessao(&cli, u.id, org, auth::VALIDADE_S).await);
    tenta!(dados::auditar(&cli, org, Some(u.id), None, "login_ok", &email, json!({ "ip": ip })).await);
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
    if let Some(id) = cookie_sessao_id(cfg, &headers) {
        let cli = cli!(st);
        if let Some(i) = tenta!(dados::sessao_info(&cli, &id).await) {
            tenta!(dados::auditar(&cli, i.org, Some(i.usuario_id), None, "sair", &i.email, json!({})).await);
        }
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

async fn inicio(State(st): S, p: Painel) -> Response {
    let cli = cli!(st);
    let resumos = tenta!(dados::resumos(&cli, p.org()).await);
    let k = tenta!(dados::kpis(&cli, p.org()).await);
    let n_incidentes = tenta!(conciliacao::contar_abertos(&cli, p.org()).await);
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
    let ok = atencao.is_empty() && k.falhas_24h == 0 && n_incidentes == 0;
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
            div class="kpi" { a href="/incidentes" { b { (n_incidentes) } span { "incidentes abertos" } } }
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
    pagina(Some(&p), "Visão geral", "/", corpo).into_response()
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

async fn fluxo_pagina(State(st): S, p: Painel, Path(slug): Path<String>, Query(q): Query<ConsultaFluxo>) -> Response {
    let cli = cli!(st);
    let Some(f) = tenta!(dados::fluxo(&cli, p.org(), &slug).await) else {
        return pagina_erro(StatusCode::NOT_FOUND, "Fluxo não encontrado.");
    };
    let pag = q.pagina.unwrap_or(1).clamp(1, dados::MAX_PAGINA);
    let (execs, total) = tenta!(dados::execucoes_do_fluxo(&cli, p.org(), &slug, pag).await);
    let ult = tenta!(dados::ultimas_30(&cli, p.org(), &slug).await);
    let por_dia = tenta!(dados::por_dia(&cli, p.org(), Some(&slug)).await);
    let pendente = tenta!(dados::comando_pendente(&cli, p.org(), &slug).await);
    let num = tenta!(dados::numeros_30d(&cli, p.org(), &slug).await);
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
            @if p.info.papel >= Papel::Operador { div class="acoes" {
                form method="post" action=(format!("{base}/pausar")) {
                    input type="hidden" name="pausado" value=(if f.pausado { "false" } else { "true" });
                    button type="submit" { (if f.pausado { "Retomar" } else { "Pausar" }) }
                }
                @if pendente {
                    button class="primario" type="button" disabled { "Rodar agora" }
                } @else {
                    a class="botao primario" href=(format!("{base}/rodar")) { "Rodar agora" }
                }
            } }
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
        @if p.info.papel >= Papel::Operador {
            form method="post" action=(format!("{base}/notas")) {
                label for="notas" class="mudo" style="font-weight:400" { "Anotações suas sobre esta automação (não vão para o agente)." }
                textarea id="notas" name="notas" { (f.notas) }
                p { button type="submit" { "Salvar notas" } }
            }
        } @else {
            p class="mudo" { "Anotações: " (if f.notas.is_empty() { "nenhuma" } else { &f.notas }) }
        }
    };
    pagina(Some(&p), &f.nome, "", corpo).into_response()
}

fn volta(slug: &str, aviso: &str) -> Response {
    Redirect::to(&format!("/fluxos/{}?aviso={aviso}", url_seg(slug))).into_response()
}

#[derive(Deserialize)]
struct PausaForm {
    pausado: bool,
}

async fn pausar(State(st): S, p: Painel, Path(slug): Path<String>, Form(f): Form<PausaForm>) -> Response {
    exigir!(p, Papel::Operador);
    let cli = cli!(st);
    if !tenta!(dados::definir_pausa(&cli, p.org(), &slug, f.pausado).await) {
        return pagina_erro(StatusCode::NOT_FOUND, "Fluxo não encontrado.");
    }
    tenta!(dados::auditar(&cli, p.org(), Some(p.usuario()), None, if f.pausado { "pausar" } else { "retomar" }, &slug, json!({})).await);
    volta(&slug, "pausa")
}

/// Página de confirmação antes do POST que enfileira o comando.
async fn rodar_confirma(State(st): S, p: Painel, Path(slug): Path<String>) -> Response {
    exigir!(p, Papel::Operador);
    let cli = cli!(st);
    let Some(f) = tenta!(dados::fluxo(&cli, p.org(), &slug).await) else {
        return pagina_erro(StatusCode::NOT_FOUND, "Fluxo não encontrado.");
    };
    let pendente = tenta!(dados::comando_pendente(&cli, p.org(), &slug).await);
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
    pagina(Some(&p), &format!("Rodar {}", f.nome), "", corpo).into_response()
}

async fn rodar(State(st): S, p: Painel, Path(slug): Path<String>) -> Response {
    exigir!(p, Papel::Operador);
    let cli = cli!(st);
    match tenta!(dados::rodar_agora(&cli, p.org(), &slug).await) {
        Rodar::Criado => {
            tenta!(dados::auditar(&cli, p.org(), Some(p.usuario()), None, "rodar", &slug, json!({})).await);
            volta(&slug, "rodar_ok")
        }
        Rodar::JaPendente => volta(&slug, "rodar_ja"),
        Rodar::SemFluxo => pagina_erro(StatusCode::NOT_FOUND, "Fluxo não encontrado."),
    }
}

#[derive(Deserialize)]
struct NotasForm {
    notas: String,
}

async fn notas(State(st): S, p: Painel, Path(slug): Path<String>, Form(f): Form<NotasForm>) -> Response {
    exigir!(p, Papel::Operador);
    let cli = cli!(st);
    if !tenta!(dados::salvar_notas(&cli, p.org(), &slug, &f.notas).await) {
        return pagina_erro(StatusCode::NOT_FOUND, "Fluxo não encontrado.");
    }
    tenta!(dados::auditar(&cli, p.org(), Some(p.usuario()), None, "nota", &slug, json!({ "tamanho": f.notas.chars().count() })).await);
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

async fn execucao_pagina(State(st): S, p: Painel, Path(id): Path<i64>) -> Response {
    let cli = cli!(st);
    let Some(x) = tenta!(dados::execucao(&cli, p.org(), id).await) else {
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
    pagina(Some(&p), &format!("Execução {}", x.id), "", corpo).into_response()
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

async fn analises(State(st): S, p: Painel) -> Response {
    let cli = cli!(st);
    let projetos = tenta!(dados::taxa_por_projeto(&cli, p.org()).await);
    let ranking = tenta!(dados::ranking_falhas(&cli, p.org()).await);
    let por_dia = tenta!(dados::por_dia(&cli, p.org(), None).await);
    let medias = tenta!(dados::duracao_media(&cli, p.org()).await);
    let calor = tenta!(dados::calor_falhas(&cli, p.org()).await);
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
    pagina(Some(&p), "Análises", "/analises", corpo).into_response()
}

// ---------- comandos ----------

fn rotulo_acao(a: &str) -> &str {
    if a == "rodar_agora" { "Rodar agora" } else { a }
}

async fn comandos_pagina(State(st): S, p: Painel) -> Response {
    let cli = cli!(st);
    let cs = tenta!(dados::comandos(&cli, p.org()).await);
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
    pagina(Some(&p), "Comandos", "/comandos", corpo).into_response()
}

// ---------- incidentes ----------

fn pilula_incidente(estado: &str) -> Markup {
    let (classe, ic, rotulo) = match estado {
        "aberto" => ("p-falha", "falha", "Aberto"),
        "recuperado" => ("p-sucesso", "sucesso", "Recuperado"),
        _ => ("p-pausado", "pausado", "Encerrado à mão"),
    };
    html! { span class=(format!("pilula {classe}")) { (icone(ic)) (rotulo) } }
}

fn rotulo_tipo(t: &str) -> &'static str {
    match t {
        "resultado_parcial" => "Resultado parcial",
        "atrasado" => "Atrasado",
        _ => "Falhou",
    }
}

fn faltando(l: &conciliacao::IncidenteLinha) -> String {
    if l.lote.is_some() { format!("{} de {} sem confirmação", (l.esperado - l.confirmado).max(0), l.esperado) } else { "-".into() }
}

fn tabela_incidentes(ls: &[conciliacao::IncidenteLinha], agora: DateTime<Utc>, vazio: &str) -> Markup {
    html! {
        div class="painel tab" {
            table class="tabela" {
                thead { tr { th { "Incidente" } th { "Fluxo" } th { "Lote" } th { "Tipo" } th { "Confirmado" } th { "Estado" } th { "Aberto" } } }
                tbody {
                    @for l in ls {
                        tr {
                            td data-r="Incidente" { a href=(format!("/incidentes/{}", l.id)) { "#" (l.id) } }
                            td data-r="Fluxo" { (l.fluxo) }
                            td data-r="Lote" { (l.lote.as_deref().unwrap_or("-")) }
                            td data-r="Tipo" { (rotulo_tipo(&l.tipo)) }
                            td data-r="Confirmado" { @if l.lote.is_some() { (l.confirmado) " de " (l.esperado) " (" (faltando(l)) ")" } @else { "-" } }
                            td data-r="Estado" { (pilula_incidente(&l.estado)) }
                            td data-r="Aberto" { (quando(l.aberto_em, agora)) }
                        }
                    }
                    @if ls.is_empty() { tr { td colspan="7" data-r="" class="mudo" { (vazio) } } }
                }
            }
        }
    }
}

async fn incidentes_pagina(State(st): S, p: Painel) -> Response {
    let cli = cli!(st);
    let agora = st.agora();
    let (abertos, outros) = tenta!(conciliacao::listar(&cli, p.org()).await);
    let esperando = tenta!(conciliacao::aguardando(&cli, p.org(), agora).await);
    let corpo = html! {
        div class="cab" { h1 { "Incidentes" } p { "Lotes que não chegaram inteiros dentro da janela e automações atrasadas. Fecham sozinhos quando tudo é confirmado." } }
        h2 { "Abertos" }
        (tabela_incidentes(&abertos, agora, "Nenhum incidente aberto."))
        @if !esperando.is_empty() {
            h2 { "Aguardando confirmação" }
            div class="painel tab" {
                table class="tabela" {
                    thead { tr { th { "Fluxo" } th { "Lote" } th { "Confirmado" } th { "Janela vence" } } }
                    tbody {
                        @for l in &esperando {
                            tr {
                                td data-r="Fluxo" { (l.fluxo) }
                                td data-r="Lote" { (l.lote) }
                                td data-r="Confirmado" { (l.confirmado) " de " (l.esperado) }
                                td data-r="Janela vence" { (quando(l.janela_ate, agora)) }
                            }
                        }
                    }
                }
            }
        }
        h2 { "Recuperados e encerrados" }
        (tabela_incidentes(&outros, agora, "Nada recuperado ainda."))
    };
    pagina(Some(&p), "Incidentes", "/incidentes", corpo).into_response()
}

async fn incidente_pagina(State(st): S, p: Painel, Path(id): Path<i64>) -> Response {
    let cli = cli!(st);
    let agora = st.agora();
    let Some(d) = tenta!(conciliacao::detalhe(&cli, p.org(), id).await) else {
        return pagina_erro(StatusCode::NOT_FOUND, "Incidente não encontrado.");
    };
    let i = &d.inc;
    let pode_encerrar = i.estado == "aberto" && p.info.papel >= Papel::Operador;
    let corpo = html! {
        a class="voltar" href="/incidentes" { "← Incidentes" }
        div class="cab" {
            h1 { "Incidente #" (i.id) " " (pilula_incidente(&i.estado)) }
            p { (rotulo_tipo(&i.tipo)) ": " (i.fluxo) @if let Some(l) = &i.lote { " / lote " (l) } }
        }
        @if i.lote.is_some() {
            div class="kpis" {
                div class="kpi" { b { (i.esperado) } span { "esperado" } }
                div class="kpi" { b { (i.confirmado) } span { "confirmado" } }
                div class="kpi" { b { (d.faltam) } span { "faltando" } }
            }
        }
        @if let Some(n) = &d.nota { p { b { "Nota do encerramento: " } (n) } }
        @if i.lote.is_some() {
            h2 { "Itens sem confirmação" }
            div class="painel" {
                @if d.faltantes.is_empty() { p class="mudo" { "Nenhum: todos os itens foram confirmados." } }
                @else {
                    p class="mudo" { "Só os 8 primeiros caracteres do hash de cada item (a Tower nunca guarda o ID original)." }
                    p { @for h in &d.faltantes { code { (h) } " " } }
                    @if d.faltam > d.faltantes.len() as i64 { p class="mudo" { "e mais " (d.faltam - d.faltantes.len() as i64) } }
                }
            }
        }
        h2 { "Linha do tempo" }
        div class="painel tab" {
            table class="tabela" {
                thead { tr { th { "Quando" } th { "O que aconteceu" } } }
                tbody {
                    @for (quando_ev, txt) in &d.linha_do_tempo {
                        tr { td data-r="Quando" { (quando(*quando_ev, agora)) " " span class="mudo" { "(" (tempo::curto(*quando_ev)) ")" } } td data-r="O que aconteceu" { (txt) } }
                    }
                }
            }
        }
        @if pode_encerrar {
            h2 { "Encerrar à mão" }
            form class="painel" method="post" action=(format!("/incidentes/{}/encerrar", i.id)) {
                label for="nota" { "Nota (obrigatória): por que está encerrando" }
                input id="nota" name="nota" type="text" maxlength="500" required;
                button type="submit" { "Encerrar incidente" }
            }
        }
    };
    pagina(Some(&p), &format!("Incidente {id}"), "/incidentes", corpo).into_response()
}

#[derive(Deserialize)]
struct EncerrarForm {
    #[serde(default)]
    nota: String,
}

async fn incidente_encerrar(State(st): S, p: Painel, Path(id): Path<i64>, Form(f): Form<EncerrarForm>) -> Response {
    exigir!(p, Papel::Operador);
    let nota = dados::limpa(f.nota.trim());
    if nota.is_empty() {
        return pagina_erro(StatusCode::BAD_REQUEST, "Para encerrar à mão é preciso escrever uma nota.");
    }
    if nota.chars().count() > 500 {
        return pagina_erro(StatusCode::BAD_REQUEST, "A nota passa de 500 caracteres.");
    }
    let mut cli = cli!(st);
    match tenta!(conciliacao::encerrar(&mut cli, p.org(), id, p.usuario(), &nota, st.agora()).await) {
        conciliacao::Encerro::Ok => Redirect::to(&format!("/incidentes/{id}")).into_response(),
        conciliacao::Encerro::NaoEncontrado => pagina_erro(StatusCode::NOT_FOUND, "Incidente não encontrado."),
        conciliacao::Encerro::NaoEstaAberto => pagina_erro(StatusCode::CONFLICT, "Este incidente já não está aberto."),
    }
}

// ---------- organização: troca, tokens, membros, auditoria ----------

#[derive(Deserialize)]
struct TrocaOrg {
    org_id: i64,
}

async fn trocar_org(State(st): S, p: Painel, Form(f): Form<TrocaOrg>) -> Response {
    let cli = cli!(st);
    if !tenta!(dados::trocar_org_sessao(&cli, &p.sessao_id, p.usuario(), f.org_id).await) {
        return negado();
    }
    Redirect::to("/").into_response()
}

/// Respostas que mostram um segredo uma única vez não podem ficar em cache.
fn sem_cache(r: Response) -> Response {
    let mut r = r;
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

async fn tokens_pagina(State(st): S, p: Painel) -> Response {
    exigir!(p, Papel::Dono);
    let cli = cli!(st);
    visao_tokens(&p, &cli, None).await
}

async fn visao_tokens(p: &Painel, cli: &tokio_postgres::Client, novo: Option<(&str, &str)>) -> Response {
    let ts = tenta!(dados::tokens(cli, p.org()).await);
    let agora = Utc::now();
    let corpo = html! {
        div class="cab" { h1 { "Tokens" } p { "Chaves que o agente local usa para falar com o Tower. Cada token vale só para esta organização e para os escopos marcados." } }
        @if let Some((nome, valor)) = novo {
            div class="painel" role="status" {
                h2 { "Token criado: " (nome) }
                p class="aviso" { "Copie agora. Este valor não será mostrado de novo." }
                p { code { (valor) } }
            }
        }
        div class="painel" {
            h2 { "Novo token" }
            form method="post" action="/config/tokens" {
                p { label for="nome" { "Nome" } }
                p { input type="text" id="nome" name="nome" maxlength="80" required; }
                fieldset {
                    legend { "Escopos" }
                    p { label { input type="checkbox" name="ingest" value="1" checked; " ingest (enviar execuções)" } }
                    p { label { input type="checkbox" name="leitura" value="1" checked; " leitura (ler o estado do agente)" } }
                    p { label { input type="checkbox" name="comandos" value="1" checked; " comandos (confirmar comandos)" } }
                }
                p { label for="dias" { "Validade em dias (vazio: não vence)" } }
                p { input type="number" id="dias" name="dias" min="1" max="3650"; }
                button class="primario" type="submit" { "Criar token" }
            }
        }
        div class="painel tab" {
            table class="tabela" {
                thead { tr { th { "Nome" } th { "Escopos" } th { "Criado" } th { "Último uso" } th { "Estado" } th { "" } } }
                tbody {
                    @for t in &ts {
                        tr {
                            td data-r="Nome" { (t.nome) }
                            td data-r="Escopos" { (t.escopos.join(", ")) }
                            td data-r="Criado" { (quando(t.criado_em, agora)) }
                            td data-r="Último uso" { (quando_opt(t.ultimo_uso, agora)) }
                            td data-r="Estado" {
                                @if t.revogado_em.is_some() { "Revogado" }
                                @else if t.expira_em.is_some_and(|e| e <= agora) { "Vencido" }
                                @else { "Ativo" @if let Some(e) = t.expira_em { " (vence " (tempo::curto(e)) ")" } }
                            }
                            td data-r="" {
                                @if t.revogado_em.is_none() {
                                    form method="post" action=(format!("/config/tokens/{}/revogar", t.id)) { button type="submit" { "Revogar" } }
                                }
                            }
                        }
                    }
                    @if ts.is_empty() { tr { td colspan="6" data-r="" class="mudo" { "Nenhum token." } } }
                }
            }
        }
    };
    sem_cache(pagina(Some(p), "Tokens", "/config/tokens", corpo).into_response())
}

#[derive(Deserialize)]
struct TokenForm {
    nome: String,
    #[serde(default)]
    ingest: Option<String>,
    #[serde(default)]
    leitura: Option<String>,
    #[serde(default)]
    comandos: Option<String>,
    #[serde(default)]
    dias: String,
}

async fn token_criar(State(st): S, p: Painel, Form(f): Form<TokenForm>) -> Response {
    exigir!(p, Papel::Dono);
    let cli = cli!(st);
    let nome = f.nome.trim().to_string();
    let escopos: Vec<String> =
        [("ingest", &f.ingest), ("leitura", &f.leitura), ("comandos", &f.comandos)].iter().filter(|(_, v)| v.is_some()).map(|(n, _)| n.to_string()).collect();
    if nome.is_empty() || nome.chars().count() > 80 || escopos.is_empty() {
        return pagina_erro(StatusCode::BAD_REQUEST, "Informe um nome (até 80 caracteres) e ao menos um escopo.");
    }
    let dias = match f.dias.trim() {
        "" => None,
        d => match d.parse::<i64>() {
            Ok(n) if (1..=3650).contains(&n) => Some(n),
            _ => return pagina_erro(StatusCode::BAD_REQUEST, "Validade inválida (1 a 3650 dias)."),
        },
    };
    let (id, valor) = tenta!(dados::criar_token(&cli, p.org(), &nome, &escopos, dias).await);
    tenta!(dados::auditar(&cli, p.org(), Some(p.usuario()), None, "token_criar", &format!("#{id} {nome}"), json!({ "escopos": escopos, "dias": dias })).await);
    visao_tokens(&p, &cli, Some((&nome, &valor))).await
}

async fn token_revogar(State(st): S, p: Painel, Path(id): Path<i64>) -> Response {
    exigir!(p, Papel::Dono);
    let cli = cli!(st);
    if tenta!(dados::revogar_token(&cli, p.org(), id).await) {
        tenta!(dados::auditar(&cli, p.org(), Some(p.usuario()), None, "token_revogar", &format!("#{id}"), json!({})).await);
    }
    Redirect::to("/config/tokens").into_response()
}

async fn membros_pagina(State(st): S, p: Painel) -> Response {
    exigir!(p, Papel::Dono);
    let cli = cli!(st);
    visao_membros(&p, &cli, None, None).await
}

async fn visao_membros(p: &Painel, cli: &tokio_postgres::Client, aviso: Option<String>, novo: Option<(&str, &str)>) -> Response {
    let ms = tenta!(dados::membros(cli, p.org()).await);
    let opcoes = |atual: Option<Papel>| {
        html! { @for x in [Papel::Leitor, Papel::Operador, Papel::Dono] { option value=(x.texto()) selected[atual == Some(x)] { (x.texto()) } } }
    };
    let corpo = html! {
        div class="cab" { h1 { "Membros" } p { "Quem acessa esta organização e com qual papel. Leitor só vê; operador pausa, roda e anota; dono também gerencia tokens e membros." } }
        @if let Some(a) = &aviso { p class="aviso" role="alert" { (a) } }
        @if let Some((email, senha)) = novo {
            div class="painel" role="status" {
                h2 { "Convite criado: " (email) }
                p class="aviso" { "Senha inicial (mostrada uma única vez, passe por um canal seguro):" }
                p { code { (senha) } }
            }
        }
        div class="painel" {
            h2 { "Convidar por e-mail" }
            form method="post" action="/config/membros" {
                p { label for="email" { "E-mail" } }
                p { input type="email" id="email" name="email" required; }
                p { label for="papel" { "Papel" } }
                p { select id="papel" name="papel" { (opcoes(Some(Papel::Leitor))) } }
                button class="primario" type="submit" { "Convidar" }
            }
        }
        div class="painel tab" {
            table class="tabela" {
                thead { tr { th { "E-mail" } th { "Papel" } th { "" } } }
                tbody {
                    @for m in &ms {
                        tr {
                            td data-r="E-mail" { (m.email) }
                            td data-r="Papel" {
                                form method="post" action=(format!("/config/membros/{}/papel", m.usuario_id)) {
                                    select name="papel" aria-label=(format!("Papel de {}", m.email)) { (opcoes(Some(m.papel))) }
                                    " " button type="submit" { "Mudar" }
                                }
                            }
                            td data-r="" { form method="post" action=(format!("/config/membros/{}/remover", m.usuario_id)) { button type="submit" { "Remover" } } }
                        }
                    }
                }
            }
        }
    };
    sem_cache(pagina(Some(p), "Membros", "/config/membros", corpo).into_response())
}

#[derive(Deserialize)]
struct ConviteForm {
    email: String,
    papel: String,
}

async fn membro_convidar(State(st): S, p: Painel, Form(f): Form<ConviteForm>) -> Response {
    exigir!(p, Papel::Dono);
    let mut cli = cli!(st);
    let email = dados::normalizar_email(&f.email);
    let Some(papel) = Papel::de_texto(&f.papel) else {
        return visao_membros(&p, &cli, Some("Papel inválido.".into()), None).await;
    };
    if !dados::email_valido(&email) {
        return visao_membros(&p, &cli, Some("E-mail inválido.".into()), None).await;
    }
    let (convite, uid) = tenta!(dados::convidar(&mut cli, p.org(), &email, papel, auth::hash_senha).await);
    if matches!(convite, dados::Convite::JaMembro) {
        return visao_membros(&p, &cli, Some(format!("{email} já é membro desta organização.")), None).await;
    }
    tenta!(dados::auditar(&cli, p.org(), Some(p.usuario()), None, "membro_convidar", &email, json!({ "papel": papel.texto(), "usuario_id": uid })).await);
    match convite {
        dados::Convite::Novo(senha) => visao_membros(&p, &cli, None, Some((&email, &senha))).await,
        _ => visao_membros(&p, &cli, Some(format!("{email} já tinha conta e entrou na organização com a senha que já usa.")), None).await,
    }
}

#[derive(Deserialize)]
struct PapelForm {
    papel: String,
}

fn texto_mudanca(m: &dados::MudancaMembro) -> Option<&'static str> {
    match m {
        dados::MudancaMembro::Feito => None,
        dados::MudancaMembro::NaoEncontrado => Some("Membro não encontrado."),
        dados::MudancaMembro::UltimoDono => Some("A organização precisa de ao menos um dono."),
    }
}

async fn membro_papel(State(st): S, p: Painel, Path(uid): Path<i64>, Form(f): Form<PapelForm>) -> Response {
    exigir!(p, Papel::Dono);
    let cli = cli!(st);
    let Some(papel) = Papel::de_texto(&f.papel) else {
        return visao_membros(&p, &cli, Some("Papel inválido.".into()), None).await;
    };
    let r = tenta!(dados::mudar_papel(&cli, p.org(), uid, papel).await);
    if let Some(m) = texto_mudanca(&r) {
        return visao_membros(&p, &cli, Some(m.into()), None).await;
    }
    tenta!(dados::auditar(&cli, p.org(), Some(p.usuario()), None, "membro_papel", &format!("usuário #{uid}"), json!({ "papel": papel.texto() })).await);
    Redirect::to("/config/membros").into_response()
}

async fn membro_remover(State(st): S, p: Painel, Path(uid): Path<i64>) -> Response {
    exigir!(p, Papel::Dono);
    let cli = cli!(st);
    let r = tenta!(dados::remover_membro(&cli, p.org(), uid).await);
    if let Some(m) = texto_mudanca(&r) {
        return visao_membros(&p, &cli, Some(m.into()), None).await;
    }
    tenta!(dados::auditar(&cli, p.org(), Some(p.usuario()), None, "membro_remover", &format!("usuário #{uid}"), json!({})).await);
    Redirect::to("/config/membros").into_response()
}

async fn auditoria_pagina(State(st): S, p: Painel) -> Response {
    exigir!(p, Papel::Dono);
    let cli = cli!(st);
    let linhas = tenta!(dados::auditoria(&cli, p.org()).await);
    let agora = Utc::now();
    let corpo = html! {
        div class="cab" { h1 { "Auditoria" } p { "As últimas 200 ações desta organização: logins, pausas, execuções pedidas, notas, tokens e membros." } }
        div class="painel tab" {
            table class="tabela" {
                thead { tr { th { "Quando" } th { "Quem" } th { "Ação" } th { "Alvo" } th { "Detalhe" } } }
                tbody {
                    @for l in &linhas {
                        tr {
                            td data-r="Quando" { (quando(l.em, agora)) " " span class="mudo" { "(" (tempo::curto(l.em)) ")" } }
                            td data-r="Quem" { (l.quem) }
                            td data-r="Ação" { (l.acao) }
                            td data-r="Alvo" { (l.alvo) }
                            td data-r="Detalhe" { @if l.detalhe.as_object().is_some_and(|o| o.is_empty()) { "-" } @else { code { (l.detalhe.to_string()) } } }
                        }
                    }
                    @if linhas.is_empty() { tr { td colspan="5" data-r="" class="mudo" { "Nada registrado ainda." } } }
                }
            }
        }
    };
    pagina(Some(&p), "Auditoria", "/auditoria", corpo).into_response()
}

// ---------- API do agente ----------

/// Servidor MCP (`POST /mcp`): o token (escopo `leitura`) já foi conferido pela guarda.
async fn mcp_post(State(st): S, api: Api, corpo: Result<Bytes, BytesRejection>) -> Response {
    let corpo = match corpo_ou_erro(corpo) {
        Ok(c) => c,
        Err(r) => return *r,
    };
    let cli = match st.db.client().await {
        Ok(c) => c,
        Err(m) => return json_erro_interno(&m),
    };
    let n = match mcp::contar_chamada(&cli, api.token_id, st.agora().timestamp().div_euclid(60)).await {
        Ok(n) => n,
        Err(m) => return json_erro_interno(&m),
    };
    if n > mcp::LIMITE_POR_MINUTO {
        let mut r = json_erro(StatusCode::TOO_MANY_REQUESTS, "limite de 60 chamadas por minuto por token");
        r.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from_static("60"));
        return r;
    }
    match mcp::tratar(&cli, api.org, &corpo).await {
        mcp::Saida::Aceito => StatusCode::ACCEPTED.into_response(),
        mcp::Saida::Json(v) => axum::Json(v).into_response(),
    }
}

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

async fn api_ingest(State(st): S, org: Org, corpo: Result<Bytes, BytesRejection>) -> Response {
    let corpo = match corpo_ou_erro(corpo) {
        Ok(c) => c,
        Err(r) => return *r,
    };
    let ing: dados::Ingest = match serde_json::from_slice(&corpo) {
        Ok(p) => p,
        Err(e) => return json_erro(StatusCode::BAD_REQUEST, &format!("JSON inválido: {e}")),
    };
    let mut cli = match st.db.client().await {
        Ok(c) => c,
        Err(m) => return json_erro_interno(&m),
    };
    match dados::ingerir(&mut cli, org, &ing).await {
        Ok(r) => axum::Json(json!({ "fluxos": r.fluxos, "execucoes": r.execucoes, "batimentos": r.batimentos, "ignoradas": r.ignoradas }))
            .into_response(),
        Err(ErroIngest::Invalido(m)) => json_erro(StatusCode::BAD_REQUEST, &m),
        Err(ErroIngest::Banco(m)) => json_erro_interno(&m),
    }
}

async fn api_estado(State(st): S, org: Org) -> Response {
    let cli = match st.db.client().await {
        Ok(c) => c,
        Err(m) => return json_erro_interno(&m),
    };
    match dados::estado_agente(&cli, org).await {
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

async fn api_confirmar(State(st): S, api: Api, Path(id): Path<i64>, corpo: Result<Bytes, BytesRejection>) -> Response {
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
    match dados::confirmar(&cli, api.org, id, c.ok, &c.detalhe).await {
        Ok(true) => {
            let det = json!({ "ok": c.ok, "detalhe": c.detalhe.chars().take(200).collect::<String>() });
            if let Err(m) = dados::auditar(&cli, api.org, None, Some(api.token_id), "comando_confirmado", &id.to_string(), det).await {
                return json_erro_interno(&m);
            }
            axum::Json(json!({ "id": id })).into_response()
        }
        Ok(false) => json_erro(StatusCode::NOT_FOUND, "comando inexistente"),
        Err(m) => json_erro_interno(&m),
    }
}

#[derive(Deserialize)]
struct LoteCorpo {
    fluxo: String,
    lote: String,
    ids_hash: Vec<String>,
    janela_min: Option<i64>,
}

#[derive(Deserialize)]
struct ConfirmacaoCorpo {
    fluxo: String,
    lote: String,
    ids_hash: Vec<String>,
}

/// Abre (ou completa, de forma idempotente) um lote com os hashes dos IDs esperados.
async fn api_lote(State(st): S, org: Org, corpo: Result<Bytes, BytesRejection>) -> Response {
    let corpo = match corpo_ou_erro(corpo) {
        Ok(c) => c,
        Err(r) => return *r,
    };
    let c: LoteCorpo = match serde_json::from_slice(&corpo) {
        Ok(c) => c,
        Err(e) => return json_erro(StatusCode::BAD_REQUEST, &format!("JSON inválido: {e}")),
    };
    let validado = conciliacao::validar_chave(&c.fluxo, &c.lote)
        .and_then(|_| conciliacao::validar_hashes(&c.ids_hash))
        .and_then(|h| conciliacao::validar_janela(c.janela_min).map(|j| (h, j)));
    let (hashes, janela) = match validado {
        Ok(v) => v,
        Err(m) => return json_erro(StatusCode::BAD_REQUEST, &m),
    };
    let mut cli = match st.db.client().await {
        Ok(c) => c,
        Err(m) => return json_erro_interno(&m),
    };
    let agora = st.agora();
    let r = match conciliacao::registrar_lote(&mut cli, org, &c.fluxo, &c.lote, &hashes, janela, agora).await {
        Ok(r) => r,
        Err(m) => return json_erro_interno(&m),
    };
    axum::Json(json!({
        "fluxo": c.fluxo, "lote": c.lote, "esperado": r.esperado, "novos": r.novos, "criado": r.criado,
        "janela_ate": r.janela_ate.with_timezone(&Sao_Paulo).to_rfc3339(),
    }))
    .into_response()
}

/// Confirma itens de um lote; avalia o lote na hora (recuperação comprovada) e avisa se algo mudou.
async fn api_confirmacao(State(st): S, org: Org, corpo: Result<Bytes, BytesRejection>) -> Response {
    let corpo = match corpo_ou_erro(corpo) {
        Ok(c) => c,
        Err(r) => return *r,
    };
    let c: ConfirmacaoCorpo = match serde_json::from_slice(&corpo) {
        Ok(c) => c,
        Err(e) => return json_erro(StatusCode::BAD_REQUEST, &format!("JSON inválido: {e}")),
    };
    let validado = conciliacao::validar_chave(&c.fluxo, &c.lote).and_then(|_| conciliacao::validar_hashes(&c.ids_hash));
    let hashes = match validado {
        Ok(h) => h,
        Err(m) => return json_erro(StatusCode::BAD_REQUEST, &m),
    };
    let mut cli = match st.db.client().await {
        Ok(c) => c,
        Err(m) => return json_erro_interno(&m),
    };
    let agora = st.agora();
    let r = match conciliacao::confirmar(&mut cli, org, &c.fluxo, &c.lote, &hashes, agora).await {
        Ok(conciliacao::Confirmacao::LoteInexistente) => return json_erro(StatusCode::NOT_FOUND, "lote inexistente"),
        Ok(conciliacao::Confirmacao::Ok { recebidos, confirmados, ja_confirmados, ignorados, esperado, confirmado_total }) => {
            json!({ "recebidos": recebidos, "confirmados": confirmados, "ja_confirmados": ja_confirmados, "ignorados": ignorados,
                    "esperado": esperado, "confirmado_total": confirmado_total })
        }
        Err(m) => return json_erro_interno(&m),
    };
    if let Err(m) = conciliacao::avaliar(&mut cli, org, Some((&c.fluxo, &c.lote)), agora).await {
        return json_erro_interno(&m);
    }
    if let Err(m) = conciliacao::notificar_pendentes(&cli, org, st.notificador.as_ref(), agora).await {
        return json_erro_interno(&m);
    }
    axum::Json(r).into_response()
}

/// Verificação agendada (cron): abre/resolve alertas de atraso, expira comandos e aplica a retenção.
async fn api_verificar(State(st): S) -> Response {
    let mut cli = match st.db.client().await {
        Ok(c) => c,
        Err(m) => return json_erro_interno(&m),
    };
    match alertas::verificar(&mut cli, st.agora(), st.cfg().retencao_dias, st.notificador.as_ref()).await {
        Ok(r) => axum::Json(json!({
            "atrasados": r.atrasados, "abertos": r.abertos, "resolvidos": r.resolvidos,
            "comandos_expirados": r.comandos_expirados, "execucoes_apagadas": r.execucoes_apagadas,
            "lotes_abertos": r.lotes_abertos, "lotes_recuperados": r.lotes_recuperados,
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
