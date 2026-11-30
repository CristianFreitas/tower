//! Roteador axum: guarda de autenticação, API do agente e telas HTML (maud).

use crate::dados::{self, ErroIngest, Rodar};
use crate::{agenda, auth, config::Config, db::Db, estilo::CSS, svg};
use axum::{
    Form, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path, Query, Request, State, rejection::BytesRejection},
    http::{HeaderValue, StatusCode, header},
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

pub struct Estado {
    pub cfg: Result<Config, String>,
    pub db: Db,
}

impl Estado {
    pub fn novo(cfg: Result<Config, String>) -> Arc<Estado> {
        let url = cfg.as_ref().map(|c| c.database_url.clone()).unwrap_or_default();
        Arc::new(Estado { cfg, db: Db::new(&url) })
    }
    fn cfg(&self) -> &Config {
        self.cfg.as_ref().expect("guarda garante config")
    }
}

type S = State<Arc<Estado>>;

pub fn router(estado: Arc<Estado>) -> Router {
    Router::new()
        .route("/", get(inicio))
        .route("/login", get(login_form).post(login_enviar))
        .route("/sair", post(sair))
        .route("/fluxos/{slug}", get(fluxo_pagina))
        .route("/fluxos/{slug}/pausar", post(pausar))
        .route("/fluxos/{slug}/rodar", post(rodar))
        .route("/fluxos/{slug}/notas", post(notas))
        .route("/execucoes/{id}", get(execucao_pagina))
        .route("/analises", get(analises))
        .route("/comandos", get(comandos_pagina))
        .route("/api/ingest", post(api_ingest))
        .route("/api/agente/estado", get(api_estado))
        .route("/api/agente/comandos/{id}/confirmar", post(api_confirmar))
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

fn agora_unix() -> i64 {
    Utc::now().timestamp()
}

const CSP: &str = "default-src 'self'; style-src 'unsafe-inline'; img-src 'self' data:";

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
    if caminho.starts_with("/api/") {
        let ok = h
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .is_some_and(|t| auth::iguais(t.trim(), &cfg.token));
        if !ok {
            return json_erro(StatusCode::UNAUTHORIZED, "token inválido");
        }
    } else if caminho != "/login" && caminho != "/sair" {
        let ok = h
            .get(header::COOKIE)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| auth::ler_cookie(v, auth::COOKIE))
            .is_some_and(|v| auth::verificar(&cfg.segredo, &v, agora_unix()));
        if !ok {
            return Redirect::to("/login").into_response();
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

fn fmt_dt(d: DateTime<Utc>) -> String {
    d.with_timezone(&Sao_Paulo).format("%d/%m %H:%M").to_string()
}

fn fmt_dt_opt(d: Option<DateTime<Utc>>) -> String {
    d.map(fmt_dt).unwrap_or_else(|| "-".into())
}

fn fmt_dur(d: Option<f64>) -> String {
    d.map(svg::formatar_dur).unwrap_or_else(|| "-".into())
}

fn selo_status(st: Option<&str>) -> Markup {
    match st {
        Some(s) => html! { span class=(format!("selo s-{s}")) { (s) } },
        None => html! { span class="mudo" { "sem execuções" } },
    }
}

fn pagina(titulo: &str, ativo: &str, refresh: bool, corpo: Markup) -> Markup {
    let item = |href: &str, nome: &str| {
        html! { a href=(href) class=(if ativo == href { "ativo" } else { "" }) { (nome) } }
    };
    html! {
        (DOCTYPE)
        html lang="pt-BR" {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width, initial-scale=1";
                @if refresh { meta http-equiv="refresh" content="60"; }
                title { (titulo) " - Tower" }
                style { (PreEscaped(CSS)) }
            }
            body {
                header {
                    strong { "Tower" }
                    nav {
                        (item("/", "Visão geral")) (item("/analises", "Análises")) (item("/comandos", "Comandos"))
                        form method="post" action="/sair" { button type="submit" class="link" { "Sair" } }
                    }
                }
                main { (corpo) }
            }
        }
    }
}

fn svg_html(s: String) -> Markup {
    PreEscaped(s)
}

fn pagina_erro(status: StatusCode, msg: &str) -> Response {
    let corpo = html! { h1 { (status.as_u16()) } p { (msg) } p { a href="/" { "Voltar ao início" } } };
    (status, pagina("Erro", "", false, corpo)).into_response()
}

fn erro_banco(msg: String) -> Response {
    pagina_erro(StatusCode::INTERNAL_SERVER_ERROR, &format!("Erro no banco: {msg}"))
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

fn tela_login(erro: bool) -> Markup {
    html! {
        (DOCTYPE)
        html lang="pt-BR" {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width, initial-scale=1";
                title { "Entrar - Tower" }
                style { (PreEscaped(CSS)) }
            }
            body {
                div class="login" {
                    h1 { "Tower" }
                    @if erro { p class="aviso" { "Senha incorreta." } }
                    form method="post" action="/login" {
                        p { label for="senha" { "Senha" } input type="password" id="senha" name="senha" autofocus required; }
                        button class="primario" type="submit" { "Entrar" }
                    }
                }
            }
        }
    }
}

async fn login_form() -> Markup {
    tela_login(false)
}

async fn login_enviar(State(st): S, Form(f): Form<LoginForm>) -> Response {
    let cfg = st.cfg();
    if !auth::iguais(&f.senha, &cfg.senha) {
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        return (StatusCode::UNAUTHORIZED, tela_login(true)).into_response();
    }
    let valor = auth::assinar(&cfg.segredo, agora_unix() + auth::VALIDADE_S);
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

async fn sair(State(st): S) -> Response {
    let cookie = format!(
        "{}=; Path=/; Max-Age=0; HttpOnly; SameSite=Lax{}",
        auth::COOKIE,
        if st.cfg().cookie_secure { "; Secure" } else { "" }
    );
    let mut r = Redirect::to("/login").into_response();
    r.headers_mut().insert(header::SET_COOKIE, HeaderValue::from_str(&cookie).expect("cookie ascii"));
    r
}

// ---------- telas ----------

async fn inicio(State(st): S) -> Response {
    let cli = cli!(st);
    let resumos = tenta!(dados::resumos(&cli).await);
    let k = tenta!(dados::kpis(&cli).await);
    let agora = Utc::now();
    let atrasado = |r: &dados::ResumoFluxo| {
        agenda::atrasado(&r.fluxo.agenda, r.ultima_atividade(), r.fluxo.criado_em, r.fluxo.pausado, agora)
    };
    let n_atrasados = resumos.iter().filter(|r| atrasado(r)).count();
    let n_pausados = resumos.iter().filter(|r| r.fluxo.pausado).count();
    let mut grupos: Vec<(String, Vec<&dados::ResumoFluxo>)> = Vec::new();
    for r in &resumos {
        match grupos.last_mut() {
            Some((p, v)) if *p == r.fluxo.projeto => v.push(r),
            _ => grupos.push((r.fluxo.projeto.clone(), vec![r])),
        }
    }
    let taxa = k.taxa_7d.map(|t| format!("{t:.0}%")).unwrap_or_else(|| "-".into());
    let corpo = html! {
        h1 { "Visão geral" }
        div class="cards" {
            div class="card" { b { (k.execucoes_24h) } span { "execuções em 24 h" } }
            div class="card" { b { (taxa) } span { "sucesso em 7 dias" } }
            div class="card" { b { (k.falhas_24h) } span { "falhas em 24 h" } }
            div class="card" { b { (n_atrasados) } span { "fluxos atrasados" } }
            div class="card" { b { (n_pausados) } span { "pausados" } }
        }
        div class="rolagem" {
            table {
                thead { tr { th { "Fluxo" } th { "Última" } th { "Quando" } th { "Duração" } th { "Próxima" } th { "Situação" } th { "Últimas 14" } } }
                tbody {
                    @for (proj, fl) in &grupos {
                        tr class="grupo" { td colspan="7" { (if proj.is_empty() { "(sem projeto)" } else { proj.as_str() }) } }
                        @for r in fl {
                            tr {
                                td { a href=(format!("/fluxos/{}", url_seg(&r.fluxo.slug))) { (r.fluxo.nome) } }
                                td { (selo_status(r.ultimo_status.as_deref())) }
                                td { (fmt_dt_opt(r.ultima_atividade())) }
                                td { (fmt_dur(r.ultima_duracao)) }
                                td { (fmt_dt_opt(agenda::proxima(&r.fluxo.agenda, agora))) }
                                td {
                                    @if r.fluxo.pausado { span class="selo pausado" { "pausado" } " " }
                                    @if atrasado(r) { span class="selo atrasado" { "atrasado" } }
                                }
                                td { (svg_html(svg::faixa(&r.faixa.iter().map(String::as_str).collect::<Vec<_>>()))) }
                            }
                        }
                    }
                    @if resumos.is_empty() { tr { td colspan="7" class="mudo" { "Nenhum fluxo recebido ainda." } } }
                }
            }
        }
    };
    pagina("Visão geral", "/", true, corpo).into_response()
}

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
    let pag = q.pagina.unwrap_or(1).max(1);
    let (execs, total) = tenta!(dados::execucoes_do_fluxo(&cli, &slug, pag).await);
    let ult = tenta!(dados::ultimas_30(&cli, &slug).await);
    let por_dia = tenta!(dados::por_dia(&cli, Some(&slug)).await);
    let pendente = tenta!(dados::comando_pendente(&cli, &slug).await);
    let agora = Utc::now();
    let dias: Vec<(String, Option<f64>)> = dados::ultimos_30_dias(agora)
        .into_iter()
        .map(|d| {
            let s = *por_dia.get(&(d, "sucesso".into())).unwrap_or(&0);
            let x = *por_dia.get(&(d, "falha".into())).unwrap_or(&0);
            (d.format("%d/%m").to_string(), (s + x > 0).then(|| s as f64 * 100.0 / (s + x) as f64))
        })
        .collect();
    let barras: Vec<(f64, &str)> = ult.iter().map(|x| (x.duracao.unwrap_or(0.0), x.status.as_str())).collect();
    let paginas = (total + dados::POR_PAGINA - 1) / dados::POR_PAGINA;
    let base = format!("/fluxos/{}", url_seg(&f.slug));
    let corpo = html! {
        h1 { (f.nome) }
        @if let Some(a) = q.aviso.as_deref().and_then(texto_aviso) { p class="aviso" { (a) } }
        div class="painel" {
            dl {
                dt { "Slug" } dd { (f.slug) }
                dt { "Projeto" } dd { (f.projeto) }
                dt { "Agenda" } dd { code { (f.agenda) } " (America/Sao_Paulo); próxima: " (fmt_dt_opt(agenda::proxima(&f.agenda, agora))) }
                dt { "Comando" } dd { code { (f.comando) } }
                dt { "Logs" } dd { code { (f.log_glob) } }
                dt { "Último batimento" } dd { (fmt_dt_opt(f.ultimo_batimento)) }
                dt { "Situação" } dd { @if f.pausado { span class="selo pausado" { "pausado" } } @else { "ativo" } }
            }
            div class="acoes" {
                form method="post" action=(format!("{base}/pausar")) {
                    input type="hidden" name="pausado" value=(if f.pausado { "false" } else { "true" });
                    button type="submit" { (if f.pausado { "Retomar" } else { "Pausar" }) }
                }
                form method="post" action=(format!("{base}/rodar")) {
                    button class="primario" type="submit" disabled[pendente] { "Rodar agora" }
                    @if pendente { " " span class="selo pendente" { "comando pendente" } }
                }
            }
        }
        h2 { "Notas" }
        form method="post" action=(format!("{base}/notas")) {
            textarea name="notas" { (f.notas) }
            p { button type="submit" { "Salvar notas" } }
        }
        h2 { "Duração das últimas 30 execuções" }
        div class="painel" { (svg_html(svg::barras_duracao(&barras))) }
        h2 { "Taxa de sucesso por dia (30 dias)" }
        div class="painel" { (svg_html(svg::barras_percentual(&dias))) }
        h2 { "Execuções" }
        div class="rolagem" {
            table {
                thead { tr { th { "#" } th { "Início" } th { "Fim" } th { "Duração" } th { "Status" } th { "Saída" } } }
                tbody {
                    @for x in &execs {
                        tr {
                            td { a href=(format!("/execucoes/{}", x.id)) { (x.id) } }
                            td { (fmt_dt(x.inicio)) } td { (fmt_dt_opt(x.fim)) } td { (fmt_dur(x.duracao)) }
                            td { (selo_status(Some(&x.status))) }
                            td { (x.codigo_saida.map(|c| c.to_string()).unwrap_or_else(|| "-".into())) }
                        }
                    }
                    @if execs.is_empty() { tr { td colspan="6" class="mudo" { "Sem execuções." } } }
                }
            }
        }
        @if paginas > 1 {
            div class="pag" {
                span { "Página " (pag) " de " (paginas) }
                @if pag > 1 { a href=(format!("{base}?pagina={}", pag - 1)) { "anterior" } }
                @if pag < paginas { a href=(format!("{base}?pagina={}", pag + 1)) { "próxima" } }
            }
        }
    };
    pagina(&f.nome, "", false, corpo).into_response()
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

async fn execucao_pagina(State(st): S, Path(id): Path<i64>) -> Response {
    let cli = cli!(st);
    let Some(x) = tenta!(dados::execucao(&cli, id).await) else {
        return pagina_erro(StatusCode::NOT_FOUND, "Execução não encontrada.");
    };
    let corpo = html! {
        h1 { "Execução " (x.id) }
        div class="painel" {
            dl {
                dt { "Fluxo" } dd { a href=(format!("/fluxos/{}", url_seg(&x.fluxo))) { (x.fluxo_nome) } }
                dt { "Status" } dd { (selo_status(Some(&x.status))) }
                dt { "Início" } dd { (fmt_dt(x.inicio)) }
                dt { "Fim" } dd { (fmt_dt_opt(x.fim)) }
                dt { "Duração" } dd { (fmt_dur(x.duracao)) }
                dt { "Código de saída" } dd { (x.codigo_saida.map(|c| c.to_string()).unwrap_or_else(|| "-".into())) }
                dt { "Arquivo" } dd { code { (x.arquivo) } }
                dt { "Chave" } dd { code { (x.chave) } }
            }
        }
        h2 { "Log final" }
        pre { (x.log_final) }
    };
    pagina(&format!("Execução {}", x.id), "", false, corpo).into_response()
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
        h1 { "Análises (30 dias)" }
        h2 { "Taxa de sucesso por projeto" }
        div class="painel" { (svg_html(svg::barras_horizontais(&taxa, "%", 100.0, "Taxa de sucesso por projeto"))) }
        h2 { "Ranking de falhas por fluxo" }
        div class="painel" { (svg_html(svg::barras_horizontais(&falhas, "", 0.0, "Falhas por fluxo"))) }
        h2 { "Execuções por dia" }
        div class="painel" { (svg_html(svg::barras_empilhadas(&dias))) }
        p class="mudo" { "Verde: sucesso. Vermelho: falha. Âmbar: rodando. Cinza: pulada." }
        h2 { "Duração média por fluxo (segundos)" }
        div class="painel" { (svg_html(svg::barras_horizontais(&medias, " s", 0.0, "Duração média por fluxo"))) }
        h2 { "Falhas por hora do dia e dia da semana" }
        div class="painel" { (svg_html(svg::mapa_calor(&calor))) }
    };
    pagina("Análises", "/analises", false, corpo).into_response()
}

async fn comandos_pagina(State(st): S) -> Response {
    let cli = cli!(st);
    let cs = tenta!(dados::comandos(&cli).await);
    let corpo = html! {
        h1 { "Comandos" }
        div class="rolagem" {
            table {
                thead { tr { th { "#" } th { "Fluxo" } th { "Ação" } th { "Criado" } th { "Estado" } th { "Entregue" } th { "Resultado" } th { "Detalhe" } } }
                tbody {
                    @for c in &cs {
                        tr {
                            td { (c.id) }
                            td { a href=(format!("/fluxos/{}", url_seg(&c.fluxo))) { (c.fluxo) } }
                            td { (c.acao) }
                            td { (fmt_dt(c.criado_em)) }
                            td { @if c.entregue_em.is_some() { "entregue" } @else { span class="selo pendente" { "pendente" } } }
                            td { (fmt_dt_opt(c.entregue_em)) }
                            td { @match c.ok { Some(true) => "ok", Some(false) => "falhou", None => "-" } }
                            td { (c.detalhe.as_deref().unwrap_or("-")) " " span class="mudo" { "(" (c.criado_por) ")" } }
                        }
                    }
                    @if cs.is_empty() { tr { td colspan="8" class="mudo" { "Nenhum comando." } } }
                }
            }
        }
    };
    pagina("Comandos", "/comandos", false, corpo).into_response()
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
        Err(m) => return json_erro(StatusCode::INTERNAL_SERVER_ERROR, &m),
    };
    match dados::ingerir(&mut cli, &p).await {
        Ok(r) => axum::Json(json!({ "fluxos": r.fluxos, "execucoes": r.execucoes, "batimentos": r.batimentos, "ignoradas": r.ignoradas }))
            .into_response(),
        Err(ErroIngest::Invalido(m)) => json_erro(StatusCode::BAD_REQUEST, &m),
        Err(ErroIngest::Banco(m)) => json_erro(StatusCode::INTERNAL_SERVER_ERROR, &m),
    }
}

async fn api_estado(State(st): S) -> Response {
    let cli = match st.db.client().await {
        Ok(c) => c,
        Err(m) => return json_erro(StatusCode::INTERNAL_SERVER_ERROR, &m),
    };
    match dados::estado_agente(&cli).await {
        Ok((pausados, comandos)) => {
            let cs: Vec<_> = comandos
                .iter()
                .map(|c| json!({ "id": c.id, "fluxo": c.fluxo, "acao": c.acao, "criado_em": c.criado_em.with_timezone(&Sao_Paulo).to_rfc3339() }))
                .collect();
            axum::Json(json!({ "pausados": pausados, "comandos": cs })).into_response()
        }
        Err(m) => json_erro(StatusCode::INTERNAL_SERVER_ERROR, &m),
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
        Err(m) => return json_erro(StatusCode::INTERNAL_SERVER_ERROR, &m),
    };
    match dados::confirmar(&cli, id, c.ok, &c.detalhe).await {
        Ok(true) => axum::Json(json!({ "id": id })).into_response(),
        Ok(false) => json_erro(StatusCode::NOT_FOUND, "comando inexistente"),
        Err(m) => json_erro(StatusCode::INTERNAL_SERVER_ERROR, &m),
    }
}

