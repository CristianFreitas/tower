//! Ferramentas GitHub, só leitura imposta no código: só `GET`, host fixo, caminhos de uma lista fechada,
//! repositórios só os liberados na credencial. O token é decifrado no instante do uso e nunca sai daqui.

use crate::cofre::{self, Chamada};
use crate::dados::Org;
use serde_json::{Value, json};
use std::io::Read;
use std::time::{Duration, Instant};
use tokio_postgres::Client;

pub const BASE_OFICIAL: &str = "https://api.github.com";
/// Teste manual feito por uma pessoa no painel: não depende da lista de agentes da credencial.
pub const AGENTE_PAINEL: &str = "painel";
pub const TIMEOUT_S: u64 = 8;
/// Teto do corpo lido (o resto é descartado).
pub const MAX_CORPO: usize = 256 * 1024;
const PARAMETROS_PERMITIDOS: [&str; 7] = ["per_page", "page", "sha", "environment", "branch", "status", "event"];

#[derive(Debug, PartialEq, Eq)]
pub enum ErroGh {
    /// Caminho, parâmetro ou repositório fora do permitido: nada foi enviado à rede.
    Recusado(String),
    Status(u16),
    Rede(String),
    Grande,
}

impl ErroGh {
    pub fn texto(&self) -> String {
        match self {
            ErroGh::Recusado(m) => format!("recusado: {m}"),
            ErroGh::Status(c) => format!("github respondeu {c}"),
            ErroGh::Rede(m) => format!("github inacessível: {m}"),
            ErroGh::Grande => "resposta do github grande demais".into(),
        }
    }
}

fn segmento_ok(s: &str) -> bool {
    !s.is_empty() && s != "." && s != ".." && s.len() <= 100 && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

fn ref_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 200 && !s.contains("..") && !s.starts_with('/') && !s.ends_with('/') && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/'))
}

/// `dono/nome` válido (um segmento de cada lado).
pub fn repo_valido(r: &str) -> bool {
    r.split_once('/').is_some_and(|(o, n)| segmento_ok(o) && segmento_ok(n))
}

/// Confere o caminho contra a lista fechada. Roda antes de qualquer acesso à rede.
pub fn validar_caminho(caminho: &str) -> Result<(), ErroGh> {
    let nao = || Err(ErroGh::Recusado(format!("caminho fora da lista: {}", caminho.chars().take(60).collect::<String>())));
    if caminho == "/user" {
        return Ok(());
    }
    let Some(resto) = caminho.strip_prefix("/repos/") else { return nao() };
    let mut p = resto.splitn(3, '/');
    let (Some(o), Some(r)) = (p.next(), p.next()) else { return nao() };
    if !segmento_ok(o) || !segmento_ok(r) {
        return nao();
    }
    match p.next() {
        None => Ok(()),
        Some("commits" | "deployments" | "actions/runs") => Ok(()),
        Some(x) => match x.strip_prefix("compare/") {
            Some(bh) if bh.split("...").count() == 2 && bh.split("...").all(ref_ok) => Ok(()),
            _ => nao(),
        },
    }
}

#[derive(Debug)]
pub struct Resposta {
    pub status: u16,
    pub corpo: String,
    pub truncado: bool,
}

/// Cliente de leitura. Não existe método que aceite outro verbo: o único acesso à rede é `get`.
#[derive(Clone)]
pub struct Cliente {
    base: String,
}

impl Cliente {
    pub fn oficial() -> Cliente {
        Cliente { base: BASE_OFICIAL.into() }
    }

    /// Base alternativa: só para testes (servidor falso local).
    pub fn com_base(base: &str) -> Cliente {
        Cliente { base: base.trim_end_matches('/').to_string() }
    }

