//! Agentes dentro da Tower. O piloto Reliability é determinístico (sem IA): ao abrir um incidente de resultado parcial,
//! confere o lote, olha deploys na janela (GitHub, só leitura) e escreve uma análise com fatos, hipóteses e incertezas.
//! Cada passo grava estado e resultado antes do seguinte, para o painel mostrar o que o agente faz agora.

use crate::cofre;
use crate::dados::{self, Org, Res};
use crate::ferramentas::github::{self, Cliente, Uso};
use crate::tempo;
use chrono::{DateTime, Duration, Utc};
use std::time::Instant;
use tokio_postgres::Client;

fn e<E: std::error::Error>(err: E) -> String {
    crate::db::cadeia(&err)
}

pub const RELIABILITY: &str = "reliability";
/// Teto de uma execução inteira, dentro da rota agendada ou da recepção de confirmação.
pub const TETO_S: u64 = 20;
/// Deploys que contam como "na janela": de 1 h antes de o lote abrir até o fim da janela.
pub const ANTES_DO_LOTE_MIN: i64 = 60;
const MAX_FALTANTES_ANALISE: i64 = 10;

/// (título, ferramenta, escopo) dos 7 passos, na ordem.
pub const PASSOS: [(&str, &str, &str); 7] = [
    ("Ler o contrato do fluxo", "tower.ler_contrato", "leitura"),
    ("Ler os eventos do lote", "tower.ler_eventos", "leitura"),
    ("Contar confirmações", "tower.contar_confirmacoes", "leitura"),
    ("Comparar os conjuntos e listar faltantes", "calculo.local", "leitura, sem IA"),
    ("Listar deploys na janela no GitHub", "github.listar_deploys", "leitura de deployments"),
    ("Escrever a análise", "analise.local", "leitura, sem IA"),
    ("Pedir revisão humana", "tower.pedir_revisao", "só registra"),
];

pub struct Deps<'a> {
    pub chave: Option<&'a [u8; 32]>,
    pub github: &'a Cliente,
}

// ---------- ligar e desligar ----------

pub async fn ligado(cli: &Client, org: Org, slug: &str) -> Res<bool> {
    Ok(cli.query_opt("SELECT ligado FROM agentes WHERE org_id = $1 AND slug = $2", &[&org.0, &slug]).await.map_err(e)?.is_some_and(|r| r.get(0)))
}

/// Só o Reliability pode ser ligado (a tabela também recusa). Grava auditoria.
pub async fn definir_ligado(cli: &Client, org: Org, slug: &str, ligar: bool, usuario: i64) -> Res<bool> {
    if slug != RELIABILITY {
        return Ok(false);
    }
    cli.execute("SELECT agentes_semear($1)", &[&org.0]).await.map_err(e)?;
    cli.execute("UPDATE agentes SET ligado = $3 WHERE org_id = $1 AND slug = $2", &[&org.0, &slug, &ligar]).await.map_err(e)?;
    dados::auditar(cli, org, Some(usuario), None, if ligar { "agente_ligado" } else { "agente_desligado" }, slug, serde_json::json!({})).await?;
    Ok(true)
}

// ---------- leitura para as telas ----------

#[derive(Clone)]
pub struct Passo {
    pub ordem: i32,
    pub titulo: String,
    pub ferramenta: Option<String>,
    pub credencial_id: Option<i64>,
    pub credencial_nome: Option<String>,
    pub credencial_final4: Option<String>,
    pub escopo: Option<String>,
    pub estado: String,
    pub resultado: Option<String>,
    pub ms: Option<i32>,
}

#[derive(Clone)]
pub struct Evidencia {
    pub codigo: String,
    pub descricao: String,
    pub referencia: Option<String>,
}

#[derive(Clone)]
pub struct Execucao {
    pub id: i64,
    pub agente: String,
    pub objetivo: String,
    pub alvo_tipo: String,
    pub alvo_id: i64,
    pub estado: String,
    pub passo_atual: i32,
    pub passos_total: i32,
    pub iniciada_em: DateTime<Utc>,
    pub terminada_em: Option<DateTime<Utc>>,
    pub custo_usd: f64,
    pub tokens: i32,
    pub proxima_acao: Option<String>,
    pub erro: Option<String>,
    pub passos: Vec<Passo>,
    pub evidencias: Vec<Evidencia>,
}

