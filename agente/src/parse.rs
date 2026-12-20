use crate::config::{Config, Fluxo, Tipo};
use chrono::{DateTime, Duration, FixedOffset, Local, SecondsFormat};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::time::SystemTime;

pub const DIAS_JANELA: i64 = 30;
const LINHAS_LOG: usize = 200;
const MAX_LOG: usize = 64 * 1024;
/// Tetos do painel (`dados::MAX_CUSTO_USD` e `dados::MAX_TOKENS`, docs/CONTRATO.md): acima disso o campo não é enviado.
pub const MAX_CUSTO_USD: f64 = 1_000_000.0;
pub const MAX_TOKENS: i64 = 1_000_000_000_000;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Execucao {
    pub chave: String,
    pub fluxo: String,
    pub inicio: String,
    pub fim: Option<String>,
    pub status: String,
    pub codigo_saida: Option<i64>,
    pub log_final: String,
    pub arquivo: String,
    /// Última linha `TOWER_CUSTO_USD=<n>` do log (custo de IA que o fluxo informa).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custo_usd: Option<f64>,
    /// Última linha `TOWER_TOKENS=<n>` do log.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tokens: Option<i64>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Batimento {
    pub fluxo: String,
    pub visto_em: String,
}

#[derive(Debug, Default)]
pub struct Varredura {
    pub execucoes: Vec<Execucao>,
    pub batimentos: Vec<Batimento>,
}

pub fn fmt(d: DateTime<FixedOffset>) -> String {
    d.to_rfc3339_opts(SecondsFormat::Secs, false)
}

pub fn de_systime(t: SystemTime) -> DateTime<FixedOffset> {
    DateTime::<Local>::from(t).fixed_offset()
}

pub fn chave(caminho: &str, inicio: &str) -> String {
    let mut h = Sha256::new();
    h.update(format!("{caminho}|{inicio}").as_bytes());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// Valor da última linha `CHAVE=valor` do log inteiro (não só do trecho enviado), sem espaços ao redor.
pub fn valor_do_log(bytes: &[u8], prefixo: &str) -> Option<String> {
    String::from_utf8_lossy(bytes).lines().rev().find_map(|l| l.trim().strip_prefix(prefixo).map(|v| v.trim().to_string()))
}

/// Últimas 200 linhas, no máximo 64 KiB, UTF-8 com perda, sem segredos óbvios (`redigir`).
pub fn log_final(bytes: &[u8]) -> String {
    let mut inicio = bytes.len();
    let mut linhas = 0;
    // ignora o \n final ao contar
    let fim = if bytes.last() == Some(&b'\n') { bytes.len() - 1 } else { bytes.len() };
    for (i, b) in bytes[..fim].iter().enumerate().rev() {
        if *b == b'\n' {
            linhas += 1;
            if linhas == LINHAS_LOG {
                inicio = i + 1;
                break;
            }
        }
        inicio = i;
    }
    let mut trecho = &bytes[inicio..];
    if trecho.len() > MAX_LOG {
        trecho = &trecho[trecho.len() - MAX_LOG..];
        // descarta bytes de continuação UTF-8 cortados no começo
        while !trecho.is_empty() && (trecho[0] & 0xC0) == 0x80 {
            trecho = &trecho[1..];
        }
    }
    crate::redigir::redigir(&String::from_utf8_lossy(trecho).replace('\0', ""))
}

fn data_apos<'a>(linha: &'a str, prefixo: &str) -> Option<&'a str> {
    linha.strip_prefix(prefixo)?.split_whitespace().next()
}

