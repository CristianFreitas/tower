//! Configuração lida das variáveis de ambiente.

#[derive(Clone)]
pub struct Config {
    pub senha: String,
    pub segredo: String,
    pub token: String,
    pub database_url: String,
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
            cookie_secure: true,
        })
    }
}
