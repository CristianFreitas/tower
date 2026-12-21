//! Agentes dentro da Tower. Os especialistas (Reliability e DevOps) são determinísticos (sem IA): a partir de um incidente
//! (resultado parcial, falha ou atraso) leem o que a Tower já recebe e escrevem uma análise com fatos, hipóteses e incertezas.
//! Este módulo é o motor comum: execução com lista de passos, cada passo grava estado e resultado antes do seguinte (o painel
//! mostra o que o agente faz agora), trava por execução, teto de tempo por chamada e achados sem duplicata.
//! Os passos de cada especialista ficam em `reliability.rs` e `devops.rs`.

pub mod devops;
pub mod finops;
pub mod operations;
pub mod reliability;
pub mod security;

use crate::cofre;
use crate::dados::{self, Org, Res};
use crate::ferramentas::github::{self, Cliente, Uso};
use crate::tempo;
use chrono::{DateTime, Duration, Utc};
use std::collections::HashMap;
use std::time::Instant;
use tokio_postgres::Client;

/// "1 vez", "2 vezes": a única forma de contar nos textos dos agentes.
pub fn plural(n: impl TryInto<i64>, sing: &str, plur: &str) -> String {
    let n: i64 = n.try_into().unwrap_or(i64::MAX);
    format!("{n} {}", if n == 1 { sing } else { plur })
}

fn e<E: std::error::Error>(err: E) -> String {
    crate::db::cadeia(&err)
}

pub const RELIABILITY: &str = "reliability";
pub const DEVOPS: &str = "devops";
pub const OPERATIONS: &str = "operations";
pub const SECURITY: &str = "security";
pub const FINOPS: &str = "finops";
/// Os cinco agentes existem de verdade.
pub const LIGAVEIS: [&str; 5] = [RELIABILITY, DEVOPS, OPERATIONS, SECURITY, FINOPS];
/// Movidos por incidente.
pub const POR_INCIDENTE: [&str; 2] = [RELIABILITY, DEVOPS];
/// Movidos pelo relógio: uma execução por dia na rota de verificação, ou a pedido ("Rodar agora").
pub const PERIODICOS: [&str; 3] = [OPERATIONS, SECURITY, FINOPS];
/// Intervalo mínimo entre duas execuções agendadas do mesmo agente.
pub const INTERVALO_H: i64 = 20;
/// Teto de uma execução inteira, dentro da rota agendada ou da recepção de confirmação.
pub const TETO_S: u64 = 20;
/// Deploys que contam como "na janela": de 1 h antes de o lote abrir até o fim da janela.
pub const ANTES_DO_LOTE_MIN: i64 = 60;

/// (título, ferramenta, escopo) de um passo.
pub type PassoDef = (&'static str, &'static str, &'static str);

/// Os 7 passos do Reliability num lote de resultado parcial (o piloto da 0010).
pub use reliability::PASSOS;

pub struct Deps<'a> {
    pub chave: Option<&'a [u8; 32]>,
    pub github: &'a Cliente,
}

// ---------- ligar e desligar ----------

pub async fn ligado(cli: &Client, org: Org, slug: &str) -> Res<bool> {
    Ok(cli.query_opt("SELECT ligado FROM agentes WHERE org_id = $1 AND slug = $2", &[&org.0, &slug]).await.map_err(e)?.is_some_and(|r| r.get(0)))
}

/// Só os cinco agentes conhecidos podem ser ligados (a tabela também recusa). Grava auditoria.
pub async fn definir_ligado(cli: &Client, org: Org, slug: &str, ligar: bool, usuario: i64) -> Res<bool> {
    if !LIGAVEIS.contains(&slug) {
        return Ok(false);
    }
    cli.execute("SELECT agentes_semear($1)", &[&org.0]).await.map_err(e)?;
    cli.execute("UPDATE agentes SET ligado = $3 WHERE org_id = $1 AND slug = $2", &[&org.0, &slug, &ligar]).await.map_err(e)?;
    if !ligar {
        // Desligar no meio: o que estava em andamento fica pausado (visível), nunca preso em "executando".
        cli.execute("UPDATE agente_execucoes SET estado = 'pausada' WHERE org_id = $1 AND agente = $2 AND estado = 'executando'", &[&org.0, &slug])
            .await
            .map_err(e)?;
    }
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
    do_incidente_de(cli, org, RELIABILITY, incidente).await
}

pub async fn do_incidente_de(cli: &Client, org: Org, agente: &str, incidente: i64) -> Res<Option<Execucao>> {
    let r = cli
        .query_opt(
            &format!("SELECT {COLS_EXEC} FROM agente_execucoes WHERE org_id = $1 AND agente = $2 AND alvo_tipo = 'incidente' AND alvo_id = $3"),
            &[&org.0, &agente, &incidente],
        )
        .await
        .map_err(e)?;
    match r {
        Some(r) => Ok(Some(completar(cli, &r).await?)),
        None => Ok(None),
    }
}

/// Execuções de todos os agentes sobre um incidente, na ordem em que começaram.
pub async fn do_incidente_todas(cli: &Client, org: Org, incidente: i64) -> Res<Vec<Execucao>> {
    let rs = cli
        .query(&format!("SELECT {COLS_EXEC} FROM agente_execucoes WHERE org_id = $1 AND alvo_tipo = 'incidente' AND alvo_id = $2 ORDER BY id"), &[&org.0, &incidente])
        .await
        .map_err(e)?;
    let mut v = Vec::new();
    for r in &rs {
        v.push(completar(cli, r).await?);
    }
    Ok(v)
}

