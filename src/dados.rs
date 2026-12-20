//! Consultas e gravações. Todas recebem um cliente já obtido do pool.

use chrono::{DateTime, Duration, NaiveDate, Utc};
use chrono_tz::America::Sao_Paulo;
use serde::Deserialize;
use std::collections::HashMap;
use tokio_postgres::{Client, Row};

pub type Res<T> = Result<T, String>;

fn e<E: std::error::Error>(err: E) -> String {
    crate::db::cadeia(&err)
}

// ---------- ingest ----------

#[derive(Deserialize, Default)]
pub struct Ingest {
    #[serde(default)]
    pub fluxos: Vec<FluxoIn>,
    #[serde(default)]
    pub execucoes: Vec<ExecIn>,
    #[serde(default)]
    pub batimentos: Vec<BatimentoIn>,
}

#[derive(Deserialize)]
pub struct FluxoIn {
    pub slug: String,
    pub nome: String,
    #[serde(default)]
    pub descricao: Option<String>,
    #[serde(default)]
    pub projeto: String,
    #[serde(default)]
    pub agenda: String,
    #[serde(default)]
    pub comando: String,
    #[serde(default)]
    pub log_glob: String,
}

#[derive(Deserialize)]
pub struct ExecIn {
    pub chave: String,
    pub fluxo: String,
    pub inicio: DateTime<Utc>,
    pub fim: Option<DateTime<Utc>>,
    pub status: String,
    pub codigo_saida: Option<i64>,
    #[serde(default)]
    pub log_final: String,
    #[serde(default)]
    pub arquivo: String,
}

#[derive(Deserialize)]
pub struct BatimentoIn {
    pub fluxo: String,
    pub visto_em: DateTime<Utc>,
}

/// Erro de validação (400) ou de banco (500).
pub enum ErroIngest {
    Invalido(String),
    Banco(String),
}

pub struct ResultadoIngest {
    pub fluxos: usize,
    pub execucoes: usize,
    pub batimentos: usize,
    pub ignoradas: usize,
}

/// Postgres recusa NUL em texto.
pub fn limpa(s: &str) -> String {
    s.replace('\0', "")
}

pub const MAX_ITENS: usize = 500;
pub const MAX_TEXTO: usize = 128;
pub const MAX_LOG: usize = 64 * 1024;
/// Relógio do agente pode adiantar um pouco; mais que isso é dado errado.
const TOLERANCIA_FUTURO_MIN: i64 = 5;