const COLS_EXEC: &str = "id, agente, objetivo, alvo_tipo, alvo_id, estado, passo_atual, passos_total, iniciada_em, terminada_em, custo_usd::float8, tokens, proxima_acao, erro";

async fn completar(cli: &Client, r: &tokio_postgres::Row) -> Res<Execucao> {
    let id: i64 = r.get(0);
    let passos = cli
        .query(
            "SELECT p.ordem, p.titulo, p.ferramenta, p.credencial_id, c.nome, c.final4, p.escopo, p.estado, p.resultado, p.ms
             FROM agente_passos p LEFT JOIN credenciais c ON c.id = p.credencial_id WHERE p.execucao_id = $1 ORDER BY p.ordem",
            &[&id],
        )
        .await
        .map_err(e)?
        .iter()
        .map(|p| Passo {
            ordem: p.get(0),
            titulo: p.get(1),
            ferramenta: p.get(2),
            credencial_id: p.get(3),
            credencial_nome: p.get(4),
            credencial_final4: p.get(5),
            escopo: p.get(6),
            estado: p.get(7),
            resultado: p.get(8),
            ms: p.get(9),
        })
        .collect();
    let evidencias = cli
        .query("SELECT codigo, descricao, ref FROM agente_evidencias WHERE execucao_id = $1 ORDER BY length(codigo), codigo", &[&id])
        .await
        .map_err(e)?
        .iter()
        .map(|x| Evidencia { codigo: x.get(0), descricao: x.get(1), referencia: x.get(2) })
        .collect();
    Ok(Execucao {
        id,
        agente: r.get(1),
        objetivo: r.get(2),
        alvo_tipo: r.get(3),
        alvo_id: r.get(4),
        estado: r.get(5),
        passo_atual: r.get(6),
        passos_total: r.get(7),
        iniciada_em: r.get(8),
        terminada_em: r.get(9),
        custo_usd: r.get(10),
        tokens: r.get(11),
        proxima_acao: r.get(12),
        erro: r.get(13),
        passos,
        evidencias,
    })
}

/// A organização vem da sessão: execução de outra organização não existe para quem pergunta.
pub async fn detalhe(cli: &Client, org: Org, id: i64) -> Res<Option<Execucao>> {
    match cli.query_opt(&format!("SELECT {COLS_EXEC} FROM agente_execucoes WHERE org_id = $1 AND id = $2"), &[&org.0, &id]).await.map_err(e)? {
        Some(r) => Ok(Some(completar(cli, &r).await?)),
        None => Ok(None),
    }
}

pub async fn ultima(cli: &Client, org: Org, agente: &str) -> Res<Option<Execucao>> {
    let r = cli
        .query_opt(&format!("SELECT {COLS_EXEC} FROM agente_execucoes WHERE org_id = $1 AND agente = $2 ORDER BY iniciada_em DESC, id DESC LIMIT 1"), &[&org.0, &agente])
        .await
        .map_err(e)?;
    match r {
        Some(r) => Ok(Some(completar(cli, &r).await?)),
        None => Ok(None),
    }
}

pub async fn do_incidente(cli: &Client, org: Org, incidente: i64) -> Res<Option<Execucao>> {
    let r = cli
        .query_opt(
            &format!("SELECT {COLS_EXEC} FROM agente_execucoes WHERE org_id = $1 AND agente = 'reliability' AND alvo_tipo = 'incidente' AND alvo_id = $2"),
            &[&org.0, &incidente],
        )
        .await
        .map_err(e)?;
    match r {
        Some(r) => Ok(Some(completar(cli, &r).await?)),
        None => Ok(None),
    }
}

pub struct ResumoAgente {
    pub slug: String,
    pub ligado: bool,
    pub estado: Option<String>,
    pub passo_atual: i32,
    pub passos_total: i32,
    pub terminada_em: Option<DateTime<Utc>>,
    pub iniciada_em: Option<DateTime<Utc>>,
}

