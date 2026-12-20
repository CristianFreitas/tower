use crate::config::{Config, Fluxo};
use crate::parse::{self, Execucao, Varredura};
use chrono::Local;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

/// 40 x 64 KiB de log = 2,6 MB por POST, abaixo do limite de 4 MB do painel (Vercel corta em 4,5 MB).
pub const LOTE: usize = 40;
/// Commits por POST (o painel aceita até 500 itens por requisição).
pub const LOTE_MUDANCAS: usize = 200;

#[derive(Debug, Deserialize, Default)]
pub struct Estado {
    #[serde(default)]
    pub pausados: Vec<String>,
    #[serde(default)]
    pub comandos: Vec<ComandoPendente>,
}

#[derive(Debug, Deserialize)]
pub struct ComandoPendente {
    pub id: i64,
    pub fluxo: String,
    pub acao: String,
}

pub fn impressao(e: &Execucao) -> String {
    format!("{}|{}|{}", e.status, e.fim.clone().unwrap_or_default(), e.log_final.len())
}

pub fn fluxos_json(cfg: &Config) -> Vec<Value> {
    cfg.fluxos
        .iter()
        .map(|f| {
            let mut j = json!({"slug": f.slug, "nome": f.nome, "projeto": f.projeto,
                   "agenda": f.agenda, "comando": f.comando, "log_glob": f.log_glob});
            if let Some(c) = f.canario_valido() {
                j["canario"] = json!(c);
            }
            if let Some(d) = f.descricao.as_deref().filter(|d| !d.trim().is_empty()) {
                j["descricao"] = json!(d);
            }
            j
        })
        .collect()
}

pub fn carga(cfg: &Config, v: &Varredura) -> Value {
    json!({"fluxos": fluxos_json(cfg), "execucoes": v.execucoes, "batimentos": v.batimentos})
}

fn agente(segundos: u64) -> ureq::Agent {
    ureq::AgentBuilder::new().timeout(Duration::from_secs(segundos)).build()
}

fn url(cfg: &Config, caminho: &str) -> String {
    format!("{}{}", cfg.url.trim_end_matches('/'), caminho)
}

fn bearer(cfg: &Config) -> String {
    format!("Bearer {}", cfg.token)
}

/// O token vai em todo pedido: só `https`, ou `http` para a própria máquina.
pub fn validar_url(url: &str) -> Result<(), String> {
    let (esquema, resto) = url.split_once("://").ok_or_else(|| format!("url inválida: {url}"))?;
    let autoridade = resto.split(['/', '?', '#']).next().unwrap_or("");
    if autoridade.is_empty() || autoridade.contains('@') {
        return Err(format!("url inválida: {url}"));
    }
    match esquema.to_ascii_lowercase().as_str() {
        "https" => Ok(()),
        "http" => {
            let host = match autoridade.strip_prefix('[') {
                Some(v6) => v6.split(']').next().unwrap_or("").to_string(),
                None => autoridade.split(':').next().unwrap_or("").to_string(),
            };
            if matches!(host.to_ascii_lowercase().as_str(), "localhost" | "127.0.0.1" | "::1") {
                Ok(())
            } else {
                Err(format!("url http recusada (o token iria em texto puro): use https, ou http só em localhost: {url}"))
            }
        }
        outro => Err(format!("esquema não suportado: {outro}")),
    }
}

fn post(cfg: &Config, caminho: &str, corpo: &Value, seg: u64) -> Result<Value, String> {
    validar_url(&cfg.url)?;
    let r = agente(seg)
        .post(&url(cfg, caminho))
        .set("Authorization", &bearer(cfg))
        .send_json(corpo.clone())
        .map_err(|e| format!("POST {caminho}: {e}"))?;
    r.into_json::<Value>().map_err(|e| format!("POST {caminho}: {e}"))
}

pub fn buscar_estado(cfg: &Config, seg: u64) -> Result<Estado, String> {
    validar_url(&cfg.url)?;
    let r = agente(seg)
        .get(&url(cfg, "/api/agente/estado"))
        .set("Authorization", &bearer(cfg))
        .call()
        .map_err(|e| format!("GET estado: {e}"))?;
    r.into_json::<Estado>().map_err(|e| format!("GET estado: {e}"))
}

pub fn carregar_enviados(p: &Path) -> BTreeMap<String, String> {
    std::fs::read_to_string(p)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn salvar_enviados(p: &Path, m: &BTreeMap<String, String>) -> Result<(), String> {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("estado: {e}"))?;
    }
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(m).unwrap())
        .and_then(|_| std::fs::rename(&tmp, p))
        .map_err(|e| format!("estado: {e}"))
}

/// Arquivo dos comandos já disparados, ao lado do estado.
pub fn disparados_path(estado_path: &Path) -> std::path::PathBuf {
    estado_path.with_file_name("comandos-disparados.json")
}

pub fn carregar_disparados(p: &Path) -> Vec<i64> {
    std::fs::read_to_string(p).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// Quantos ids ficam guardados (os mais recentes).
const MAX_DISPARADOS: usize = 1000;

/// Grava o id antes de executar: se a confirmação falhar, o comando não roda de novo.
fn marcar_disparado(p: &Path, ids: &mut Vec<i64>, id: i64) -> Result<(), String> {
    ids.push(id);
    if ids.len() > MAX_DISPARADOS {
        ids.drain(..ids.len() - MAX_DISPARADOS);
    }
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("disparados: {e}"))?;
    }
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string(ids).unwrap())
        .and_then(|_| std::fs::rename(&tmp, p))
        .map_err(|e| format!("disparados: {e}"))
}