/// Slug: minúsculas, dígitos e hífen, até 128 caracteres.
pub fn slug_valido(s: &str) -> bool {
    !s.is_empty() && s.chars().count() <= MAX_TEXTO && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Regras do ingest que não dependem do banco. `Err` vira 400 com o motivo.
pub fn validar(p: &Ingest, agora: DateTime<Utc>) -> Result<(), String> {
    let total = p.fluxos.len() + p.execucoes.len() + p.batimentos.len();
    if total > MAX_ITENS {
        return Err(format!("itens demais: {total} (máximo {MAX_ITENS} por requisição)"));
    }
    let limite = agora + Duration::minutes(TOLERANCIA_FUTURO_MIN);
    for f in &p.fluxos {
        let slug = limpa(&f.slug);
        if !slug_valido(&slug) {
            return Err(format!("slug inválido (use a-z, 0-9 e hífen, até {MAX_TEXTO} caracteres): {}", slug.chars().take(40).collect::<String>()));
        }
        if limpa(&f.nome).chars().count() > MAX_TEXTO {
            return Err(format!("nome do fluxo {slug} passa de {MAX_TEXTO} caracteres"));
        }
    }
    for x in &p.execucoes {
        if !["sucesso", "falha", "rodando", "pulada"].contains(&x.status.as_str()) {
            return Err(format!("status inválido: {}", limpa(&x.status).chars().take(40).collect::<String>()));
        }
        if limpa(&x.chave).chars().count() > MAX_TEXTO || limpa(&x.fluxo).chars().count() > MAX_TEXTO {
            return Err(format!("chave ou fluxo da execução passa de {MAX_TEXTO} caracteres"));
        }
        if x.inicio > limite {
            return Err(format!("execução {}: inicio no futuro ({})", limpa(&x.chave), x.inicio.to_rfc3339()));
        }
        if x.fim.is_some_and(|fim| fim < x.inicio) {
            return Err(format!("execução {}: fim anterior ao inicio", limpa(&x.chave)));
        }
    }
    for b in &p.batimentos {
        if limpa(&b.fluxo).chars().count() > MAX_TEXTO {
            return Err(format!("batimento: fluxo passa de {MAX_TEXTO} caracteres"));
        }
        if b.visto_em > limite {
            return Err(format!("batimento de {}: visto_em no futuro ({})", limpa(&b.fluxo), b.visto_em.to_rfc3339()));
        }
    }
    Ok(())
}

/// Fica com o final do log (o que importa) em no máximo `MAX_LOG` bytes, sem cortar caractere.
pub fn trunca_log(s: &str) -> String {
    if s.len() <= MAX_LOG {
        return s.to_string();
    }
    let mut ini = s.len() - MAX_LOG;
    while !s.is_char_boundary(ini) {
        ini += 1;
    }
    s[ini..].to_string()
}

/// Mantém só a última ocorrência de cada chave, preservando a ordem de chegada.
fn dedup<T>(v: Vec<T>, chave: impl Fn(&T) -> String) -> Vec<T> {
    let mut vistos = std::collections::HashSet::new();
    let mut r: Vec<T> = v.into_iter().rev().filter(|x| vistos.insert(chave(x))).collect();
    r.reverse();
    r
}

pub async fn ingerir(cli: &mut Client, p: &Ingest) -> Result<ResultadoIngest, ErroIngest> {
    validar(p, Utc::now()).map_err(ErroIngest::Invalido)?;
    let fluxos = dedup(p.fluxos.iter().filter(|f| !limpa(&f.slug).is_empty()).collect::<Vec<_>>(), |f| limpa(&f.slug));
    let execs = dedup(p.execucoes.iter().filter(|x| !limpa(&x.chave).is_empty()).collect::<Vec<_>>(), |x| format!("{}\u{1}{}", limpa(&x.fluxo), limpa(&x.chave)));
    let b = |err: tokio_postgres::Error| ErroIngest::Banco(crate::db::cadeia(&err));
    let tx = cli.transaction().await.map_err(b)?;

    if !fluxos.is_empty() {
        let col = |f: fn(&FluxoIn) -> &str| fluxos.iter().map(|x| limpa(f(x))).collect::<Vec<String>>();
        // Descrição ausente ou vazia vira NULL e não sobrescreve a existente.
        let desc: Vec<Option<String>> =
            fluxos.iter().map(|f| f.descricao.as_deref().map(limpa).filter(|d| !d.trim().is_empty())).collect();
        tx.execute(
            "INSERT INTO fluxos (slug, nome, projeto, agenda, comando, log_glob, descricao)
             SELECT t.slug, t.nome, t.projeto, t.agenda, t.comando, t.log_glob, COALESCE(t.descricao, '')
             FROM UNNEST($1::text[], $2::text[], $3::text[], $4::text[], $5::text[], $6::text[], $7::text[])
                  AS t(slug, nome, projeto, agenda, comando, log_glob, descricao)
             ON CONFLICT (slug) DO UPDATE SET nome=EXCLUDED.nome, projeto=EXCLUDED.projeto, agenda=EXCLUDED.agenda,
               comando=EXCLUDED.comando, log_glob=EXCLUDED.log_glob,
               descricao=COALESCE(NULLIF(EXCLUDED.descricao, ''), fluxos.descricao), atualizado_em=now()",
            &[&col(|f| &f.slug), &col(|f| &f.nome), &col(|f| &f.projeto), &col(|f| &f.agenda), &col(|f| &f.comando), &col(|f| &f.log_glob), &desc],
        )
        .await
        .map_err(b)?;
    }

    let mut gravadas = 0;
    if !execs.is_empty() {
        let col = |f: fn(&ExecIn) -> &str| execs.iter().map(|x| limpa(f(x))).collect::<Vec<String>>();
        let logs: Vec<String> = execs.iter().map(|x| trunca_log(&limpa(&x.log_final))).collect();
        let inicio: Vec<DateTime<Utc>> = execs.iter().map(|x| x.inicio).collect();
        let fim: Vec<Option<DateTime<Utc>>> = execs.iter().map(|x| x.fim).collect();
        let codigo: Vec<Option<i32>> =
            execs.iter().map(|x| x.codigo_saida.map(|c| c.clamp(i32::MIN as i64, i32::MAX as i64) as i32)).collect();
        // O JOIN com fluxos descarta execuções de fluxo desconhecido sem derrubar o lote.
        gravadas = tx
            .execute(
                "INSERT INTO execucoes (chave, fluxo, inicio, fim, status, codigo_saida, log_final, arquivo)
                 SELECT t.chave, t.fluxo, t.inicio, t.fim, t.status, t.codigo, t.log, t.arq
                 FROM UNNEST($1::text[], $2::text[], $3::timestamptz[], $4::timestamptz[], $5::text[], $6::int4[], $7::text[], $8::text[])
                      AS t(chave, fluxo, inicio, fim, status, codigo, log, arq)
                 JOIN fluxos f ON f.slug = t.fluxo
                 ON CONFLICT (fluxo, chave) DO UPDATE SET inicio=EXCLUDED.inicio, fim=EXCLUDED.fim, status=EXCLUDED.status,
                   codigo_saida=EXCLUDED.codigo_saida, log_final=EXCLUDED.log_final, arquivo=EXCLUDED.arquivo
                 WHERE execucoes.fluxo = EXCLUDED.fluxo
                   AND NOT (EXCLUDED.status = 'rodando' AND execucoes.status <> 'rodando')",
                &[&col(|x| &x.chave), &col(|x| &x.fluxo), &inicio, &fim, &col(|x| &x.status), &codigo, &logs, &col(|x| &x.arquivo)],
            )
            .await
            .map_err(b)? as usize;
    }

    let mut bat = 0;
    if !p.batimentos.is_empty() {
        let f: Vec<String> = p.batimentos.iter().map(|x| limpa(&x.fluxo)).collect();
        let v: Vec<DateTime<Utc>> = p.batimentos.iter().map(|x| x.visto_em).collect();
        bat = tx
            .execute(
                "UPDATE fluxos SET ultimo_batimento = GREATEST(COALESCE(ultimo_batimento, t.v), t.v)
                 FROM (SELECT fluxo, max(v) AS v FROM UNNEST($1::text[], $2::timestamptz[]) AS u(fluxo, v) GROUP BY fluxo) t
                 WHERE fluxos.slug = t.fluxo",
                &[&f, &v],
            )
            .await
            .map_err(b)? as usize;
    }
    tx.commit().await.map_err(b)?;
    Ok(ResultadoIngest { fluxos: fluxos.len(), execucoes: gravadas, batimentos: bat, ignoradas: execs.len() - gravadas })
}

// ---------- agente ----------

pub struct ComandoAgente {
    pub id: i64,
    pub fluxo: String,
    pub acao: String,
    pub criado_em: DateTime<Utc>,
    pub expira_em: DateTime<Utc>,
}

pub async fn estado_agente(cli: &Client) -> Res<(Vec<String>, Vec<ComandoAgente>)> {
    let pausados = cli
        .query("SELECT slug FROM fluxos WHERE pausado ORDER BY slug", &[])
        .await
        .map_err(e)?
        .iter()
        .map(|r| r.get::<_, String>(0))
        .collect();
    let comandos = cli
        .query("SELECT id, fluxo, acao, criado_em, expira_em FROM comandos WHERE entregue_em IS NULL AND expira_em > now() ORDER BY id", &[])
        .await
        .map_err(e)?
        .iter()
        .map(|r| ComandoAgente { id: r.get(0), fluxo: r.get(1), acao: r.get(2), criado_em: r.get(3), expira_em: r.get(4) })
        .collect();
    Ok((pausados, comandos))
}

/// Marca entregue (só se ainda pendente; reconfirmar não altera). `false` se o id não existe.
pub async fn confirmar(cli: &Client, id: i64, ok: bool, detalhe: &str) -> Res<bool> {
    let detalhe = limpa(detalhe);
    let n = cli
        .execute(
            "UPDATE comandos SET entregue_em=now(), ok=$2, detalhe=$3 WHERE id=$1 AND entregue_em IS NULL",
            &[&id, &ok, &detalhe],
        )
        .await
        .map_err(e)?;
    if n > 0 {
        return Ok(true);
    }
    Ok(cli.query_opt("SELECT 1 FROM comandos WHERE id=$1", &[&id]).await.map_err(e)?.is_some())
}

// ---------- painel: ações ----------

pub async fn definir_pausa(cli: &Client, slug: &str, pausado: bool) -> Res<bool> {
    Ok(cli.execute("UPDATE fluxos SET pausado=$2, atualizado_em=now() WHERE slug=$1", &[&slug, &pausado]).await.map_err(e)? > 0)
}

pub async fn salvar_notas(cli: &Client, slug: &str, notas: &str) -> Res<bool> {
    Ok(cli.execute("UPDATE fluxos SET notas=$2, atualizado_em=now() WHERE slug=$1", &[&slug, &notas]).await.map_err(e)? > 0)
}

pub enum Rodar {
    Criado,
    JaPendente,
    SemFluxo,
}

pub async fn rodar_agora(cli: &Client, slug: &str) -> Res<Rodar> {
    if cli.query_opt("SELECT 1 FROM fluxos WHERE slug=$1", &[&slug]).await.map_err(e)?.is_none() {
        return Ok(Rodar::SemFluxo);
    }
    // Pedido vencido e nunca entregue não pode travar um novo (o índice único cobre só os pendentes).
    expirar_comandos(cli, Some(slug)).await?;
    // O índice único parcial (um pendente por fluxo e ação) torna a recusa atômica.
    let n = cli
        .execute("INSERT INTO comandos (fluxo, acao) VALUES ($1, 'rodar_agora') ON CONFLICT DO NOTHING", &[&slug])
        .await
        .map_err(e)?;
    Ok(if n > 0 { Rodar::Criado } else { Rodar::JaPendente })
}

/// Encerra como "expirado" os comandos pendentes vencidos (de um fluxo, ou de todos).
pub async fn expirar_comandos(cli: &Client, slug: Option<&str>) -> Res<u64> {
    cli.execute(
        "UPDATE comandos SET entregue_em=now(), ok=false, detalhe='expirado sem ser entregue'
         WHERE entregue_em IS NULL AND expira_em <= now() AND ($1::text IS NULL OR fluxo=$1)",
        &[&slug],
    )
    .await
    .map_err(e)
}

// ---------- painel: leitura ----------

pub struct Fluxo {
    pub slug: String,
    pub nome: String,
    pub descricao: String,
    pub projeto: String,
    pub agenda: String,
    pub comando: String,
    pub log_glob: String,
    pub pausado: bool,
    pub notas: String,
    pub ultimo_batimento: Option<DateTime<Utc>>,
    pub criado_em: DateTime<Utc>,
}

fn fluxo_de(r: &Row) -> Fluxo {
    Fluxo {
        slug: r.get("slug"),
        nome: r.get("nome"),
        descricao: r.get("descricao"),
        projeto: r.get("projeto"),
        agenda: r.get("agenda"),
        comando: r.get("comando"),
        log_glob: r.get("log_glob"),
        pausado: r.get("pausado"),
        notas: r.get("notas"),
        ultimo_batimento: r.get("ultimo_batimento"),
        criado_em: r.get("criado_em"),
    }
}

pub async fn fluxo(cli: &Client, slug: &str) -> Res<Option<Fluxo>> {
    Ok(cli.query_opt("SELECT slug, nome, descricao, projeto, agenda, comando, log_glob, pausado, notas, ultimo_batimento, criado_em FROM fluxos WHERE slug=$1", &[&slug]).await.map_err(e)?.as_ref().map(fluxo_de))
}

pub struct ResumoFluxo {
    pub fluxo: Fluxo,
    pub ultimo_status: Option<String>,
    pub ultimo_inicio: Option<DateTime<Utc>>,
    pub ultima_duracao: Option<f64>,
    pub ultimo_id: Option<i64>,
    /// Últimas 14 execuções (id, status), da mais antiga para a mais nova.
    pub faixa: Vec<(i64, String)>,
    /// Duração p90 (s) das execuções dos últimos 30 dias.
    pub p90: Option<f64>,
}

impl ResumoFluxo {
    /// Rodando há mais que o dobro do p90 (mínimo 10 min); sem histórico, mais de 3 h.
    pub fn rodando_alem_do_normal(&self, agora: DateTime<Utc>) -> bool {
        if self.ultimo_status.as_deref() != Some("rodando") {
            return false;
        }
        let Some(ini) = self.ultimo_inicio else { return false };
        let limite = self.p90.map_or(3.0 * 3600.0, |p| (p * 2.0).max(600.0));
        (agora - ini).num_seconds() as f64 > limite
    }

    pub fn ultima_atividade(&self) -> Option<DateTime<Utc>> {
        match (self.ultimo_inicio, self.fluxo.ultimo_batimento) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        }
    }
}