/// Uma linha por agente com a execução mais recente (para a Operação e a lista de agentes).
pub async fn resumos(cli: &Client, org: Org) -> Res<Vec<ResumoAgente>> {
    Ok(cli
        .query(
            "SELECT a.slug, a.ligado, x.estado, x.passo_atual, x.passos_total, x.terminada_em, x.iniciada_em
             FROM agentes a LEFT JOIN LATERAL (SELECT * FROM agente_execucoes x WHERE x.org_id = a.org_id AND x.agente = a.slug ORDER BY x.iniciada_em DESC, x.id DESC LIMIT 1) x ON true
             WHERE a.org_id = $1 ORDER BY a.slug",
            &[&org.0],
        )
        .await
        .map_err(e)?
        .iter()
        .map(|r| ResumoAgente {
            slug: r.get(0),
            ligado: r.get(1),
            estado: r.get(2),
            passo_atual: r.get::<_, Option<i32>>(3).unwrap_or(0),
            passos_total: r.get::<_, Option<i32>>(4).unwrap_or(0),
            terminada_em: r.get(5),
            iniciada_em: r.get(6),
        })
        .collect())
}

// ---------- pausar, retomar ----------

pub async fn pausar(cli: &Client, org: Org, id: i64, usuario: i64) -> Res<bool> {
    let n = cli.execute("UPDATE agente_execucoes SET estado = 'pausada' WHERE org_id = $1 AND id = $2 AND estado = 'executando'", &[&org.0, &id]).await.map_err(e)?;
    if n == 1 {
        dados::auditar(cli, org, Some(usuario), None, "agente_pausado", &id.to_string(), serde_json::json!({ "agente": RELIABILITY })).await?;
    }
    Ok(n == 1)
}

/// Retoma uma pausada ou repete uma que falhou, a partir do primeiro passo que não terminou bem.
pub async fn retomar(cli: &Client, org: Org, id: i64, usuario: i64) -> Res<bool> {
    let n = cli
        .execute(
            "UPDATE agente_execucoes SET estado = 'executando', erro = NULL, terminada_em = NULL WHERE org_id = $1 AND id = $2 AND estado IN ('pausada','falhou')",
            &[&org.0, &id],
        )
        .await
        .map_err(e)?;
    if n == 1 {
        cli.execute("UPDATE agente_passos SET estado = 'pendente', resultado = NULL, ms = NULL, em = NULL WHERE execucao_id = $1 AND estado IN ('falhou','executando')", &[&id]).await.map_err(e)?;
        dados::auditar(cli, org, Some(usuario), None, "agente_retomado", &id.to_string(), serde_json::json!({ "agente": RELIABILITY })).await?;
    }
    Ok(n == 1)
}

// ---------- gatilho e execução ----------

/// Cria a execução dos incidentes de resultado parcial ainda sem uma e avança as que estão em andamento.
/// Não faz nada se o Reliability estiver desligado na organização. Devolve quantas execuções avançou.
pub async fn processar_org(cli: &Client, org: Org, d: &Deps<'_>, agora: DateTime<Utc>) -> Res<usize> {
    if !ligado(cli, org, RELIABILITY).await? {
        return Ok(0);
    }
    let novos = cli
        .query(
            "SELECT i.id, i.fluxo, i.lote, i.esperado FROM incidentes i
             WHERE i.org_id = $1 AND i.tipo = 'resultado_parcial' AND i.lote IS NOT NULL AND i.estado = 'aberto'
               AND NOT EXISTS (SELECT 1 FROM agente_execucoes x WHERE x.org_id = i.org_id AND x.agente = 'reliability' AND x.alvo_tipo = 'incidente' AND x.alvo_id = i.id)
             ORDER BY i.id LIMIT 20",
            &[&org.0],
        )
        .await
        .map_err(e)?;
    for r in &novos {
        let (inc, fluxo, lote, esperado): (i64, String, String, i32) = (r.get(0), r.get(1), r.get(2), r.get(3));
        let objetivo = format!("Conferir se os {esperado} itens do lote {lote} de {fluxo} foram confirmados e reunir evidências do incidente #{inc}.");
        // Execução e os 7 passos num único comando: outro processo nunca vê a execução sem os passos.
        let titulos: Vec<&str> = PASSOS.iter().map(|p| p.0).collect();
        let ferramentas: Vec<&str> = PASSOS.iter().map(|p| p.1).collect();
        let escopos: Vec<&str> = PASSOS.iter().map(|p| p.2).collect();
        cli.query_opt(
            "WITH x AS (
               INSERT INTO agente_execucoes (org_id, agente, objetivo, alvo_tipo, alvo_id, passos_total, iniciada_em, proxima_acao)
               VALUES ($1, 'reliability', $2, 'incidente', $3, 7, $4, 'Ler o contrato do fluxo e os eventos do lote.') ON CONFLICT DO NOTHING RETURNING id),
             p AS (
               INSERT INTO agente_passos (execucao_id, ordem, titulo, ferramenta, escopo)
               SELECT x.id, t.ordem::int, t.titulo, t.ferramenta, t.escopo
               FROM x, unnest($5::text[], $6::text[], $7::text[]) WITH ORDINALITY AS t(titulo, ferramenta, escopo, ordem))
             SELECT id FROM x",
            &[&org.0, &objetivo, &inc, &agora, &titulos, &ferramentas, &escopos],
        )
        .await
        .map_err(e)?;
    }
    let ids: Vec<i64> = cli
        .query("SELECT id FROM agente_execucoes WHERE org_id = $1 AND agente = 'reliability' AND estado = 'executando' ORDER BY id LIMIT 20", &[&org.0])
        .await
        .map_err(e)?
        .iter()
        .map(|r| r.get(0))
        .collect();
    let mut n = 0;
    for id in ids {
        // Trava por execução: dois processos não rodam o mesmo passo.
        let travou: bool = cli.query_one("SELECT pg_try_advisory_lock(8810, $1::int)", &[&(id as i32)]).await.map_err(e)?.get(0);
        if !travou {
            continue;
        }
        let r = executar(cli, org, id, d, agora).await;
        cli.execute("SELECT pg_advisory_unlock(8810, $1::int)", &[&(id as i32)]).await.map_err(e)?;
        r?;
        n += 1;
    }
    Ok(n)
}