pub struct ResumoAgente {
    pub slug: String,
    pub ligado: bool,
    pub estado: Option<String>,
    pub passo_atual: i32,
    pub passos_total: i32,
    pub terminada_em: Option<DateTime<Utc>>,
    pub iniciada_em: Option<DateTime<Utc>>,
    /// Achados abertos por gravidade: alta, média, baixa, info.
    pub achados: [i64; 4],
}

/// Uma linha por agente com a execução mais recente (para a Operação e a lista de agentes).
pub async fn resumos(cli: &Client, org: Org) -> Res<Vec<ResumoAgente>> {
    let cont = contagem_achados(cli, org).await?;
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
            achados: [0; 4],
        })
        .collect::<Vec<_>>())
    .map(|mut v| {
        for r in &mut v {
            r.achados = cont.get(&r.slug).copied().unwrap_or([0; 4]);
        }
        v
    })
}

// ---------- pausar, retomar ----------

pub async fn pausar(cli: &Client, org: Org, id: i64, usuario: i64) -> Res<bool> {
    let r = cli.query_opt("UPDATE agente_execucoes SET estado = 'pausada' WHERE org_id = $1 AND id = $2 AND estado = 'executando' RETURNING agente", &[&org.0, &id]).await.map_err(e)?;
    if let Some(r) = &r {
        let agente: String = r.get(0);
        dados::auditar(cli, org, Some(usuario), None, "agente_pausado", &id.to_string(), serde_json::json!({ "agente": agente })).await?;
    }
    Ok(r.is_some())
}

/// Retoma uma pausada ou repete uma que falhou, a partir do primeiro passo que não terminou bem.
pub async fn retomar(cli: &Client, org: Org, id: i64, usuario: i64) -> Res<bool> {
    let r = cli
        .query_opt(
            "UPDATE agente_execucoes SET estado = 'executando', erro = NULL, terminada_em = NULL WHERE org_id = $1 AND id = $2 AND estado IN ('pausada','falhou') RETURNING agente",
            &[&org.0, &id],
        )
        .await
        .map_err(e)?;
    if let Some(r) = &r {
        let agente: String = r.get(0);
        cli.execute("UPDATE agente_passos SET estado = 'pendente', resultado = NULL, ms = NULL, em = NULL WHERE execucao_id = $1 AND estado IN ('falhou','executando')", &[&id]).await.map_err(e)?;
        dados::auditar(cli, org, Some(usuario), None, "agente_retomado", &id.to_string(), serde_json::json!({ "agente": agente })).await?;
    }
    Ok(r.is_some())
}

// ---------- achados ----------

#[derive(Clone)]
pub struct Achado {
    pub id: i64,
    pub agente: String,
    pub execucao_id: Option<i64>,
    pub gravidade: String,
    pub titulo: String,
    pub detalhe: String,
    pub fluxo: Option<String>,
    pub chave: String,
    pub criado_em: DateTime<Utc>,
    pub resolvido_em: Option<DateTime<Utc>>,
}

pub struct NovoAchado {
    pub gravidade: &'static str,
    pub titulo: String,
    pub detalhe: String,
    pub fluxo: Option<String>,
    pub chave: String,
}

const COLS_ACHADO: &str = "id, agente, execucao_id, gravidade, titulo, detalhe, fluxo, chave, criado_em, resolvido_em";

fn achado_de(r: &tokio_postgres::Row) -> Achado {
    Achado {
        id: r.get(0),
        agente: r.get(1),
        execucao_id: r.get(2),
        gravidade: r.get(3),
        titulo: r.get(4),
        detalhe: r.get(5),
        fluxo: r.get(6),
        chave: r.get(7),
        criado_em: r.get(8),
        resolvido_em: r.get(9),
    }
}

/// Grava o achado. Se já existe um aberto com a mesma chave (organização, agente), atualiza título e detalhe e não duplica.
/// Devolve `true` quando criou um novo.
pub async fn registrar_achado(cli: &Client, org: Org, agente: &str, execucao: Option<i64>, a: &NovoAchado, agora: DateTime<Utc>) -> Res<bool> {
    let r = cli
        .query_one(
            "INSERT INTO agente_achados (org_id, agente, execucao_id, gravidade, titulo, detalhe, fluxo, chave, criado_em)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
             ON CONFLICT (org_id, agente, chave) WHERE resolvido_em IS NULL DO UPDATE SET titulo = EXCLUDED.titulo, detalhe = EXCLUDED.detalhe, gravidade = EXCLUDED.gravidade,
               execucao_id = COALESCE(EXCLUDED.execucao_id, agente_achados.execucao_id)
             RETURNING (xmax = 0)",
            &[&org.0, &agente, &execucao, &a.gravidade, &a.titulo, &a.detalhe, &a.fluxo, &a.chave, &agora],
        )
        .await
        .map_err(e)?;
    Ok(r.get(0))
}