pub async fn resumos(cli: &Client) -> Res<Vec<ResumoFluxo>> {
    let rs = cli
        .query(
            "SELECT f.slug, f.nome, f.descricao, f.projeto, f.agenda, f.comando, f.log_glob, f.pausado, f.notas, f.ultimo_batimento, f.criado_em, u.id AS ultimo_id, u.status AS ultimo_status, u.inicio AS ultimo_inicio,
                    EXTRACT(EPOCH FROM (u.fim - u.inicio))::float8 AS ultima_duracao
             FROM fluxos f
             LEFT JOIN LATERAL (SELECT x.id, x.status, x.inicio, x.fim FROM execucoes x WHERE x.fluxo=f.slug ORDER BY inicio DESC LIMIT 1) u ON true
             ORDER BY f.projeto, f.slug",
            &[],
        )
        .await
        .map_err(e)?;
    // Índice (fluxo, inicio DESC): cada fluxo lê só as suas 14 últimas, sem varrer a tabela inteira.
    let faixas = cli
        .query(
            "SELECT f.slug, u.status, u.id
             FROM fluxos f
             CROSS JOIN LATERAL (SELECT x.id, x.status, x.inicio FROM execucoes x WHERE x.fluxo = f.slug ORDER BY x.inicio DESC LIMIT 14) u
             ORDER BY f.slug, u.inicio",
            &[],
        )
        .await
        .map_err(e)?;
    let mut mapa: HashMap<String, Vec<(i64, String)>> = HashMap::new();
    for r in &faixas {
        mapa.entry(r.get(0)).or_default().push((r.get(2), r.get(1)));
    }
    let p90s: HashMap<String, f64> = cli
        .query(
            "SELECT fluxo, percentile_cont(0.9) WITHIN GROUP (ORDER BY EXTRACT(EPOCH FROM (fim - inicio)))::float8
             FROM execucoes WHERE fim IS NOT NULL AND status IN ('sucesso','falha') AND inicio > now() - interval '30 days'
             GROUP BY fluxo",
            &[],
        )
        .await
        .map_err(e)?
        .iter()
        .map(|r| (r.get(0), r.get(1)))
        .collect();
    Ok(rs
        .iter()
        .map(|r| {
            let f = fluxo_de(r);
            let faixa = mapa.remove(&f.slug).unwrap_or_default();
            ResumoFluxo {
                p90: p90s.get(&f.slug).copied(),
                ultimo_status: r.get("ultimo_status"),
                ultimo_inicio: r.get("ultimo_inicio"),
                ultima_duracao: r.get("ultima_duracao"),
                ultimo_id: r.get("ultimo_id"),
                fluxo: f,
                faixa,
            }
        })
        .collect())
}

