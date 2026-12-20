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
    let porta = std::env::var("TOWER_PORTA").ok().filter(|p| !p.is_empty()).unwrap_or_else(|| "8787".into());
    let listener = tokio::net::TcpListener::bind(format!("127.0.0.1:{porta}")).await.expect("porta do servidor local");
    println!("Tower em http://127.0.0.1:{porta}");
    axum::serve(listener, router(Estado::novo(cfg))).await.expect("servidor");
}
