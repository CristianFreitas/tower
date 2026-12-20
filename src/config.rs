//! Configuração lida das variáveis de ambiente.

#[derive(Clone)]
pub struct Config {
    /// Senha do administrador criado na primeira partida (`TOWER_SENHA`); depois disso o login usa a tabela `usuarios`.
    pub senha: String,
    /// E-mail do administrador da primeira partida (`TOWER_ADMIN_EMAIL`).
    pub admin_email: String,
    pub segredo: String,
    /// Token do agente atual, registrado na primeira partida como token da organização `axapps` (`TOWER_TOKEN`).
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
            admin_email: std::env::var("TOWER_ADMIN_EMAIL").ok().map(|v| v.trim().to_lowercase()).filter(|v| !v.is_empty()).unwrap_or_else(|| "admin@axapps.local".into()),
            segredo: var("TOWER_SEGREDO")?,
            token: var("TOWER_TOKEN")?,
            database_url: var("DATABASE_URL")?,
            cron_secret: std::env::var("CRON_SECRET").ok().filter(|v| !v.is_empty()),
            retencao_dias: std::env::var("TOWER_RETENCAO_DIAS").ok().and_then(|v| v.trim().parse().ok()).filter(|d| *d > 0).unwrap_or(90),
            cookie_secure: true,
        })
    }
}
