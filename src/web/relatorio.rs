//! `/relatorio`: resumo semanal só de leitura (semana ISO, fuso de São Paulo), com um texto simples pronto para copiar.
//! Tudo sai de dados medidos; o texto é montado por regras, sem IA. Nada é enviado sozinho.

use super::*;
use crate::agentes as ag;
use chrono::{Datelike, Duration, NaiveDate, Weekday};

/// Semana ISO: segunda 00:00 a domingo 24:00 em São Paulo.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Semana {
    pub segunda: NaiveDate,
}

fn meia_noite(d: NaiveDate) -> DateTime<Utc> {
    let t = d.and_hms_opt(0, 0, 0).expect("meia-noite");
    t.and_local_timezone(Sao_Paulo).earliest().map(|x| x.with_timezone(&Utc)).unwrap_or_else(|| t.and_utc() + Duration::hours(3))
}

impl Semana {
    /// `AAAA-Www` (ex.: `2026-W53`); semana que não existe no ano (W53 de ano curto) é recusada.
    pub fn ler(s: &str) -> Option<Semana> {
        let (a, w) = s.split_once("-W")?;
        let (ano, num): (i32, u32) = (a.parse().ok()?, w.parse().ok()?);
        if !(2000..=2100).contains(&ano) || a.len() != 4 || w.len() != 2 {
            return None;
        }
        NaiveDate::from_isoywd_opt(ano, num, Weekday::Mon).map(|segunda| Semana { segunda })
    }
    /// A semana ISO que contém o dia.
    pub fn do_dia(d: NaiveDate) -> Semana {
        Semana { segunda: d - Duration::days(d.weekday().num_days_from_monday() as i64) }
    }
    /// A semana anterior à de `agora` (padrão da tela).
    pub fn anterior_a(agora: DateTime<Utc>) -> Semana {
        Semana { segunda: Semana::do_dia(agora.with_timezone(&Sao_Paulo).date_naive()).segunda - Duration::days(7) }
    }
    pub fn rotulo(&self) -> String {
        let w = self.segunda.iso_week();
        format!("{}-W{:02}", w.year(), w.week())
    }
    pub fn domingo(&self) -> NaiveDate {
        self.segunda + Duration::days(6)
    }
    pub fn inicio(&self) -> DateTime<Utc> {
        meia_noite(self.segunda)
    }
    pub fn fim(&self) -> DateTime<Utc> {
        meia_noite(self.segunda + Duration::days(7))
    }
    pub fn menos(&self) -> Semana {
        Semana { segunda: self.segunda - Duration::days(7) }
    }
    pub fn mais(&self) -> Semana {
        Semana { segunda: self.segunda + Duration::days(7) }
    }
    pub fn periodo(&self) -> String {
        format!("{} a {}", self.segunda.format("%d/%m"), self.domingo().format("%d/%m/%Y"))
    }
}

pub struct IncidenteSemana {
    pub id: i64,
    pub fluxo: String,
    pub tipo: String,
    pub estado: String,
    pub aberto_em: DateTime<Utc>,
    pub recuperado_em: Option<DateTime<Utc>>,
}

impl IncidenteSemana {
    fn minutos(&self) -> Option<i64> {
        self.recuperado_em.map(|r| ((r - self.aberto_em).num_seconds() + 30).div_euclid(60).max(0))
    }
}

pub struct Achado {
    pub agente: String,
    pub gravidade: String,
    pub titulo: String,
}

pub struct Relatorio {
    pub org: String,
    pub semana: Semana,
    pub em_andamento: bool,
    pub execucoes: i64,
    pub sucessos: i64,
    pub falhas: i64,
    pub mais_falhas: Vec<(String, i64)>,
    pub incidentes: Vec<IncidenteSemana>,
    pub achados: Vec<Achado>,
    pub vencidos: Vec<String>,
    pub redigidos: i64,
}

