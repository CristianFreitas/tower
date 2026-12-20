//! Conciliação de lotes: esperado x confirmado, incidentes e aviso por e-mail.
//! A Tower só vê `sha256(fluxo + ":" + id)` em hex; o ID cru nunca chega aqui.

use crate::alertas::{Aviso, Entrega, Evento, Notificador};
use crate::dados::{self, Org, Res};
use chrono::{DateTime, Duration, Utc};
use tokio_postgres::Client;

fn e<E: std::error::Error>(err: E) -> String {
    crate::db::cadeia(&err)
}

pub const MAX_HASHES: usize = 5000;
pub const JANELA_PADRAO_MIN: i64 = 5;
pub const JANELA_MAX_MIN: i64 = 1440;
pub const TIPO_PARCIAL: &str = "resultado_parcial";

// ---------- validação (sem banco) ----------

/// Hex de 64 caracteres (sha-256). Maiúsculas viram minúsculas; repetidos somem. `Err` vira 400.
pub fn validar_hashes(v: &[String]) -> Result<Vec<String>, String> {
    if v.is_empty() {
        return Err("ids_hash vazio".into());
    }
    if v.len() > MAX_HASHES {
        return Err(format!("hashes demais: {} (máximo {MAX_HASHES} por requisição)", v.len()));
    }
    let mut vistos = std::collections::HashSet::new();
    let mut fora = Vec::with_capacity(v.len());
    for (i, h) in v.iter().enumerate() {
        if h.len() != 64 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!("ids_hash[{i}] não é um sha-256 em hexadecimal (64 caracteres)"));
        }
        let h = h.to_ascii_lowercase();
        if vistos.insert(h.clone()) {
            fora.push(h);
        }
    }
    Ok(fora)
}

/// Fluxo é slug; lote é texto livre curto, sem controle.
pub fn validar_chave(fluxo: &str, lote: &str) -> Result<(), String> {
    if !dados::slug_valido(fluxo) {
        return Err("fluxo inválido: use só a-z, 0-9 e hífen, até 128 caracteres".into());
    }
    if lote.trim().is_empty() || lote.chars().count() > dados::MAX_TEXTO || lote.chars().any(char::is_control) {
        return Err("lote inválido: texto de 1 a 128 caracteres, sem controle".into());
    }
    Ok(())
}

pub fn validar_janela(j: Option<i64>) -> Result<i64, String> {
    match j.unwrap_or(JANELA_PADRAO_MIN) {
        m if (1..=JANELA_MAX_MIN).contains(&m) => Ok(m),
        _ => Err(format!("janela_min fora de 1 a {JANELA_MAX_MIN}")),
    }
}

// ---------- gravação ----------

pub struct ResumoLote {
    pub esperado: i32,
    pub novos: u64,
    pub criado: bool,
    pub janela_ate: DateTime<Utc>,
}

/// Idempotente: reenviar o mesmo lote soma só os itens novos e mantém a janela original.
pub async fn registrar_lote(cli: &mut Client, org: Org, fluxo: &str, lote: &str, hashes: &[String], janela_min: i64, agora: DateTime<Utc>) -> Res<ResumoLote> {
    let tx = cli.transaction().await.map_err(e)?;
    let janela_ate = agora + Duration::minutes(janela_min);
    let criado = tx
        .execute(
            "INSERT INTO lotes (org_id, fluxo, lote, esperado, aberto_em, janela_ate) VALUES ($1, $2, $3, 0, $4, $5) ON CONFLICT DO NOTHING",
            &[&org.0, &fluxo, &lote, &agora, &janela_ate],
        )
        .await
        .map_err(e)?
        == 1;
    let novos = tx
        .execute(
            "INSERT INTO lote_itens (org_id, fluxo, lote, id_hash) SELECT $1, $2, $3, h FROM unnest($4::text[]) h ON CONFLICT DO NOTHING",
            &[&org.0, &fluxo, &lote, &hashes],
        )
        .await
        .map_err(e)?;
    let r = tx
        .query_one(
            "UPDATE lotes SET esperado = (SELECT count(*) FROM lote_itens i WHERE i.org_id = lotes.org_id AND i.fluxo = lotes.fluxo AND i.lote = lotes.lote)::int,
                    fechado_em = CASE WHEN $4::bigint > 0 THEN NULL ELSE fechado_em END
             WHERE org_id = $1 AND fluxo = $2 AND lote = $3 RETURNING esperado, janela_ate",
            &[&org.0, &fluxo, &lote, &(novos as i64)],
        )
        .await
        .map_err(e)?;
    tx.commit().await.map_err(e)?;
    Ok(ResumoLote { esperado: r.get(0), novos, criado, janela_ate: r.get(1) })
}

