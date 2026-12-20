//! Painéis do detalhe do fluxo (canário de resultado e orçamento mensal), o POST do orçamento e a seção "Orçamento" do FinOps.

use super::*;
use crate::orcamento::{self, Nivel, PorProjeto, Uso};

fn pct(v: f64, teto: f64) -> f64 {
    if teto > 0.0 { (v / teto * 100.0).clamp(0.0, 999.0) } else { 0.0 }
}

fn nome_nivel(n: Nivel) -> (&'static str, &'static str, &'static str) {
    match n {
        Nivel::Estourou => ("falha", "falha", "Estourou"),
        Nivel::Atencao => ("parcial", "parcial", "Acima de 80% da projeção"),
        Nivel::Ok => ("sucesso", "sucesso", "Dentro do orçamento"),
        Nivel::Sem => ("pausado", "pausado", "Sem orçamento"),
    }
}

/// Barra horizontal: o preenchimento é o gasto real; a marca é a projeção do mês. Largura em % do teto (até 100).
fn barra(real: f64, proj: f64, teto: f64, n: Nivel, texto: &str) -> Markup {
    let classe = match n {
        Nivel::Estourou => "orc-b ruim",
        Nivel::Atencao => "orc-b aviso",
        _ => "orc-b",
    };
    html! {
        div class=(classe) role="img" aria-label=(texto) {
            i style=(format!("width:{:.1}%", pct(real, teto).min(100.0))) {}
            @if proj > 0.0 { em style=(format!("left:{:.1}%", pct(proj, teto).min(100.0))) title="Projeção do mês" {} }
        }
    }
}

fn usd(v: f64) -> String {
    format!("US$ {v:.2}").replace('.', ",")
}

fn minutos(v: f64) -> String {
    tempo::duracao_curta(v * 60.0)
}

/// Uma dimensão do orçamento: texto, barra e selo.
fn dimensao(nome: &str, real: f64, proj: f64, teto: f64, n: Nivel, fmt: fn(f64) -> String) -> Markup {
    let (c, f, t) = nome_nivel(n);
    let txt = format!("{nome}: {} de {} ({:.0}%), projeção do mês {}", fmt(real), fmt(teto), pct(real, teto), fmt(proj));
    html! {
        div class="orc-d" {
            div class="orc-t" { b { (nome) } (selo_estado(c, f, t)) }
            (barra(real, proj, teto, n, &txt))
            p class="mudo" { (fmt(real)) " de " (fmt(teto)) " (" (format!("{:.0}", pct(real, teto))) "%) · projeção do mês " b { (fmt(proj)) } }
        }
    }
}