impl Relatorio {
    /// Sucesso entre as execuções que terminaram (as que ainda rodam não entram na conta).
    pub fn taxa(&self) -> Option<f64> {
        let t = self.sucessos + self.falhas;
        (t > 0).then(|| self.sucessos as f64 * 100.0 / t as f64)
    }
    pub fn recuperados(&self) -> usize {
        self.incidentes.iter().filter(|i| i.recuperado_em.is_some()).count()
    }
    pub fn ainda_abertos(&self) -> usize {
        self.incidentes.iter().filter(|i| i.estado == "aberto").count()
    }
    pub fn media_recuperacao(&self) -> Option<i64> {
        let v: Vec<i64> = self.incidentes.iter().filter_map(|i| i.minutos()).collect();
        (!v.is_empty()).then(|| (v.iter().sum::<i64>() as f64 / v.len() as f64).round() as i64)
    }
}

fn pct(x: f64) -> String {
    format!("{x:.1}%").replace('.', ",")
}

fn grav(g: &str) -> &'static str {
    if g == "alta" { "alta" } else { "média" }
}

fn nome_agente(slug: &str) -> &'static str {
    super::agentes::AGENTES.iter().find(|a| a.slug == slug).map(|a| a.nome).unwrap_or("Agente")
}

fn dur(min: i64) -> String {
    if min >= 120 { format!("{} h {:02} min", min / 60, min % 60) } else { format!("{min} min") }
}

/// Texto simples para colar em e-mail ou WhatsApp. Só números medidos, nomes de fluxo e títulos de achado: nunca log, token nem detalhe.
pub fn texto(r: &Relatorio) -> String {
    let mut t = String::new();
    t.push_str(&format!("Relatório semanal da Tower - {}\nSemana {} ({})\n", r.org, r.semana.rotulo(), r.semana.periodo()));
    if r.em_andamento {
        t.push_str("(semana ainda em andamento: os números mudam até domingo)\n");
    }
    t.push_str("\nO que aconteceu\n");
    if r.execucoes == 0 {
        t.push_str("- Nenhuma execução recebida na semana.\n");
    } else {
        let taxa = r.taxa().map(|x| format!(", {} com sucesso", pct(x))).unwrap_or_default();
        t.push_str(&format!("- {}{}, {}.\n", plural(r.execucoes as usize, "execução", "execuções"), taxa, plural(r.falhas as usize, "falha", "falhas")));
    }
    for (f, n) in &r.mais_falhas {
        t.push_str(&format!("- Mais falhas: {f} ({n}).\n"));
    }
    if r.incidentes.is_empty() {
        t.push_str("- Nenhum incidente aberto na semana.\n");
    } else {
        let media = r.media_recuperacao().map(|m| format!(" Tempo médio até recuperar: {}.", dur(m))).unwrap_or_default();
        t.push_str(&format!(
            "- {} na semana: {} recuperado(s), {} ainda aberto(s).{media}\n",
            plural(r.incidentes.len(), "incidente aberto", "incidentes abertos"),
            r.recuperados(),
            r.ainda_abertos()
        ));
        for i in &r.incidentes {
            let fim = match (i.minutos(), i.estado.as_str()) {
                (Some(m), _) => format!("recuperado em {}", dur(m)),
                (None, "aberto") => "ainda aberto".to_string(),
                _ => "encerrado manualmente".to_string(),
            };
            t.push_str(&format!("  * {} em {} ({}), {}\n", rotulo_tipo(&i.tipo), i.fluxo, i.aberto_em.with_timezone(&Sao_Paulo).format("%d/%m %H:%M"), fim));
        }
    }
    t.push_str("\nO que vem a seguir\n");
    if r.achados.is_empty() && r.vencidos.is_empty() {
        t.push_str("- Nada pendente de gravidade alta ou média e nenhum fluxo vencido agora.\n");
    }
    for a in &r.achados {
        t.push_str(&format!("- {} (gravidade {}): {}\n", nome_agente(&a.agente), grav(&a.gravidade), a.titulo));
    }
    if !r.vencidos.is_empty() {
        t.push_str(&format!("- {} agora: {}.\n", plural(r.vencidos.len(), "fluxo vencido", "fluxos vencidos"), r.vencidos.join(", ")));
    }
    if r.redigidos > 0 {
        t.push_str(&format!("\nPrivacidade\n- {} antes de chegar à Tower; nenhum segredo aparece neste texto.\n", plural(r.redigidos as usize, "trecho de log foi redigido", "trechos de log foram redigidos")));
    }
    t.push_str("\nNúmeros medidos pela Tower; nada foi estimado.\n");
    t
}

