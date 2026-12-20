#![allow(dead_code)]
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, Response, header},
};
use tower::ServiceExt;
use tower_panel::{Estado, auth, config::Config, db::Db, router};

pub const TOKEN: &str = "token-de-teste";
pub const SENHA: &str = "senha-de-teste";
pub const SEGREDO: &str = "segredo-de-teste";
pub const CRON: &str = "cron-de-teste";

pub fn cfg(db: &str) -> Config {
    Config {
        senha: SENHA.into(),
        segredo: SEGREDO.into(),
        token: TOKEN.into(),
        database_url: db.into(),
        cron_secret: Some(CRON.into()),
        retencao_dias: 90,
        cookie_secure: true,
    }
}

pub fn app(db: &str) -> Router {
    router(Estado::novo(Ok(cfg(db))))
}

/// Cookie de uma sessão que nunca existiu no banco (assinatura certa, id desconhecido).
pub fn cookie_valido() -> String {
    format!("{}={}", auth::COOKIE, auth::assinar(SEGREDO, "sessao-que-nao-existe"))
}

/// Cria uma sessão de verdade no banco e devolve o cookie (já aplica as migrações se faltarem).
pub async fn cookie_sessao(url: &str) -> String {
    let cli = Db::new(url).client().await.expect("banco de teste");
    let id = tower_panel::dados::criar_sessao(&cli, auth::VALIDADE_S).await.expect("sessão");
    format!("{}={}", auth::COOKIE, auth::assinar(SEGREDO, &id))
}

/// Falha (não pula) quando `CI` está definido e falta `DATABASE_URL_TEST`.
pub fn url() -> Option<String> {
    let u = std::env::var("DATABASE_URL_TEST").ok().filter(|v| !v.is_empty());
    if u.is_none() {
        assert!(std::env::var("CI").is_err(), "CI definido e DATABASE_URL_TEST ausente: os testes de integração não podem ser pulados");
        eprintln!("DATABASE_URL_TEST ausente: teste pulado");
    }
    u
}

pub struct Resp {
    pub status: u16,
    pub corpo: String,
    pub set_cookie: Option<String>,
    pub location: Option<String>,
}

pub async fn chamar(app: &Router, metodo: &str, uri: &str, bearer: Option<&str>, cookie: Option<&str>, corpo: Option<(&str, &str)>) -> Resp {
    chamar_h(app, metodo, uri, bearer, cookie, corpo, &[]).await
}

/// POST do painel como o navegador faz: `Sec-Fetch-Site: same-origin`.
pub async fn painel_post(app: &Router, uri: &str, cookie: &str, corpo: Option<(&str, &str)>) -> Resp {
    chamar_h(app, "POST", uri, None, Some(cookie), corpo, &[("sec-fetch-site", "same-origin")]).await
}

pub async fn chamar_h(
    app: &Router,
    metodo: &str,
    uri: &str,
    bearer: Option<&str>,
    cookie: Option<&str>,
    corpo: Option<(&str, &str)>,
    extras: &[(&str, &str)],
) -> Resp {
    let mut b = Request::builder().method(metodo).uri(uri);
    for (k, v) in extras {
        b = b.header(*k, *v);
    }
    if let Some(t) = bearer {
        b = b.header(header::AUTHORIZATION, format!("Bearer {t}"));
    }
    if let Some(c) = cookie {
        b = b.header(header::COOKIE, c);
    }
    let body = match corpo {
        Some((tipo, txt)) => {
            b = b.header(header::CONTENT_TYPE, tipo);
            Body::from(txt.to_string())
        }
        None => Body::empty(),
    };
    let r: Response<Body> = app.clone().oneshot(b.body(body).unwrap()).await.unwrap();
    let h = r.headers().clone();
    let status = r.status().as_u16();
    let bytes = to_bytes(r.into_body(), 10 << 20).await.unwrap();
    Resp {
        status,
        corpo: String::from_utf8_lossy(&bytes).into_owned(),
        set_cookie: h.get(header::SET_COOKIE).and_then(|v| v.to_str().ok()).map(String::from),
        location: h.get(header::LOCATION).and_then(|v| v.to_str().ok()).map(String::from),
    }
}
