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
        .route("/", get(operacao::inicio))
        .route("/relatorio", get(relatorio::relatorio_pagina))
        .route("/agentes", get(agentes::agentes_pagina))
        .route("/agentes/{slug}", get(agentes::agente_pagina))
        .route("/agentes/{slug}/fragmento", get(agentes::agente_fragmento))
        .route("/agentes/{slug}/ligar", post(agentes::agente_ligar))
        .route("/agentes/{slug}/rodar", post(agentes::agente_rodar))
        .route("/agentes/{slug}/execucoes/{id}/pausar", post(agentes::agente_pausar))
        .route("/agentes/{slug}/execucoes/{id}/retomar", post(agentes::agente_retomar))
        .route("/permissoes", get(agentes::permissoes_pagina))
        .route("/conectar", get(onboarding::conectar_pagina))
        .route("/conectar/teste", post(onboarding::evento_teste))
        .route("/estatico/{arquivo}", get(estatico))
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

pub const CSP: &str = "default-src 'self'; style-src 'unsafe-inline'; font-src 'self'; img-src 'self' data:; form-action 'self'";

static FONTE_WOFF2: &[u8] = include_bytes!("../static/HankenGrotesk-latin.woff2");
static FONTE_LICENCA: &[u8] = include_bytes!("../static/OFL.txt");

/// Arquivos estáticos embutidos (fonte e licença); públicos e imutáveis.
async fn estatico(Path(arquivo): Path<String>) -> Response {
    let (tipo, corpo): (&'static str, &'static [u8]) = match arquivo.as_str() {
        "HankenGrotesk-latin.woff2" => ("font/woff2", FONTE_WOFF2),
        "OFL.txt" => ("text/plain; charset=utf-8", FONTE_LICENCA),
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    let mut r = Response::new(axum::body::Body::from(corpo));
    r.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static(tipo));
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("public, max-age=31536000, immutable"));
    r
}

