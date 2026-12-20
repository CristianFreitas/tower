//! Commits recentes do diretório de cada fluxo (`git log`), sem autor nem e-mail.

use crate::config::{Config, Fluxo};
use crate::redigir::redigir;
use chrono::DateTime;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const MAX_MENSAGEM: usize = 120;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Mudanca {
    pub projeto: String,
    pub sha: String,
    /// RFC 3339 com fuso.
    pub em: String,
    pub mensagem: String,
}

impl Mudanca {
    /// Chave no estado do agente: o mesmo commit não sobe duas vezes.
    pub fn chave(&self) -> String {
        format!("mudanca:{}:{}", self.projeto, self.sha)
    }
}

/// Diretório do `cd <dir>` do comando (primeiro `cd`), senão sobe do diretório do `log_glob` até achar `.git`.
pub fn diretorio(f: &Fluxo) -> Option<PathBuf> {
    if let Some(d) = diretorio_do_comando(&f.comando) {
        if d.exists() {
            return Some(d);
        }
    }
    let mut p = Path::new(&f.log_glob).parent()?.to_path_buf();
    // o diretório do glob pode conter curinga
    while p.to_string_lossy().contains(['*', '?', '[']) {
        p = p.parent()?.to_path_buf();
    }
    loop {
        if p.join(".git").exists() {
            return Some(p);
        }
        p = p.parent()?.to_path_buf();
    }
}

fn diretorio_do_comando(cmd: &str) -> Option<PathBuf> {
    let mut it = cmd.split_whitespace();
    while let Some(t) = it.next() {
        if t == "cd" {
            let d = it.next()?.trim_end_matches([';', '&']).trim_matches(['"', '\'']);
            if d.is_empty() || d.starts_with('-') {
                return None;
            }
            let d = match d.strip_prefix("~/") {
                Some(r) => crate::config::home().join(r),
                None => PathBuf::from(d),
            };
            return d.is_absolute().then_some(d);
        }
    }
    None
}

fn cortar(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

/// Commits (sem merges) dos últimos 30 dias do repositório em `dir`.
pub fn ler(projeto: &str, dir: &Path) -> Vec<Mudanca> {
    let saida = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["log", "--since=30.days", "--no-merges", "--format=%H%x1f%aI%x1f%s"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    let Ok(o) = saida else { return vec![] };
    if !o.status.success() {
        return vec![];
    }
    String::from_utf8_lossy(&o.stdout)
        .lines()
        .filter_map(|l| {
            let mut c = l.split('\x1f');
            let sha = cortar(c.next()?.trim(), 7);
            let em = DateTime::parse_from_rfc3339(c.next()?).ok()?.to_rfc3339();
            let msg = cortar(&redigir(c.next().unwrap_or("").trim()), MAX_MENSAGEM);
            (sha.len() == 7).then(|| Mudanca { projeto: projeto.to_string(), sha, em, mensagem: msg })
        })
        .collect()
}

/// Mudanças de todos os fluxos (um repositório por projeto e diretório, sem repetir).
pub fn coletar(cfg: &Config) -> Vec<Mudanca> {
    let mut vistos: Vec<(String, PathBuf)> = Vec::new();
    let mut tudo: Vec<Mudanca> = Vec::new();
    for f in &cfg.fluxos {
        let Some(d) = diretorio(f) else { continue };
        if vistos.iter().any(|(p, dd)| *p == f.projeto && *dd == d) {
            continue;
        }
        vistos.push((f.projeto.clone(), d.clone()));
        for m in ler(&f.projeto, &d) {
            if !tudo.iter().any(|x| x.chave() == m.chave()) {
                tudo.push(m);
            }
        }
    }
    tudo
}
