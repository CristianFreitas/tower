//! Cofre de credenciais: o segredo é cifrado com AES-256-GCM (chave mestra `TOWER_CHAVE_COFRE`) e nunca volta para
//! tela, log, auditoria ou resposta de API. Só o código das ferramentas decifra, no instante do uso.

use crate::dados::{Org, Res};
use aes_gcm::{
    Aes256Gcm, Nonce,
    aead::{Aead, KeyInit, Payload},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use chrono::{DateTime, Utc};
use rand_core::{OsRng, RngCore};
use tokio_postgres::Client;

pub const TIPOS: [&str; 5] = ["github", "http", "postgres", "whatsapp_web", "outro"];

fn e<E: std::error::Error>(err: E) -> String {
    crate::db::cadeia(&err)
}

/// Chave mestra: exatamente 32 bytes em base64 (padrão ou sem preenchimento).
pub fn chave_de_base64(v: &str) -> Option<[u8; 32]> {
    let v = v.trim();
    let bytes = STANDARD.decode(v).ok().or_else(|| base64::engine::general_purpose::STANDARD_NO_PAD.decode(v).ok())?;
    bytes.try_into().ok()
}

/// Cifra o segredo. O id da organização entra como dado autenticado: a linha não decifra se for copiada para outra organização.
pub fn cifrar(chave: &[u8; 32], org: Org, claro: &str) -> Res<(Vec<u8>, Vec<u8>)> {
    let mut nonce = [0u8; 12];
    OsRng.fill_bytes(&mut nonce);
    let c = Aes256Gcm::new(chave.into());
    let ct = c
        .encrypt(Nonce::from_slice(&nonce), Payload { msg: claro.as_bytes(), aad: &org.0.to_be_bytes() })
        .map_err(|_| "falha ao cifrar".to_string())?;
    Ok((ct, nonce.to_vec()))
}

pub fn decifrar(chave: &[u8; 32], org: Org, ct: &[u8], nonce: &[u8]) -> Option<String> {
    if nonce.len() != 12 {
        return None;
    }
    let c = Aes256Gcm::new(chave.into());
    let claro = c.decrypt(Nonce::from_slice(nonce), Payload { msg: ct, aad: &org.0.to_be_bytes() }).ok()?;
    String::from_utf8(claro).ok()
}

/// Últimos 4 caracteres (para reconhecer o token na lista).
pub fn final4(segredo: &str) -> String {
    let v: Vec<char> = segredo.chars().collect();
    v[v.len().saturating_sub(4)..].iter().collect()
}

pub struct NovaCredencial<'a> {
    pub nome: &'a str,
    pub tipo: &'a str,
    pub escopos: &'a [String],
    pub agentes: &'a [String],
    pub segredo: &'a str,
    pub expira_em: Option<DateTime<Utc>>,
}

pub async fn criar(cli: &Client, chave: &[u8; 32], org: Org, usuario: Option<i64>, n: &NovaCredencial<'_>) -> Res<i64> {
    if !TIPOS.contains(&n.tipo) {
        return Err("tipo inválido".into());
    }
    if n.segredo.is_empty() {
        return Err("segredo vazio".into());
    }
    let (ct, nonce) = cifrar(chave, org, n.segredo)?;
    let nome: String = crate::dados::limpa(n.nome).trim().chars().take(80).collect();
    Ok(cli
        .query_one(
            "INSERT INTO credenciais (org_id, nome, tipo, escopos, agentes, segredo, nonce, final4, criado_por, expira_em)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10) RETURNING id",
            &[&org.0, &nome, &n.tipo, &n.escopos, &n.agentes, &ct, &nonce, &final4(n.segredo), &usuario, &n.expira_em],
        )
        .await
        .map_err(e)?
        .get(0))
}

pub struct Linha {
    pub id: i64,
    pub nome: String,
    pub tipo: String,
    pub escopos: Vec<String>,
    pub agentes: Vec<String>,
    pub final4: String,
    pub criado_em: DateTime<Utc>,
    pub ultimo_uso: Option<DateTime<Utc>>,
    pub expira_em: Option<DateTime<Utc>>,
    pub revogado_em: Option<DateTime<Utc>>,
    pub ultimo_erro: Option<String>,
    pub ultimo_erro_em: Option<DateTime<Utc>>,
    pub chamadas_24h: i64,
}

impl Linha {
    /// Repositórios liberados (`repo:dono/nome` em `escopos`).
    pub fn repositorios(&self) -> Vec<String> {
        repos_de(&self.escopos)
    }

