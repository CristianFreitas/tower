//! Consultas e gravações. Todas recebem um cliente já obtido do pool.

use chrono::{DateTime, Duration, NaiveDate, Utc};
use chrono_tz::America::Sao_Paulo;
use serde::Deserialize;
use std::collections::HashMap;
use tokio_postgres::{Client, Row};

pub type Res<T> = Result<T, String>;

/// Organização (id) em que toda consulta de dados acontece. Nenhuma função daqui roda sem ela.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Org(pub i64);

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
    #[serde(default)]
    pub mudancas: Vec<MudancaIn>,
}

/// Commit recente do diretório de um fluxo (`git log`), sem autor nem e-mail.
#[derive(Deserialize)]
pub struct MudancaIn {
    pub projeto: String,
    pub sha: String,
    pub em: DateTime<Utc>,
    #[serde(default)]
    pub mensagem: String,
}

pub const MAX_MENSAGEM: usize = 120;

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
    /// Canário de resultado: regex que o log final de uma execução de sucesso precisa ter (até 200 caracteres).
    #[serde(default)]
    pub canario: Option<String>,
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
    /// Custo de IA da execução em dólares, quando o fluxo informa (`TOWER_CUSTO_USD` no log).
    #[serde(default)]
    pub custo_usd: Option<f64>,
    /// Tokens da execução, quando o fluxo informa (`TOWER_TOKENS` no log).
    #[serde(default)]
    pub tokens: Option<i64>,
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
    pub mudancas: usize,
    pub ignoradas: usize,
}

/// Postgres recusa NUL em texto.
pub fn limpa(s: &str) -> String {
    s.replace('\0', "")
}

pub const MAX_ITENS: usize = 500;
pub const MAX_TEXTO: usize = 128;
pub const MAX_LOG: usize = 64 * 1024;
/// Teto compartilhado com o agente local (`agente/src/parse.rs`) e o CONTRATO.md.
pub const MAX_CUSTO_USD: f64 = 1_000_000.0;
pub const MAX_TOKENS: i64 = 1_000_000_000_000;
/// Relógio do agente pode adiantar um pouco; mais que isso é dado errado.
const TOLERANCIA_FUTURO_MIN: i64 = 5;