/// Todas as organizações com incidente parcial aberto ou execução em andamento (rota agendada).
pub async fn processar_todas(cli: &Client, d: &Deps<'_>, agora: DateTime<Utc>) -> Res<usize> {
    let orgs: Vec<i64> = cli
        .query(
            "SELECT org_id FROM agentes WHERE slug = 'reliability' AND ligado AND (
               EXISTS (SELECT 1 FROM agente_execucoes x WHERE x.org_id = agentes.org_id AND x.estado = 'executando')
               OR EXISTS (SELECT 1 FROM incidentes i WHERE i.org_id = agentes.org_id AND i.tipo = 'resultado_parcial' AND i.estado = 'aberto'))",
            &[],
        )
        .await
        .map_err(e)?
        .iter()
        .map(|r| r.get(0))
        .collect();
    let mut n = 0;
    for o in orgs {
        n += processar_org(cli, Org(o), d, agora).await?;
    }
    Ok(n)
}

struct Contexto {
    fluxo: String,
    lote: String,
    aberto_em: DateTime<Utc>,
    janela_ate: DateTime<Utc>,
    esperado: i32,
    incidente: i64,
}

struct Saida {
    estado: &'static str,
    resultado: String,
    credencial: Option<i64>,
    evidencias: Vec<(String, Option<String>)>,
}

struct Falha {
    msg: String,
    credencial: Option<i64>,
}

fn banco(m: String) -> Falha {
    Falha { msg: m, credencial: None }
}

async fn carregar(cli: &Client, org: Org, exec: i64) -> Res<Option<Contexto>> {
    let Some(r) = cli
        .query_opt(
            "SELECT i.id, i.fluxo, i.lote, l.aberto_em, l.janela_ate, l.esperado
             FROM agente_execucoes x JOIN incidentes i ON i.org_id = x.org_id AND i.id = x.alvo_id
             JOIN lotes l ON l.org_id = i.org_id AND l.fluxo = i.fluxo AND l.lote = i.lote
             WHERE x.org_id = $1 AND x.id = $2 AND x.alvo_tipo = 'incidente'",
            &[&org.0, &exec],
        )
        .await
        .map_err(e)?
    else {
        return Ok(None);
    };
    Ok(Some(Contexto { incidente: r.get(0), fluxo: r.get(1), lote: r.get(2), aberto_em: r.get(3), janela_ate: r.get(4), esperado: r.get(5) }))
}