/// Achados abertos, os mais graves primeiro.
pub async fn achados_abertos(cli: &Client, org: Org, agente: Option<&str>) -> Res<Vec<Achado>> {
    Ok(cli
        .query(
            &format!(
                "SELECT {COLS_ACHADO} FROM agente_achados WHERE org_id = $1 AND resolvido_em IS NULL AND ($2::text IS NULL OR agente = $2)
                 ORDER BY CASE gravidade WHEN 'alta' THEN 0 WHEN 'media' THEN 1 WHEN 'baixa' THEN 2 ELSE 3 END, criado_em DESC, id DESC LIMIT 200"
            ),
            &[&org.0, &agente],
        )
        .await
        .map_err(e)?
        .iter()
        .map(achado_de)
        .collect())
}

/// Achados (abertos ou já resolvidos) ligados a um incidente.
pub async fn achados_do_incidente(cli: &Client, org: Org, incidente: i64) -> Res<Vec<Achado>> {
    Ok(cli
        .query(
            &format!("SELECT {COLS_ACHADO} FROM agente_achados WHERE org_id = $1 AND chave = $2 ORDER BY id"),
            &[&org.0, &format!("incidente:{incidente}")],
        )
        .await
        .map_err(e)?
        .iter()
        .map(achado_de)
        .collect())
}

/// Abertos por agente e gravidade (alta, média, baixa, info).
pub async fn contagem_achados(cli: &Client, org: Org) -> Res<HashMap<String, [i64; 4]>> {
    let mut m: HashMap<String, [i64; 4]> = HashMap::new();
    for r in cli
        .query("SELECT agente, gravidade, count(*) FROM agente_achados WHERE org_id = $1 AND resolvido_em IS NULL GROUP BY 1, 2", &[&org.0])
        .await
        .map_err(e)?
    {
        let (ag, g, n): (String, String, i64) = (r.get(0), r.get(1), r.get(2));
        let i = ["alta", "media", "baixa", "info"].iter().position(|x| *x == g).unwrap_or(3);
        m.entry(ag).or_insert([0; 4])[i] = n;
    }
    Ok(m)
}

/// O agente fecha sozinho o achado cuja condição deixou de valer: incidente que não está mais aberto e resumo de mudanças
/// de um projeto que ficou 24 h sem commit. Devolve quantos fechou.
pub async fn resolver_achados_vencidos(cli: &Client, org: Org, agora: DateTime<Utc>) -> Res<u64> {
    let a = cli
        .execute(
            "UPDATE agente_achados a SET resolvido_em = $2
             WHERE a.org_id = $1 AND a.resolvido_em IS NULL AND a.chave LIKE 'incidente:%'
               AND NOT EXISTS (SELECT 1 FROM incidentes i WHERE i.org_id = a.org_id AND i.id::text = split_part(a.chave, ':', 2) AND i.estado = 'aberto')",
            &[&org.0, &agora],
        )
        .await
        .map_err(e)?;
    let b = cli
        .execute(
            "UPDATE agente_achados a SET resolvido_em = $2
             WHERE a.org_id = $1 AND a.resolvido_em IS NULL AND a.chave LIKE 'mudancas:%'
               AND NOT EXISTS (SELECT 1 FROM mudancas m WHERE m.org_id = a.org_id AND m.projeto = substr(a.chave, 10) AND m.em >= $2::timestamptz - interval '24 hours')",
            &[&org.0, &agora],
        )
        .await
        .map_err(e)?;
    Ok(a + b)
}

// ---------- gatilho e execução ----------

/// Tudo o que uma execução precisa saber do incidente que a originou.
pub(crate) struct Contexto {
    pub agente: String,
    /// `resultado_parcial`, `falhou`, `canario`, `atrasado` ou `diario`.
    pub tipo: String,
    pub fluxo: String,
    pub projeto: String,
    pub lote: String,
    pub aberto_em: DateTime<Utc>,
    pub janela_ate: DateTime<Utc>,
    pub esperado: i32,
    pub incidente: i64,
    /// Falha e canário: início da execução que falhou / que veio sem o resultado. Atraso: horário esperado da agenda. Parcial e diário: abertura.
    pub evento_em: DateTime<Utc>,
    pub execucao_falha: Option<i64>,
    pub agora: DateTime<Utc>,
}

pub(crate) struct Saida {
    pub estado: &'static str,
    pub resultado: String,
    pub credencial: Option<i64>,
    pub evidencias: Vec<(String, Option<String>)>,
    pub achados: Vec<NovoAchado>,
}

impl Saida {
    pub fn ok(resultado: String) -> Saida {
        Saida { estado: "ok", resultado, credencial: None, evidencias: vec![], achados: vec![] }
    }
}

pub(crate) struct Falha {
    pub msg: String,
    pub credencial: Option<i64>,
}

pub(crate) fn banco(m: String) -> Falha {
    Falha { msg: m, credencial: None }
}

pub(crate) fn hora(d: DateTime<Utc>) -> String {
    d.with_timezone(&chrono_tz::America::Sao_Paulo).format("%Hh%M").to_string()
}

/// Dia e hora no fuso de São Paulo, para o texto das análises.
pub(crate) fn dia_hora(d: DateTime<Utc>) -> String {
    d.with_timezone(&chrono_tz::America::Sao_Paulo).format("%d/%m %Hh%M").to_string()
}