pub enum Confirmacao {
    LoteInexistente,
    Ok { recebidos: usize, confirmados: u64, ja_confirmados: i64, ignorados: i64, esperado: i32, confirmado_total: i64 },
}

/// Hash que não é do lote não confirma nada (conta em `ignorados`). O lote é sempre o da organização do token.
pub async fn confirmar(cli: &mut Client, org: Org, fluxo: &str, lote: &str, hashes: &[String], agora: DateTime<Utc>) -> Res<Confirmacao> {
    let tx = cli.transaction().await.map_err(e)?;
    let Some(l) = tx.query_opt("SELECT esperado FROM lotes WHERE org_id = $1 AND fluxo = $2 AND lote = $3", &[&org.0, &fluxo, &lote]).await.map_err(e)? else {
        return Ok(Confirmacao::LoteInexistente);
    };
    let confirmados = tx
        .execute(
            "INSERT INTO lote_confirmacoes (org_id, fluxo, lote, id_hash, em)
             SELECT $1, $2, $3, i.id_hash, $5 FROM lote_itens i
             WHERE i.org_id = $1 AND i.fluxo = $2 AND i.lote = $3 AND i.id_hash = ANY($4) ON CONFLICT DO NOTHING",
            &[&org.0, &fluxo, &lote, &hashes, &agora],
        )
        .await
        .map_err(e)?;
    let do_lote: i64 = tx
        .query_one("SELECT count(*) FROM lote_itens WHERE org_id = $1 AND fluxo = $2 AND lote = $3 AND id_hash = ANY($4)", &[&org.0, &fluxo, &lote, &hashes])
        .await
        .map_err(e)?
        .get(0);
    let total: i64 = tx
        .query_one("SELECT count(*) FROM lote_confirmacoes WHERE org_id = $1 AND fluxo = $2 AND lote = $3", &[&org.0, &fluxo, &lote])
        .await
        .map_err(e)?
        .get(0);
    tx.commit().await.map_err(e)?;
    Ok(Confirmacao::Ok {
        recebidos: hashes.len(),
        confirmados,
        ja_confirmados: do_lote - confirmados as i64,
        ignorados: hashes.len() as i64 - do_lote,
        esperado: l.get(0),
        confirmado_total: total,
    })
}

// ---------- regra de incidente (determinística) ----------

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Transicoes {
    pub abertos: usize,
    pub recuperados: usize,
}

/// Lotes ainda abertos: tudo confirmado fecha o lote e recupera o incidente; janela vencida com falta abre um
/// `resultado_parcial` (um por lote, nunca reabre). `so_este` limita a um lote (chamada ao receber confirmação).
pub async fn avaliar(cli: &mut Client, org: Org, so_este: Option<(&str, &str)>, agora: DateTime<Utc>) -> Res<Transicoes> {
    let tx = cli.transaction().await.map_err(e)?;
    let (f, l) = so_este.unzip();
    let rs = tx
        .query(
            "SELECT l.fluxo, l.lote, l.esperado, l.janela_ate,
                    (SELECT count(*) FROM lote_confirmacoes c WHERE c.org_id = l.org_id AND c.fluxo = l.fluxo AND c.lote = l.lote)
             FROM lotes l
             WHERE l.org_id = $1 AND l.fechado_em IS NULL AND ($2::text IS NULL OR (l.fluxo = $2 AND l.lote = $3))
             ORDER BY l.aberto_em FOR UPDATE OF l",
            &[&org.0, &f, &l],
        )
        .await
        .map_err(e)?;
    let mut t = Transicoes::default();
    for r in &rs {
        let (fluxo, lote, esperado, janela_ate, conf): (String, String, i32, DateTime<Utc>, i64) = (r.get(0), r.get(1), r.get(2), r.get(3), r.get(4));
        let conf = conf as i32;
        if conf >= esperado {
            tx.execute("UPDATE lotes SET fechado_em = $4 WHERE org_id = $1 AND fluxo = $2 AND lote = $3", &[&org.0, &fluxo, &lote, &agora]).await.map_err(e)?;
            let n = tx
                .execute(
                    "UPDATE incidentes SET estado = 'recuperado', recuperado_em = $4, confirmado = $5
                     WHERE org_id = $1 AND fluxo = $2 AND lote = $3 AND estado = 'aberto'",
                    &[&org.0, &fluxo, &lote, &agora, &conf],
                )
                .await
                .map_err(e)?;
            t.recuperados += n as usize;
        } else if janela_ate <= agora {
            let novo = tx
                .query_opt(
                    "INSERT INTO incidentes (org_id, fluxo, lote, tipo, esperado, confirmado, aberto_em)
                     VALUES ($1, $2, $3, 'resultado_parcial', $4, $5, $6) ON CONFLICT DO NOTHING RETURNING id",
                    &[&org.0, &fluxo, &lote, &esperado, &conf, &agora],
                )
                .await
                .map_err(e)?;
            if novo.is_some() {
                t.abertos += 1;
            } else {
                tx.execute(
                    "UPDATE incidentes SET esperado = $4, confirmado = $5 WHERE org_id = $1 AND fluxo = $2 AND lote = $3 AND estado = 'aberto'",
                    &[&org.0, &fluxo, &lote, &esperado, &conf],
                )
                .await
                .map_err(e)?;
            }
        }
    }
    tx.commit().await.map_err(e)?;
    Ok(t)
}