/// Trava exclusiva não bloqueante. `None` = outro sincronizar em curso.
pub fn travar(p: &Path) -> Result<Option<std::fs::File>, String> {
    use std::os::fd::AsRawFd;
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("trava: {e}"))?;
    }
    let f = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(p.with_extension("lock"))
        .map_err(|e| format!("trava: {e}"))?;
    // SAFETY: fd válido pelo tempo da chamada.
    let r = unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    Ok(if r == 0 { Some(f) } else { None })
}

fn disparar(f: &Fluxo) -> Result<u32, String> {
    let filho = Command::new("setsid")
        .arg("sh")
        .arg("-c")
        .arg(&f.comando)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("falha ao iniciar: {e}"))?;
    Ok(filho.id())
}

/// Sincroniza. Erro de rede = Err (nada do estado é perdido).
pub fn sincronizar(cfg: &Config, estado_path: &Path) -> Result<String, String> {
    let agora = Local::now().fixed_offset();
    let v = parse::varrer(cfg, agora);
    let enviados = carregar_enviados(estado_path);
    let mut novo: BTreeMap<String, String> = BTreeMap::new();
    let mudancas = crate::mudancas::coletar(cfg);
    // commits já enviados que ainda estão na janela de 30 dias continuam marcados
    for m in &mudancas {
        if let Some(v) = enviados.get(&m.chave()) {
            novo.insert(m.chave(), v.clone());
        }
    }
    let mut pendentes: Vec<&Execucao> = Vec::new();
    for e in &v.execucoes {
        let imp = impressao(e);
        if enviados.get(&e.chave) == Some(&imp) {
            novo.insert(e.chave.clone(), imp);
        } else {
            pendentes.push(e);
        }
    }
    let mut n_exec = 0;
    let mut lotes: Vec<&[&Execucao]> = pendentes.chunks(LOTE).collect();
    if lotes.is_empty() {
        lotes.push(&[]);
    }
    for (i, lote) in lotes.iter().enumerate() {
        let corpo = json!({
            "fluxos": if i == 0 { fluxos_json(cfg) } else { vec![] },
            "execucoes": lote,
            "batimentos": if i == 0 { serde_json::to_value(&v.batimentos).unwrap() } else { json!([]) },
        });
        post(cfg, "/api/ingest", &corpo, 30)?;
        for e in *lote {
            novo.insert(e.chave.clone(), impressao(e));
            n_exec += 1;
        }
        // grava a cada lote confirmado: se o próximo falhar, o que subiu não reenvia
        let mut parcial = enviados.clone();
        parcial.extend(novo.clone());
        salvar_enviados(estado_path, &parcial)?;
    }
    salvar_enviados(estado_path, &novo)?;

    // Mudanças (commits): POSTs de até 200, só as que o estado ainda não tem.
    let mut n_mud = 0;
    let pend_mud: Vec<_> = mudancas.into_iter().filter(|m| !novo.contains_key(&m.chave())).collect();
    for bloco in pend_mud.chunks(LOTE_MUDANCAS) {
        post(cfg, "/api/ingest", &json!({"fluxos": [], "execucoes": [], "batimentos": [], "mudancas": bloco}), 30)?;
        for m in bloco {
            novo.insert(m.chave(), "1".to_string());
            n_mud += 1;
        }
        salvar_enviados(estado_path, &novo)?;
    }

    let est = buscar_estado(cfg, 10)?;
    let mut rodados = 0;
    let disp_path = disparados_path(estado_path);
    let mut disparados = carregar_disparados(&disp_path);
    for c in est.comandos.iter().filter(|c| c.acao == "rodar_agora") {
        let (ok, detalhe) = match cfg.fluxos.iter().find(|f| f.slug == c.fluxo) {
            None => (false, "fluxo desconhecido no agente".to_string()),
            Some(_) if est.pausados.contains(&c.fluxo) => (false, "pausado".to_string()),
            // Já disparado num ciclo anterior cuja confirmação falhou: só confirma de novo.
            Some(_) if disparados.contains(&c.id) => (true, "já disparado antes; confirmação reenviada".to_string()),
            Some(f) => match marcar_disparado(&disp_path, &mut disparados, c.id) {
                // Sem conseguir gravar o id não há como garantir "uma vez só": não executa.
                Err(e) => (false, e),
                Ok(()) => match disparar(f) {
                    Ok(pid) => {
                        rodados += 1;
                        (true, format!("pid {pid}"))
                    }
                    Err(e) => (false, e),
                },
            },
        };
        post(cfg, &format!("/api/agente/comandos/{}/confirmar", c.id), &json!({"ok": ok, "detalhe": detalhe}), 10)?;
    }
    Ok(format!(
        "execucoes enviadas: {n_exec}; batimentos: {}; mudancas enviadas: {n_mud}; comandos executados: {rodados}",
        v.batimentos.len()
    ))
}

/// 0 = pode, 3 = pausado. Qualquer erro = 0 (falha aberta).
pub fn pode_rodar(cfg: &Config, slug: &str) -> i32 {
    match buscar_estado(cfg, 5) {
        Ok(e) if e.pausados.iter().any(|s| s == slug) => 3,
        _ => 0,
    }
}
