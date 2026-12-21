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
    /// Canário de resultado: regex que o log final de uma execução de sucesso precisa mostrar (até 200 caracteres).
    /// O painel valida a regex; o agente só confere o tamanho para um padrão ruim não derrubar a sincronização.
    #[serde(default)]
    pub canario: Option<String>,
}

/// Teto do canário, igual ao do painel (`MAX_PADRAO` em `src/canario.rs`).
pub const CANARIO_MAX: usize = 200;

impl Fluxo {
    /// Canário pronto para enviar: sem espaços nas pontas, não vazio e dentro do tamanho. Padrão grande demais não é enviado.
    pub fn canario_valido(&self) -> Option<String> {
        let c = self.canario.as_deref()?.trim();
        if c.is_empty() {
            return None;
        }
        if c.chars().count() > CANARIO_MAX {
            eprintln!("fluxo {}: canario passa de {CANARIO_MAX} caracteres e não foi enviado", self.slug);
            return None;
        }
        // Mesmos limites do painel: uma regex ruim no agent.toml não pode derrubar a sincronização dos outros fluxos.
        let ok = regex::RegexBuilder::new(c).size_limit(256 * 1024).dfa_size_limit(256 * 1024).nest_limit(40).build();
        if let Err(err) = ok {
            eprintln!("fluxo {}: canario inválido e não foi enviado ({})", self.slug, err.to_string().lines().last().unwrap_or("regex inválida").trim());
            return None;
        }
        Some(c.to_string())
    }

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

#[cfg(test)]
mod testes_canario {
    use super::*;

    fn com(c: Option<&str>) -> Fluxo {
        Fluxo {
            slug: "f".into(),
            nome: "F".into(),
            descricao: None,
            projeto: "p".into(),
            agenda: "* * * * *".into(),
            comando: "true".into(),
            log_glob: "/x/*.log".into(),
            tipo: Tipo::Marcadores,
            limite_horas: None,
            canario: c.map(str::to_string),
        }
    }

    #[test]
    fn canario_invalido_nao_vai_e_valido_vai() {
        assert_eq!(com(Some("(abc")).canario_valido(), None);
        assert_eq!(com(Some(r"ok \\d+")).canario_valido().as_deref(), Some(r"ok \\d+"));
    }

    #[test]
    fn canario_vazio_ou_grande_demais_nao_vai() {
        assert_eq!(com(None).canario_valido(), None);
        assert_eq!(com(Some("   ")).canario_valido(), None);
        assert_eq!(com(Some(" ok=\\d+ ")).canario_valido().as_deref(), Some("ok=\\d+"));
        assert!(com(Some(&"a".repeat(CANARIO_MAX))).canario_valido().is_some());
        assert_eq!(com(Some(&"a".repeat(CANARIO_MAX + 1))).canario_valido(), None);
    }
}