/// Base dos links do e-mail (`TOWER_URL_BASE`, ou o domínio de produção do Vercel); vazio gera link relativo.
pub fn link_base() -> String {
    let v = |n: &str| std::env::var(n).ok().map(|v| v.trim().trim_end_matches('/').to_string()).filter(|v| !v.is_empty());
    match (v("TOWER_URL_BASE"), v("VERCEL_PROJECT_PRODUCTION_URL")) {
        (Some(b), _) => b,
        (None, Some(d)) if d.starts_with("http") => d,
        (None, Some(d)) => format!("https://{d}"),
        _ => String::new(),
    }
}

/// Envia o que ainda não foi avisado: um e-mail ao abrir e um ao recuperar, nunca repetidos. A vaga é reservada no
/// banco antes do envio (dois processos não mandam o mesmo aviso) e devolvida se o envio falhar. Falha de envio não é erro.
pub async fn notificar_pendentes(cli: &Client, org: Org, notif: &dyn Notificador, agora: DateTime<Utc>) -> Res<usize> {
    let base = link_base();
    let rs = cli
        .query(
            "SELECT i.id, i.fluxo, i.lote, i.tipo, i.esperado, i.confirmado, i.estado, o.alerta_email
             FROM incidentes i JOIN organizacoes o ON o.id = i.org_id
             WHERE i.org_id = $1 AND ((i.estado = 'aberto' AND i.notificado_em IS NULL)
                OR (i.estado = 'recuperado' AND i.notificado_em IS NOT NULL AND i.recuperacao_notificada_em IS NULL))
             ORDER BY i.id",
            &[&org.0],
        )
        .await
        .map_err(e)?;
    let mut enviados = 0;
    for r in &rs {
        let id: i64 = r.get(0);
        let estado: String = r.get(6);
        let (evento, coluna, cond) = if estado == "aberto" {
            (Evento::Aberto, "notificado_em", "estado = 'aberto'")
        } else {
            (Evento::Recuperado, "recuperacao_notificada_em", "estado = 'recuperado'")
        };
        let reservou = cli
            .execute(&format!("UPDATE incidentes SET {coluna} = $2 WHERE id = $1 AND org_id = $3 AND {coluna} IS NULL AND {cond}"), &[&id, &agora, &org.0])
            .await
            .map_err(e)?;
        if reservou == 0 {
            continue;
        }
        let aviso = Aviso {
            org_id: org.0,
            incidente_id: id,
            evento,
            fluxo: r.get(1),
            lote: r.get(2),
            tipo: r.get(3),
            esperado: r.get(4),
            confirmado: r.get(5),
            link: format!("{base}/incidentes/{id}"),
            para: r.get(7),
        };
        match notif.notificar(&aviso).await {
            Entrega::Enviado | Entrega::Registrado => enviados += 1,
            Entrega::Falhou(m) => {
                eprintln!("aviso do incidente {id} falhou ({m}); tenta de novo na próxima verificação");
                cli.execute(&format!("UPDATE incidentes SET {coluna} = NULL WHERE id = $1 AND org_id = $2"), &[&id, &org.0]).await.map_err(e)?;
            }
        }
    }
    Ok(enviados)
}

