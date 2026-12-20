//! Configuração lida das variáveis de ambiente.

#[derive(Clone)]
pub struct Config {
    pub senha: String,
    pub segredo: String,
    pub token: String,
    pub database_url: String,
    /// Segredo do `Authorization: Bearer` da rota agendada (`CRON_SECRET`); sem ele a rota fica desligada.
    pub cron_secret: Option<String>,
    /// Execuções mais velhas que isso são apagadas pela rota agendada.
    pub retencao_dias: i64,
    /// Cookie com atributo Secure (desligado só no binário dev).
    pub cookie_secure: bool,
}

impl Config {
    pub fn from_env() -> Result<Config, String> {
        fn var(nome: &str) -> Result<String, String> {
            match std::env::var(nome) {
                Ok(v) if !v.is_empty() => Ok(v),
                _ => Err(format!("variável de ambiente {nome} ausente")),
            }
        }
        Ok(Config {
            senha: var("TOWER_SENHA")?,
            segredo: var("TOWER_SEGREDO")?,
            token: var("TOWER_TOKEN")?,
            database_url: var("DATABASE_URL")?,
            cron_secret: std::env::var("CRON_SECRET").ok().filter(|v| !v.is_empty()),
            retencao_dias: std::env::var("TOWER_RETENCAO_DIAS").ok().and_then(|v| v.trim().parse().ok()).filter(|d| *d > 0).unwrap_or(90),
            cookie_secure: true,
        })
    }
}