    /// `GET` síncrono (bloqueante, timeout de 8 s, sem seguir redirecionamentos).
    pub fn get(&self, token: &str, caminho: &str, query: &[(&str, &str)]) -> Result<Resposta, ErroGh> {
        validar_caminho(caminho)?;
        for (k, _) in query {
            if !PARAMETROS_PERMITIDOS.contains(k) {
                return Err(ErroGh::Recusado(format!("parâmetro fora da lista: {k}")));
            }
        }
        let agente = ureq::AgentBuilder::new().timeout(Duration::from_secs(TIMEOUT_S)).redirects(0).user_agent("tower-torre").build();
        let mut req = agente
            .get(&format!("{}{caminho}", self.base))
            .set("Authorization", &format!("Bearer {token}"))
            .set("Accept", "application/vnd.github+json")
            .set("X-GitHub-Api-Version", "2022-11-28");
        for (k, v) in query {
            req = req.query(k, v);
        }
        let resp = match req.call() {
            Ok(r) => r,
            Err(ureq::Error::Status(c, _)) => return Err(ErroGh::Status(c)),
            Err(ureq::Error::Transport(t)) => return Err(ErroGh::Rede(t.kind().to_string())),
        };
        let status = resp.status();
        let mut buf = Vec::new();
        resp.into_reader().take(MAX_CORPO as u64 + 1).read_to_end(&mut buf).map_err(|e| ErroGh::Rede(format!("{:?}", e.kind())))?;
        let truncado = buf.len() > MAX_CORPO;
        buf.truncate(MAX_CORPO);
        Ok(Resposta { status, corpo: String::from_utf8_lossy(&buf).into_owned(), truncado })
    }
}

/// Onde as ferramentas rodam: banco, chave do cofre, base do GitHub e quem chama.
pub struct Uso<'a> {
    pub cli: &'a Client,
    pub chave: Option<&'a [u8; 32]>,
    pub github: &'a Cliente,
    pub org: Org,
    pub agente: &'a str,
    pub credencial: i64,
}

struct Pedido {
    caminho: String,
    query: Vec<(String, String)>,
}

fn pedido(caminho: String, query: &[(&str, &str)]) -> Pedido {
    Pedido { caminho, query: query.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect() }
}

fn texto_de<'v>(v: &'v Value, k: &str) -> &'v str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