/// Passos de cada especialista por tipo de incidente. `diario` é o resumo de mudanças do DevOps.
pub fn plano(agente: &str, tipo: &str) -> &'static [PassoDef] {
    match (agente, tipo) {
        (RELIABILITY, "resultado_parcial") => &reliability::PASSOS,
        (RELIABILITY, "falhou") => &reliability::PASSOS_FALHA,
        (RELIABILITY, "canario") => &reliability::PASSOS_CANARIO,
        (RELIABILITY, "atrasado") => &reliability::PASSOS_ATRASO,
        (DEVOPS, "diario") => &devops::PASSOS_DIARIO,
        (DEVOPS, _) => &devops::PASSOS,
        (OPERATIONS, _) => &operations::PASSOS,
        (SECURITY, _) => &security::PASSOS,
        (FINOPS, _) => &finops::PASSOS,
        _ => &[],
    }
}

struct Alvo {
    incidente: i64,
    fluxo: String,
    lote: Option<String>,
    tipo: String,
    esperado: i32,
}

fn objetivo(agente: &str, a: &Alvo) -> String {
    match (agente, a.tipo.as_str()) {
        (RELIABILITY, "resultado_parcial") => {
            let lote = a.lote.clone().unwrap_or_default();
            let itens = if a.esperado == 1 { "o item".to_string() } else { format!("os {} itens", a.esperado) };
            format!("Conferir se {itens} do lote {lote} de {} {} confirmados e reunir evidências do incidente #{}.", a.fluxo, if a.esperado == 1 { "foi" } else { "foram" }, a.incidente)
        }
        (RELIABILITY, "falhou") => format!("Entender por que {} falhou e reunir evidências do incidente #{}.", a.fluxo, a.incidente),
        (RELIABILITY, "canario") => format!("Entender por que {} terminou com sucesso sem o resultado esperado e reunir evidências do incidente #{}.", a.fluxo, a.incidente),
        (RELIABILITY, _) => format!("Entender por que {} não rodou no horário e reunir evidências do incidente #{}.", a.fluxo, a.incidente),
        _ => format!("Verificar se uma mudança de código ou um deploy explica o incidente #{} de {}.", a.incidente, a.fluxo),
    }
}

/// Execução e passos num único comando: outro processo nunca vê a execução sem os passos. `None` se já existia.
#[allow(clippy::too_many_arguments)]
async fn criar_execucao(cli: &Client, org: Org, agente: &str, objetivo: &str, alvo_tipo: &str, alvo_id: i64, plano: &[PassoDef], agora: DateTime<Utc>) -> Res<Option<i64>> {
    let titulos: Vec<&str> = plano.iter().map(|p| p.0).collect();
    let ferramentas: Vec<&str> = plano.iter().map(|p| p.1).collect();
    let escopos: Vec<&str> = plano.iter().map(|p| p.2).collect();
    let primeira = format!("{}.", plano.first().map(|p| p.0).unwrap_or("Começar"));
    let r = cli
        .query_opt(
            "WITH x AS (
               INSERT INTO agente_execucoes (org_id, agente, objetivo, alvo_tipo, alvo_id, passos_total, iniciada_em, proxima_acao)
               VALUES ($1, $2, $3, $4, $5, $6, $7, $8) ON CONFLICT DO NOTHING RETURNING id),
             p AS (
               INSERT INTO agente_passos (execucao_id, ordem, titulo, ferramenta, escopo)
               SELECT x.id, t.ordem::int, t.titulo, t.ferramenta, t.escopo
               FROM x, unnest($9::text[], $10::text[], $11::text[]) WITH ORDINALITY AS t(titulo, ferramenta, escopo, ordem))
             SELECT id FROM x",
            &[&org.0, &agente, &objetivo, &alvo_tipo, &alvo_id, &(plano.len() as i32), &agora, &primeira, &titulos, &ferramentas, &escopos],
        )
        .await
        .map_err(e)?;
    Ok(r.map(|r| r.get(0)))
}

/// Cria a execução dos incidentes abertos ainda sem uma (por agente ligado) e avança as que estão em andamento, até
/// `TETO_S` segundos somando tudo; o que não couber fica para a próxima chamada. Devolve quantas execuções avançou.
pub async fn processar_org(cli: &Client, org: Org, d: &Deps<'_>, agora: DateTime<Utc>) -> Res<usize> {
    processar_org_com_teto(cli, org, d, agora, std::time::Duration::from_secs(TETO_S), Instant::now()).await
}

