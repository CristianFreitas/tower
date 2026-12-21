//! Pool Postgres com TLS (rustls) e migração aplicada na partida a frio.

use deadpool_postgres::{Manager, ManagerConfig, Object, Pool, RecyclingMethod, Runtime, Timeouts};
use std::{sync::Arc, time::Duration};
use tokio::sync::OnceCell;
use tokio_postgres::config::{ChannelBinding, SslMode};

/// Migrações em ordem. Nunca edite uma já publicada: mudança nova vira o próximo arquivo.
const MIGRACOES: &[(&str, &str)] = &[
    ("0001", include_str!("../migrations/0001.sql")),
    ("0002_seguro", include_str!("../migrations/0002_seguro.sql")),
    ("0003_multiempresa", include_str!("../migrations/0003_multiempresa.sql")),
    ("0004_conciliacao", include_str!("../migrations/0004_conciliacao.sql")),
    ("0005_cofre", include_str!("../migrations/0005_cofre.sql")),
    ("0006_demo", include_str!("../migrations/0006_demo.sql")),
    ("0007_agentes", include_str!("../migrations/0007_agentes.sql")),
    ("0008_achados", include_str!("../migrations/0008_achados.sql")),
    ("0009_especialistas", include_str!("../migrations/0009_especialistas.sql")),
    ("0010_demo", include_str!("../migrations/0010_demo.sql")),
    ("0011_canario_orcamento", include_str!("../migrations/0011_canario_orcamento.sql")),
];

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

/// Aplica só as migrações que faltam, sob trava de transação (evita corrida entre partidas a frio).
pub async fn migrar(cli: &mut tokio_postgres::Client) -> Result<(), String> {
    let tx = cli.transaction().await.map_err(|e| cadeia(&e))?;
    tx.batch_execute("SELECT pg_advisory_xact_lock(7001)").await.map_err(|e| cadeia(&e))?;
    tx.batch_execute("CREATE TABLE IF NOT EXISTS schema_migrations (versao text PRIMARY KEY, aplicada_em timestamptz NOT NULL DEFAULT now())")
        .await
        .map_err(|e| cadeia(&e))?;
    let feitas: Vec<String> =
        tx.query("SELECT versao FROM schema_migrations", &[]).await.map_err(|e| cadeia(&e))?.iter().map(|r| r.get(0)).collect();
    for (versao, sql) in MIGRACOES {
        if feitas.iter().any(|f| f == versao) {
            continue;
        }
        tx.batch_execute(sql).await.map_err(|e| format!("migração {versao} falhou: {}", cadeia(&e)))?;
        tx.execute("INSERT INTO schema_migrations (versao) VALUES ($1)", &[versao]).await.map_err(|e| cadeia(&e))?;
    }
    tx.commit().await.map_err(|e| cadeia(&e))
}

/// Credenciais atuais (`TOWER_ADMIN_EMAIL`, `TOWER_SENHA`, `TOWER_TOKEN`) que a partida registra se o banco ainda não tem usuário ou token.
#[derive(Clone)]
pub struct Bootstrap {
    pub email: String,
    pub senha: String,
    pub token: String,
}

pub struct Db {
    url: String,
    bootstrap: Option<Bootstrap>,
    pool: OnceCell<Pool>,
}

impl Db {
    pub fn new(url: &str) -> Db {
        Db { url: url.to_string(), bootstrap: None, pool: OnceCell::new() }
    }

    pub fn com_bootstrap(url: &str, b: Option<Bootstrap>) -> Db {
        Db { url: url.to_string(), bootstrap: b, pool: OnceCell::new() }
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
        // Conectar pode levar até 15 s (banco serverless acordando).
        let conectar = Some(Duration::from_secs(15));
        let pool = Pool::builder(mgr)
            .max_size(4)
            .runtime(Runtime::Tokio1)
            .timeouts(Timeouts { wait: t, create: conectar, recycle: t })
            .build()
            .map_err(|e| cadeia(&e))?;
        // Uma nova tentativa se a primeira conexão falhar.
        let mut cli = match pool.get().await {
            Ok(c) => c,
            Err(_) => pool.get().await.map_err(|e| format!("banco indisponível: {}", cadeia(&e)))?,
        };
        migrar(&mut cli).await?;
        if std::env::var("TOWER_DEMO").is_ok_and(|v| v.trim() == "1") {
            crate::demo::semear(&cli).await?;
        }
        if let Some(b) = &self.bootstrap {
            crate::dados::bootstrap(&mut cli, &b.email, &b.senha, &b.token, crate::auth::hash_senha).await?;
        }
        drop(cli);
        Ok(pool)
    }

    pub async fn client(&self) -> Result<Object, String> {
        let pool = self.pool.get_or_try_init(|| self.criar_pool()).await?;
        pool.get().await.map_err(|e| format!("banco indisponível: {}", cadeia(&e)))
    }
}