    /// Estado para a lista: revogada, vencida, falhando, expira em N dias ou ok.
    pub fn estado(&self, agora: DateTime<Utc>) -> String {
        if self.revogado_em.is_some() {
            "revogada".into()
        } else if self.expira_em.is_some_and(|x| x <= agora) {
            "vencida".into()
        } else if self.ultimo_erro.is_some() {
            "falhando".into()
        } else if let Some(x) = self.expira_em {
            let dias = (x - agora).num_days().max(0);
            format!("expira em {dias} {}", if dias == 1 { "dia" } else { "dias" })
        } else {
            "ok".into()
        }
    }

    pub fn ativa(&self, agora: DateTime<Utc>) -> bool {
        self.revogado_em.is_none() && self.expira_em.is_none_or(|x| x > agora)
    }
}

pub fn repos_de(escopos: &[String]) -> Vec<String> {
    escopos.iter().filter_map(|x| x.strip_prefix("repo:")).map(str::to_string).collect()
}

const COLUNAS: &str = "c.id, c.nome, c.tipo, c.escopos, c.agentes, c.final4, c.criado_em, c.ultimo_uso, c.expira_em, c.revogado_em, c.ultimo_erro, c.ultimo_erro_em,
    (SELECT count(*) FROM chamadas_ferramenta h WHERE h.credencial_id = c.id AND h.em > now() - interval '24 hours') AS chamadas";

fn linha(r: &tokio_postgres::Row) -> Linha {
    Linha {
        id: r.get(0),
        nome: r.get(1),
        tipo: r.get(2),
        escopos: r.get(3),
        agentes: r.get(4),
        final4: r.get(5),
        criado_em: r.get(6),
        ultimo_uso: r.get(7),
        expira_em: r.get(8),
        revogado_em: r.get(9),
        ultimo_erro: r.get(10),
        ultimo_erro_em: r.get(11),
        chamadas_24h: r.get(12),
    }
}

pub async fn listar(cli: &Client, org: Org) -> Res<Vec<Linha>> {
    let sql = format!("SELECT {COLUNAS} FROM credenciais c WHERE c.org_id=$1 ORDER BY c.id DESC");
    Ok(cli.query(&sql, &[&org.0]).await.map_err(e)?.iter().map(linha).collect())
}

pub async fn obter(cli: &Client, org: Org, id: i64) -> Res<Option<Linha>> {
    let sql = format!("SELECT {COLUNAS} FROM credenciais c WHERE c.org_id=$1 AND c.id=$2");
    Ok(cli.query_opt(&sql, &[&org.0, &id]).await.map_err(e)?.as_ref().map(linha))
}

/// Decifra o segredo (só da própria organização). `None` se não existe, foi revogado ou a linha não abre com a chave.
pub async fn segredo(cli: &Client, chave: &[u8; 32], org: Org, id: i64) -> Res<Option<String>> {
    let Some(r) = cli
        .query_opt("SELECT segredo, nonce FROM credenciais WHERE org_id=$1 AND id=$2 AND revogado_em IS NULL", &[&org.0, &id])
        .await
        .map_err(e)?
    else {
        return Ok(None);
    };
    let (ct, nonce): (Vec<u8>, Vec<u8>) = (r.get(0), r.get(1));
    Ok(decifrar(chave, org, &ct, &nonce))
}

/// Troca o segredo (gira) e limpa o erro anterior. `false` se não existe ou já foi revogada.
pub async fn girar(cli: &Client, chave: &[u8; 32], org: Org, id: i64, novo: &str) -> Res<bool> {
    if novo.is_empty() {
        return Err("segredo vazio".into());
    }
    let (ct, nonce) = cifrar(chave, org, novo)?;
    Ok(cli
        .execute(
            "UPDATE credenciais SET segredo=$3, nonce=$4, final4=$5, ultimo_erro=NULL, ultimo_erro_em=NULL WHERE org_id=$1 AND id=$2 AND revogado_em IS NULL",
            &[&org.0, &id, &ct, &nonce, &final4(novo)],
        )
        .await
        .map_err(e)?
        > 0)
}

pub async fn revogar(cli: &Client, org: Org, id: i64) -> Res<bool> {
    Ok(cli.execute("UPDATE credenciais SET revogado_em=now() WHERE org_id=$1 AND id=$2 AND revogado_em IS NULL", &[&org.0, &id]).await.map_err(e)? > 0)
}