async fn executar(cli: &Client, org: Org, id: i64, d: &Deps<'_>, agora: DateTime<Utc>) -> Res<()> {
    let inicio = Instant::now();
    let Some(ctx) = carregar(cli, org, id).await? else {
        return terminar(cli, id, "falhou", agora, Some("incidente ou lote não encontrado"), Some("Conferir se o incidente ainda existe.")).await;
    };
    for ordem in 1..=PASSOS.len() as i32 {
        let atual: String = cli.query_one("SELECT estado FROM agente_execucoes WHERE id = $1", &[&id]).await.map_err(e)?.get(0);
        if atual != "executando" {
            return Ok(());
        }
        let estado_passo: String = cli.query_one("SELECT estado FROM agente_passos WHERE execucao_id = $1 AND ordem = $2", &[&id, &ordem]).await.map_err(e)?.get(0);
        if estado_passo == "ok" || estado_passo == "pulado" {
            continue;
        }
        let proximo = PASSOS.get(ordem as usize).map(|p| format!("Próximo passo: {}.", p.0.to_lowercase()));
        cli.execute("UPDATE agente_passos SET estado = 'executando', em = $3 WHERE execucao_id = $1 AND ordem = $2", &[&id, &ordem, &(agora + Duration::milliseconds(inicio.elapsed().as_millis() as i64))]).await.map_err(e)?;
        cli.execute("UPDATE agente_execucoes SET passo_atual = $2, proxima_acao = $3 WHERE id = $1", &[&id, &ordem, &format!("Em andamento: {}.", PASSOS[ordem as usize - 1].0.to_lowercase())]).await.map_err(e)?;
        let t0 = Instant::now();
        let resta = std::time::Duration::from_secs(TETO_S).saturating_sub(inicio.elapsed());
        let r = tokio::time::timeout(resta, rodar_passo(cli, org, id, ordem, &ctx, d)).await;
        let ms = t0.elapsed().as_millis().min(i32::MAX as u128) as i32;
        let em = agora + Duration::milliseconds(inicio.elapsed().as_millis() as i64);
        let falha = match r {
            Err(_) => Some(Falha { msg: format!("o passo estourou o teto de {TETO_S} s da execução"), credencial: None }),
            Ok(Err(f)) => Some(f),
            Ok(Ok(s)) => {
                cli.execute(
                    "UPDATE agente_passos SET estado = $3, resultado = $4, ms = $5, em = $6, credencial_id = $7 WHERE execucao_id = $1 AND ordem = $2",
                    &[&id, &ordem, &s.estado, &s.resultado, &ms, &em, &s.credencial],
                )
                .await
                .map_err(e)?;
                for (desc, referencia) in &s.evidencias {
                    let n: i64 = cli.query_one("SELECT count(*) FROM agente_evidencias WHERE execucao_id = $1", &[&id]).await.map_err(e)?.get(0);
                    cli.execute("INSERT INTO agente_evidencias (execucao_id, codigo, descricao, ref) VALUES ($1, $2, $3, $4)", &[&id, &format!("E{}", n + 1), desc, referencia]).await.map_err(e)?;
                }
                if let Some(p) = &proximo {
                    cli.execute("UPDATE agente_execucoes SET proxima_acao = $2 WHERE id = $1", &[&id, p]).await.map_err(e)?;
                }
                None
            }
        };
        if let Some(f) = falha {
            cli.execute(
                "UPDATE agente_passos SET estado = 'falhou', resultado = $3, ms = $4, em = $5, credencial_id = COALESCE($6, credencial_id) WHERE execucao_id = $1 AND ordem = $2",
                &[&id, &ordem, &f.msg, &ms, &em, &f.credencial],
            )
            .await
            .map_err(e)?;
            let acao = if f.credencial.is_some() {
                "Girar ou revisar a credencial da conexão e tentar de novo. Nada foi alterado."
            } else {
                "Tentar de novo. Nada foi alterado."
            };
            return terminar(cli, id, "falhou", em, Some(&format!("passo {ordem} de {}: {}", PASSOS.len(), f.msg)), Some(acao)).await;
        }
    }
    let fim = agora + Duration::milliseconds(inicio.elapsed().as_millis() as i64);
    terminar(cli, id, "concluida", fim, None, Some("Revisar a análise e decidir. Aprovar só registra a decisão; o agente não executa nada.")).await
}

async fn terminar(cli: &Client, id: i64, estado: &str, em: DateTime<Utc>, erro: Option<&str>, proxima: Option<&str>) -> Res<()> {
    cli.execute("UPDATE agente_execucoes SET estado = $2, terminada_em = $3, erro = $4, proxima_acao = $5 WHERE id = $1 AND estado = 'executando'", &[&id, &estado, &em, &erro, &proxima]).await.map_err(e)?;
    Ok(())
}

fn hora(d: DateTime<Utc>) -> String {
    d.with_timezone(&chrono_tz::America::Sao_Paulo).format("%Hh%M").to_string()
}

struct Contagem {
    confirmados: i64,
    na_janela: i64,
    faltam: i64,
    faltantes: Vec<String>,
}