// ---------- consultas das telas ----------

#[derive(Clone)]
pub struct IncidenteLinha {
    pub id: i64,
    pub fluxo: String,
    pub lote: Option<String>,
    pub tipo: String,
    pub estado: String,
    pub esperado: i32,
    pub confirmado: i32,
    pub aberto_em: DateTime<Utc>,
    pub recuperado_em: Option<DateTime<Utc>>,
}

fn linha(r: &tokio_postgres::Row) -> IncidenteLinha {
    IncidenteLinha {
        id: r.get(0),
        fluxo: r.get(1),
        lote: r.get(2),
        tipo: r.get(3),
        estado: r.get(4),
        esperado: r.get(5),
        confirmado: r.get(6),
        aberto_em: r.get(7),
        recuperado_em: r.get(8),
    }
}

const COLUNAS: &str = "id, fluxo, lote, tipo, estado, esperado,
    CASE WHEN lote IS NULL OR estado <> 'aberto' THEN confirmado
         ELSE (SELECT count(*) FROM lote_confirmacoes c WHERE c.org_id = incidentes.org_id AND c.fluxo = incidentes.fluxo AND c.lote = incidentes.lote)::int END,
    aberto_em, recuperado_em";

/// Abertos (todos) e os 50 últimos já recuperados ou encerrados.
pub async fn listar(cli: &Client, org: Org) -> Res<(Vec<IncidenteLinha>, Vec<IncidenteLinha>)> {
    let abertos = cli
        .query(&format!("SELECT {COLUNAS} FROM incidentes WHERE org_id = $1 AND estado = 'aberto' ORDER BY aberto_em DESC, id DESC"), &[&org.0])
        .await
        .map_err(e)?;
    let outros = cli
        .query(
            &format!("SELECT {COLUNAS} FROM incidentes WHERE org_id = $1 AND estado <> 'aberto' ORDER BY COALESCE(recuperado_em, encerrado_em, aberto_em) DESC, id DESC LIMIT 50"),
            &[&org.0],
        )
        .await
        .map_err(e)?;
    Ok((abertos.iter().map(linha).collect(), outros.iter().map(linha).collect()))
}

/// Só os incidentes abertos (uma consulta), para a fila da operação.
pub async fn abertos(cli: &Client, org: Org) -> Res<Vec<IncidenteLinha>> {
    let r = cli
        .query(&format!("SELECT {COLUNAS} FROM incidentes WHERE org_id = $1 AND estado = 'aberto' ORDER BY aberto_em DESC, id DESC"), &[&org.0])
        .await
        .map_err(e)?;
    Ok(r.iter().map(linha).collect())
}

pub async fn contar_abertos(cli: &Client, org: Org) -> Res<i64> {
    Ok(cli.query_one("SELECT count(*) FROM incidentes WHERE org_id = $1 AND estado = 'aberto'", &[&org.0]).await.map_err(e)?.get(0))
}

pub struct LoteAguardando {
    pub fluxo: String,
    pub lote: String,
    pub esperado: i32,
    pub confirmado: i64,
    pub janela_ate: DateTime<Utc>,
}

/// Lotes dentro da janela e ainda incompletos: "Aguardando confirmação" (não é incidente).
pub async fn aguardando(cli: &Client, org: Org, agora: DateTime<Utc>) -> Res<Vec<LoteAguardando>> {
    Ok(cli
        .query(
            "SELECT l.fluxo, l.lote, l.esperado, l.janela_ate,
                    (SELECT count(*) FROM lote_confirmacoes c WHERE c.org_id = l.org_id AND c.fluxo = l.fluxo AND c.lote = l.lote)
             FROM lotes l WHERE l.org_id = $1 AND l.fechado_em IS NULL AND l.janela_ate > $2 ORDER BY l.janela_ate LIMIT 100",
            &[&org.0, &agora],
        )
        .await
        .map_err(e)?
        .iter()
        .filter_map(|r| {
            let (esperado, confirmado): (i32, i64) = (r.get(2), r.get(4));
            (confirmado < esperado as i64).then(|| LoteAguardando { fluxo: r.get(0), lote: r.get(1), esperado, confirmado, janela_ate: r.get(3) })
        })
        .collect())
}