pub struct Kpis {
    pub execucoes_24h: i64,
    pub falhas_24h: i64,
    pub taxa_7d: Option<f64>,
}

pub async fn kpis(cli: &Client) -> Res<Kpis> {
    let r = cli
        .query_one(
            "SELECT count(*) FILTER (WHERE inicio > now() - interval '24 hours'),
                    count(*) FILTER (WHERE inicio > now() - interval '24 hours' AND status='falha'),
                    count(*) FILTER (WHERE inicio > now() - interval '7 days' AND status='sucesso'),
                    count(*) FILTER (WHERE inicio > now() - interval '7 days' AND status IN ('sucesso','falha'))
             FROM execucoes",
            &[],
        )
        .await
        .map_err(e)?;
    let (s, t): (i64, i64) = (r.get(2), r.get(3));
    Ok(Kpis { execucoes_24h: r.get(0), falhas_24h: r.get(1), taxa_7d: (t > 0).then(|| s as f64 * 100.0 / t as f64) })
}

/// Números de 30 dias de um fluxo.
pub struct Numeros30d {
    pub sucesso: i64,
    pub falha: i64,
    pub mediana: Option<f64>,
    pub p90: Option<f64>,
    /// Última falha (id, início).
    pub ultima_falha: Option<(i64, DateTime<Utc>)>,
}

