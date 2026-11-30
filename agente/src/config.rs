use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Deserialize)]
pub struct Config {
    pub url: String,
    pub token: String,
    #[serde(default, rename = "fluxo")]
    pub fluxos: Vec<Fluxo>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Tipo {
    Marcadores,
    Batimento,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Fluxo {
    pub slug: String,
    pub nome: String,
    /// O que a automação faz (aparece no painel).
    #[serde(default)]
    pub descricao: Option<String>,
    pub projeto: String,
    pub agenda: String,
    pub comando: String,
    pub log_glob: String,
    pub tipo: Tipo,
    /// Horas sem EXIT até considerar a execução estourada (padrão 3).
    pub limite_horas: Option<u64>,
}

impl Fluxo {
    pub fn limite_horas(&self) -> u64 {
        self.limite_horas.unwrap_or(3)
    }
}

pub fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/".into()))
}

pub fn config_padrao() -> PathBuf {
    home().join(".config/tower/agent.toml")
}

pub fn estado_padrao() -> PathBuf {
    home().join(".local/state/tower/enviados.json")
}

pub fn carregar(caminho: &Path) -> Result<Config, String> {
    let txt = std::fs::read_to_string(caminho)
        .map_err(|e| format!("config {}: {e}", caminho.display()))?;
    toml::from_str(&txt).map_err(|e| format!("config {}: {e}", caminho.display()))
}