pub async fn montar(cli: &tokio_postgres::Client, org: Org, org_nome: &str, semana: Semana, agora: DateTime<Utc>) -> Result<Relatorio, String> {
    let e = |x: tokio_postgres::Error| crate::db::cadeia(&x);
    let (ini, fim) = (semana.inicio(), semana.fim());
    let r = cli
        .query_one(
            "SELECT count(*), count(*) FILTER (WHERE status = 'sucesso'), count(*) FILTER (WHERE status = 'falha'),
                    COALESCE(sum((length(log_final) - length(replace(log_final, '[REDIGIDO]', ''))) / 10), 0)::int8
             FROM execucoes WHERE org_id = $1 AND inicio >= $2 AND inicio < $3 AND fluxo <> $4",
            &[&org.0, &ini, &fim, &dados::FLUXO_TESTE],
        )
        .await
        .map_err(e)?;
    let mais_falhas = cli
        .query(
            "SELECT fluxo, count(*) FROM execucoes WHERE org_id = $1 AND inicio >= $2 AND inicio < $3 AND status = 'falha' AND fluxo <> $4
             GROUP BY fluxo ORDER BY 2 DESC, fluxo LIMIT 3",
            &[&org.0, &ini, &fim, &dados::FLUXO_TESTE],
        )
        .await
        .map_err(e)?
        .iter()
        .map(|r| (r.get(0), r.get(1)))
        .collect();
    let incidentes = cli
        .query(
            "SELECT id, fluxo, tipo, estado, aberto_em, recuperado_em FROM incidentes
             WHERE org_id = $1 AND aberto_em >= $2 AND aberto_em < $3 AND fluxo <> $4 ORDER BY aberto_em, id",
            &[&org.0, &ini, &fim, &dados::FLUXO_TESTE],
        )
        .await
        .map_err(e)?
        .iter()
        .map(|r| IncidenteSemana { id: r.get(0), fluxo: r.get(1), tipo: r.get(2), estado: r.get(3), aberto_em: r.get(4), recuperado_em: r.get(5) })
        .collect();
    let achados = ag::achados_abertos(cli, org, None)
        .await?
        .into_iter()
        .filter(|a| a.gravidade == "alta" || a.gravidade == "media")
        .map(|a| Achado { agente: a.agente, gravidade: a.gravidade, titulo: a.titulo })
        .collect();
    let vencidos = dados::resumos(cli, org).await?.iter().filter(|r| !r.fluxo.pausado && atrasado(r, agora)).map(|r| r.fluxo.slug.clone()).collect();
    Ok(Relatorio {
        org: org_nome.to_string(),
        semana,
        em_andamento: fim > agora,
        execucoes: r.get(0),
        sucessos: r.get(1),
        falhas: r.get(2),
        mais_falhas,
        incidentes,
        achados,
        vencidos,
        redigidos: r.get(3),
    })
}

#[derive(Deserialize)]
pub(super) struct ConsultaRelatorio {
    semana: Option<String>,
}