async fn contar(cli: &Client, org: Org, c: &Contexto) -> Res<Contagem> {
    let r = cli
        .query_one(
            "SELECT count(*), count(*) FILTER (WHERE em <= $4) FROM lote_confirmacoes WHERE org_id = $1 AND fluxo = $2 AND lote = $3",
            &[&org.0, &c.fluxo, &c.lote, &c.janela_ate],
        )
        .await
        .map_err(e)?;
    let (confirmados, na_janela): (i64, i64) = (r.get(0), r.get(1));
    let faltantes = cli
        .query(
            "SELECT left(i.id_hash, 8) FROM lote_itens i WHERE i.org_id = $1 AND i.fluxo = $2 AND i.lote = $3
               AND NOT EXISTS (SELECT 1 FROM lote_confirmacoes k WHERE k.org_id = i.org_id AND k.fluxo = i.fluxo AND k.lote = i.lote AND k.id_hash = i.id_hash)
             ORDER BY i.id_hash LIMIT $4",
            &[&org.0, &c.fluxo, &c.lote, &MAX_FALTANTES_ANALISE],
        )
        .await
        .map_err(e)?
        .iter()
        .map(|r| r.get(0))
        .collect();
    Ok(Contagem { confirmados, na_janela, faltam: (c.esperado as i64 - confirmados).max(0), faltantes })
}

async fn rodar_passo(cli: &Client, org: Org, exec: i64, ordem: i32, c: &Contexto, d: &Deps<'_>) -> Result<Saida, Falha> {
    let pronto = |resultado: String| Saida { estado: "ok", resultado, credencial: None, evidencias: vec![] };
    match ordem {
        1 => {
            let r = cli.query_opt("SELECT nome, agenda, repositorio FROM fluxos WHERE org_id = $1 AND slug = $2", &[&org.0, &c.fluxo]).await.map_err(|x| banco(e(x)))?;
            Ok(pronto(match r {
                Some(r) => {
                    let (agenda, repo): (String, Option<String>) = (r.get(1), r.get(2));
                    format!(
                        "fluxo {} · agenda {} · {}",
                        c.fluxo,
                        if agenda.trim().is_empty() { "sem agenda".to_string() } else { agenda },
                        repo.filter(|x| !x.is_empty()).map(|x| format!("repositório {x}")).unwrap_or_else(|| "sem repositório configurado".into())
                    )
                }
                None => format!("fluxo {} ainda não cadastrado: só o lote existe", c.fluxo),
            }))
        }
        2 => Ok(Saida {
            estado: "ok",
            resultado: format!("{} IDs esperados no lote {} · janela até {}", c.esperado, c.lote, hora(c.janela_ate)),
            credencial: None,
            evidencias: vec![(format!("lote {} · {} itens esperados · aberto {}", c.lote, c.esperado, hora(c.aberto_em)), Some(format!("lote:{}:{}", c.fluxo, c.lote)))],
        }),
        3 => {
            let n = contar(cli, org, c).await.map_err(banco)?;
            Ok(Saida {
                estado: "ok",
                resultado: format!("{} confirmados ({} dentro da janela)", n.confirmados, n.na_janela),
                credencial: None,
                evidencias: vec![(format!("{} confirmações · janela até {}", n.confirmados, hora(c.janela_ate)), Some(format!("confirmacoes:{}:{}", c.fluxo, c.lote)))],
            })
        }
        4 => {
            let n = contar(cli, org, c).await.map_err(banco)?;
            let lista = if n.faltantes.is_empty() { String::new() } else { format!(": {}", n.faltantes.join(", ")) };
            Ok(Saida {
                estado: "ok",
                resultado: format!("{} ausentes{lista}", n.faltam),
                credencial: None,
                evidencias: if n.faltam > 0 { vec![(format!("{} itens sem confirmação (hashes curtos)", n.faltam), Some(format!("incidente:{}", c.incidente)))] } else { vec![] },
            })
        }
        5 => passo_github(cli, org, c, d).await,
        6 => {
            let n = contar(cli, org, c).await.map_err(banco)?;
            let deploys: Vec<String> = cli
                .query("SELECT descricao FROM agente_evidencias WHERE execucao_id = $1 AND ref LIKE 'github:%' ORDER BY codigo", &[&exec])
                .await
                .map_err(|x| banco(e(x)))?
                .iter()
                .map(|r| r.get(0))
                .collect();
            let p5: Option<(String, Option<String>)> = cli
                .query_opt("SELECT estado, resultado FROM agente_passos WHERE execucao_id = $1 AND ordem = 5", &[&exec])
                .await
                .map_err(|x| banco(e(x)))?
                .map(|r| (r.get(0), r.get(1)));
            let mut t = format!(
                "Fatos: o lote {} de {} esperava {} itens. {} foram confirmados e {} de {} itens seguem sem confirmação (janela encerrada às {}, {} confirmados dentro dela).",
                c.lote, c.fluxo, c.esperado, n.confirmados, n.faltam, c.esperado, hora(c.janela_ate), n.na_janela
            );
            if !n.faltantes.is_empty() {
                t.push_str(&format!("\nItens sem confirmação (8 primeiros caracteres do hash): {}.", n.faltantes.join(", ")));
            }
            t.push_str("\nHipóteses (baixa confiança): ");
            if !deploys.is_empty() {
                t.push_str(&format!("houve deploy na janela ({}). A coincidência de horário pode ter relação com a falta, mas não está comprovada.", deploys.join("; ")));
            } else if p5.as_ref().is_some_and(|p| p.0 == "pulado") {
                t.push_str(&format!("nenhuma, o GitHub não foi consultado ({}).", p5.and_then(|p| p.1).unwrap_or_default()));
            } else {
                t.push_str("nenhum deploy encontrado na janela; não há hipótese de mudança de código.");
            }
            t.push_str("\nIncertezas: a Tower só vê hashes, então não sabe se os itens faltantes foram processados no destino sem confirmar ou nunca chegaram; confirmações tardias ainda podem chegar e fechar o lote.");
            Ok(pronto(t))
        }
        _ => Ok(pronto("revisão humana pedida; nada foi executado nem alterado".into())),
    }
}

