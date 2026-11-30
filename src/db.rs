//! Pool Postgres com TLS (rustls) e migração aplicada na partida a frio.

use deadpool_postgres::{Manager, ManagerConfig, Object, Pool, RecyclingMethod};
use std::sync::Arc;
use tokio::sync::OnceCell;
use tokio_postgres::config::SslMode;

const MIGRACAO: &str = include_str!("../migrations/0001.sql");

pub struct Db {
    url: String,
    pool: OnceCell<Pool>,
}

impl Db {
    pub fn new(url: &str) -> Db {
        Db { url: url.to_string(), pool: OnceCell::new() }
    }

    async fn criar_pool(&self) -> Result<Pool, String> {
        let cfg: tokio_postgres::Config = self.url.parse().map_err(|e| format!("DATABASE_URL inválida: {e}"))?;
        let mc = ManagerConfig { recycling_method: RecyclingMethod::Fast };
        let mgr = if cfg.get_ssl_mode() == SslMode::Disable {
            Manager::from_config(cfg, tokio_postgres::NoTls, mc)
        } else {
            let mut raizes = rustls::RootCertStore::empty();
            raizes.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
            let tls_cfg = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
                .with_safe_default_protocol_versions()
                .map_err(|e| e.to_string())?
                .with_root_certificates(raizes)
                .with_no_client_auth();
            Manager::from_config(cfg, tokio_postgres_rustls::MakeRustlsConnect::new(tls_cfg), mc)
        };
        let pool = Pool::builder(mgr).max_size(4).build().map_err(|e| e.to_string())?;
        let cli = pool.get().await.map_err(|e| format!("banco indisponível: {e}"))?;
        // Trava consultiva evita corrida entre partidas a frio simultâneas.
        cli.batch_execute("SELECT pg_advisory_lock(7001)").await.map_err(|e| e.to_string())?;
        let r = cli.batch_execute(MIGRACAO).await;
        let _ = cli.batch_execute("SELECT pg_advisory_unlock(7001)").await;
        r.map_err(|e| format!("migração falhou: {e}"))?;
        Ok(pool)
    }

    pub async fn client(&self) -> Result<Object, String> {
        let pool = self.pool.get_or_try_init(|| self.criar_pool()).await?;
        pool.get().await.map_err(|e| format!("banco indisponível: {e}"))
    }
}