pub async fn processar_org_com_teto(cli: &Client, org: Org, d: &Deps<'_>, agora: DateTime<Utc>, teto: std::time::Duration, inicio: Instant) -> Res<usize> {
    resolver_achados_vencidos(cli, org, agora).await?;
    let mut ligados: Vec<&str> = Vec::new();
    for a in LIGAVEIS {
        if ligado(cli, org, a).await? {
            ligados.push(a);
        }
    }
    if ligados.is_empty() {
        return Ok(0);
    }
    for agente in ligados.iter().filter(|a| POR_INCIDENTE.contains(a)) {
        let tipos: &[&str] = if *agente == RELIABILITY { &["resultado_parcial", "falhou", "atrasado", "canario"] } else { &["falhou", "atrasado"] };
        let tipos: Vec<String> = tipos.iter().map(|t| t.to_string()).collect();
        let novos = cli
            .query(
                "SELECT i.id, i.fluxo, i.lote, i.tipo, i.esperado FROM incidentes i
                 WHERE i.org_id = $1 AND i.tipo = ANY($3) AND (i.tipo <> 'resultado_parcial' OR i.lote IS NOT NULL) AND i.estado = 'aberto'
                   AND NOT EXISTS (SELECT 1 FROM agente_execucoes x WHERE x.org_id = i.org_id AND x.agente = $2 AND x.alvo_tipo = 'incidente' AND x.alvo_id = i.id)
                 ORDER BY i.id LIMIT 20",
                &[&org.0, agente, &tipos],
            )
            .await
            .map_err(e)?;
        for r in &novos {
            let alvo = Alvo { incidente: r.get(0), fluxo: r.get(1), lote: r.get(2), tipo: r.get(3), esperado: r.get(4) };
            criar_execucao(cli, org, agente, &objetivo(agente, &alvo), "incidente", alvo.incidente, plano(agente, &alvo.tipo), agora).await?;
        }
    }
    if ligados.contains(&DEVOPS) {
        devops::criar_diario(cli, org, agora).await?;
    }
    for agente in ligados.iter().copied().filter(|a| PERIODICOS.contains(a)) {
        criar_periodica(cli, org, agente, "diario", agora, false).await?;
    }
    let ids: Vec<i64> = cli
        .query(
            "SELECT id FROM agente_execucoes WHERE org_id = $1 AND estado = 'executando' AND agente = ANY($2) ORDER BY id LIMIT 40",
            &[&org.0, &ligados.iter().map(|s| s.to_string()).collect::<Vec<_>>()],
        )
        .await
        .map_err(e)?
        .iter()
        .map(|r| r.get(0))
        .collect();
    let mut n = 0;
    for id in ids {
        if inicio.elapsed() >= teto {
            break;
        }
        // Trava por execução: dois processos não rodam o mesmo passo.
        let travou: bool = cli.query_one("SELECT pg_try_advisory_lock(8810, $1::int)", &[&(id as i32)]).await.map_err(e)?.get(0);
        if !travou {
            continue;
        }
        let r = executar(cli, org, id, d, agora, teto, inicio).await;
        cli.execute("SELECT pg_advisory_unlock(8810, $1::int)", &[&(id as i32)]).await.map_err(e)?;
        r?;
        n += 1;
    }
    Ok(n)
}

/// Todas as organizações com algum agente ligado (rota agendada). O teto de tempo vale para a chamada inteira.
pub async fn processar_todas(cli: &Client, d: &Deps<'_>, agora: DateTime<Utc>) -> Res<usize> {
    let orgs: Vec<i64> = cli.query("SELECT DISTINCT a.org_id FROM agentes a JOIN organizacoes o ON o.id = a.org_id WHERE a.ligado AND NOT o.demo", &[]).await.map_err(e)?.iter().map(|r| r.get(0)).collect();
    let inicio = Instant::now();
    let mut n = 0;
    for o in orgs {
        // Uma organização com problema não derruba as outras.
        match processar_org_com_teto(cli, Org(o), d, agora, std::time::Duration::from_secs(TETO_S), inicio).await {
            Ok(k) => n += k,
            Err(m) => eprintln!("agentes da organização {o}: {m}"),
        }
    }
    Ok(n)
}

async fn carregar(cli: &Client, org: Org, exec: i64, agora: DateTime<Utc>) -> Res<Option<Contexto>> {
    let Some(r) = cli
        .query_opt(
            "SELECT x.agente, x.alvo_tipo, i.id, i.fluxo, i.lote, i.tipo, i.aberto_em, i.execucao_id,
                    l.aberto_em, l.janela_ate, l.esperado, COALESCE(NULLIF(f.projeto, ''), f.slug), f.agenda, x.iniciada_em
             FROM agente_execucoes x
             LEFT JOIN incidentes i ON x.alvo_tipo = 'incidente' AND i.org_id = x.org_id AND i.id = x.alvo_id
             LEFT JOIN lotes l ON l.org_id = i.org_id AND l.fluxo = i.fluxo AND l.lote = i.lote
             LEFT JOIN fluxos f ON f.org_id = i.org_id AND f.slug = i.fluxo
             WHERE x.org_id = $1 AND x.id = $2",
            &[&org.0, &exec],
        )
        .await
        .map_err(e)?
    else {
        return Ok(None);
    };
    let (agente, alvo_tipo): (String, String) = (r.get(0), r.get(1));
    let iniciada: DateTime<Utc> = r.get(13);
    if alvo_tipo != "incidente" {
        return Ok(Some(Contexto {
            agente,
            tipo: "diario".into(),
            fluxo: String::new(),
            projeto: String::new(),
            lote: String::new(),
            aberto_em: iniciada,
            janela_ate: iniciada,
            esperado: 0,
            incidente: 0,
            evento_em: iniciada,
            execucao_falha: None,
            agora,
        }));
    }
    let Some(incidente): Option<i64> = r.get(2) else { return Ok(None) };
    let fluxo: String = r.get(3);
    let tipo: String = r.get(5);
    let incidente_em: DateTime<Utc> = r.get(6);
    let execucao_falha: Option<i64> = r.get(7);
    let projeto: String = r.get::<_, Option<String>>(11).unwrap_or_else(|| fluxo.clone());
    let agenda: Option<String> = r.get(12);
    let evento_em = match tipo.as_str() {
        "falhou" | "canario" => match execucao_falha {
            Some(x) => cli.query_opt("SELECT inicio FROM execucoes WHERE org_id = $1 AND id = $2", &[&org.0, &x]).await.map_err(e)?.map(|r| r.get(0)).unwrap_or(incidente_em),
            None => incidente_em,
        },
        "atrasado" => agenda.and_then(|a| crate::agenda::anterior(&a, incidente_em)).unwrap_or(incidente_em),
        _ => r.get::<_, Option<DateTime<Utc>>>(8).unwrap_or(incidente_em),
    };
    Ok(Some(Contexto {
        agente,
        tipo,
        fluxo,
        projeto,
        lote: r.get::<_, Option<String>>(4).unwrap_or_default(),
        aberto_em: r.get::<_, Option<DateTime<Utc>>>(8).unwrap_or(incidente_em),
        janela_ate: r.get::<_, Option<DateTime<Utc>>>(9).unwrap_or(incidente_em),
        esperado: r.get::<_, Option<i32>>(10).unwrap_or(0),
        incidente,
        evento_em,
        execucao_falha,
        agora,
    }))
}