fn curto(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// Roda os pedidos em sequência com a credencial, grava a chamada e atualiza o estado da credencial.
async fn executar(u: &Uso<'_>, ferramenta: &str, params: Value, repo: Option<&str>, pedidos: Vec<Pedido>, resumo: fn(&[Value]) -> Value) -> Result<Value, String> {
    let t0 = Instant::now();
    let r = executar_interno(u, repo, pedidos).await;
    let ms = t0.elapsed().as_millis().min(i32::MAX as u128) as i32;
    let (ok, texto, saida) = match &r {
        Ok(v) => {
            let s = resumo(v);
            (true, s.to_string(), Ok(s))
        }
        Err((m, _)) => (false, m.clone(), Err(m.clone())),
    };
    let existe = r.as_ref().err().is_none_or(|(_, existe)| *existe);
    let cred = existe.then_some(u.credencial);
    cofre::registrar_chamada(u.cli, u.org, &Chamada { agente: u.agente, ferramenta, credencial_id: cred, parametros: params, resultado: &texto, ok, ms }).await?;
    if existe {
        match &r {
            Ok(_) => cofre::marcar_uso(u.cli, u.org, u.credencial, None).await?,
            Err((m, _)) if m == &ErroGh::Status(401).texto() => cofre::marcar_uso(u.cli, u.org, u.credencial, Some("401: o GitHub recusou o token")).await?,
            Err((_, _)) => cofre::tocar_uso(u.cli, u.org, u.credencial).await?,
        }
    }
    saida
}

/// Erro: (mensagem, a credencial existe nesta organização?).
async fn executar_interno(u: &Uso<'_>, repo: Option<&str>, pedidos: Vec<Pedido>) -> Result<Vec<Value>, (String, bool)> {
    let sem = |m: &str| (m.to_string(), false);
    let c = cofre::obter(u.cli, u.org, u.credencial).await.map_err(|m| (m, false))?.ok_or_else(|| sem("recusado: credencial inexistente"))?;
    let com = |m: &str| (m.to_string(), true);
    if c.tipo != "github" {
        return Err(com("recusado: a credencial não é do GitHub"));
    }
    if !c.ativa(chrono::Utc::now()) {
        return Err(com("recusado: credencial revogada ou vencida"));
    }
    if u.agente != AGENTE_PAINEL && !c.agentes.iter().any(|a| a == u.agente) {
        return Err(com("recusado: este agente não pode usar a credencial"));
    }
    if let Some(r) = repo
        && !c.repositorios().iter().any(|x| x == r)
    {
        return Err(com("recusado: repositório não liberado nesta credencial"));
    }
    let Some(chave) = u.chave else { return Err(com("cofre desligado (sem TOWER_CHAVE_COFRE)")) };
    let token = cofre::segredo(u.cli, chave, u.org, u.credencial)
        .await
        .map_err(|m| (m, true))?
        .ok_or_else(|| com("segredo não abre com a chave atual"))?;
    let cliente = u.github.clone();
    let r = tokio::task::spawn_blocking(move || {
        let mut saidas = Vec::new();
        for p in &pedidos {
            let q: Vec<(&str, &str)> = p.query.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
            let resp = cliente.get(&token, &p.caminho, &q).map_err(|e| e.texto())?;
            let v: Value = serde_json::from_str(&resp.corpo).map_err(|_| if resp.truncado { ErroGh::Grande.texto() } else { "resposta do github ilegível".to_string() })?;
            saidas.push(v);
        }
        Ok::<_, String>(saidas)
    })
    .await
    .map_err(|e| (e.to_string(), true))?;
    r.map_err(|m| (m, true))
}

/// `/user` e um repositório liberado (até 5): confirma que o token vale e enxerga o que deveria.
pub async fn testar_conexao(u: &Uso<'_>) -> Result<Value, String> {
    let repos = match cofre::obter(u.cli, u.org, u.credencial).await? {
        Some(c) => c.repositorios().into_iter().take(5).collect::<Vec<_>>(),
        None => vec![],
    };
    let mut pedidos = vec![pedido("/user".into(), &[])];
    pedidos.extend(repos.iter().map(|r| pedido(format!("/repos/{r}"), &[])));
    executar(u, "github.testar_conexao", json!({ "repos": repos }), None, pedidos, |v| {
        let repos: Vec<Value> = v.iter().skip(1).map(|r| json!({ "repo": texto_de(r, "full_name"), "privado": r.get("private").and_then(Value::as_bool).unwrap_or(false) })).collect();
        json!({ "login": texto_de(&v[0], "login"), "repositorios": repos })
    })
    .await
}

pub async fn listar_deploys(u: &Uso<'_>, repo: &str) -> Result<Value, String> {
    let p = pedido_repo(repo, "deployments", &[("per_page", "10")]);
    executar(u, "github.listar_deploys", json!({ "repo": repo }), Some(repo), vec![p], |v| {
        let itens: Vec<Value> = v[0]
            .as_array()
            .map(|a| {
                a.iter()
                    .take(10)
                    .map(|d| json!({ "id": d.get("id"), "ambiente": texto_de(d, "environment"), "ref": texto_de(d, "ref"), "sha": curto(texto_de(d, "sha"), 7), "criado_em": texto_de(d, "created_at") }))
                    .collect()
            })
            .unwrap_or_default();
        json!({ "deploys": itens })
    })
    .await
}

pub async fn comparar_commits(u: &Uso<'_>, repo: &str, base: &str, head: &str) -> Result<Value, String> {
    let p = pedido_repo(repo, &format!("compare/{base}...{head}"), &[]);
    executar(u, "github.comparar_commits", json!({ "repo": repo, "base": base, "head": head }), Some(repo), vec![p], |v| {
        let commits: Vec<Value> = v[0]
            .get("commits")
            .and_then(Value::as_array)
            .map(|a| a.iter().take(20).map(|c| json!({ "sha": curto(texto_de(c, "sha"), 7), "mensagem": curto(c["commit"]["message"].as_str().unwrap_or("").lines().next().unwrap_or(""), 120) })).collect())
            .unwrap_or_default();
        json!({ "estado": texto_de(&v[0], "status"), "adiante": v[0].get("ahead_by"), "atras": v[0].get("behind_by"), "total_commits": v[0].get("total_commits"), "commits": commits })
    })
    .await
}

pub async fn listar_runs(u: &Uso<'_>, repo: &str) -> Result<Value, String> {
    let p = pedido_repo(repo, "actions/runs", &[("per_page", "10")]);
    executar(u, "github.listar_runs", json!({ "repo": repo }), Some(repo), vec![p], |v| {
        let itens: Vec<Value> = v[0]
            .get("workflow_runs")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .take(10)
                    .map(|r| json!({ "id": r.get("id"), "nome": texto_de(r, "name"), "estado": texto_de(r, "status"), "conclusao": r.get("conclusion"), "branch": texto_de(r, "head_branch"), "criado_em": texto_de(r, "created_at") }))
                    .collect()
            })
            .unwrap_or_default();
        json!({ "runs": itens })
    })
    .await
}

/// Pedido de um repositório; o caminho é validado de novo em `Cliente::get`, antes da rede.
fn pedido_repo(repo: &str, parte: &str, query: &[(&str, &str)]) -> Pedido {
    pedido(format!("/repos/{repo}/{parte}"), query)
}