pub struct Detalhe {
    pub inc: IncidenteLinha,
    pub nota: Option<String>,
    /// Primeiros 8 caracteres de cada hash que falta (até `MAX_FALTANTES`) e o total que falta.
    pub faltantes: Vec<String>,
    pub faltam: i64,
    pub linha_do_tempo: Vec<(DateTime<Utc>, String)>,
}

pub const MAX_FALTANTES: i64 = 200;
const MAX_TARDIAS: i64 = 200;

pub async fn detalhe(cli: &Client, org: Org, id: i64) -> Res<Option<Detalhe>> {
    let Some(r) = cli
        .query_opt(&format!("SELECT {COLUNAS}, nota, encerrado_em, confirmado FROM incidentes WHERE org_id = $1 AND id = $2"), &[&org.0, &id])
        .await
        .map_err(e)?
    else {
        return Ok(None);
    };
    let inc = linha(&r);
    let (nota, encerrado_em): (Option<String>, Option<DateTime<Utc>>) = (r.get(9), r.get(10));
    // O texto do incidente usa o número gravado na abertura, não a contagem de agora.
    let conf_gravado: i32 = r.get(11);
    let mut tempo: Vec<(DateTime<Utc>, String)> = Vec::new();
    let (mut faltantes, mut faltam) = (Vec::new(), 0i64);
    if let Some(lote) = &inc.lote {
        if let Some(l) = cli
            .query_opt("SELECT aberto_em, janela_ate, esperado FROM lotes WHERE org_id = $1 AND fluxo = $2 AND lote = $3", &[&org.0, &inc.fluxo, lote])
            .await
            .map_err(e)?
        {
            let (aberto, janela, esperado): (DateTime<Utc>, DateTime<Utc>, i32) = (l.get(0), l.get(1), l.get(2));
            tempo.push((aberto, format!("Lote aberto, {esperado} itens esperados")));
            let na_janela: i64 = cli
                .query_one("SELECT count(*) FROM lote_confirmacoes WHERE org_id = $1 AND fluxo = $2 AND lote = $3 AND em <= $4", &[&org.0, &inc.fluxo, lote, &janela])
                .await
                .map_err(e)?
                .get(0);
            tempo.push((janela, format!("Janela encerrada com {na_janela} de {esperado} confirmados")));
            let tardias = cli
                .query(
                    "SELECT em, left(id_hash, 8) FROM lote_confirmacoes WHERE org_id = $1 AND fluxo = $2 AND lote = $3 AND em > $4 ORDER BY em, id_hash LIMIT $5",
                    &[&org.0, &inc.fluxo, lote, &janela, &MAX_TARDIAS],
                )
                .await
                .map_err(e)?;
            for t in &tardias {
                tempo.push((t.get(0), format!("Confirmação tardia do item {}", t.get::<_, String>(1))));
            }
            let n_tardias: i64 = cli
                .query_one("SELECT count(*) FROM lote_confirmacoes WHERE org_id = $1 AND fluxo = $2 AND lote = $3 AND em > $4", &[&org.0, &inc.fluxo, lote, &janela])
                .await
                .map_err(e)?
                .get(0);
            if n_tardias > MAX_TARDIAS {
                tempo.push((tardias.last().map(|t| t.get(0)).unwrap_or(janela), format!("... e mais {} confirmações tardias", n_tardias - MAX_TARDIAS)));
            }
        }
        faltantes = cli
            .query(
                "SELECT left(i.id_hash, 8) FROM lote_itens i
                 WHERE i.org_id = $1 AND i.fluxo = $2 AND i.lote = $3
                   AND NOT EXISTS (SELECT 1 FROM lote_confirmacoes c WHERE c.org_id = i.org_id AND c.fluxo = i.fluxo AND c.lote = i.lote AND c.id_hash = i.id_hash)
                 ORDER BY i.id_hash LIMIT $4",
                &[&org.0, &inc.fluxo, lote, &MAX_FALTANTES],
            )
            .await
            .map_err(e)?
            .iter()
            .map(|r| r.get(0))
            .collect();
        faltam = (inc.esperado as i64 - inc.confirmado as i64).max(0);
    }
    let resumo = if inc.lote.is_some() {
        format!("Incidente aberto: {} de {} sem confirmação", inc.esperado - conf_gravado.min(inc.esperado), inc.esperado)
    } else if inc.tipo == "falhou" {
        "Incidente aberto: a execução falhou".to_string()
    } else if inc.tipo == "canario" {
        "Incidente aberto: sucesso sem o resultado esperado".to_string()
    } else {
        "Incidente aberto: automação atrasada".to_string()
    };
    tempo.push((inc.aberto_em, resumo));
    if let Some(rec) = inc.recuperado_em {
        tempo.push((rec, if inc.lote.is_some() { "Recuperado: todos os itens confirmados".into() } else if inc.tipo == "canario" { "Recuperado: um sucesso voltou a ter o resultado esperado".into() } else { "Recuperado: a automação voltou a rodar".into() }));
    }
    if let Some(enc) = encerrado_em {
        tempo.push((enc, "Encerrado manualmente".into()));
    }
    tempo.sort_by_key(|t| t.0);
    Ok(Some(Detalhe { inc, nota, faltantes, faltam, linha_do_tempo: tempo }))
}