async fn executar(cli: &Client, org: Org, id: i64, d: &Deps<'_>, agora: DateTime<Utc>, teto: std::time::Duration, inicio: Instant) -> Res<()> {
    let Some(ctx) = carregar(cli, org, id, agora).await? else {
        return terminar(cli, id, "falhou", agora, Some("incidente ou lote não encontrado"), Some("Conferir se o incidente ainda existe.")).await;
    };
    let passos = plano(&ctx.agente, &ctx.tipo);
    let total = passos.len() as i32;
    for ordem in 1..=total {
        if inicio.elapsed() >= teto {
            // Sem tempo nesta chamada: o passo seguinte fica pendente e a execução continua no próximo ciclo.
            return Ok(());
        }
        let atual: String = cli.query_one("SELECT estado FROM agente_execucoes WHERE id = $1", &[&id]).await.map_err(e)?.get(0);
        if atual != "executando" {
            return Ok(());
        }
        let estado_passo: String = cli.query_one("SELECT estado FROM agente_passos WHERE execucao_id = $1 AND ordem = $2", &[&id, &ordem]).await.map_err(e)?.get(0);
        if estado_passo == "ok" || estado_passo == "pulado" {
            continue;
        }
        let proximo = passos.get(ordem as usize).map(|p| format!("Próximo passo: {}.", p.0.to_lowercase()));
        cli.execute("UPDATE agente_passos SET estado = 'executando', em = $3 WHERE execucao_id = $1 AND ordem = $2", &[&id, &ordem, &(agora + Duration::milliseconds(inicio.elapsed().as_millis() as i64))]).await.map_err(e)?;
        cli.execute("UPDATE agente_execucoes SET passo_atual = $2, proxima_acao = $3 WHERE id = $1", &[&id, &ordem, &format!("Em andamento: {}.", passos[ordem as usize - 1].0.to_lowercase())]).await.map_err(e)?;
        let t0 = Instant::now();
        let resta = teto.saturating_sub(inicio.elapsed()).max(std::time::Duration::from_secs(1));
        let r = tokio::time::timeout(resta, rodar_passo(cli, org, id, ordem, &ctx, d)).await;
        let ms = t0.elapsed().as_millis().min(i32::MAX as u128) as i32;
        let em = agora + Duration::milliseconds(inicio.elapsed().as_millis() as i64);
        let falha = match r {
            Err(_) => Some(Falha { msg: format!("o passo estourou o teto de {} s da execução", teto.as_secs()), credencial: None }),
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
                for a in &s.achados {
                    registrar_achado(cli, org, &ctx.agente, Some(id), a, em).await?;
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
            return terminar(cli, id, "falhou", em, Some(&format!("passo {ordem} de {total}: {}", f.msg)), Some(acao)).await;
        }
    }
    let fim = agora + Duration::milliseconds(inicio.elapsed().as_millis() as i64);
    if PERIODICOS.contains(&ctx.agente.as_str()) {
        // Condição que sumiu: o achado aberto que esta execução não confirmou se resolve sozinho.
        cli.execute(
            "UPDATE agente_achados SET resolvido_em = $3 WHERE org_id = $1 AND agente = $2 AND resolvido_em IS NULL AND execucao_id IS DISTINCT FROM $4",
            &[&org.0, &ctx.agente, &fim, &id],
        )
        .await
        .map_err(e)?;
    }
    let acao = if ctx.tipo == "diario" { "Nada a decidir: o resumo ficou nos achados." } else { "Revisar a análise e decidir. Aprovar só registra a decisão; o agente não executa nada." };
    terminar(cli, id, "concluida", fim, None, Some(acao)).await
}

async fn terminar(cli: &Client, id: i64, estado: &str, em: DateTime<Utc>, erro: Option<&str>, proxima: Option<&str>) -> Res<()> {
    cli.execute("UPDATE agente_execucoes SET estado = $2, terminada_em = $3, erro = $4, proxima_acao = $5 WHERE id = $1 AND estado = 'executando'", &[&id, &estado, &em, &erro, &proxima]).await.map_err(e)?;
    Ok(())
}

async fn rodar_passo(cli: &Client, org: Org, exec: i64, ordem: i32, c: &Contexto, d: &Deps<'_>) -> Result<Saida, Falha> {
    match c.agente.as_str() {
        RELIABILITY => reliability::passo(cli, org, exec, ordem, c, d).await,
        DEVOPS => devops::passo(cli, org, exec, ordem, c, d).await,
        OPERATIONS => operations::passo(cli, org, exec, ordem, c).await,
        SECURITY => security::passo(cli, org, exec, ordem, c).await,
        FINOPS => finops::passo(cli, org, exec, ordem, c).await,
        outro => Err(banco(format!("agente sem passos: {outro}"))),
    }
}

// ---------- agentes periódicos ----------

fn objetivo_periodico(agente: &str) -> &'static str {
    match agente {
        OPERATIONS => "Procurar gargalos: duração dos fluxos, execuções paradas, colisões de agenda e atrasos recorrentes.",
        SECURITY => "Revisar tokens, credenciais, conexões não oficiais, acessos e chamadas de ferramenta negadas.",
        _ => "Medir o custo do mês: tempo de execução, IA informada pelos fluxos e o uso da própria Tower.",
    }
}

