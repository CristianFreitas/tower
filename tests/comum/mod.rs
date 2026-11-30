#![allow(dead_code)]
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, Response, header},
};
use tower::ServiceExt;
use tower_panel::{Estado, auth, config::Config, router};

pub const TOKEN: &str = "token-de-teste";
pub const SENHA: &str = "senha-de-teste";
pub const SEGREDO: &str = "segredo-de-teste";

pub fn cfg(db: &str) -> Config {
    Config {
        senha: SENHA.into(),
        segredo: SEGREDO.into(),
        token: TOKEN.into(),
        database_url: db.into(),
        cookie_secure: true,
    }
}

pub fn app(db: &str) -> Router {
    router(Estado::novo(Ok(cfg(db))))
}

pub fn cookie_valido() -> String {
    let v = auth::assinar(SEGREDO, chrono::Utc::now().timestamp() + 3600);
    format!("{}={v}", auth::COOKIE)
}

pub struct Resp {
    pub status: u16,
    pub corpo: String,
    pub set_cookie: Option<String>,
    pub location: Option<String>,
}

pub async fn chamar(app: &Router, metodo: &str, uri: &str, bearer: Option<&str>, cookie: Option<&str>, corpo: Option<(&str, &str)>) -> Resp {
    let mut b = Request::builder().method(metodo).uri(uri);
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