pub(super) async fn relatorio_pagina(State(st): S, p: Painel, Query(q): Query<ConsultaRelatorio>) -> Response {
    let agora = st.agora();
    let semana = match q.semana.as_deref().filter(|s| !s.is_empty()) {
        None => Semana::anterior_a(agora),
        Some(s) => match Semana::ler(s) {
            Some(w) => w,
            None => return pagina_erro(StatusCode::BAD_REQUEST, "Semana inválida. Use o formato AAAA-Www, por exemplo 2026-W51."),
        },
    };
    let cli = cli!(st);
    let rel = tenta!(montar(&cli, p.org(), &p.info.org_nome, semana, agora).await);
    let atual = Semana::do_dia(agora.with_timezone(&Sao_Paulo).date_naive());
    let txt = texto(&rel);
    let nonce = super::agentes::novo_nonce();
    let link = |w: Semana| format!("/relatorio?semana={}", w.rotulo());
    let corpo = html! {
        div class="cab-op" {
            div {
                p class="migalha" {
                    (p.info.org_nome) " · semana " (semana.rotulo()) " · " (semana.periodo())
                    @if rel.em_andamento { span class="selo aviso-s" { "Em andamento" } }
                    @if p.info.demo { span class="fic" { "Cenário simulado" } }
                }
                h1 { "Relatório semanal." }
                p { "O que aconteceu, o que vem a seguir e um texto pronto para copiar. Só leitura: a Tower mostra o que mediu e nunca envia sozinha." }
            }
            nav class="logbar" aria-label="Semanas" {
                a class="botao pq" href=(link(semana.menos())) { "Semana anterior" }
                @if semana != atual { a class="botao pq" href=(link(atual)) { "Semana atual" } }
                @if semana.mais().segunda <= atual.segunda { a class="botao pq" href=(link(semana.mais())) { "Semana seguinte" } }
            }
        }
        div class="contadores" role="list" aria-label="Números da semana" {
            div role="listitem" { b { (rel.execucoes) } span { "execuções" } }
            div role="listitem" { b { (rel.taxa().map(pct).unwrap_or_else(|| "-".into())) } span { "com sucesso" } }
            div role="listitem" { b { (rel.falhas) } span { "falhas" } }
            div role="listitem" { b { (rel.incidentes.len()) } span { "incidentes" } }
        }
        section class="painel" aria-labelledby="h-rel-1" {
            h2 id="h-rel-1" { "O que aconteceu" }
            @if rel.execucoes == 0 { p { "Nenhuma execução recebida nesta semana." } }
            @else {
                p { (plural(rel.execucoes as usize, "execução", "execuções")) @if let Some(x) = rel.taxa() { ", " (pct(x)) " com sucesso" } ", " (plural(rel.falhas as usize, "falha", "falhas")) "." }
                @if !rel.mais_falhas.is_empty() {
                    p class="mudo" { "Mais falhas: " @for (i, (f, n)) in rel.mais_falhas.iter().enumerate() { @if i > 0 { ", " } a href=(format!("/fluxos/{}", url_seg(f))) { (f) } " (" (n) ")" } }
                }
            }
            @if rel.incidentes.is_empty() { p { "Nenhum incidente aberto nesta semana." } }
            @else {
                p { (plural(rel.incidentes.len(), "incidente aberto", "incidentes abertos")) ": " (rel.recuperados()) " recuperado(s), " (rel.ainda_abertos()) " ainda aberto(s)."
                    @if let Some(m) = rel.media_recuperacao() { " Tempo médio até recuperar: " (dur(m)) "." } }
                div class="painel tab" { table {
                    thead { tr { th { "Incidente" } th { "Fluxo" } th { "Aberto em" } th { "Situação" } } }
                    tbody { @for i in &rel.incidentes { tr {
                        td { a href=(format!("/incidentes/{}", i.id)) { "#" (i.id) " " (rotulo_tipo(&i.tipo)) } }
                        td { (i.fluxo) }
                        td { (tempo::curto(i.aberto_em)) }
                        td { @match (i.minutos(), i.estado.as_str()) {
                            (Some(m), _) => { (selo_estado("sucesso", "sucesso", "Recuperado")) " em " (dur(m)) }
                            (None, "aberto") => { (selo_estado("falha", "falha", "Ainda aberto")) }
                            _ => { (selo_estado("pausado", "pausado", "Encerrado à mão")) }
                        } }
                    } } }
                } }
            }
        }
        section class="painel" aria-labelledby="h-rel-2" {
            h2 id="h-rel-2" { "O que vem a seguir" }
            p { "Situação de agora, não da semana: achados abertos de gravidade alta ou média dos agentes e fluxos vencidos." }
            @if rel.achados.is_empty() && rel.vencidos.is_empty() { p { "Nada pendente de gravidade alta ou média e nenhum fluxo vencido." } }
            @if !rel.achados.is_empty() {
                ul class="regras-demo" { @for a in &rel.achados { li { b { (nome_agente(&a.agente)) } " · gravidade " (grav(&a.gravidade)) ": " (a.titulo) } } }
            }
            @if !rel.vencidos.is_empty() {
                p { (plural(rel.vencidos.len(), "fluxo vencido", "fluxos vencidos")) ": " @for (i, f) in rel.vencidos.iter().enumerate() { @if i > 0 { ", " } a href=(format!("/fluxos/{}", url_seg(f))) { (f) } } "." }
            }
        }
        @if rel.redigidos > 0 {
            section class="painel" aria-labelledby="h-rel-3" {
                h2 id="h-rel-3" { "O que a Tower tirou" }
                p { (plural(rel.redigidos as usize, "trecho de log foi redigido", "trechos de log foram redigidos")) " antes de chegar à Tower. Os valores removidos não aparecem aqui nem no texto para copiar." }
            }
        }
        section class="painel" aria-labelledby="h-rel-4" {
            h2 id="h-rel-4" { "Revise e copie" }
            p { "Texto simples, montado por regras a partir dos números acima. Leia antes de mandar por e-mail ou WhatsApp." }
            div class="copiar" { pre id="texto-rel" { (txt) } (super::onboarding::botao_copiar("texto-rel")) }
        }
        p class="discreto" { span class="selo planejado" { "Planejado" } " Envio por e-mail, toda semana, quando houver chave Resend. Hoje a Tower não envia nada sozinha." }
        (super::onboarding::script_copiar(&nonce))
    };
    super::agentes::com_csp(pagina(Some(&p), "Relatório", "/relatorio", corpo).into_response(), &nonce)
}