impl Numeros30d {
    pub fn taxa(&self) -> Option<f64> {
        let t = self.sucesso + self.falha;
        (t > 0).then(|| self.sucesso as f64 * 100.0 / t as f64)
    }
}

pub async fn numeros_30d(cli: &Client, slug: &str) -> Res<Numeros30d> {
    let r = cli
        .query_one(
            "SELECT count(*) FILTER (WHERE status='sucesso'), count(*) FILTER (WHERE status='falha'),
                    (percentile_cont(0.5) WITHIN GROUP (ORDER BY EXTRACT(EPOCH FROM (fim - inicio)))
                      FILTER (WHERE fim IS NOT NULL AND status IN ('sucesso','falha')))::float8,
                    (percentile_cont(0.9) WITHIN GROUP (ORDER BY EXTRACT(EPOCH FROM (fim - inicio)))
                      FILTER (WHERE fim IS NOT NULL AND status IN ('sucesso','falha')))::float8
             FROM execucoes WHERE fluxo=$1 AND inicio > now() - interval '30 days'",
            &[&slug],
        )
        .await
        .map_err(e)?;
    let falha = cli
        .query_opt("SELECT id, inicio FROM execucoes WHERE fluxo=$1 AND status='falha' ORDER BY inicio DESC LIMIT 1", &[&slug])
        .await
        .map_err(e)?
        .map(|r| (r.get(0), r.get(1)));
    Ok(Numeros30d { sucesso: r.get(0), falha: r.get(1), mediana: r.get(2), p90: r.get(3), ultima_falha: falha })
}