/// Slug: minúsculas, dígitos e hífen, até 128 caracteres.
pub fn slug_valido(s: &str) -> bool {
    !s.is_empty() && s.chars().count() <= MAX_TEXTO && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Regras do ingest que não dependem do banco. `Err` vira 400 com o motivo.
pub fn validar(p: &Ingest, agora: DateTime<Utc>) -> Result<(), String> {
    let total = p.fluxos.len() + p.execucoes.len() + p.batimentos.len() + p.mudancas.len();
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
        if let Some(c) = &f.canario {
            crate::canario::validar(&limpa(c)).map_err(|m| format!("canário do fluxo {slug}: {m}"))?;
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
    for m in &p.mudancas {
        let projeto = limpa(&m.projeto);
        if projeto.is_empty() || projeto.chars().count() > MAX_TEXTO {
            return Err(format!("mudança: projeto vazio ou acima de {MAX_TEXTO} caracteres"));
        }
        if !(7..=40).contains(&m.sha.len()) || !m.sha.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!("mudança de {projeto}: sha inválido (hexadecimal de 7 a 40 caracteres)"));
        }
        if limpa(&m.mensagem).chars().count() > MAX_MENSAGEM {
            return Err(format!("mudança {}: mensagem passa de {MAX_MENSAGEM} caracteres", m.sha));
        }
        if m.em > limite {
            return Err(format!("mudança {}: em no futuro ({})", m.sha, m.em.to_rfc3339()));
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

/// Dedup das execuções do lote por (fluxo, chave): vale a última, mas um "rodando" nunca rebaixa um estado final do mesmo lote.
fn dedup_execs<'a>(v: Vec<&'a ExecIn>) -> Vec<&'a ExecIn> {
    let mut ordem: Vec<String> = Vec::new();
    let mut mapa: HashMap<String, &'a ExecIn> = HashMap::new();
    for x in v {
        let k = format!("{}\u{1}{}", limpa(&x.fluxo), limpa(&x.chave));
        match mapa.get(&k) {
            Some(atual) if x.status == "rodando" && atual.status != "rodando" => {}
            Some(_) => {
                mapa.insert(k, x);
            }
            None => {
                ordem.push(k.clone());
                mapa.insert(k, x);
            }
        }
    }
    ordem.into_iter().filter_map(|k| mapa.remove(&k)).collect()
}

pub async fn ingerir(cli: &mut Client, org: Org, p: &Ingest) -> Result<ResultadoIngest, ErroIngest> {
    validar(p, Utc::now()).map_err(ErroIngest::Invalido)?;
    let fluxos = dedup(p.fluxos.iter().filter(|f| !limpa(&f.slug).is_empty()).collect::<Vec<_>>(), |f| limpa(&f.slug));
    let execs = dedup_execs(p.execucoes.iter().filter(|x| !limpa(&x.chave).is_empty()).collect::<Vec<_>>());
    let b = |err: tokio_postgres::Error| ErroIngest::Banco(crate::db::cadeia(&err));
    let tx = cli.transaction().await.map_err(b)?;

    if !fluxos.is_empty() {
        let col = |f: fn(&FluxoIn) -> &str| fluxos.iter().map(|x| limpa(f(x))).collect::<Vec<String>>();
        // Descrição ausente ou vazia vira NULL e não sobrescreve a existente.
        let desc: Vec<Option<String>> =
            fluxos.iter().map(|f| f.descricao.as_deref().map(limpa).filter(|d| !d.trim().is_empty())).collect();
        tx.execute(
            "INSERT INTO fluxos (org_id, slug, nome, projeto, agenda, comando, log_glob, descricao)
             SELECT $8::bigint, t.slug, t.nome, t.projeto, t.agenda, t.comando, t.log_glob, COALESCE(t.descricao, '')
             FROM UNNEST($1::text[], $2::text[], $3::text[], $4::text[], $5::text[], $6::text[], $7::text[])
                  AS t(slug, nome, projeto, agenda, comando, log_glob, descricao)
             ON CONFLICT (org_id, slug) DO UPDATE SET nome=EXCLUDED.nome, projeto=EXCLUDED.projeto, agenda=EXCLUDED.agenda,
               comando=EXCLUDED.comando, log_glob=EXCLUDED.log_glob,
               descricao=COALESCE(NULLIF(EXCLUDED.descricao, ''), fluxos.descricao), atualizado_em=now()",
            &[&col(|f| &f.slug), &col(|f| &f.nome), &col(|f| &f.projeto), &col(|f| &f.agenda), &col(|f| &f.comando), &col(|f| &f.log_glob), &desc, &org.0],
        )
        .await
        .map_err(b)?;
        // O canário é sempre o que o agente declara: fluxo sem o campo volta a não ter canário.
        let slugs = col(|f| &f.slug);
        let canarios: Vec<Option<String>> = fluxos.iter().map(|f| crate::canario::normalizar(f.canario.as_deref())).collect();
        tx.execute(
            "UPDATE fluxos SET canario = t.c FROM UNNEST($1::text[], $2::text[]) AS t(slug, c) WHERE fluxos.org_id = $3 AND fluxos.slug = t.slug AND fluxos.canario IS DISTINCT FROM t.c",
            &[&slugs, &canarios, &org.0],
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
        // Custo ou tokens fora da faixa: o campo vira NULL e o resto da execução (e do lote) entra.
        let custo: Vec<Option<f64>> = execs.iter().map(|x| x.custo_usd.filter(|c| c.is_finite() && (0.0..=MAX_CUSTO_USD).contains(c))).collect();
        let tokens: Vec<Option<i64>> = execs.iter().map(|x| x.tokens.filter(|t| (0..=MAX_TOKENS).contains(t))).collect();
        // O JOIN com fluxos descarta execuções de fluxo desconhecido sem derrubar o lote.
        gravadas = tx
            .execute(
                "INSERT INTO execucoes (org_id, chave, fluxo, inicio, fim, status, codigo_saida, log_final, arquivo, custo_usd, tokens)
                 SELECT $9::bigint, t.chave, t.fluxo, t.inicio, t.fim, t.status, t.codigo, t.log, t.arq, t.custo::numeric(12,4), t.tokens
                 FROM UNNEST($1::text[], $2::text[], $3::timestamptz[], $4::timestamptz[], $5::text[], $6::int4[], $7::text[], $8::text[], $10::float8[], $11::int8[])
                      AS t(chave, fluxo, inicio, fim, status, codigo, log, arq, custo, tokens)
                 JOIN fluxos f ON f.org_id = $9::bigint AND f.slug = t.fluxo
                 ON CONFLICT (org_id, fluxo, chave) DO UPDATE SET inicio=EXCLUDED.inicio, fim=EXCLUDED.fim, status=EXCLUDED.status,
                   codigo_saida=EXCLUDED.codigo_saida, log_final=EXCLUDED.log_final, arquivo=EXCLUDED.arquivo,
                   custo_usd=COALESCE(EXCLUDED.custo_usd, execucoes.custo_usd), tokens=COALESCE(EXCLUDED.tokens, execucoes.tokens)
                 WHERE execucoes.fluxo = EXCLUDED.fluxo
                   AND NOT (EXCLUDED.status = 'rodando' AND execucoes.status <> 'rodando')",
                &[&col(|x| &x.chave), &col(|x| &x.fluxo), &inicio, &fim, &col(|x| &x.status), &codigo, &logs, &col(|x| &x.arquivo), &org.0, &custo, &tokens],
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
                 WHERE fluxos.org_id = $3 AND fluxos.slug = t.fluxo",
                &[&f, &v, &org.0],
            )
            .await
            .map_err(b)? as usize;
    }
    let mut mud = 0;
    if !p.mudancas.is_empty() {
        let projeto: Vec<String> = p.mudancas.iter().map(|m| limpa(&m.projeto)).collect();
        let sha: Vec<String> = p.mudancas.iter().map(|m| m.sha.to_ascii_lowercase().chars().take(7).collect()).collect();
        let em: Vec<DateTime<Utc>> = p.mudancas.iter().map(|m| m.em).collect();
        let msg: Vec<String> = p.mudancas.iter().map(|m| crate::redigir::redigir(&limpa(&m.mensagem)).chars().take(MAX_MENSAGEM).collect()).collect();
        mud = tx
            .execute(
                "INSERT INTO mudancas (org_id, projeto, sha, em, mensagem)
                 SELECT $5::bigint, t.projeto, t.sha, t.em, t.msg FROM UNNEST($1::text[], $2::text[], $3::timestamptz[], $4::text[]) AS t(projeto, sha, em, msg)
                 ON CONFLICT (org_id, projeto, sha) DO NOTHING",
                &[&projeto, &sha, &em, &msg, &org.0],
            )
            .await
            .map_err(b)? as usize;
    }
    tx.commit().await.map_err(b)?;
    Ok(ResultadoIngest { fluxos: fluxos.len(), execucoes: gravadas, batimentos: bat, mudancas: mud, ignoradas: execs.len() - gravadas })
}

// ---------- agente ----------

pub struct ComandoAgente {
    pub id: i64,
    pub fluxo: String,
    pub acao: String,
    pub criado_em: DateTime<Utc>,
    pub expira_em: DateTime<Utc>,
}

pub async fn estado_agente(cli: &Client, org: Org) -> Res<(Vec<String>, Vec<ComandoAgente>)> {
    let pausados = cli
        .query("SELECT slug FROM fluxos WHERE org_id=$1 AND pausado ORDER BY slug", &[&org.0])
        .await
        .map_err(e)?
        .iter()
        .map(|r| r.get::<_, String>(0))
        .collect();
    let comandos = cli
        .query("SELECT id, fluxo, acao, criado_em, expira_em FROM comandos WHERE org_id=$1 AND entregue_em IS NULL AND expira_em > now() ORDER BY id", &[&org.0])
        .await
        .map_err(e)?
        .iter()
        .map(|r| ComandoAgente { id: r.get(0), fluxo: r.get(1), acao: r.get(2), criado_em: r.get(3), expira_em: r.get(4) })
        .collect();
    Ok((pausados, comandos))
}

/// Marca entregue (só se ainda pendente; reconfirmar não altera). `false` se o id não existe.
pub async fn confirmar(cli: &Client, org: Org, id: i64, ok: bool, detalhe: &str) -> Res<bool> {
    let detalhe = limpa(detalhe);
    let n = cli
        .execute(
            "UPDATE comandos SET entregue_em=now(), ok=$2, detalhe=$3 WHERE id=$1 AND org_id=$4 AND entregue_em IS NULL",
            &[&id, &ok, &detalhe, &org.0],
        )
        .await
        .map_err(e)?;
    if n > 0 {
        return Ok(true);
    }
    Ok(cli.query_opt("SELECT 1 FROM comandos WHERE id=$1 AND org_id=$2", &[&id, &org.0]).await.map_err(e)?.is_some())
}

// ---------- painel: ações ----------

pub async fn definir_pausa(cli: &Client, org: Org, slug: &str, pausado: bool) -> Res<bool> {
    Ok(cli.execute("UPDATE fluxos SET pausado=$2, atualizado_em=now() WHERE org_id=$3 AND slug=$1", &[&slug, &pausado, &org.0]).await.map_err(e)? > 0)
}

pub async fn salvar_notas(cli: &Client, org: Org, slug: &str, notas: &str) -> Res<bool> {
    Ok(cli.execute("UPDATE fluxos SET notas=$2, atualizado_em=now() WHERE org_id=$3 AND slug=$1", &[&slug, &notas, &org.0]).await.map_err(e)? > 0)
}

pub enum Rodar {
    Criado,
    JaPendente,
    SemFluxo,
}

pub async fn rodar_agora(cli: &Client, org: Org, slug: &str) -> Res<Rodar> {
    if cli.query_opt("SELECT 1 FROM fluxos WHERE org_id=$1 AND slug=$2", &[&org.0, &slug]).await.map_err(e)?.is_none() {
        return Ok(Rodar::SemFluxo);
    }
    // Pedido vencido e nunca entregue não pode travar um novo (o índice único cobre só os pendentes).
    expirar_comandos(cli, org, Some(slug)).await?;
    // O índice único parcial (um pendente por fluxo e ação) torna a recusa atômica.
    let n = cli
        .execute("INSERT INTO comandos (org_id, fluxo, acao) VALUES ($2, $1, 'rodar_agora') ON CONFLICT DO NOTHING", &[&slug, &org.0])
        .await
        .map_err(e)?;
    Ok(if n > 0 { Rodar::Criado } else { Rodar::JaPendente })
}

/// Encerra como "expirado" os comandos pendentes vencidos (de um fluxo, ou de todos).
pub async fn expirar_comandos(cli: &Client, org: Org, slug: Option<&str>) -> Res<u64> {
    cli.execute(
        "UPDATE comandos SET entregue_em=now(), ok=false, detalhe='expirado sem ser entregue'
         WHERE org_id=$2 AND entregue_em IS NULL AND expira_em <= now() AND ($1::text IS NULL OR fluxo=$1)",
        &[&slug, &org.0],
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
    /// Regex que o log de um sucesso precisa ter (0015).
    pub canario: Option<String>,
    /// Orçamento mensal de IA em US$ e em minutos de agente (0015).
    pub orcamento_usd_mes: Option<f64>,
    pub orcamento_min_mes: Option<i32>,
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
        canario: r.get("canario"),
        orcamento_usd_mes: r.get("orcamento_usd_mes"),
        orcamento_min_mes: r.get("orcamento_min_mes"),
    }
}

pub async fn fluxo(cli: &Client, org: Org, slug: &str) -> Res<Option<Fluxo>> {
    Ok(cli.query_opt("SELECT slug, nome, descricao, projeto, agenda, comando, log_glob, pausado, notas, ultimo_batimento, criado_em, canario, orcamento_usd_mes::float8 AS orcamento_usd_mes, orcamento_min_mes FROM fluxos WHERE org_id=$2 AND slug=$1", &[&slug, &org.0]).await.map_err(e)?.as_ref().map(fluxo_de))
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

/// Fluxo que o botão "Enviar evento de teste" do /conectar alimenta: fica fora da Operação, dos agentes e das contagens.
pub const FLUXO_TESTE: &str = "tower-teste";

pub async fn resumos(cli: &Client, org: Org) -> Res<Vec<ResumoFluxo>> {
    let rs = cli
        .query(
            "SELECT f.slug, f.nome, f.descricao, f.projeto, f.agenda, f.comando, f.log_glob, f.pausado, f.notas, f.ultimo_batimento, f.criado_em, f.canario, f.orcamento_usd_mes::float8 AS orcamento_usd_mes, f.orcamento_min_mes, u.id AS ultimo_id, u.status AS ultimo_status, u.inicio AS ultimo_inicio,
                    EXTRACT(EPOCH FROM (u.fim - u.inicio))::float8 AS ultima_duracao
             FROM fluxos f
             LEFT JOIN LATERAL (SELECT x.id, x.status, x.inicio, x.fim FROM execucoes x WHERE x.org_id=f.org_id AND x.fluxo=f.slug ORDER BY inicio DESC LIMIT 1) u ON true
             WHERE f.org_id=$1 AND f.slug <> 'tower-teste'
             ORDER BY f.projeto, f.slug",
            &[&org.0],
        )
        .await
        .map_err(e)?;
    // Índice (fluxo, inicio DESC): cada fluxo lê só as suas 14 últimas, sem varrer a tabela inteira.
    let faixas = cli
        .query(
            "SELECT f.slug, u.status, u.id
             FROM fluxos f
             CROSS JOIN LATERAL (SELECT x.id, x.status, x.inicio FROM execucoes x WHERE x.org_id = f.org_id AND x.fluxo = f.slug ORDER BY x.inicio DESC LIMIT 14) u
             WHERE f.org_id = $1
             ORDER BY f.slug, u.inicio",
            &[&org.0],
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
             FROM execucoes WHERE org_id=$1 AND fim IS NOT NULL AND status IN ('sucesso','falha') AND inicio > now() - interval '30 days'
             GROUP BY fluxo",
            &[&org.0],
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

pub async fn kpis(cli: &Client, org: Org) -> Res<Kpis> {
    let r = cli
        .query_one(
            "SELECT count(*) FILTER (WHERE inicio > now() - interval '24 hours'),
                    count(*) FILTER (WHERE inicio > now() - interval '24 hours' AND status='falha'),
                    count(*) FILTER (WHERE inicio > now() - interval '7 days' AND status='sucesso'),
                    count(*) FILTER (WHERE inicio > now() - interval '7 days' AND status IN ('sucesso','falha'))
             FROM execucoes WHERE org_id=$1",
            &[&org.0],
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

pub async fn numeros_30d(cli: &Client, org: Org, slug: &str) -> Res<Numeros30d> {
    let r = cli
        .query_one(
            "SELECT count(*) FILTER (WHERE status='sucesso'), count(*) FILTER (WHERE status='falha'),
                    (percentile_cont(0.5) WITHIN GROUP (ORDER BY EXTRACT(EPOCH FROM (fim - inicio)))
                      FILTER (WHERE fim IS NOT NULL AND status IN ('sucesso','falha')))::float8,
                    (percentile_cont(0.9) WITHIN GROUP (ORDER BY EXTRACT(EPOCH FROM (fim - inicio)))
                      FILTER (WHERE fim IS NOT NULL AND status IN ('sucesso','falha')))::float8
             FROM execucoes WHERE org_id=$2 AND fluxo=$1 AND inicio > now() - interval '30 days'",
            &[&slug, &org.0],
        )
        .await
        .map_err(e)?;
    let falha = cli
        .query_opt("SELECT id, inicio FROM execucoes WHERE org_id=$2 AND fluxo=$1 AND status='falha' ORDER BY inicio DESC LIMIT 1", &[&slug, &org.0])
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
pub async fn execucoes_do_fluxo(cli: &Client, org: Org, slug: &str, pagina: i64) -> Res<(Vec<ExecLinha>, i64)> {
    let off = (pagina.clamp(1, MAX_PAGINA) - 1).saturating_mul(POR_PAGINA);
    let rs = cli
        .query(
            &format!("SELECT {COLS_LINHA} FROM execucoes WHERE org_id=$4 AND fluxo=$1 ORDER BY inicio DESC LIMIT $2 OFFSET $3"),
            &[&slug, &POR_PAGINA, &off, &org.0],
        )
        .await
        .map_err(e)?;
    let total: i64 = cli.query_one("SELECT count(*) FROM execucoes WHERE org_id=$2 AND fluxo=$1", &[&slug, &org.0]).await.map_err(e)?.get(0);
    Ok((rs.iter().map(exec_linha).collect(), total))
}

/// Últimas 30 execuções em ordem cronológica (para o gráfico de duração).
pub async fn ultimas_30(cli: &Client, org: Org, slug: &str) -> Res<Vec<ExecLinha>> {
    let mut v: Vec<ExecLinha> = cli
        .query(
            &format!("SELECT {COLS_LINHA} FROM execucoes WHERE org_id=$2 AND fluxo=$1 ORDER BY inicio DESC LIMIT 30"),
            &[&slug, &org.0],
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

pub async fn execucao(cli: &Client, org: Org, id: i64) -> Res<Option<ExecDetalhe>> {
    Ok(cli
        .query_opt(
            "SELECT x.id, x.chave, x.fluxo, f.nome AS fluxo_nome, x.inicio, x.fim, x.status, x.codigo_saida,
                    EXTRACT(EPOCH FROM (x.fim - x.inicio))::float8 AS duracao, x.log_final, x.arquivo
             FROM execucoes x JOIN fluxos f ON f.org_id=x.org_id AND f.slug=x.fluxo WHERE x.id=$1 AND x.org_id=$2",
            &[&id, &org.0],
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

pub async fn comandos(cli: &Client, org: Org) -> Res<Vec<ComandoLinha>> {
    Ok(cli
        .query("SELECT id, fluxo, acao, criado_em, entregue_em, ok, detalhe, criado_por FROM comandos WHERE org_id=$1 ORDER BY id DESC LIMIT 200", &[&org.0])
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

pub async fn comando_pendente(cli: &Client, org: Org, slug: &str) -> Res<bool> {
    Ok(cli
        .query_opt("SELECT 1 FROM comandos WHERE org_id=$2 AND fluxo=$1 AND acao='rodar_agora' AND entregue_em IS NULL AND expira_em > now()", &[&slug, &org.0])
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
pub async fn por_dia(cli: &Client, org: Org, slug: Option<&str>) -> Res<HashMap<(NaiveDate, String), i64>> {
    let rs = cli
        .query(
            &format!(
                "SELECT {DIA_SP} AS dia, status, count(*) FROM execucoes
                 WHERE org_id=$2 AND inicio > now() - interval '31 days' AND ($1::text IS NULL OR fluxo=$1)
                 GROUP BY 1, 2"
            ),
            &[&slug, &org.0],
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

pub async fn taxa_por_projeto(cli: &Client, org: Org) -> Res<Vec<TaxaProjeto>> {
    Ok(cli
        .query(
            "SELECT f.projeto, count(*) FILTER (WHERE x.status='sucesso'), count(*) FILTER (WHERE x.status='falha')
             FROM execucoes x JOIN fluxos f ON f.org_id=x.org_id AND f.slug=x.fluxo
             WHERE x.org_id=$1 AND x.inicio > now() - interval '30 days' GROUP BY f.projeto ORDER BY f.projeto",
            &[&org.0],
        )
        .await
        .map_err(e)?
        .iter()
        .map(|r| TaxaProjeto { projeto: r.get(0), sucesso: r.get(1), falha: r.get(2) })
        .collect())
}

pub async fn ranking_falhas(cli: &Client, org: Org) -> Res<Vec<(String, i64)>> {
    Ok(cli
        .query(
            "SELECT COALESCE(f.nome, e.fluxo), count(*) AS n FROM execucoes e LEFT JOIN fluxos f ON f.org_id = e.org_id AND f.slug = e.fluxo
             WHERE e.org_id=$1 AND e.status='falha' AND e.inicio > now() - interval '30 days'
             GROUP BY e.fluxo, f.nome ORDER BY n DESC, e.fluxo LIMIT 15",
            &[&org.0],
        )
        .await
        .map_err(e)?
        .iter()
        .map(|r| (r.get(0), r.get(1)))
        .collect())
}

pub async fn duracao_media(cli: &Client, org: Org) -> Res<Vec<(String, f64)>> {
    Ok(cli
        .query(
            "SELECT COALESCE(f.nome, e.fluxo), avg(EXTRACT(EPOCH FROM (e.fim - e.inicio)))::float8 AS media
             FROM execucoes e LEFT JOIN fluxos f ON f.org_id = e.org_id AND f.slug = e.fluxo
             WHERE e.org_id=$1 AND e.fim IS NOT NULL AND e.inicio > now() - interval '30 days' GROUP BY e.fluxo, f.nome ORDER BY media DESC LIMIT 20",
            &[&org.0],
        )
        .await
        .map_err(e)?
        .iter()
        .map(|r| (r.get(0), r.get(1)))
        .collect())
}

/// Falhas por dia da semana (0 = domingo) e hora em São Paulo, 30 dias.
pub async fn calor_falhas(cli: &Client, org: Org) -> Res<[[i64; 24]; 7]> {
    let rs = cli
        .query(
            "SELECT EXTRACT(DOW FROM inicio AT TIME ZONE 'America/Sao_Paulo')::int,
                    EXTRACT(HOUR FROM inicio AT TIME ZONE 'America/Sao_Paulo')::int, count(*)
             FROM execucoes WHERE org_id=$1 AND status='falha' AND inicio > now() - interval '30 days' GROUP BY 1, 2",
            &[&org.0],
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

/// Papel do membro numa organização (ordem: cada um pode tudo o que o anterior pode).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Papel {
    Leitor,
    Operador,
    Dono,
}

impl Papel {
    pub fn de_texto(t: &str) -> Option<Papel> {
        match t {
            "leitor" => Some(Papel::Leitor),
            "operador" => Some(Papel::Operador),
            "dono" => Some(Papel::Dono),
            _ => None,
        }
    }
    pub fn texto(self) -> &'static str {
        match self {
            Papel::Leitor => "leitor",
            Papel::Operador => "operador",
            Papel::Dono => "dono",
        }
    }
}

/// Quem está logado no painel, na organização ativa da sessão.
pub struct SessaoInfo {
    pub usuario_id: i64,
    pub email: String,
    pub org: Org,
    pub org_nome: String,
    pub papel: Papel,
    /// Todas as organizações do usuário (id, nome), para o seletor.
    pub orgs: Vec<(i64, String)>,
    /// Organização de demonstração: o painel mostra o selo "Dados fictícios".
    pub demo: bool,
}

/// Cria a sessão do usuário na organização e devolve o id opaco (128 bits de `gen_random_uuid`, duas vezes).
pub async fn criar_sessao(cli: &Client, usuario_id: i64, org: Org, validade_s: i64) -> Res<String> {
    let r = cli
        .query_one(
            "INSERT INTO sessoes (id, expira_em, usuario_id, org_id)
             VALUES (replace(gen_random_uuid()::text || gen_random_uuid()::text, '-', ''), now() + make_interval(secs => $1), $2, $3)
             RETURNING id",
            &[&(validade_s as f64), &usuario_id, &org.0],
        )
        .await
        .map_err(e)?;
    cli.execute("UPDATE usuarios SET ultimo_login = now() WHERE id = $1", &[&usuario_id]).await.map_err(e)?;
    // Sessões vencidas há mais de um dia saem junto (barato, tem índice).
    cli.execute("DELETE FROM sessoes WHERE expira_em < now() - interval '1 day'", &[]).await.map_err(e)?;
    Ok(r.get(0))
}

/// Sessão existente, não revogada, não vencida e cujo usuário ainda é membro da organização ativa.
/// Na organização demo qualquer usuário entra, como leitor virtual (sem virar membro): nunca pode escrever.
pub async fn sessao_info(cli: &Client, id: &str) -> Res<Option<SessaoInfo>> {
    let Some(r) = cli
        .query_opt(
            "SELECT s.usuario_id, u.email, s.org_id, o.nome, m.papel, o.demo
             FROM sessoes s
             JOIN usuarios u ON u.id = s.usuario_id
             JOIN organizacoes o ON o.id = s.org_id
             LEFT JOIN membros m ON m.usuario_id = s.usuario_id AND m.org_id = s.org_id
             WHERE s.id=$1 AND s.revogada_em IS NULL AND s.expira_em > now() AND (m.usuario_id IS NOT NULL OR o.demo)",
            &[&id],
        )
        .await
        .map_err(e)?
    else {
        return Ok(None);
    };
    let usuario_id: i64 = r.get(0);
    let demo: bool = r.get(5);
    let papel: Option<String> = r.get(4);
    let papel = if demo { Papel::Leitor } else { papel.as_deref().and_then(Papel::de_texto).unwrap_or(Papel::Leitor) };
    let mut orgs: Vec<(i64, String)> = orgs_do_usuario(cli, usuario_id).await?.into_iter().map(|(i, n, _)| (i, n)).collect();
    for (i, n) in orgs_demo(cli).await? {
        if !orgs.iter().any(|(o, _)| *o == i) {
            orgs.push((i, n));
        }
    }
    Ok(Some(SessaoInfo { usuario_id, email: r.get(1), org: Org(r.get(2)), org_nome: r.get(3), papel, orgs, demo }))
}

/// Organizações de demonstração (abertas a todo usuário logado, só leitura).
pub async fn orgs_demo(cli: &Client) -> Res<Vec<(i64, String)>> {
    Ok(cli.query("SELECT id, nome FROM organizacoes WHERE demo ORDER BY id", &[]).await.map_err(e)?.iter().map(|r| (r.get(0), r.get(1))).collect())
}

/// Organizações do usuário (id, nome, papel), pela ordem de id.
pub async fn orgs_do_usuario(cli: &Client, usuario_id: i64) -> Res<Vec<(i64, String, Papel)>> {
    Ok(cli
        .query(
            "SELECT o.id, o.nome, m.papel FROM membros m JOIN organizacoes o ON o.id = m.org_id WHERE m.usuario_id=$1 ORDER BY o.id",
            &[&usuario_id],
        )
        .await
        .map_err(e)?
        .iter()
        .map(|r| (r.get(0), r.get(1), Papel::de_texto(&r.get::<_, String>(2)).unwrap_or(Papel::Leitor)))
        .collect())
}

/// Troca a organização ativa da sessão; `false` se o usuário não é membro dela.
pub async fn trocar_org_sessao(cli: &Client, sessao_id: &str, usuario_id: i64, org_id: i64) -> Res<bool> {
    Ok(cli
        .execute(
            "UPDATE sessoes SET org_id=$3 WHERE id=$1 AND usuario_id=$2 AND revogada_em IS NULL
               AND (EXISTS (SELECT 1 FROM membros WHERE usuario_id=$2 AND org_id=$3) OR EXISTS (SELECT 1 FROM organizacoes WHERE id=$3 AND demo))",
            &[&sessao_id, &usuario_id, &org_id],
        )
        .await
        .map_err(e)?
        > 0)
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

/// `usuario` é quem existe com o e-mail digitado (para o Security contar por organização); e-mail desconhecido fica sem dono.
pub async fn registrar_falha_login(cli: &Client, ip: &str, usuario: Option<i64>) -> Res<()> {
    cli.execute("INSERT INTO login_tentativas (ip, usuario_id) VALUES ($1, $2)", &[&ip, &usuario]).await.map_err(e)?;
    cli.execute("DELETE FROM login_tentativas WHERE em < now() - interval '1 day'", &[]).await.map_err(e)?;
    Ok(())
}

// ---------- retenção ----------

/// Apaga execuções com mais de `dias` dias (por `inicio`). Devolve quantas.
pub async fn apagar_execucoes_antigas(cli: &Client, org: Org, dias: i64) -> Res<u64> {
    cli.execute("DELETE FROM execucoes WHERE org_id=$2 AND inicio < now() - make_interval(days => $1)", &[&(dias.clamp(1, 36_500) as i32), &org.0])
        .await
        .map_err(e)
}

// ---------- usuários, membros e organizações ----------

pub struct Usuario {
    pub id: i64,
    pub senha_hash: String,
}

pub async fn usuario_por_email(cli: &Client, email: &str) -> Res<Option<Usuario>> {
    Ok(cli
        .query_opt("SELECT id, senha_hash FROM usuarios WHERE email=$1", &[&email])
        .await
        .map_err(e)?
        .map(|r| Usuario { id: r.get(0), senha_hash: r.get(1) }))
}

/// E-mail aceitável: sem espaço, com um `@` no meio, até 254 caracteres.
pub fn email_valido(s: &str) -> bool {
    let Some((l, d)) = s.split_once('@') else { return false };
    s.len() <= 254 && !l.is_empty() && d.contains('.') && !d.starts_with('.') && !d.ends_with('.') && !d.contains('@') && !s.chars().any(|c| c.is_whitespace() || c.is_control())
}

pub fn normalizar_email(s: &str) -> String {
    s.trim().to_lowercase()
}

/// Texto aleatório de `n` caracteres hexadecimais (a partir de `gen_random_uuid`).
pub async fn aleatorio_hex(cli: &impl tokio_postgres::GenericClient, n: usize) -> Res<String> {
    let r = cli.query_one("SELECT replace(gen_random_uuid()::text || gen_random_uuid()::text, '-', '')", &[]).await.map_err(e)?;
    Ok(r.get::<_, String>(0).chars().take(n.min(64)).collect())
}

pub struct Membro {
    pub usuario_id: i64,
    pub email: String,
    pub papel: Papel,
}

pub async fn membros(cli: &Client, org: Org) -> Res<Vec<Membro>> {
    Ok(cli
        .query(
            "SELECT m.usuario_id, u.email, m.papel FROM membros m JOIN usuarios u ON u.id = m.usuario_id WHERE m.org_id=$1 ORDER BY u.email",
            &[&org.0],
        )
        .await
        .map_err(e)?
        .iter()
        .map(|r| Membro { usuario_id: r.get(0), email: r.get(1), papel: Papel::de_texto(&r.get::<_, String>(2)).unwrap_or(Papel::Leitor) })
        .collect())
}

pub enum Convite {
    /// Usuário novo, com a senha inicial (mostrada uma única vez).
    Novo(String),
    /// Usuário que já existia: entra na organização com a senha que já tem.
    Existente,
    /// Já era membro.
    JaMembro,
}

/// Convida por e-mail: cria o usuário se faltar (senha inicial gerada, `hash` calculado por quem chama) e o torna membro.
pub async fn convidar(cli: &mut Client, org: Org, email: &str, papel: Papel, gerar_hash: impl FnOnce(&str) -> String) -> Res<(Convite, i64)> {
    let tx = cli.transaction().await.map_err(e)?;
    let (usuario_id, novo) = match tx.query_opt("SELECT id FROM usuarios WHERE email=$1", &[&email]).await.map_err(e)? {
        Some(r) => (r.get::<_, i64>(0), None),
        None => {
            let senha = aleatorio_hex(&tx, 20).await?;
            let hash = gerar_hash(&senha);
            let r = tx
                .query_opt("INSERT INTO usuarios (email, senha_hash) VALUES ($1, $2) ON CONFLICT (email) DO NOTHING RETURNING id", &[&email, &hash])
                .await
                .map_err(e)?;
            match r {
                Some(r) => (r.get(0), Some(senha)),
                None => (tx.query_one("SELECT id FROM usuarios WHERE email=$1", &[&email]).await.map_err(e)?.get(0), None),
            }
        }
    };
    let n = tx
        .execute("INSERT INTO membros (org_id, usuario_id, papel) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING", &[&org.0, &usuario_id, &papel.texto()])
        .await
        .map_err(e)?;
    tx.commit().await.map_err(e)?;
    let c = match (n, novo) {
        (0, _) => Convite::JaMembro,
        (_, Some(s)) => Convite::Novo(s),
        (_, None) => Convite::Existente,
    };
    Ok((c, usuario_id))
}

/// Resultado de mudar ou remover membro.
#[derive(Debug, PartialEq, Eq)]
pub enum MudancaMembro {
    Feito,
    NaoEncontrado,
    /// A organização ficaria sem dono.
    UltimoDono,
}

/// Serializa mudanças de dono por organização (trava de sessão, solta sempre). Cada comando depois da
/// trava lê um snapshot novo (READ COMMITTED), então a contagem de donos já vê a mudança concorrente.
async fn com_trava_donos<F, Fut>(cli: &Client, org: Org, f: F) -> Res<u64>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Res<u64>>,
{
    cli.execute("SELECT pg_advisory_lock(hashtextextended('donos:' || ($1::bigint)::text, 0))", &[&org.0]).await.map_err(e)?;
    let r = f().await;
    let solta = cli.execute("SELECT pg_advisory_unlock(hashtextextended('donos:' || ($1::bigint)::text, 0))", &[&org.0]).await.map_err(e);
    let n = r?;
    solta?;
    Ok(n)
}

pub async fn mudar_papel(cli: &Client, org: Org, usuario_id: i64, papel: Papel) -> Res<MudancaMembro> {
    let n = com_trava_donos(cli, org, || async { cli
        .execute(
            "UPDATE membros SET papel=$3 WHERE org_id=$1 AND usuario_id=$2
               AND (papel <> 'dono' OR $3 = 'dono' OR (SELECT count(*) FROM membros WHERE org_id=$1 AND papel='dono') > 1)",
            &[&org.0, &usuario_id, &papel.texto()],
        )
        .await
        .map_err(e) })
    .await?;
    resultado_membro(cli, org, usuario_id, n).await
}

pub async fn remover_membro(cli: &Client, org: Org, usuario_id: i64) -> Res<MudancaMembro> {
    let n = com_trava_donos(cli, org, || async { cli
        .execute(
            "DELETE FROM membros WHERE org_id=$1 AND usuario_id=$2
               AND (papel <> 'dono' OR (SELECT count(*) FROM membros WHERE org_id=$1 AND papel='dono') > 1)",
            &[&org.0, &usuario_id],
        )
        .await
        .map_err(e) })
    .await?;
    resultado_membro(cli, org, usuario_id, n).await
}

async fn resultado_membro(cli: &Client, org: Org, usuario_id: i64, n: u64) -> Res<MudancaMembro> {
    if n > 0 {
        return Ok(MudancaMembro::Feito);
    }
    let existe = cli.query_opt("SELECT 1 FROM membros WHERE org_id=$1 AND usuario_id=$2", &[&org.0, &usuario_id]).await.map_err(e)?.is_some();
    Ok(if existe { MudancaMembro::UltimoDono } else { MudancaMembro::NaoEncontrado })
}

pub struct OrgCriada {
    pub org: Org,
    /// Senha inicial, só quando o usuário foi criado agora.
    pub senha_inicial: Option<String>,
}

/// Cria a organização e o dono (usuário novo com senha gerada, ou existente promovido a dono dela).
pub async fn criar_org(cli: &mut Client, slug: &str, nome: &str, email: &str, gerar_hash: impl FnOnce(&str) -> String) -> Res<OrgCriada> {
    if !slug_valido(slug) {
        return Err("slug inválido (use a-z, 0-9 e hífen)".into());
    }
    if nome.trim().is_empty() {
        return Err("nome vazio".into());
    }
    let email = normalizar_email(email);
    if !email_valido(&email) {
        return Err("e-mail inválido".into());
    }
    let tx = cli.transaction().await.map_err(e)?;
    let org: i64 = tx
        .query_opt("INSERT INTO organizacoes (slug, nome) VALUES ($1, $2) ON CONFLICT (slug) DO NOTHING RETURNING id", &[&slug, &nome.trim()])
        .await
        .map_err(e)?
        .ok_or_else(|| format!("a organização {slug} já existe"))?
        .get(0);
    let (uid, senha) = match tx.query_opt("SELECT id FROM usuarios WHERE email=$1", &[&email]).await.map_err(e)? {
        Some(r) => (r.get::<_, i64>(0), None),
        None => {
            let senha = aleatorio_hex(&tx, 20).await?;
            let hash = gerar_hash(&senha);
            let id: i64 = tx.query_one("INSERT INTO usuarios (email, senha_hash) VALUES ($1, $2) RETURNING id", &[&email, &hash]).await.map_err(e)?.get(0);
            (id, Some(senha))
        }
    };
    tx.execute("INSERT INTO membros (org_id, usuario_id, papel) VALUES ($1, $2, 'dono')", &[&org, &uid]).await.map_err(e)?;
    tx.execute(
        "INSERT INTO auditoria (org_id, usuario_id, acao, alvo) VALUES ($1, $2, 'org_criar', $3)",
        &[&org, &uid, &slug],
    )
    .await
    .map_err(e)?;
    tx.commit().await.map_err(e)?;
    Ok(OrgCriada { org: Org(org), senha_inicial: senha })
}

/// Partida idempotente: sem usuário nenhum, cria o administrador como dono de `axapps`; sem token nenhum, registra o atual.
/// `gerar_hash` só roda quando falta usuário.
pub async fn bootstrap(cli: &mut Client, email: &str, senha: &str, token: &str, gerar_hash: impl FnOnce(&str) -> String) -> Res<()> {
    let tx = cli.transaction().await.map_err(e)?;
    tx.batch_execute("SELECT pg_advisory_xact_lock(7002)").await.map_err(e)?;
    let org: i64 = tx.query_one("SELECT id FROM organizacoes WHERE slug='axapps'", &[]).await.map_err(e)?.get(0);
    let usuarios: i64 = tx.query_one("SELECT count(*) FROM usuarios", &[]).await.map_err(e)?.get(0);
    if usuarios == 0 {
        let email = normalizar_email(email);
        let hash = gerar_hash(senha);
        let uid: i64 = tx.query_one("INSERT INTO usuarios (email, senha_hash) VALUES ($1, $2) RETURNING id", &[&email, &hash]).await.map_err(e)?.get(0);
        tx.execute("INSERT INTO membros (org_id, usuario_id, papel) VALUES ($1, $2, 'dono')", &[&org, &uid]).await.map_err(e)?;
    }
    let tokens: i64 = tx.query_one("SELECT count(*) FROM tokens", &[]).await.map_err(e)?.get(0);
    if tokens == 0 {
        let escopos: Vec<String> = ESCOPOS.iter().map(|x| x.to_string()).collect();
        tx.execute(
            "INSERT INTO tokens (org_id, nome, hash, escopos) VALUES ($1, 'agente (inicial)', $2, $3) ON CONFLICT (hash) DO NOTHING",
            &[&org, &crate::auth::hash_token(token), &escopos],
        )
        .await
        .map_err(e)?;
    }
    tx.commit().await.map_err(e)
}

// ---------- tokens ----------

pub const ESCOPOS: [&str; 3] = ["ingest", "leitura", "comandos"];

pub struct TokenAcesso {
    pub id: i64,
    pub org: Org,
    pub escopos: Vec<String>,
}

/// Token ativo (não revogado, não vencido) pelo hash. Atualiza `ultimo_uso` no máximo 1x por minuto.
pub async fn token_por_hash(cli: &Client, hash: &str) -> Res<Option<TokenAcesso>> {
    let Some(r) = cli
        .query_opt(
            "SELECT id, org_id, escopos FROM tokens WHERE hash=$1 AND revogado_em IS NULL AND (expira_em IS NULL OR expira_em > now())",
            &[&hash],
        )
        .await
        .map_err(e)?
    else {
        return Ok(None);
    };
    let id: i64 = r.get(0);
    cli.execute(
        "UPDATE tokens SET ultimo_uso=now() WHERE id=$1 AND (ultimo_uso IS NULL OR ultimo_uso < now() - interval '1 minute')",
        &[&id],
    )
    .await
    .map_err(e)?;
    Ok(Some(TokenAcesso { id, org: Org(r.get(1)), escopos: r.get(2) }))
}

/// Cria o token e devolve (id, valor em claro). O valor nunca mais é recuperável: só o hash fica no banco.
pub async fn criar_token(cli: &Client, org: Org, nome: &str, escopos: &[String], validade_dias: Option<i64>) -> Res<(i64, String)> {
    if escopos.is_empty() || escopos.iter().any(|x| !ESCOPOS.contains(&x.as_str())) {
        return Err("escopo inválido".into());
    }
    let valor = format!("tw_{}", aleatorio_hex(cli, 48).await?);
    let id: i64 = cli
        .query_one(
            "INSERT INTO tokens (org_id, nome, hash, escopos, expira_em)
             VALUES ($1, $2, $3, $4, CASE WHEN $5::int IS NULL THEN NULL ELSE now() + make_interval(days => $5::int) END) RETURNING id",
            &[&org.0, &limpa(nome).trim(), &crate::auth::hash_token(&valor), &escopos, &validade_dias.map(|d| d.clamp(1, 3650) as i32)],
        )
        .await
        .map_err(e)?
        .get(0);
    Ok((id, valor))
}

pub struct TokenLinha {
    pub id: i64,
    pub nome: String,
    pub escopos: Vec<String>,
    pub criado_em: DateTime<Utc>,
    pub ultimo_uso: Option<DateTime<Utc>>,
    pub revogado_em: Option<DateTime<Utc>>,
    pub expira_em: Option<DateTime<Utc>>,
}

pub async fn tokens(cli: &Client, org: Org) -> Res<Vec<TokenLinha>> {
    Ok(cli
        .query("SELECT id, nome, escopos, criado_em, ultimo_uso, revogado_em, expira_em FROM tokens WHERE org_id=$1 ORDER BY id DESC", &[&org.0])
        .await
        .map_err(e)?
        .iter()
        .map(|r| TokenLinha {
            id: r.get(0),
            nome: r.get(1),
            escopos: r.get(2),
            criado_em: r.get(3),
            ultimo_uso: r.get(4),
            revogado_em: r.get(5),
            expira_em: r.get(6),
        })
        .collect())
}

/// Revoga (só da própria organização). `false` se não existe ou já estava revogado.
pub async fn revogar_token(cli: &Client, org: Org, id: i64) -> Res<bool> {
    Ok(cli.execute("UPDATE tokens SET revogado_em=now() WHERE id=$1 AND org_id=$2 AND revogado_em IS NULL", &[&id, &org.0]).await.map_err(e)? > 0)
}

// ---------- auditoria ----------

pub async fn auditar(cli: &Client, org: Org, usuario: Option<i64>, token: Option<i64>, acao: &str, alvo: &str, detalhe: serde_json::Value) -> Res<()> {
    cli.execute(
        "INSERT INTO auditoria (org_id, usuario_id, token_id, acao, alvo, detalhe) VALUES ($1, $2, $3, $4, $5, $6)",
        &[&org.0, &usuario, &token, &acao, &limpa(alvo).chars().take(200).collect::<String>(), &detalhe],
    )
    .await
    .map_err(e)?;
    Ok(())
}

pub struct AuditLinha {
    pub em: DateTime<Utc>,
    pub quem: String,
    pub acao: String,
    pub alvo: String,
    pub detalhe: serde_json::Value,
}

/// Últimas 200 linhas da organização.
pub async fn auditoria(cli: &Client, org: Org) -> Res<Vec<AuditLinha>> {
    Ok(cli
        .query(
            "SELECT a.em, COALESCE(u.email, CASE WHEN a.token_id IS NOT NULL THEN 'token #' || a.token_id END, 'sistema'), a.acao, a.alvo, a.detalhe
             FROM auditoria a LEFT JOIN usuarios u ON u.id = a.usuario_id
             WHERE a.org_id=$1 ORDER BY a.id DESC LIMIT 200",
            &[&org.0],
        )
        .await
        .map_err(e)?
        .iter()
        .map(|r| AuditLinha { em: r.get(0), quem: r.get(1), acao: r.get(2), alvo: r.get(3), detalhe: r.get(4) })
        .collect())
}

/// Organizações reais (para a verificação agendada, que percorre todas menos as de demonstração).
pub async fn todas_orgs(cli: &Client) -> Res<Vec<Org>> {
    Ok(cli.query("SELECT id FROM organizacoes WHERE NOT demo ORDER BY id", &[]).await.map_err(e)?.iter().map(|r| Org(r.get(0))).collect())
}