/// Canário e orçamento no detalhe do fluxo.
pub(super) fn paineis(f: &dados::Fluxo, pode_editar: bool, uso: Option<&Uso>, canario: &EstadoCanario, base: &str) -> Markup {
    html! {
        h2 style="margin:22px 0 10px" { "Canário de resultado" }
        div class="painel" {
            @match f.canario.as_deref().filter(|c| !c.is_empty()) {
                None => {
                    p { "Este fluxo não declara um canário. O canário é um padrão (regex) que o log final de uma execução com sucesso precisa mostrar; sucesso sem ele vira incidente." }
                    p class="mudo" { "Para ativar, declare " code { "canario = \"enviados: [1-9]\"" } " no fluxo do " code { "agente.toml" } " (até " (crate::canario::MAX_PADRAO) " caracteres)." }
                }
                Some(c) => {
                    dl class="ficha" {
                        dt { "Padrão esperado" } dd { code { (c) } }
                        dt { "Último sucesso" } dd {
                            @match canario.ultimo {
                                Some((id, em, casa)) => {
                                    a href=(format!("/execucoes/{id}")) { "Execução #" (id) } " em " (tempo::curto(em)) " · "
                                    @if casa { (selo_estado("sucesso", "sucesso", "Tem o resultado")) } @else { (selo_estado("parcial", "parcial", "Sem o resultado")) }
                                }
                                None => { "nenhum sucesso registrado ainda" }
                            }
                        }
                        @if let Some(i) = canario.incidente { dt { "Incidente" } dd { a href=(format!("/incidentes/{i}")) { "Sucesso sem resultado, incidente #" (i) } } }
                    }
                }
            }
        }
        h2 style="margin:22px 0 10px" { "Orçamento mensal" }
        div class="painel" {
            @if let (Some(u), true) = (uso, f.orcamento_usd_mes.is_some() || f.orcamento_min_mes.is_some()) {
                @if let Some(t) = u.orc_usd { (dimensao("Custo de IA", u.usd, u.usd_proj, t, u.nivel_usd(), usd)) }
                @if let Some(t) = u.orc_min { (dimensao("Tempo de execução", u.min, u.min_proj, f64::from(t), u.nivel_min(), minutos)) }
                p class="mudo" { "O custo vem do que o fluxo informa no log (" code { "TOWER_CUSTO_USD" } "); o tempo, das execuções do mês. A projeção é linear até o fim do mês." }
            } @else {
                p class="mudo" { "Sem orçamento. Defina um teto em US$ e/ou em minutos por mês: o FinOps avisa ao chegar em 80% da projeção e ao estourar o gasto real." }
            }
            @if pode_editar {
                form method="post" action=(format!("{base}/orcamento")) class="orc-form" {
                    label { "US$ por mês" input type="text" inputmode="decimal" name="usd" value=(f.orcamento_usd_mes.map(|v| format!("{v:.2}")).unwrap_or_default()) placeholder="sem teto" autocomplete="off"; }
                    label { "Minutos por mês" input type="text" inputmode="numeric" name="min" value=(f.orcamento_min_mes.map(|v| v.to_string()).unwrap_or_default()) placeholder="sem teto" autocomplete="off"; }
                    button type="submit" { "Salvar orçamento" }
                }
                p class="mudo" { "Deixe um campo vazio para tirar aquele teto." }
            }
        }
    }
}

/// O que a página do fluxo mostra do canário.
#[derive(Default)]
pub(super) struct EstadoCanario {
    /// Último sucesso: id, início e se o log tem o padrão.
    pub ultimo: Option<(i64, DateTime<Utc>, bool)>,
    pub incidente: Option<i64>,
}

pub(super) async fn estado_canario(cli: &tokio_postgres::Client, org: Org, f: &dados::Fluxo) -> Result<EstadoCanario, String> {
    let Some(padrao) = f.canario.as_deref().filter(|c| !c.is_empty()) else { return Ok(EstadoCanario::default()) };
    let ultimo = cli
        .query_opt("SELECT id, inicio, log_final FROM execucoes WHERE org_id = $1 AND fluxo = $2 AND status = 'sucesso' ORDER BY inicio DESC, id DESC LIMIT 1", &[&org.0, &f.slug])
        .await
        .map_err(|e| crate::db::cadeia(&e))?
        .map(|r| {
            let log: String = r.get(2);
            (r.get::<_, i64>(0), r.get::<_, DateTime<Utc>>(1), crate::canario::casa(padrao, &log))
        });
    let incidente = cli
        .query_opt("SELECT id FROM incidentes WHERE org_id = $1 AND fluxo = $2 AND tipo = 'canario' AND estado = 'aberto' LIMIT 1", &[&org.0, &f.slug])
        .await
        .map_err(|e| crate::db::cadeia(&e))?
        .map(|r| r.get(0));
    Ok(EstadoCanario { ultimo, incidente })
}

pub(super) async fn uso_do_fluxo(cli: &tokio_postgres::Client, org: Org, slug: &str, agora: DateTime<Utc>) -> Result<Option<Uso>, String> {
    Ok(orcamento::uso_do_mes(cli, org, agora).await?.into_iter().find(|u| u.slug == slug))
}

#[derive(Deserialize)]
pub(super) struct OrcamentoForm {
    #[serde(default)]
    usd: String,
    #[serde(default)]
    min: String,
}