/// Classifica o conteúdo de um log em uma execução. `None` = sem marcador (ignorar).
pub fn classificar(
    fluxo: &str,
    caminho: &str,
    conteudo: &[u8],
    mtime: DateTime<FixedOffset>,
    agora: DateTime<FixedOffset>,
    limite: Duration,
) -> Option<Execucao> {
    let texto = String::from_utf8_lossy(conteudo);
    let mut inicio: Option<String> = None;
    let mut saida: Option<(Option<i64>, Option<String>)> = None;
    let mut pulada = false;
    for linha in texto.lines() {
        if let Some(resto) = linha.strip_prefix("== EXIT=") {
            let mut it = resto.split_whitespace();
            let cod = it.next().and_then(|c| c.parse::<i64>().ok());
            let data = it
                .next()
                .and_then(|d| DateTime::parse_from_rfc3339(d).ok())
                .map(fmt);
            saida = Some((cod, data));
        } else if linha.starts_with("== ") && linha.contains("pausado no Tower") {
            pulada = true;
        } else if linha.starts_with("== ") && inicio.is_none() {
            if let Some(d) = data_apos(linha, "== ") {
                if let Ok(dt) = DateTime::parse_from_rfc3339(d) {
                    inicio = Some(fmt(dt));
                }
            }
        } else if linha.contains("outra rotina rodando") || linha.contains("pausado no Tower") {
            pulada = true;
        }
    }
    let (inicio, fim, status, codigo) = match (inicio, saida) {
        (Some(i), Some((cod, data))) => {
            let st = if cod == Some(0) { "sucesso" } else { "falha" };
            (i, Some(data.unwrap_or_else(|| fmt(mtime))), st, cod)
        }
        (Some(i), None) => {
            if agora - mtime < limite {
                (i, None, "rodando", None)
            } else {
                (i, Some(fmt(mtime)), "falha", None)
            }
        }
        (None, _) if pulada => (fmt(mtime), Some(fmt(mtime)), "pulada", None),
        _ => return None,
    };
    Some(Execucao {
        chave: chave(caminho, &inicio),
        fluxo: fluxo.to_string(),
        inicio,
        fim,
        status: status.to_string(),
        codigo_saida: codigo,
        log_final: log_final(conteudo),
        arquivo: caminho.to_string(),
        custo_usd: valor_do_log(conteudo, "TOWER_CUSTO_USD=").and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite() && (0.0..=MAX_CUSTO_USD).contains(v)),
        tokens: valor_do_log(conteudo, "TOWER_TOKENS=").and_then(|v| v.parse::<i64>().ok()).filter(|v| (0..=MAX_TOKENS).contains(v)),
    })
}

fn arquivos(f: &Fluxo, agora: DateTime<FixedOffset>) -> Vec<(String, DateTime<FixedOffset>)> {
    let mut v = Vec::new();
    let Ok(paths) = glob::glob(&f.log_glob) else { return v };
    for p in paths.flatten() {
        let Ok(meta) = std::fs::metadata(&p) else { continue };
        if !meta.is_file() {
            continue;
        }
        let Ok(m) = meta.modified() else { continue };
        let m = de_systime(m);
        if agora - m > Duration::days(DIAS_JANELA) {
            continue;
        }
        v.push((p.to_string_lossy().into_owned(), m));
    }
    v.sort();
    v
}

pub fn varrer(cfg: &Config, agora: DateTime<FixedOffset>) -> Varredura {
    let mut out = Varredura::default();
    for f in &cfg.fluxos {
        let arqs = arquivos(f, agora);
        match f.tipo {
            Tipo::Batimento => {
                if let Some(m) = arqs.iter().map(|(_, m)| *m).max() {
                    out.batimentos.push(Batimento { fluxo: f.slug.clone(), visto_em: fmt(m) });
                }
            }
            Tipo::Marcadores => {
                let limite = Duration::hours(f.limite_horas() as i64);
                for (caminho, m) in arqs {
                    let Ok(bytes) = std::fs::read(&caminho) else { continue };
                    if let Some(e) = classificar(&f.slug, &caminho, &bytes, m, agora, limite) {
                        out.execucoes.push(e);
                    }
                }
            }
        }
    }
    out
}

pub fn contagem(v: &Varredura) -> std::collections::BTreeMap<String, usize> {
    let mut m = std::collections::BTreeMap::new();
    for e in &v.execucoes {
        *m.entry(e.status.clone()).or_insert(0) += 1;
    }
    m
}
