//! Pool Postgres com TLS (rustls) e migração aplicada na partida a frio.

use deadpool_postgres::{Manager, ManagerConfig, Object, Pool, RecyclingMethod, Runtime, Timeouts};
use std::{sync::Arc, time::Duration};
use tokio::sync::OnceCell;
use tokio_postgres::config::{ChannelBinding, SslMode};

const MIGRACAO: &str = include_str!("../migrations/0001.sql");

/// Mensagem com a cadeia completa de causas (`source()`).
pub fn cadeia(e: &dyn std::error::Error) -> String {
    let mut s = e.to_string();
    let mut atual = e.source();
    while let Some(c) = atual {
        let t = c.to_string();
        if !s.contains(&t) {
            s.push_str(": ");
            s.push_str(&t);
        }
        atual = c.source();
    }
    s
}

pub struct Db {
    url: String,
    pool: OnceCell<Pool>,
}

impl Db {
    pub fn new(url: &str) -> Db {
        Db { url: url.to_string(), pool: OnceCell::new() }
    }

    async fn criar_pool(&self) -> Result<Pool, String> {
        let mut cfg: tokio_postgres::Config = self.url.parse().map_err(|e| format!("DATABASE_URL inválida: {}", cadeia(&e)))?;
        let mc = ManagerConfig { recycling_method: RecyclingMethod::Verified };
        let mgr = if cfg.get_ssl_mode() == SslMode::Disable {
            Manager::from_config(cfg, tokio_postgres::NoTls, mc)
        } else {
            // O conector rustls não faz channel binding; `require` na URL (Neon) derrubaria a conexão.
            cfg.channel_binding(ChannelBinding::Prefer);
            let mut raizes = rustls::RootCertStore::empty();
            raizes.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
            let tls_cfg = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
                .with_safe_default_protocol_versions()
                .map_err(|e| e.to_string())?
                .with_root_certificates(raizes)
                .with_no_client_auth();
            Manager::from_config(cfg, tokio_postgres_rustls::MakeRustlsConnect::new(tls_cfg), mc)
        };
        let t = Some(Duration::from_secs(5));
        let pool = Pool::builder(mgr)
            .max_size(4)
            .runtime(Runtime::Tokio1)
            .timeouts(Timeouts { wait: t, create: t, recycle: t })
            .build()
            .map_err(|e| cadeia(&e))?;
        let mut cli = pool.get().await.map_err(|e| format!("banco indisponível: {}", cadeia(&e)))?;
        // Trava de transação evita corrida entre partidas a frio simultâneas e some no commit.
        let tx = cli.transaction().await.map_err(|e| cadeia(&e))?;
        tx.batch_execute("SELECT pg_advisory_xact_lock(7001)").await.map_err(|e| cadeia(&e))?;
        tx.batch_execute(MIGRACAO).await.map_err(|e| format!("migração falhou: {}", cadeia(&e)))?;
        tx.commit().await.map_err(|e| cadeia(&e))?;
        drop(cli);
        Ok(pool)
    }

    pub async fn client(&self) -> Result<Object, String> {
        let pool = self.pool.get_or_try_init(|| self.criar_pool()).await?;
        pool.get().await.map_err(|e| format!("banco indisponível: {}", cadeia(&e)))
    }
}