pub(super) async fn salvar_orcamento(State(st): S, p: Painel, Path(slug): Path<String>, Form(f): Form<OrcamentoForm>) -> Response {
    exigir!(p, Papel::Operador);
    let (usd, min) = match (orcamento::ler_usd(&f.usd), orcamento::ler_min(&f.min)) {
        (Ok(u), Ok(m)) => (u, m),
        (Err(m), _) | (_, Err(m)) => return pagina_erro(StatusCode::BAD_REQUEST, &m),
    };
    let cli = cli!(st);
    if !tenta!(orcamento::salvar(&cli, p.org(), &slug, usd, min).await) {
        return pagina_erro(StatusCode::NOT_FOUND, "Fluxo não encontrado.");
    }
    tenta!(dados::auditar(&cli, p.org(), Some(p.usuario()), None, "orcamento", &slug, json!({ "usd_mes": usd, "min_mes": min })).await);
    volta(&slug, "orcamento")
}

fn linha_projeto(p: &PorProjeto) -> Markup {
    let n = p.nivel();
    let (c, f, t) = nome_nivel(n);
    html! {
        div class="orc-lin" {
            div class="orc-nm" { b { (p.projeto) } span { (plural(p.fluxos, "fluxo", "fluxos")) " com orçamento" } }
            div class="orc-bs" {
                @if p.orc_usd > 0.0 { div { span { "Custo de IA" } (barra(p.usd, p.usd_proj, p.orc_usd, nivel_de(p.usd, p.usd_proj, p.orc_usd), "custo de IA do projeto")) small { (usd(p.usd)) " de " (usd(p.orc_usd)) " · proj. " (usd(p.usd_proj)) } } }
                @if p.orc_min > 0.0 { div { span { "Tempo" } (barra(p.min, p.min_proj, p.orc_min, nivel_de(p.min, p.min_proj, p.orc_min), "tempo de execução do projeto")) small { (minutos(p.min)) " de " (minutos(p.orc_min)) " · proj. " (minutos(p.min_proj)) } } }
            }
            div class="orc-st" { (selo_estado(c, f, t)) }
        }
    }
}

fn nivel_de(real: f64, proj: f64, teto: f64) -> Nivel {
    orcamento::nivel(real, proj, Some(teto))
}

fn linha_fluxo(u: &Uso) -> Markup {
    let (c, f, t) = nome_nivel(u.nivel());
    html! {
        div class="orc-lin" {
            div class="orc-nm" { b { a href=(format!("/fluxos/{}", url_seg(&u.slug))) { (u.nome) } } span { (u.projeto) } }
            div class="orc-bs" {
                @if let Some(o) = u.orc_usd { div { span { "Custo de IA" } (barra(u.usd, u.usd_proj, o, u.nivel_usd(), "custo de IA do fluxo")) small { (usd(u.usd)) " de " (usd(o)) " · proj. " (usd(u.usd_proj)) } } }
                @if let Some(o) = u.orc_min { div { span { "Tempo" } (barra(u.min, u.min_proj, f64::from(o), u.nivel_min(), "tempo de execução do fluxo")) small { (minutos(u.min)) " de " (minutos(f64::from(o))) " · proj. " (minutos(u.min_proj)) } } }
            }
            div class="orc-st" { (selo_estado(c, f, t)) }
        }
    }
}

/// Seção do painel do FinOps: barra por fluxo e soma por projeto ("por cliente").
pub(super) fn secao_finops(usos: &[Uso]) -> Markup {
    let projetos = orcamento::por_projeto(usos);
    html! {
        section class="painel" aria-labelledby="h-orc" {
            h2 id="h-orc" { "Orçamento do mês" }
            @if usos.is_empty() {
                p class="mudo" { "Nenhum fluxo tem orçamento. Defina o teto em US$ e em minutos no detalhe de cada fluxo; o FinOps avisa ao chegar em 80% da projeção (média) e ao estourar o gasto real (alta)." }
            } @else {
                p class="mudo" { "O preenchimento é o gasto real do mês; o traço é a projeção até o fim do mês." }
                h3 { "Por projeto (cliente)" }
                div class="orc" { @for p in &projetos { (linha_projeto(p)) } }
                h3 { "Por fluxo" }
                div class="orc" { @for u in usos { (linha_fluxo(u)) } }
            }
        }
    }
}