async fn guarda(State(st): S, req: Request, next: Next) -> Response {
    let mut r = guarda_interna(st, req, next).await;
    let h = r.headers_mut();
    h.insert("x-frame-options", HeaderValue::from_static("DENY"));
    if !h.contains_key("content-security-policy") {
        h.insert("content-security-policy", HeaderValue::from_static(CSP));
    }
    h.insert("referrer-policy", HeaderValue::from_static("no-referrer"));
    h.insert("x-content-type-options", HeaderValue::from_static("nosniff"));
    // Páginas do painel mostram dado vivo (e às vezes um segredo uma única vez): nunca em cache.
    if !h.contains_key(header::CACHE_CONTROL) {
        h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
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
        if caminho != "/login" && caminho != "/sair" && !caminho.starts_with("/estatico/") {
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
                if caminho.ends_with("/fragmento") {
                    return texto(StatusCode::UNAUTHORIZED, "sessão necessária");
                }
                return Redirect::to("/login").into_response();
            };
            req.extensions_mut().insert(painel);
        }
        // Ações do painel (POST) só valem quando partem do próprio painel (CSRF).
        let h = req.headers();
        if caminho != "/login" && !matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS) && !mesma_origem(h) {
            return texto(StatusCode::FORBIDDEN, "origem não permitida");
        }
        // Organização de demonstração: nenhuma escrita, nem de dono de outra organização (só sair e trocar de org).
        let escrita = !matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS);
        if escrita && !matches!(caminho.as_str(), "/login" | "/sair" | "/org/trocar") && req.extensions().get::<Painel>().is_some_and(|p| p.info.demo) {
            return pagina_erro(StatusCode::FORBIDDEN, "Esta é a demonstração: os dados são fictícios e nada pode ser alterado aqui. Troque de organização para agir.");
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
        "parcial" => r#"<circle cx="6" cy="6" r="5"/><path d="M6 1v10" /><path d="M6 1a5 5 0 010 10z" fill="currentColor"/>"#,
        "velho" => r#"<circle cx="6" cy="6" r="5"/><path d="M2.6 9.4l6.8-6.8"/>"#,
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

/// Selo de estado com classe, forma e texto próprios (estado nunca só por cor).
fn selo_estado(classe: &str, forma: &str, texto: &str) -> Markup {
    html! { span class=(format!("pilula p-{classe}")) { (icone(forma)) (texto) } }
}

fn pilula_status(st: Option<&str>) -> Markup {
    pilula(st.unwrap_or("vazio"))
}

const LOGO: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 3.5v17M8.5 20.5h7M8.5 9.5L12 3.5l3.5 6M6.5 16L12 9l5.5 7"/></svg>"#;

const FAVICON: &str = "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 32 32'%3E%3Crect width='32' height='32' fill='%230d0d0c'/%3E%3Cpath d='M16 6v20M11.5 26h9M11.5 13L16 6l4.5 7M9 21l7-9 7 9' fill='none' stroke='%23ffe600' stroke-width='2.4' stroke-linecap='round' stroke-linejoin='round'/%3E%3C/svg%3E";

fn cabeca(titulo: &str) -> Markup {
    html! {
        meta charset="utf-8";
        meta name="viewport" content="width=device-width, initial-scale=1";
        meta name="color-scheme" content="light dark";
        link rel="icon" href=(FAVICON);
        link rel="preload" href="/estatico/HankenGrotesk-latin.woff2" as="font" type="font/woff2" crossorigin;
        title { (titulo) " - Tower" }
        style { (PreEscaped(CSS)) }
    }
}

fn pagina(ctx: Option<&Painel>, titulo: &str, ativo: &str, corpo: Markup) -> Markup {
    let operador = ctx.is_some_and(|c| c.info.papel >= Papel::Operador);
    let dono = ctx.is_some_and(|c| c.info.papel == Papel::Dono);
    let mut itens: Vec<(&str, &str)> = vec![("/", "Operação"), ("/incidentes", "Incidentes"), ("/agentes", "Agentes")];
    if operador {
        itens.push(("/conexoes", "Conexões"));
    }
    itens.push(("/relatorio", "Relatório"));
    itens.push(("/permissoes", "Permissões"));
    itens.push(("/conectar", "Conectar"));
    let ativo_nav = |href: &str| ativo == href || (href != "/" && ativo.starts_with(href));
    let links = html! {
        @for (href, nome) in &itens {
            @if ativo_nav(href) { a class="nav" href=(href) aria-current="page" { (nome) } }
            @else { a class="nav" href=(href) { (nome) } }
        }
    };
    html! {
        (DOCTYPE)
        html lang="pt-BR" {
            head { (cabeca(titulo)) }
            body {
                a class="pular" href="#conteudo" { "Ir para o conteúdo" }
                header class="topo-app" {
                    a class="marca" href="/" aria-label="Tower, operação" { span class="logo" { (PreEscaped(LOGO)) } "Tower" }
                    nav class="nav-desk" aria-label="Principal" { (links) }
                    @if let Some(c) = ctx {
                        div class="quem" {
                            @if c.info.demo { span class="fic" { "Dados fictícios" } }
                            span class="org-nome" { (c.info.org_nome) }
                            details class="conta" {
                                summary { (c.info.email) }
                                div class="gaveta" {
                                    p { (c.info.org_nome) " · " (c.info.papel.texto()) }
                                    @if c.info.orgs.len() > 1 {
                                        form class="troca" method="post" action="/org/trocar" {
                                            label for="org_id" { "Trocar de organização" }
                                            select id="org_id" name="org_id" {
                                                @for (id, nome) in &c.info.orgs { option value=(id) selected[*id == c.info.org.0] { (nome) } }
                                            }
                                            button type="submit" { "Trocar" }
                                        }
                                    }
                                    a href="/analises" { "Análises" }
                                    a href="/comandos" { "Comandos" }
                                    @if dono {
                                        a href="/config/tokens" { "Tokens" }
                                        a href="/config/membros" { "Membros" }
                                        a href="/auditoria" { "Auditoria" }
                                    }
                                    form method="post" action="/sair" { button type="submit" { "Sair" } }
                                }
                            }
                        }
                        details class="menu-m" {
                            summary { "Menu" }
                            nav aria-label="Principal (celular)" { (links) }
                        }
                    }
                }
                @if ctx.is_some_and(|c| c.info.demo) { (crate::demo::faixa()) }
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
        p { a class="botao" href="/" { "Voltar à operação" } }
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

mod agentes;
mod conexoes;
mod onboarding;
mod operacao;
mod relatorio;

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
                        h1 { "Entrar" }
                        p class="mudo" { "Painel das automações e dos agentes. Entre com seu e-mail e sua senha." }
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
        tenta!(dados::registrar_falha_login(&cli, &ip, usuario.as_ref().map(|u| u.id)).await);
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

fn atrasado(r: &dados::ResumoFluxo, agora: DateTime<Utc>) -> bool {
    agenda::atrasado(&r.fluxo.agenda, r.ultima_atividade(), r.fluxo.criado_em, r.fluxo.pausado, agora)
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
        a class="voltar" href="/" { "← Operação" }
        @if let Some(a) = q.aviso.as_deref().and_then(texto_aviso) { p class="aviso" role="status" { (a) } }
        div class="cab-op" {
            div {
                p class="migalha" { a href="/" { "Operação" } " · " (if f.projeto.is_empty() { "sem projeto" } else { f.projeto.as_str() }) @if p.info.demo { span class="fic" { "Cenário simulado" } } }
                h1 { (f.nome) }
                @if !f.descricao.trim().is_empty() { p { (f.descricao) } }
            }
            div class="pilulas" {
                @if f.pausado { (pilula("pausado")) }
                @else if atras { (pilula("atrasado")) span class="mudo" { "último ciclo " (quando_opt(ultimo.map(|u| u.inicio).max(f.ultimo_batimento), agora)) } }
                (pilula_status(ultimo.map(|u| u.status.as_str())))
                @if pendente { (pilula("pendente")) span class="mudo" { "comando aguardando o agente" } }
            }
        }
        div class="painel" {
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
                    a class="botao sinal" href=(format!("{base}/rodar")) { "Rodar agora" }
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
        h2 id="execucoes" style="margin:22px 0 10px" { "Linha do tempo das execuções" }
        div class="painel" {
            @if execs.is_empty() { p class="mudo" { "Sem execuções." } }
            @else {
                ol class="tempo" {
                    @for x in &execs {
                        li class=(if x.status == "falha" { "ruim" } else if x.status == "rodando" { "espera" } else { "feito" }) {
                            i {} time datetime=(x.inicio.to_rfc3339()) { (tempo::curto(x.inicio)) " · " (tempo::relativo(x.inicio, agora)) }
                            p { a href=(format!("/execucoes/{}", x.id)) { "Execução #" (x.id) } " " (pilula_status(Some(&x.status))) " " span class="mudo" style="display:block" { "duração " (fmt_dur(x.duracao)) ", saída " (x.codigo_saida.map(|c| c.to_string()).unwrap_or_else(|| "-".into())) } }
                        }
                    }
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
        div class="cab-op" {
            div {
                p class="migalha" { a href="/" { "Operação" } " · " a href=(format!("/fluxos/{}", url_seg(&x.fluxo))) { (x.fluxo_nome) } @if p.info.demo { span class="fic" { "Cenário simulado" } } }
                h1 { "Execução #" (x.id) }
            }
            div class="pilulas" { (pilula_status(Some(&x.status))) }
        }
        div class="painel" {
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
    match estado {
        "aberto" => selo_estado("falha", "falha", "Aberto"),
        "recuperado" => selo_estado("sucesso", "sucesso", "Recuperado"),
        _ => selo_estado("pausado", "pausado", "Encerrado à mão"),
    }
}

fn rotulo_tipo(t: &str) -> &'static str {
    match t {
        "resultado_parcial" => "Resultado parcial",
        "atrasado" => "Atrasado",
        _ => "Execução falhou",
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
        div class="cab" {
            span class="migalha" { (p.info.org_nome) @if p.info.demo { span class="fic" { "Cenário simulado" } } }
            h1 { @if abertos.is_empty() { "Nenhum incidente aberto" } @else { (plural(abertos.len(), "incidente aberto", "incidentes abertos")) } }
            p { "Lotes que não chegaram inteiros dentro da janela, execuções que falharam e automações atrasadas. Fecham sozinhos quando tudo é confirmado." }
        }
        h2 style="margin-top:0" { "Abertos" }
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
    let titulo = if i.lote.is_some() {
        format!("{} de {} itens sem confirmação", d.faltam, i.esperado)
    } else {
        format!("{} em {}", rotulo_tipo(&i.tipo), i.fluxo)
    };
    // Confirmações tardias em sequência viram uma linha só (o lote pode ter centenas).
    let mut tempo_ev: Vec<(DateTime<Utc>, String)> = Vec::new();
    let mut corrida: Option<(DateTime<Utc>, DateTime<Utc>, usize)> = None;
    let fechar = |c: &mut Option<(DateTime<Utc>, DateTime<Utc>, usize)>, v: &mut Vec<(DateTime<Utc>, String)>| {
        if let Some((a, b, n)) = c.take() {
            v.push((a, if n == 1 { "Confirmação tardia de 1 item".to_string() } else { format!("{n} confirmações tardias, até {}", tempo::curto(b)) }));
        }
    };
    for (t, txt) in &d.linha_do_tempo {
        if txt.starts_with("Confirmação tardia") {
            corrida = Some(match corrida { Some((a, _, n)) => (a, *t, n + 1), None => (*t, *t, 1) });
        } else {
            fechar(&mut corrida, &mut tempo_ev);
            tempo_ev.push((*t, txt.clone()));
        }
    }
    fechar(&mut corrida, &mut tempo_ev);
    let conf_n = i.confirmado.max(0) as usize;
    let falta_n = d.faltam.max(0) as usize;
    let pontos = (conf_n + falta_n).min(240);
    let falta_pts = falta_n.min(pontos);
    let execs = tenta!(crate::agentes::do_incidente_todas(&cli, p.org(), id).await);
    let achados = tenta!(crate::agentes::achados_do_incidente(&cli, p.org(), id).await);
    let nonce = agentes::novo_nonce();
    let vivo = execs.iter().any(|x| x.estado == "executando");
    let corpo = html! {
        a class="voltar" href="/incidentes" { "← Incidentes" }
        div class="cab-op" {
            div {
                p class="migalha" { a href="/incidentes" { "Incidentes" } " · #" (i.id) " · " a href=(format!("/fluxos/{}", url_seg(&i.fluxo))) { (i.fluxo) } @if p.info.demo { span class="fic" { "Cenário simulado" } } }
                h1 { (titulo) }
                p { (rotulo_tipo(&i.tipo)) @if let Some(l) = &i.lote { ": lote " (l) } ". Aberto " (quando(i.aberto_em, agora)) "." }
            }
            (pilula_incidente(&i.estado))
        }
        div class="painel" {
            h2 { "Linha do tempo" }
            ol class="tempo" {
                @for (n, (quando_ev, txt)) in tempo_ev.iter().enumerate() {
                    li class=(if n + 1 == tempo_ev.len() && i.estado == "aberto" { "espera" } else { "feito" }) {
                        i {} time datetime=(quando_ev.to_rfc3339()) { (tempo::curto(*quando_ev)) " · " (tempo::relativo(*quando_ev, agora)) }
                        p { (txt) }
                    }
                }
            }
        }
        @if i.lote.is_some() {
            div class="painel" {
                h2 { "Só os " (d.faltam) " que faltam" }
                p class="mudo" { "Os " (i.confirmado) " confirmados estão contados, não listados." }
                div class="numeros" {
                    div { b { (i.esperado) } span { "esperados" } }
                    div { b { (i.confirmado) } span { "confirmados" } }
                    div { b class="ruim" { (d.faltam) } span { "sem confirmação" } }
                }
                @if pontos > 0 {
                    div class="matriz" role="img" aria-label=(format!("{conf_n} confirmados, {falta_n} sem confirmação")) {
                        @for n in 0..pontos { i class=(if n >= pontos - falta_pts { "v" } else { "" }) {} }
                    }
                    ul class="legenda" { li { i style="background:var(--ink);border-radius:50%" {} "Confirmado (" (i.confirmado) ")" } li { i style="border:2.5px dashed var(--bad);border-radius:50%" {} "Sem confirmação (" (d.faltam) ")" } }
                }
                @if d.faltantes.is_empty() { p class="mudo" style="margin-top:14px" { "Nenhum: todos os itens foram confirmados." } }
                @else {
                    p class="mudo" style="margin:14px 0 8px" { "Só os 8 primeiros caracteres do hash de cada item (a Tower nunca guarda o ID original)." }
                    div class="chips" { @for h in &d.faltantes { code class="chip" { (h) } } }
                    @if d.faltam > d.faltantes.len() as i64 { p class="mudo" style="margin-top:8px" { "e mais " (d.faltam - d.faltantes.len() as i64) } }
                }
            }
        }
        @for x in &execs {
            h2 { "O agente " (agentes::AGENTES.iter().find(|a| a.slug == x.agente).map_or(x.agente.as_str(), |a| a.nome)) " trabalhando neste incidente" }
            (agentes::bloco_vivo(x, agora, p.info.papel >= Papel::Operador, p.info.papel == Papel::Dono, &x.agente))
        }
        @if vivo { (agentes::script_vivo(&nonce)) }
        @if !achados.is_empty() { (agentes::lista_achados(&achados, agora, "Achados dos agentes neste incidente")) }
        @if let Some(n) = &d.nota { div class="aviso" { b { "Nota do encerramento: " } (n) } }
        @if pode_encerrar {
            form class="painel" method="post" action=(format!("/incidentes/{}/encerrar", i.id)) {
                h2 { "Encerrar à mão" }
                p { label for="nota" { "Nota (obrigatória): por que está encerrando" } }
                p { input id="nota" name="nota" type="text" maxlength="500" required; }
                button type="submit" { "Encerrar incidente" }
            }
        }
    };
    let r = pagina(Some(&p), &format!("Incidente {id}"), "/incidentes", corpo).into_response();
    if vivo { agentes::com_csp(r, &nonce) } else { r }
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
    // `tower-teste` é do botão de evento de teste: um job real com esse nome sumiria dos alertas.
    if ing.fluxos.iter().any(|f| f.slug.trim() == dados::FLUXO_TESTE) || ing.execucoes.iter().any(|x| x.fluxo.trim() == dados::FLUXO_TESTE) {
        return json_erro(StatusCode::BAD_REQUEST, &format!("o slug {} é reservado para o evento de teste da Tower; use outro nome", dados::FLUXO_TESTE));
    }
    let mut cli = match st.db.client().await {
        Ok(c) => c,
        Err(m) => return json_erro_interno(&m),
    };
    match dados::ingerir(&mut cli, org, &ing).await {
        Ok(r) => {
            // Falha nova abre incidente e sucesso seguinte recupera na hora; erro aqui não derruba o ingest já gravado.
            let agora = st.agora();
            if r.execucoes > 0 {
                match alertas::avaliar_falhas(&mut cli, org, agora).await {
                    Ok(_) => {
                        if let Err(m) = conciliacao::notificar_pendentes(&cli, org, st.notificador.as_ref(), agora).await {
                            eprintln!("aviso de falha: {m}");
                        }
                    }
                    Err(m) => eprintln!("incidente de falha: {m}"),
                }
            }
            let deps = crate::agentes::Deps { chave: st.chave_cofre(), github: &st.github };
            if let Err(m) = crate::agentes::processar_org(&cli, org, &deps, agora).await {
                eprintln!("agentes: {m}");
            }
            axum::Json(json!({ "fluxos": r.fluxos, "execucoes": r.execucoes, "batimentos": r.batimentos, "mudancas": r.mudancas, "ignoradas": r.ignoradas })).into_response()
        }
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
    let deps = crate::agentes::Deps { chave: st.chave_cofre(), github: &st.github };
    if let Err(m) = crate::agentes::processar_org(&cli, org, &deps, agora).await {
        eprintln!("agente reliability: {m}");
    }
    axum::Json(r).into_response()
}

/// Verificação agendada (cron): abre/resolve alertas de atraso, expira comandos e aplica a retenção.
async fn api_verificar(State(st): S) -> Response {
    let mut cli = match st.db.client().await {
        Ok(c) => c,
        Err(m) => return json_erro_interno(&m),
    };
    if let Err(m) = crate::agentes::registrar_ciclo(&cli, st.agora()).await {
        eprintln!("ciclo: {m}");
    }
    let resultado = alertas::verificar(&mut cli, st.agora(), st.cfg().retencao_dias, st.notificador.as_ref()).await;
    if resultado.is_ok() {
        let deps = crate::agentes::Deps { chave: st.chave_cofre(), github: &st.github };
        if let Err(m) = crate::agentes::processar_todas(&cli, &deps, st.agora()).await {
            eprintln!("agente reliability: {m}");
        }
    }
    match resultado {
        Ok(r) => axum::Json(json!({
            "atrasados": r.atrasados, "abertos": r.abertos, "resolvidos": r.resolvidos,
            "comandos_expirados": r.comandos_expirados, "execucoes_apagadas": r.execucoes_apagadas,
            "lotes_abertos": r.lotes_abertos, "lotes_recuperados": r.lotes_recuperados,
            "falhas_abertas": r.falhas_abertas, "falhas_recuperadas": r.falhas_recuperadas,
        }))
        .into_response(),
        Err(m) => json_erro_interno(&m),
    }
}

#[cfg(test)]
mod testes {
    use super::*;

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