/// Cria a execução do dia (`tipo` = `diario`) se a última do agente tem mais de `INTERVALO_H` horas; `forcar` ignora o intervalo
/// (`manual`, o botão "Rodar agora"). Devolve o id da execução criada.
pub(crate) async fn criar_periodica(cli: &Client, org: Org, agente: &str, tipo: &str, agora: DateTime<Utc>, forcar: bool) -> Res<Option<i64>> {
    // Trava por organização e agente: duas chamadas ao mesmo tempo não criam duas execuções.
    let chave = (org.0 as i32).wrapping_mul(8).wrapping_add(PERIODICOS.iter().position(|a| *a == agente).unwrap_or(0) as i32);
    let travou: bool = cli.query_one("SELECT pg_try_advisory_lock(8811, $1::int)", &[&chave]).await.map_err(e)?.get(0);
    if !travou {
        return Ok(None);
    }
    let r = async {
        let ultima: Option<DateTime<Utc>> = cli.query_one("SELECT max(iniciada_em) FROM agente_execucoes WHERE org_id = $1 AND agente = $2", &[&org.0, &agente]).await.map_err(e)?.get(0);
        if forcar && recente(cli, org, agente, agora).await?.is_some() {
            return Ok(None);
        }
        if !forcar && ultima.is_some_and(|u| agora - u < Duration::hours(INTERVALO_H)) {
            return Ok(None);
        }
        criar_execucao(cli, org, agente, objetivo_periodico(agente), tipo, agora.timestamp_micros(), plano(agente, tipo), agora).await
    }
    .await;
    cli.execute("SELECT pg_advisory_unlock(8811, $1::int)", &[&chave]).await.map_err(e)?;
    r
}

/// Execução do agente criada há menos de 5 min ou ainda executando: "Rodar agora" não cria outra.
async fn recente(cli: &Client, org: Org, agente: &str, agora: DateTime<Utc>) -> Res<Option<i64>> {
    let r = cli
        .query_opt(
            "SELECT id FROM agente_execucoes WHERE org_id = $1 AND agente = $2 AND (estado = 'executando' OR iniciada_em > $3) ORDER BY id DESC LIMIT 1",
            &[&org.0, &agente, &(agora - Duration::minutes(RODAR_AGORA_INTERVALO_MIN))],
        )
        .await
        .map_err(e)?;
    Ok(r.map(|r| r.get(0)))
}

/// Resultado de "Rodar agora".
pub enum Rodar {
    Criada(i64),
    /// Já existe uma execução recente ou em andamento (o id dela); nada foi criado.
    Recente(i64),
    /// Agente não periódico, desligado, ou chamada concorrente.
    Nao,
}

const RODAR_AGORA_INTERVALO_MIN: i64 = 5;

/// "Rodar agora": cria a execução imediata de um agente periódico ligado e audita, salvo se já existe uma criada há menos de 5 min ou executando.
pub async fn rodar_agora(cli: &Client, org: Org, slug: &str, usuario: i64, agora: DateTime<Utc>) -> Res<Rodar> {
    if !PERIODICOS.contains(&slug) || !ligado(cli, org, slug).await? {
        return Ok(Rodar::Nao);
    }
    match criar_periodica(cli, org, slug, "manual", agora, true).await? {
        Some(id) => {
            dados::auditar(cli, org, Some(usuario), None, "agente_rodar_agora", slug, serde_json::json!({ "execucao": id })).await?;
            Ok(Rodar::Criada(id))
        }
        None => Ok(recente(cli, org, slug, agora).await?.map_or(Rodar::Nao, Rodar::Recente)),
    }
}

/// Um registro por ciclo da rota de verificação (o FinOps conta). Guarda 8 dias.
pub async fn registrar_ciclo(cli: &Client, agora: DateTime<Utc>) -> Res<()> {
    cli.execute("INSERT INTO ciclos_verificacao (em) VALUES ($1) ON CONFLICT DO NOTHING", &[&agora]).await.map_err(e)?;
    cli.execute("DELETE FROM ciclos_verificacao WHERE em < $1", &[&(agora - Duration::days(8))]).await.map_err(e)?;
    Ok(())
}

/// Ferramentas internas (`tower.*`) que o agente usa em qualquer um dos seus planos, sem repetir. Tudo é leitura.
pub fn ferramentas_internas(agente: &str) -> Vec<&'static str> {
    let mut v: Vec<&'static str> = Vec::new();
    for tipo in ["resultado_parcial", "falhou", "canario", "atrasado", "diario"] {
        for p in plano(agente, tipo) {
            if p.1.starts_with("tower.") && !v.contains(&p.1) {
                v.push(p.1);
            }
        }
    }
    v.sort();
    v
}