/// Define os repositórios liberados e os agentes que podem usar a credencial (mantém os demais escopos).
pub async fn definir_acesso(cli: &Client, org: Org, id: i64, repos: &[String], agentes: &[String]) -> Res<bool> {
    let Some(l) = obter(cli, org, id).await? else { return Ok(false) };
    let mut escopos: Vec<String> = l.escopos.into_iter().filter(|x| !x.starts_with("repo:")).collect();
    escopos.extend(repos.iter().map(|r| format!("repo:{r}")));
    Ok(cli
        .execute("UPDATE credenciais SET escopos=$3, agentes=$4 WHERE org_id=$1 AND id=$2 AND revogado_em IS NULL", &[&org.0, &id, &escopos, &agentes])
        .await
        .map_err(e)?
        > 0)
}

pub async fn marcar_uso(cli: &Client, org: Org, id: i64, erro: Option<&str>) -> Res<()> {
    match erro {
        None => cli
            .execute("UPDATE credenciais SET ultimo_uso=now(), ultimo_erro=NULL, ultimo_erro_em=NULL WHERE org_id=$1 AND id=$2", &[&org.0, &id])
            .await,
        Some(m) => cli
            .execute("UPDATE credenciais SET ultimo_uso=now(), ultimo_erro=$3, ultimo_erro_em=now() WHERE org_id=$1 AND id=$2", &[&org.0, &id, &m])
            .await,
    }
    .map_err(e)?;
    Ok(())
}

/// Só registra que a credencial foi usada (falha que não é 401 não muda o estado ok/falhando).
pub async fn tocar_uso(cli: &Client, org: Org, id: i64) -> Res<()> {
    cli.execute("UPDATE credenciais SET ultimo_uso=now() WHERE org_id=$1 AND id=$2", &[&org.0, &id]).await.map_err(e)?;
    Ok(())
}

// ---------- trilha de chamadas ----------

pub const MAX_RESULTADO: usize = 500;

/// Resumo curto de uma chamada (nunca o segredo; o chamador só passa dados já resumidos).
pub fn resumir(t: &str) -> String {
    let t = crate::dados::limpa(t);
    t.chars().take(MAX_RESULTADO).collect()
}

pub struct Chamada<'a> {
    pub agente: &'a str,
    pub ferramenta: &'a str,
    pub credencial_id: Option<i64>,
    pub parametros: serde_json::Value,
    pub resultado: &'a str,
    pub ok: bool,
    pub ms: i32,
}

pub async fn registrar_chamada(cli: &Client, org: Org, c: &Chamada<'_>) -> Res<()> {
    cli.execute(
        "INSERT INTO chamadas_ferramenta (org_id, agente, ferramenta, credencial_id, parametros, resultado, ok, ms)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8)",
        &[&org.0, &c.agente, &c.ferramenta, &c.credencial_id, &c.parametros, &resumir(c.resultado), &c.ok, &c.ms],
    )
    .await
    .map_err(e)?;
    Ok(())
}

pub struct ChamadaLinha {
    pub em: DateTime<Utc>,
    pub agente: String,
    pub ferramenta: String,
    pub parametros: serde_json::Value,
    pub resultado: String,
    pub ok: bool,
    pub ms: i32,
}

/// Últimas 200 chamadas feitas com a credencial (só da própria organização).
pub async fn trilha(cli: &Client, org: Org, id: i64) -> Res<Vec<ChamadaLinha>> {
    Ok(cli
        .query(
            "SELECT em, agente, ferramenta, parametros, resultado, ok, ms FROM chamadas_ferramenta WHERE org_id=$1 AND credencial_id=$2 ORDER BY id DESC LIMIT 200",
            &[&org.0, &id],
        )
        .await
        .map_err(e)?
        .iter()
        .map(|r| ChamadaLinha { em: r.get(0), agente: r.get(1), ferramenta: r.get(2), parametros: r.get(3), resultado: r.get(4), ok: r.get(5), ms: r.get(6) })
        .collect())
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn cifra_e_decifra() {
        let k = [7u8; 32];
        let (ct, n) = cifrar(&k, Org(1), "ghp_segredo").unwrap();
        assert!(!String::from_utf8_lossy(&ct).contains("ghp_segredo"));
        assert_eq!(decifrar(&k, Org(1), &ct, &n).as_deref(), Some("ghp_segredo"));
        assert_eq!(decifrar(&k, Org(2), &ct, &n), None, "outra organização não abre");
        assert_eq!(decifrar(&[8u8; 32], Org(1), &ct, &n), None, "outra chave não abre");
    }

    #[test]
    fn chave_exige_32_bytes() {
        assert!(chave_de_base64(&STANDARD.encode([1u8; 32])).is_some());
        assert!(chave_de_base64(&STANDARD.encode([1u8; 16])).is_none());
        assert!(chave_de_base64("não é base64").is_none());
    }

    #[test]
    fn final4_curto() {
        assert_eq!(final4("abcdefgh"), "efgh");
        assert_eq!(final4("ab"), "ab");
    }
}