pub struct ExecLinha {
    pub id: i64,
    pub inicio: DateTime<Utc>,
    pub fim: Option<DateTime<Utc>>,
    pub status: String,
    pub codigo_saida: Option<i32>,
    pub duracao: Option<f64>,
}

fn exec_linha(r: &Row) -> ExecLinha {
    ExecLinha {
        id: r.get("id"),
        inicio: r.get("inicio"),
        fim: r.get("fim"),
        status: r.get("status"),
        codigo_saida: r.get("codigo_saida"),
        duracao: r.get("duracao"),
    }
}

const COLS_LINHA: &str = "id, inicio, fim, status, codigo_saida, EXTRACT(EPOCH FROM (fim - inicio))::float8 AS duracao";

pub const POR_PAGINA: i64 = 50;
/// Teto do número da página (evita OFFSET absurdo).
pub const MAX_PAGINA: i64 = 100_000;

/// Execuções do fluxo, mais recentes primeiro; devolve também o total.
pub async fn execucoes_do_fluxo(cli: &Client, slug: &str, pagina: i64) -> Res<(Vec<ExecLinha>, i64)> {
    let off = (pagina.clamp(1, MAX_PAGINA) - 1).saturating_mul(POR_PAGINA);
    let rs = cli
        .query(
            &format!("SELECT {COLS_LINHA} FROM execucoes WHERE fluxo=$1 ORDER BY inicio DESC LIMIT $2 OFFSET $3"),
            &[&slug, &POR_PAGINA, &off],
        )
        .await
        .map_err(e)?;
    let total: i64 = cli.query_one("SELECT count(*) FROM execucoes WHERE fluxo=$1", &[&slug]).await.map_err(e)?.get(0);
    Ok((rs.iter().map(exec_linha).collect(), total))
}

/// Últimas 30 execuções em ordem cronológica (para o gráfico de duração).
pub async fn ultimas_30(cli: &Client, slug: &str) -> Res<Vec<ExecLinha>> {
    let mut v: Vec<ExecLinha> = cli
        .query(
            &format!("SELECT {COLS_LINHA} FROM execucoes WHERE fluxo=$1 ORDER BY inicio DESC LIMIT 30"),
            &[&slug],
        )
        .await
        .map_err(e)?
        .iter()
        .map(exec_linha)
        .collect();
    v.reverse();
    Ok(v)
}

pub struct ExecDetalhe {
    pub id: i64,
    pub chave: String,
    pub fluxo: String,
    pub fluxo_nome: String,
    pub inicio: DateTime<Utc>,
    pub fim: Option<DateTime<Utc>>,
    pub status: String,
    pub codigo_saida: Option<i32>,
    pub duracao: Option<f64>,
    pub log_final: String,
    pub arquivo: String,
}

pub async fn execucao(cli: &Client, id: i64) -> Res<Option<ExecDetalhe>> {
    Ok(cli
        .query_opt(
            "SELECT x.id, x.chave, x.fluxo, f.nome AS fluxo_nome, x.inicio, x.fim, x.status, x.codigo_saida,
                    EXTRACT(EPOCH FROM (x.fim - x.inicio))::float8 AS duracao, x.log_final, x.arquivo
             FROM execucoes x JOIN fluxos f ON f.slug=x.fluxo WHERE x.id=$1",
            &[&id],
        )
        .await
        .map_err(e)?
        .map(|r| ExecDetalhe {
            id: r.get("id"),
            chave: r.get("chave"),
            fluxo: r.get("fluxo"),
            fluxo_nome: r.get("fluxo_nome"),
            inicio: r.get("inicio"),
            fim: r.get("fim"),
            status: r.get("status"),
            codigo_saida: r.get("codigo_saida"),
            duracao: r.get("duracao"),
            log_final: r.get("log_final"),
            arquivo: r.get("arquivo"),
        }))
}