#[cfg(test)]
mod testes {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn semana_iso_vira_o_ano() {
        let w = Semana::ler("2026-W53").unwrap();
        assert_eq!(w.segunda, NaiveDate::from_ymd_opt(2026, 12, 28).unwrap());
        assert_eq!(w.domingo(), NaiveDate::from_ymd_opt(2027, 1, 3).unwrap());
        assert_eq!(w.rotulo(), "2026-W53");
        assert_eq!(w.mais().rotulo(), "2027-W01");
        assert_eq!(Semana::ler("2027-W01").unwrap().menos(), w);
        assert!(Semana::ler("2027-W53").is_none(), "2027 só tem 52 semanas");
        for ruim in ["", "2026", "2026-W5", "2026-W00", "2026-W54", "26-W10", "abc", "2026-w10", "1999-W10", "2026-W10; DROP"] {
            assert!(Semana::ler(ruim).is_none(), "{ruim}");
        }
    }

    #[test]
    fn limites_da_semana_sao_meia_noite_de_sao_paulo() {
        let w = Semana::ler("2026-W51").unwrap();
        assert_eq!(w.inicio(), Utc.with_ymd_and_hms(2026, 12, 14, 3, 0, 0).unwrap());
        assert_eq!(w.fim(), Utc.with_ymd_and_hms(2026, 12, 21, 3, 0, 0).unwrap());
    }

    #[test]
    fn padrao_e_a_semana_anterior() {
        // quarta 06/01/2027 12:00 em SP (2027-W01): a anterior é 2026-W53
        let agora = Utc.with_ymd_and_hms(2027, 1, 6, 15, 0, 0).unwrap();
        assert_eq!(Semana::anterior_a(agora).rotulo(), "2026-W53");
        // domingo 20/12/2026 23:30 em SP ainda é 2026-W51: a anterior é W50
        let agora = Utc.with_ymd_and_hms(2026, 12, 21, 2, 30, 0).unwrap();
        assert_eq!(Semana::anterior_a(agora).rotulo(), "2026-W50");
    }
}