pub enum Encerro {
    Ok,
    NaoEncontrado,
    NaoEstaAberto,
}

/// Encerra à mão (nota obrigatória, conferida por quem chama) e fecha o lote para a regra não reabrir.
pub async fn encerrar(cli: &mut Client, org: Org, id: i64, usuario: i64, nota: &str, agora: DateTime<Utc>) -> Res<Encerro> {
    let tx = cli.transaction().await.map_err(e)?;
    let Some(r) = tx.query_opt("SELECT estado, fluxo, lote FROM incidentes WHERE org_id = $1 AND id = $2 FOR UPDATE", &[&org.0, &id]).await.map_err(e)? else {
        return Ok(Encerro::NaoEncontrado);
    };
    let estado: String = r.get(0);
    if estado != "aberto" {
        return Ok(Encerro::NaoEstaAberto);
    }
    tx.execute(
        "UPDATE incidentes SET estado = 'encerrado_manual', encerrado_por = $3, encerrado_em = $4, nota = $5 WHERE org_id = $1 AND id = $2",
        &[&org.0, &id, &usuario, &agora, &nota],
    )
    .await
    .map_err(e)?;
    let (fluxo, lote): (String, Option<String>) = (r.get(1), r.get(2));
    if let Some(lote) = lote {
        tx.execute("UPDATE lotes SET fechado_em = COALESCE(fechado_em, $4) WHERE org_id = $1 AND fluxo = $2 AND lote = $3", &[&org.0, &fluxo, &lote, &agora]).await.map_err(e)?;
    }
    let detalhe = serde_json::json!({ "fluxo": fluxo, "nota": nota.chars().take(200).collect::<String>() });
    tx.execute(
        "INSERT INTO auditoria (org_id, usuario_id, acao, alvo, detalhe) VALUES ($1, $2, 'incidente_encerrado', $3, $4)",
        &[&org.0, &usuario, &id.to_string(), &detalhe],
    )
    .await
    .map_err(e)?;
    tx.commit().await.map_err(e)?;
    Ok(Encerro::Ok)
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn hashes() {
        let ok = "a".repeat(64);
        assert_eq!(validar_hashes(&[ok.clone(), ok.to_uppercase()]).unwrap(), vec![ok.clone()]);
        assert!(validar_hashes(&[]).is_err());
        assert!(validar_hashes(&["abc".into()]).is_err());
        assert!(validar_hashes(&["g".repeat(64)]).is_err());
        assert!(validar_hashes(&vec![ok; MAX_HASHES + 1]).is_err());
    }

    #[test]
    fn chaves_e_janela() {
        assert!(validar_chave("pedidos-erp", "L100").is_ok());
        assert!(validar_chave("Pedidos", "L100").is_err());
        assert!(validar_chave("pedidos", " ").is_err());
        assert!(validar_chave("pedidos", "a\nb").is_err());
        assert_eq!(validar_janela(None), Ok(5));
        assert!(validar_janela(Some(0)).is_err());
        assert!(validar_janela(Some(1441)).is_err());
        assert_eq!(validar_janela(Some(1440)), Ok(1440));
    }
}
