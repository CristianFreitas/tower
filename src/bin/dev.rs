//! Servidor local para prova: `cargo run --bin dev` (porta 8787 ou `TOWER_DEV_PORTA`, cookie sem Secure).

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
    let porta = ["TOWER_DEV_PORTA", "TOWER_PORTA"].iter().find_map(|v| std::env::var(v).ok().and_then(|p| p.parse::<u16>().ok())).unwrap_or(8787);
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", porta)).await.expect("porta do servidor dev");
    println!("Tower em http://127.0.0.1:{porta}");
    axum::serve(listener, router(Estado::novo(cfg))).await.expect("servidor");
}