/// Último passo dos periódicos: conta o que a execução achou e grava o resumo (achado `info`, sempre atualizado).
pub(crate) async fn passo_resumo(cli: &Client, org: Org, exec: i64, nome: &str, extra: &str) -> Result<Saida, Falha> {
    let mut c = [0i64; 4];
    for r in cli
        .query("SELECT gravidade, count(*) FROM agente_achados WHERE org_id = $1 AND execucao_id = $2 AND resolvido_em IS NULL AND chave <> 'resumo' GROUP BY 1", &[&org.0, &exec])
        .await
        .map_err(|x| banco(e(x)))?
    {
        let g: String = r.get(0);
        let i = ["alta", "media", "baixa", "info"].iter().position(|x| *x == g).unwrap_or(3);
        c[i] = r.get(1);
    }
    let total: i64 = c.iter().sum();
    let texto = format!("{total} achados: {} alta, {} média, {} baixa, {} info", c[0], c[1], c[2], c[3]);
    let mut s = Saida::ok(texto.clone());
    let detalhe = if extra.is_empty() { texto.clone() } else { format!("{texto}.\n{extra}") };
    s.achados.push(NovoAchado { gravidade: "info", titulo: format!("{nome}: resumo da última verificação"), detalhe, fluxo: None, chave: "resumo".into() });
    Ok(s)
}

// ---------- leituras comuns aos especialistas ----------

pub(crate) struct Mudanca {
    pub projeto: String,
    pub sha: String,
    pub em: DateTime<Utc>,
    pub mensagem: String,
}

/// Mudanças de código do projeto entre `de` e `ate`, as mais recentes primeiro (até 10). Vêm do agente local.
pub(crate) async fn mudancas_do_projeto(cli: &Client, org: Org, projeto: &str, de: DateTime<Utc>, ate: DateTime<Utc>) -> Res<Vec<Mudanca>> {
    Ok(cli
        .query(
            "SELECT projeto, sha, em, mensagem FROM mudancas WHERE org_id = $1 AND projeto = $2 AND em >= $3 AND em <= $4 ORDER BY em DESC, sha LIMIT 10",
            &[&org.0, &projeto, &de, &ate],
        )
        .await
        .map_err(e)?
        .iter()
        .map(|r| Mudanca { projeto: r.get(0), sha: r.get(1), em: r.get(2), mensagem: r.get(3) })
        .collect())
}

pub(crate) fn texto_mudancas(v: &[Mudanca]) -> String {
    v.iter().map(|m| format!("{} {} ({})", m.sha, m.mensagem, dia_hora(m.em))).collect::<Vec<_>>().join("; ")
}

/// Deploys do GitHub na janela, se houver credencial liberada ao agente para o repositório do fluxo. Sem credencial: pulado.
pub(crate) async fn passo_github(cli: &Client, org: Org, c: &Contexto, d: &Deps<'_>, agente: &str, de: DateTime<Utc>, ate: DateTime<Utc>) -> Result<Saida, Falha> {
    let pulo = |m: &str| Ok(Saida { estado: "pulado", resultado: format!("pulado: {m}"), credencial: None, evidencias: vec![], achados: vec![] });
    let repo: Option<String> = cli
        .query_opt("SELECT repositorio FROM fluxos WHERE org_id = $1 AND slug = $2", &[&org.0, &c.fluxo])
        .await
        .map_err(|x| banco(e(x)))?
        .and_then(|r| r.get::<_, Option<String>>(0))
        .filter(|r| !r.is_empty());
    let Some(repo) = repo else { return pulo("sem credencial (o fluxo não tem repositório configurado)") };
    let agora = Utc::now();
    let creds = cofre::listar(cli, org).await.map_err(banco)?;
    let Some(cred) = creds
        .iter()
        .find(|x| x.tipo == "github" && x.ativa(agora) && x.agentes.iter().any(|a| a.eq_ignore_ascii_case(agente)) && x.repositorios().contains(&repo))
    else {
        return pulo("sem credencial GitHub liberada para o agente neste repositório");
    };
    if d.chave.is_none() {
        return pulo("cofre desligado");
    }
    let uso = Uso { cli, chave: d.chave, github: d.github, org, agente, credencial: cred.id };
    let v = github::listar_deploys(&uso, &repo).await.map_err(|m| Falha { msg: m, credencial: Some(cred.id) })?;
    let lista = v.get("deploys").and_then(|x| x.as_array()).cloned().unwrap_or_default();
    let mut evid = Vec::new();
    for dep in &lista {
        let Some(quando) = dep.get("criado_em").and_then(|x| x.as_str()).and_then(|x| DateTime::parse_from_rfc3339(x).ok()).map(|x| x.with_timezone(&Utc)) else { continue };
        if quando >= de && quando <= ate {
            let sha = dep.get("sha").and_then(|x| x.as_str()).unwrap_or("");
            let amb = dep.get("ambiente").and_then(|x| x.as_str()).unwrap_or("");
            evid.push((format!("deploy {sha} em {amb} · {}", tempo::curto(quando)), Some(format!("github:{repo}:deployments:{sha}"))));
        }
    }
    Ok(Saida { estado: "ok", resultado: format!("{} na janela ({} lidos) em {repo}", plural(evid.len(), "deploy", "deploys"), plural(lista.len(), "deploy", "deploys")), credencial: Some(cred.id), evidencias: evid, achados: vec![] })
}