pub struct ComandoLinha {
    pub id: i64,
    pub fluxo: String,
    pub acao: String,
    pub criado_em: DateTime<Utc>,
    pub entregue_em: Option<DateTime<Utc>>,
    pub ok: Option<bool>,
    pub detalhe: Option<String>,
    pub criado_por: String,
}

pub async fn comandos(cli: &Client) -> Res<Vec<ComandoLinha>> {
    Ok(cli
        .query("SELECT id, fluxo, acao, criado_em, entregue_em, ok, detalhe, criado_por FROM comandos ORDER BY id DESC LIMIT 200", &[])
        .await
        .map_err(e)?
        .iter()
        .map(|r| ComandoLinha {
            id: r.get("id"),
            fluxo: r.get("fluxo"),
            acao: r.get("acao"),
            criado_em: r.get("criado_em"),
            entregue_em: r.get("entregue_em"),
            ok: r.get("ok"),
            detalhe: r.get("detalhe"),
            criado_por: r.get("criado_por"),
        })
        .collect())
}

pub async fn comando_pendente(cli: &Client, slug: &str) -> Res<bool> {
    Ok(cli
        .query_opt("SELECT 1 FROM comandos WHERE fluxo=$1 AND acao='rodar_agora' AND entregue_em IS NULL AND expira_em > now()", &[&slug])
        .await
        .map_err(e)?
        .is_some())
}

// ---------- séries (30 dias, dias em São Paulo) ----------

/// Últimos 30 dias (hoje incluído), do mais antigo ao mais novo.
pub fn ultimos_30_dias(agora: DateTime<Utc>) -> Vec<NaiveDate> {
    let hoje = agora.with_timezone(&Sao_Paulo).date_naive();
    (0..30).rev().map(|i| hoje - Duration::days(i)).collect()
}

const DIA_SP: &str = "(inicio AT TIME ZONE 'America/Sao_Paulo')::date";

/// Contagens por dia e status; `slug` opcional restringe a um fluxo.
pub async fn por_dia(cli: &Client, slug: Option<&str>) -> Res<HashMap<(NaiveDate, String), i64>> {
    let rs = cli
        .query(
            &format!(
                "SELECT {DIA_SP} AS dia, status, count(*) FROM execucoes
                 WHERE inicio > now() - interval '31 days' AND ($1::text IS NULL OR fluxo=$1)
                 GROUP BY 1, 2"
            ),
            &[&slug],
        )
        .await
        .map_err(e)?;
    Ok(rs.iter().map(|r| ((r.get(0), r.get(1)), r.get(2))).collect())
}

pub struct TaxaProjeto {
    pub projeto: String,
    pub sucesso: i64,
    pub falha: i64,
}

pub async fn taxa_por_projeto(cli: &Client) -> Res<Vec<TaxaProjeto>> {
    Ok(cli
        .query(
            "SELECT f.projeto, count(*) FILTER (WHERE x.status='sucesso'), count(*) FILTER (WHERE x.status='falha')
             FROM execucoes x JOIN fluxos f ON f.slug=x.fluxo
             WHERE x.inicio > now() - interval '30 days' GROUP BY f.projeto ORDER BY f.projeto",
            &[],
        )
        .await
        .map_err(e)?
        .iter()
        .map(|r| TaxaProjeto { projeto: r.get(0), sucesso: r.get(1), falha: r.get(2) })
        .collect())
}

pub async fn ranking_falhas(cli: &Client) -> Res<Vec<(String, i64)>> {
    Ok(cli
        .query(
            "SELECT COALESCE(f.nome, e.fluxo), count(*) AS n FROM execucoes e LEFT JOIN fluxos f ON f.slug = e.fluxo
             WHERE e.status='falha' AND e.inicio > now() - interval '30 days'
             GROUP BY e.fluxo, f.nome ORDER BY n DESC, e.fluxo LIMIT 15",
            &[],
        )
        .await
        .map_err(e)?
        .iter()
        .map(|r| (r.get(0), r.get(1)))
        .collect())
}

