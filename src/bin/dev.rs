//! Servidor local para prova: `cargo run --bin dev` (porta 8787, cookie sem Secure).

use tower_panel::{Estado, config::Config, router};

#[tokio::main]
async fn main() {
    let cfg = Config::from_env().map(|mut c| {
        c.cookie_secure = false;
        c
    });
    if let Err(m) = &cfg {
        eprintln!("aviso: {m}");
    }
    let listener = tokio::net::TcpListener::bind("127.0.0.1:8787").await.expect("porta 8787");
    println!("Tower em http://127.0.0.1:8787");
    axum::serve(listener, router(Estado::novo(cfg))).await.expect("servidor");
}
