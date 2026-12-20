//! Subcomandos `lote` e `confirmar`: leem IDs (um por linha) da entrada padrão, calculam
//! `sha256(fluxo + ":" + id)` em hex e mandam só o hash ao painel, em blocos de 5.000.
//! O ID cru nunca sai da máquina.

use crate::config::Config;
use crate::sync::validar_url;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::io::BufRead;
use std::time::Duration;

/// Limite de hashes por requisição do painel.
pub const BLOCO: usize = 5000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Modo {
    Lote,
    Confirmar,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Opcoes {
    pub fluxo: String,
    pub lote: String,
    pub janela: Option<u32>,
}

/// `--fluxo X --lote L [--janela N]` (janela só vale no `lote`).
pub fn ler_opcoes(modo: Modo, args: &[String]) -> Result<Opcoes, String> {
    let (mut fluxo, mut lote, mut janela) = (None, None, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut valor = |nome: &str| it.next().cloned().ok_or_else(|| format!("{nome} pede um valor"));
        match a.as_str() {
            "--fluxo" => fluxo = Some(valor("--fluxo")?),
            "--lote" => lote = Some(valor("--lote")?),
            "--janela" if modo == Modo::Lote => {
                janela = Some(valor("--janela")?.parse::<u32>().map_err(|_| "--janela deve ser um número de minutos (1 a 1440)".to_string())?)
            }
            outro => return Err(format!("argumento desconhecido: {outro}")),
        }
    }
    let fluxo = fluxo.filter(|v| !v.is_empty()).ok_or("falta --fluxo")?;
    let lote = lote.filter(|v| !v.is_empty()).ok_or("falta --lote")?;
    Ok(Opcoes { fluxo, lote, janela })
}

/// `sha256(fluxo + ":" + id)` em hexadecimal minúsculo.
pub fn hash_id(fluxo: &str, id: &str) -> String {
    let mut h = Sha256::new();
    h.update(fluxo.as_bytes());
    h.update(b":");
    h.update(id.as_bytes());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// Um ID por linha; espaços nas pontas e linhas vazias somem; repetidos contam uma vez.
pub fn ler_ids(entrada: impl BufRead) -> Result<Vec<String>, String> {
    let mut vistos = HashSet::new();
    let mut ids = Vec::new();
    for l in entrada.lines() {
        let l = l.map_err(|e| format!("entrada: {e}"))?;
        let id = l.trim();
        if !id.is_empty() && vistos.insert(id.to_string()) {
            ids.push(id.to_string());
        }
    }
    Ok(ids)
}

pub fn hashes(fluxo: &str, ids: &[String]) -> Vec<String> {
    ids.iter().map(|i| hash_id(fluxo, i)).collect()
}

fn post(cfg: &Config, caminho: &str, corpo: &Value) -> Result<Value, String> {
    validar_url(&cfg.url)?;
    let url = format!("{}{}", cfg.url.trim_end_matches('/'), caminho);
    let r = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(60))
        .build()
        .post(&url)
        .set("Authorization", &format!("Bearer {}", cfg.token))
        .send_json(corpo.clone());
    match r {
        Ok(r) => r.into_json::<Value>().map_err(|e| format!("POST {caminho}: {e}")),
        Err(ureq::Error::Status(c, r)) => {
            let motivo = r.into_json::<Value>().ok().and_then(|j| j["erro"].as_str().map(String::from)).unwrap_or_default();
            Err(format!("POST {caminho}: o painel respondeu {c} {motivo}"))
        }
        Err(e) => Err(format!("POST {caminho}: {e}")),
    }
}

/// Envia os IDs (já lidos) em blocos. Devolve o resumo para imprimir.
pub fn enviar(cfg: &Config, modo: Modo, o: &Opcoes, ids: &[String]) -> Result<String, String> {
    if ids.is_empty() {
        return Err("nenhum ID na entrada (um por linha)".into());
    }
    let hs = hashes(&o.fluxo, ids);
    let caminho = if modo == Modo::Lote { "/api/lotes" } else { "/api/confirmacoes" };
    let (mut novos, mut ignorados, mut ja) = (0u64, 0u64, 0u64);
    let mut ultimo = Value::Null;
    for bloco in hs.chunks(BLOCO) {
        let mut corpo = json!({"fluxo": o.fluxo, "lote": o.lote, "ids_hash": bloco});
        if modo == Modo::Lote {
            if let Some(j) = o.janela {
                corpo["janela_min"] = json!(j);
            }
        }
        let r = post(cfg, caminho, &corpo)?;
        let campo = |k: &str| r[k].as_u64().unwrap_or(0);
        novos += campo(if modo == Modo::Lote { "novos" } else { "confirmados" });
        ignorados += campo("ignorados");
        ja += campo("ja_confirmados");
        ultimo = r;
    }
    Ok(match modo {
        Modo::Lote => format!("lote {} do fluxo {}: {} IDs enviados, {} novos, esperado {}", o.lote, o.fluxo, ids.len(), novos, ultimo["esperado"]),
        Modo::Confirmar => format!(
            "lote {} do fluxo {}: {} IDs enviados, {} confirmados agora, {} já confirmados, {} fora do lote; confirmado {} de {}",
            o.lote, o.fluxo, ids.len(), novos, ja, ignorados, ultimo["confirmado_total"], ultimo["esperado"]
        ),
    })
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn hash_igual_ao_sha256sum() {
        // printf 'pedidos:123' | sha256sum
        assert_eq!(hash_id("pedidos", "123"), "5c664997450e9bd678ded0b14286f1f9963073179b1e3e78505fcbc187bf6d0f");
        assert_ne!(hash_id("pedidos", "123"), hash_id("outro", "123"));
    }

    #[test]
    fn ids_sem_vazios_nem_repetidos() {
        let ids = ler_ids("a1\n  b2 \n\nA1\na1\r\nc3\n".as_bytes()).unwrap();
        assert_eq!(ids, vec!["a1", "b2", "A1", "c3"]);
    }

    #[test]
    fn opcoes() {
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let o = ler_opcoes(Modo::Lote, &a(&["--fluxo", "x", "--lote", "L1", "--janela", "10"])).unwrap();
        assert_eq!(o, Opcoes { fluxo: "x".into(), lote: "L1".into(), janela: Some(10) });
        assert!(ler_opcoes(Modo::Lote, &a(&["--fluxo", "x"])).is_err());
        assert!(ler_opcoes(Modo::Confirmar, &a(&["--fluxo", "x", "--lote", "L", "--janela", "5"])).is_err());
        assert!(ler_opcoes(Modo::Lote, &a(&["--fluxo", "x", "--lote", "L", "--janela", "abc"])).is_err());
    }
}