pub async fn duracao_media(cli: &Client) -> Res<Vec<(String, f64)>> {
    Ok(cli
        .query(
            "SELECT COALESCE(f.nome, e.fluxo), avg(EXTRACT(EPOCH FROM (e.fim - e.inicio)))::float8 AS media
             FROM execucoes e LEFT JOIN fluxos f ON f.slug = e.fluxo
             WHERE e.fim IS NOT NULL AND e.inicio > now() - interval '30 days' GROUP BY e.fluxo, f.nome ORDER BY media DESC LIMIT 20",
            &[],
        )
        .await
        .map_err(e)?
        .iter()
        .map(|r| (r.get(0), r.get(1)))
        .collect())
}

/// Falhas por dia da semana (0 = domingo) e hora em São Paulo, 30 dias.
pub async fn calor_falhas(cli: &Client) -> Res<[[i64; 24]; 7]> {
    let rs = cli
        .query(
            "SELECT EXTRACT(DOW FROM inicio AT TIME ZONE 'America/Sao_Paulo')::int,
                    EXTRACT(HOUR FROM inicio AT TIME ZONE 'America/Sao_Paulo')::int, count(*)
             FROM execucoes WHERE status='falha' AND inicio > now() - interval '30 days' GROUP BY 1, 2",
            &[],
        )
        .await
        .map_err(e)?;
    let mut m = [[0i64; 24]; 7];
    for r in &rs {
        let (d, h, n): (i32, i32, i64) = (r.get(0), r.get(1), r.get(2));
        if (0..7).contains(&d) && (0..24).contains(&h) {
            m[d as usize][h as usize] = n;
        }
    }
    Ok(m)
}

// ---------- sessões e tentativas de login ----------

/// Cria a sessão e devolve o id opaco (128 bits de `gen_random_uuid`, duas vezes).
pub async fn criar_sessao(cli: &Client, validade_s: i64) -> Res<String> {
    let r = cli
        .query_one(
            "INSERT INTO sessoes (id, expira_em)
             VALUES (replace(gen_random_uuid()::text || gen_random_uuid()::text, '-', ''), now() + make_interval(secs => $1))
             RETURNING id",
            &[&(validade_s as f64)],
        )
        .await
        .map_err(e)?;
    // Sessões vencidas há mais de um dia saem junto (barato, tem índice).
    cli.execute("DELETE FROM sessoes WHERE expira_em < now() - interval '1 day'", &[]).await.map_err(e)?;
    Ok(r.get(0))
}

/// Sessão existente, não revogada e não vencida.
pub async fn sessao_valida(cli: &Client, id: &str) -> Res<bool> {
    Ok(cli
        .query_opt("SELECT 1 FROM sessoes WHERE id=$1 AND revogada_em IS NULL AND expira_em > now()", &[&id])
        .await
        .map_err(e)?
        .is_some())
}

pub async fn revogar_sessao(cli: &Client, id: &str) -> Res<()> {
    cli.execute("UPDATE sessoes SET revogada_em=now() WHERE id=$1 AND revogada_em IS NULL", &[&id]).await.map_err(e)?;
    Ok(())
}

/// Tentativas de login por IP: 10 falhas em 15 minutos bloqueiam.
pub const LOGIN_MAX_FALHAS: i64 = 10;
pub const LOGIN_JANELA_MIN: i64 = 15;

pub async fn login_bloqueado(cli: &Client, ip: &str) -> Res<bool> {
    let n: i64 = cli
        .query_one(
            "SELECT count(*) FROM login_tentativas WHERE ip=$1 AND em > now() - make_interval(mins => $2)",
            &[&ip, &(LOGIN_JANELA_MIN as i32)],
        )
        .await
        .map_err(e)?
        .get(0);
    Ok(n >= LOGIN_MAX_FALHAS)
}

pub async fn registrar_falha_login(cli: &Client, ip: &str) -> Res<()> {
    cli.execute("INSERT INTO login_tentativas (ip) VALUES ($1)", &[&ip]).await.map_err(e)?;
    cli.execute("DELETE FROM login_tentativas WHERE em < now() - interval '1 day'", &[]).await.map_err(e)?;
    Ok(())
}

// ---------- retenção ----------

/// Apaga execuções com mais de `dias` dias (por `inicio`). Devolve quantas.
pub async fn apagar_execucoes_antigas(cli: &Client, dias: i64) -> Res<u64> {
    cli.execute("DELETE FROM execucoes WHERE inicio < now() - make_interval(days => $1)", &[&(dias.clamp(1, 36_500) as i32)])
        .await
        .map_err(e)
}