async fn passo_github(cli: &Client, org: Org, c: &Contexto, d: &Deps<'_>) -> Result<Saida, Falha> {
    let pulo = |m: &str| Ok(Saida { estado: "pulado", resultado: format!("pulado: {m}"), credencial: None, evidencias: vec![] });
    let repo: Option<String> = cli
        .query_opt("SELECT repositorio FROM fluxos WHERE org_id = $1 AND slug = $2", &[&org.0, &c.fluxo])
        .await
        .map_err(|x| banco(e(x)))?
        .and_then(|r| r.get::<_, Option<String>>(0))
        .filter(|r| !r.is_empty());
    let Some(repo) = repo else { return pulo("o fluxo não tem repositório configurado") };
    let agora = Utc::now();
    let creds = cofre::listar(cli, org).await.map_err(banco)?;
    let Some(cred) = creds
        .iter()
        .find(|x| x.tipo == "github" && x.ativa(agora) && x.agentes.iter().any(|a| a.eq_ignore_ascii_case(RELIABILITY)) && x.repositorios().contains(&repo))
    else {
        return pulo("sem credencial GitHub liberada para o agente neste repositório");
    };
    if d.chave.is_none() {
        return pulo("cofre desligado");
    }
    let uso = Uso { cli, chave: d.chave, github: d.github, org, agente: RELIABILITY, credencial: cred.id };
    let v = github::listar_deploys(&uso, &repo).await.map_err(|m| Falha { msg: m, credencial: Some(cred.id) })?;
    let de = c.aberto_em - Duration::minutes(ANTES_DO_LOTE_MIN);
    let lista = v.get("deploys").and_then(|x| x.as_array()).cloned().unwrap_or_default();
    let mut evid = Vec::new();
    for dep in &lista {
        let Some(quando) = dep.get("criado_em").and_then(|x| x.as_str()).and_then(|x| DateTime::parse_from_rfc3339(x).ok()).map(|x| x.with_timezone(&Utc)) else { continue };
        if quando >= de && quando <= c.janela_ate {
            let sha = dep.get("sha").and_then(|x| x.as_str()).unwrap_or("");
            let amb = dep.get("ambiente").and_then(|x| x.as_str()).unwrap_or("");
            evid.push((format!("deploy {sha} em {amb} · {}", tempo::curto(quando)), Some(format!("github:{repo}:deployments:{sha}"))));
        }
    }
    Ok(Saida { estado: "ok", resultado: format!("{} deploys na janela ({} lidos) em {repo}", evid.len(), lista.len()), credencial: Some(cred.id), evidencias: evid })
}
