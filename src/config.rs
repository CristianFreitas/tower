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
    /// Chave mestra do cofre (`TOWER_CHAVE_COFRE`, 32 bytes em base64). Sem ela (ou inválida) o cofre fica desligado.
    pub chave_cofre: Option<[u8; 32]>,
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
            // TOWER_DATABASE_URL vence: o DATABASE_URL é da integração Neon antiga (cota estourada em 12/2026).
            database_url: std::env::var("TOWER_DATABASE_URL").ok().filter(|v| !v.is_empty()).map(Ok).unwrap_or_else(|| var("DATABASE_URL"))?,
            cron_secret: std::env::var("CRON_SECRET").ok().filter(|v| !v.is_empty()),
            retencao_dias: std::env::var("TOWER_RETENCAO_DIAS").ok().and_then(|v| v.trim().parse().ok()).filter(|d| *d > 0).unwrap_or(90),
            chave_cofre: std::env::var("TOWER_CHAVE_COFRE").ok().and_then(|v| crate::cofre::chave_de_base64(&v)),
            cookie_secure: true,
        })
    }
}
