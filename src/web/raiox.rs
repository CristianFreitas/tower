//! Raio-x de uma execução (`/execucoes/{id}`): linha do tempo contra o normal do fluxo, log redigido com a 1ª linha de erro
//! destacada, comparação com o último sucesso, mudanças das 24 h antes, incidentes e achados ligados e tempo por passo.
//! Só lê o que o agente local já enviou; replay seria executar código e fica como "Planejado".

use super::*;
use crate::agentes::reliability::posicao_primeiro_erro;
use chrono::Duration;

const CSS_RAIOX: &str = ".rx-escala{position:relative;height:22px;margin:14px 0 6px;background:var(--plano2);border:2px solid var(--ink)}\
.rx-barra{position:absolute;left:0;top:0;bottom:0;background:var(--ink)}\
.rx-barra.lenta{background:repeating-linear-gradient(45deg,var(--bad) 0 6px,var(--ink) 6px 12px)}\
.rx-marca{position:absolute;top:-6px;bottom:-6px;border-left:3px solid var(--warn)}\
.rx-marca.p90{border-left-style:dashed;border-left-color:var(--bad)}\
.rx-leg{display:flex;flex-wrap:wrap;gap:6px 20px;font-size:13px;color:var(--ink2)}\
.rx-leg b{color:var(--ink)}\
.rx-2col{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,420px),1fr));gap:20px}\
.rx-lista{list-style:none;padding:0;margin:0;display:grid;gap:8px}\
.rx-lista li{display:grid;gap:2px;border-top:1.5px solid var(--hair);padding-top:8px;font-size:14px}\
.rx-lista li:first-child{border-top:0;padding-top:0}\
.rx-erro1{border:2px solid var(--bad);border-left-width:8px;padding:10px 14px;margin-bottom:10px;background:var(--bg);display:grid;gap:4px}\
.rx-erro1 code{overflow-wrap:anywhere;font-size:13px}\
ol.log li.primeiro{outline:3px solid var(--bad);outline-offset:-3px}\
.rx-passo{display:grid;grid-template-columns:minmax(8em,16em) minmax(0,1fr) 6em;gap:10px;align-items:center;font-size:14px;padding:5px 0}\
.rx-passo .t{height:14px;background:var(--plano2);border:1.5px solid var(--ink);position:relative}\
.rx-passo .t i{position:absolute;top:0;bottom:0;background:var(--ink)}\
.rx-passo .v{text-align:right;font-variant-numeric:tabular-nums}\
@media (max-width:600px){.rx-passo{grid-template-columns:1fr 5em}.rx-passo .t{grid-column:1/-1;order:3}}";

/// Um passo extraído de `TOWER_PASSO=<nome> <RFC3339>`.
#[derive(Debug, Clone, PartialEq)]
pub struct Passo {
    pub nome: String,
    pub inicio: DateTime<Utc>,
    /// Até o início do passo seguinte (o último vai até o fim da execução, se houver).
    pub seg: Option<f64>,
}

/// Extrai os passos do log, pela ordem em que aparecem. Linha malformada (sem nome ou sem horário RFC 3339) é ignorada.
pub fn passos(log: &str, fim: Option<DateTime<Utc>>) -> Vec<Passo> {
    let mut v: Vec<(String, DateTime<Utc>)> = Vec::new();
    for l in log.lines() {
        let Some(i) = l.find("TOWER_PASSO=") else { continue };
        let mut it = l[i + "TOWER_PASSO=".len()..].split_whitespace();
        let (Some(nome), Some(ts)) = (it.next(), it.next()) else { continue };
        let Ok(t) = DateTime::parse_from_rfc3339(ts) else { continue };
        v.push((nome.chars().take(60).collect(), t.with_timezone(&Utc)));
    }
    let n = v.len();
    (0..n)
        .map(|k| {
            let fim_k = if k + 1 < n { Some(v[k + 1].1) } else { fim };
            Passo { nome: v[k].0.clone(), inicio: v[k].1, seg: fim_k.map(|f| (f - v[k].1).num_milliseconds().max(0) as f64 / 1000.0) }
        })
        .collect()
}

struct Sucesso {
    id: i64,
    inicio: DateTime<Utc>,
    duracao: Option<f64>,
    codigo: Option<i32>,
    linhas: usize,
    bytes: usize,
}

pub async fn execucao_pagina(State(st): S, p: Painel, Path(id): Path<i64>) -> Response {
    let cli = cli!(st);
    let org = p.org();
    let Some(x) = tenta!(dados::execucao(&cli, org, id).await) else {
        return pagina_erro(StatusCode::NOT_FOUND, "Execução não encontrada.");
    };
    let agora = st.agora();
    let fluxo = tenta!(dados::fluxo(&cli, org, &x.fluxo).await);
    let n30 = tenta!(dados::numeros_30d(&cli, org, &x.fluxo).await);
    let ultimo: Option<Sucesso> = tenta!(
        cli.query_opt(
            "SELECT id, inicio, fim, codigo_saida, log_final FROM execucoes
             WHERE org_id=$1 AND fluxo=$2 AND status='sucesso' AND id<>$3 AND inicio<=$4 ORDER BY inicio DESC LIMIT 1",
            &[&org.0, &x.fluxo, &x.id, &x.inicio],
        )
        .await
        .map_err(|e| e.to_string())
    )
    .map(|r| {
        let (ini, fim): (DateTime<Utc>, Option<DateTime<Utc>>) = (r.get(1), r.get(2));
        let log: String = r.get(4);
        Sucesso { id: r.get(0), inicio: ini, duracao: fim.map(|f| (f - ini).num_milliseconds().max(0) as f64 / 1000.0), codigo: r.get(3), linhas: log.lines().count(), bytes: log.len() }
    });
    let projeto = fluxo.as_ref().map(|f| f.projeto.clone()).unwrap_or_default();
    let mudancas = if projeto.is_empty() { vec![] } else { tenta!(crate::agentes::mudancas_do_projeto(&cli, org, &projeto, x.inicio - Duration::hours(24), x.inicio).await) };
    let incs: Vec<(i64, String, String, DateTime<Utc>)> = tenta!(
        cli.query("SELECT id, tipo, estado, aberto_em FROM incidentes WHERE org_id=$1 AND execucao_id=$2 ORDER BY id", &[&org.0, &x.id]).await.map_err(|e| e.to_string())
    )
    .iter()
    .map(|r| (r.get(0), r.get(1), r.get(2), r.get(3)))
    .collect();
    let achados: Vec<(String, String, String, DateTime<Utc>, bool)> = tenta!(
        cli.query(
            "SELECT agente, gravidade, titulo, criado_em, resolvido_em IS NOT NULL FROM agente_achados
             WHERE org_id=$1 AND fluxo=$2 AND criado_em >= $3 AND criado_em <= $4 ORDER BY criado_em LIMIT 10",
            &[&org.0, &x.fluxo, &x.inicio, &(x.inicio + Duration::hours(24))],
        )
        .await
        .map_err(|e| e.to_string())
    )
    .iter()
    .map(|r| (r.get(0), r.get(1), r.get(2), r.get(3), r.get(4)))
    .collect();

    // O log sai redigido mesmo que o agente antigo tenha mandado algo a mais.
    let log = crate::redigir::redigir(&x.log_final);
    let linhas: Vec<&str> = log.lines().collect();
    let primeiro = posicao_primeiro_erro(&x.log_final);
    let n_erros = linhas.iter().filter(|l| linha_com_erro(l)).count();
    let ps = passos(&log, x.fim);
    let total: f64 = ps.iter().filter_map(|s| s.seg).sum::<f64>().max(0.001);
    let mut acum = 0.0_f64;
    let barras_passos: Vec<(&Passo, f64, f64)> = ps
        .iter()
        .map(|s| {
            let d = s.seg.unwrap_or(0.0);
            let r = (s, acum / total * 100.0, (d / total * 100.0).max(0.8));
            acum += d;
            r
        })
        .collect();
    let url_fluxo = format!("/fluxos/{}", url_seg(&x.fluxo));

    let corpo = html! {
        style { (PreEscaped(CSS_RAIOX)) }
        a class="voltar" href=(url_fluxo) { "← " (x.fluxo_nome) }
        div class="cab-op" {
            div {
                p class="migalha" { a href="/" { "Operação" } " · " a href=(url_fluxo) { (x.fluxo_nome) } @if p.info.demo { span class="fic" { "Cenário simulado" } } }
                h1 { "Execução #" (x.id) }
                p { "Raio-x: o que aconteceu, quanto demorou contra o normal do fluxo e o que mudou antes." }
            }
            div class="pilulas" { (pilula_status(Some(&x.status))) }
        }

        div class="painel" {
            h2 { "Linha do tempo" }
            dl class="ficha" {
                dt { "Início" } dd { (quando(x.inicio, agora)) " " span class="mudo" { "(" (tempo::exato(x.inicio)) ")" } }
                dt { "Fim" } dd { @if let Some(f) = x.fim { (quando(f, agora)) " " span class="mudo" { "(" (tempo::exato(f)) ")" } } @else { "-" } }
                dt { "Duração" } dd { (fmt_dur(x.duracao)) }
                dt { "Código de saída" } dd { (x.codigo_saida.map(|c| c.to_string()).unwrap_or_else(|| "-".into())) }
                @if !x.arquivo.is_empty() { dt { "Arquivo" } dd { code { (crate::redigir::redigir(&x.arquivo)) } } }
                dt { "Chave" } dd { code { (x.chave) } }
            }
            (barra_duracao(x.duracao, n30.mediana, n30.p90))
        }

        h2 style="margin:22px 0 10px" { "Log final" }
        @if linhas.is_empty() {
            div class="painel vazio-estado" { b { "Log vazio" } "O agente não encontrou linhas para esta execução." }
        } @else {
            @if let Some((i, texto)) = &primeiro {
                div class="rx-erro1" role="note" {
                    span class="rotulo" { "Primeira linha de erro" }
                    code { (texto) }
                    a href=(format!("#l{}", i + 1)) { "linha " (i + 1) " do log" }
                }
            }
            div class="logbar" {
                span class="mudo" { (plural(linhas.len(), "linha", "linhas")) " (as últimas 200 do arquivo, sem segredos)" @if n_erros > 0 { ", " (plural(n_erros, "destacada", "destacadas")) } }
                nav aria-label="Atalhos do log" {
                    @if let Some((i, _)) = &primeiro { a href=(format!("#l{}", i + 1)) { "ir ao primeiro erro" } }
                    a href=(format!("#l{}", linhas.len())) { "ir ao fim" }
                }
            }
            ol class="log" tabindex="0" aria-label="Log da execução" {
                @for (i, l) in linhas.iter().enumerate() {
                    @let e1 = primeiro.as_ref().is_some_and(|(k, _)| *k == i);
                    li id=(format!("l{}", i + 1)) class=(if e1 { "erro primeiro" } else if linha_com_erro(l) { "erro" } else { "" }) { (l) }
                }
            }
        }

        div class="rx-2col" style="margin-top:20px" {
            div class="painel" {
                h2 { "Contra o último sucesso" }
                @if let Some(u) = &ultimo {
                    table class="tabela" {
                        thead { tr { th { "" } th { "Esta execução" } th { "Último sucesso" } } }
                        tbody {
                            tr { td data-r="" { b { "Execução" } } td data-r="Esta execução" { "#" (x.id) } td data-r="Último sucesso" { a href=(format!("/execucoes/{}", u.id)) { "#" (u.id) } " " span class="mudo" { (quando(u.inicio, agora)) } } }
                            tr { td data-r="" { b { "Duração" } } td data-r="Esta execução" { (fmt_dur(x.duracao)) } td data-r="Último sucesso" { (fmt_dur(u.duracao)) } }
                            tr { td data-r="" { b { "Código de saída" } } td data-r="Esta execução" { (cod(x.codigo_saida)) } td data-r="Último sucesso" { (cod(u.codigo)) } }
                            tr { td data-r="" { b { "Tamanho do log" } } td data-r="Esta execução" { (plural(linhas.len(), "linha", "linhas")) ", " (x.log_final.len()) " bytes" } td data-r="Último sucesso" { (plural(u.linhas, "linha", "linhas")) ", " (u.bytes) " bytes" } }
                        }
                    }
                } @else {
                    p class="mudo" { "Este fluxo não tem sucesso anterior a esta execução para comparar." }
                }
            }
            div class="painel" {
                h2 { "Mudanças nas 24 h antes" }
                @if projeto.is_empty() {
                    p class="mudo" { "O fluxo não tem projeto definido; sem projeto não há como ligar mudanças de código." }
                } @else if mudancas.is_empty() {
                    p class="mudo" { "Nenhuma mudança registrada em " code { (projeto) } " nas 24 h antes do início." }
                } @else {
                    ul class="rx-lista" {
                        @for m in &mudancas {
                            li { span { code { (m.sha.chars().take(10).collect::<String>()) } " " (m.mensagem) } span class="mudo" { (tempo::curto(m.em)) " · " (m.projeto) } }
                        }
                    }
                }
            }
        }

        div class="painel" {
            h2 { "Incidentes e achados ligados" }
            @if incs.is_empty() && achados.is_empty() {
                p class="mudo" { "Nenhum incidente nasceu desta execução e nenhum achado do fluxo apareceu nas 24 h seguintes." }
            }
            @if !incs.is_empty() {
                ul class="rx-lista" {
                    @for (iid, tipo, estado, em) in &incs {
                        li { span { a href=(format!("/incidentes/{iid}")) { "Incidente #" (iid) } " · " (rotulo_tipo(tipo)) " · " (estado) } span class="mudo" { "aberto " (quando(*em, agora)) } }
                    }
                }
            }
            @if !achados.is_empty() {
                h3 style="margin:14px 0 8px" { "Achados dos agentes sobre o fluxo (24 h seguintes)" }
                ul class="rx-lista" {
                    @for (ag, grav, tit, em, res) in &achados {
                        li { span { b { (grav) } " · " a href=(format!("/agentes/{}", url_seg(ag))) { (ag) } " · " (tit) @if *res { " (resolvido)" } } span class="mudo" { (quando(*em, agora)) } }
                    }
                }
            }
        }

        div class="painel" {
            h2 { "Tempo por passo" }
            @if ps.is_empty() {
                p class="mudo" { "Este log não marca passos. Para ver o tempo de cada etapa, o comando do fluxo imprime uma linha por passo, no começo dele: " code { "echo \"TOWER_PASSO=baixar $(date -Iseconds)\"" } ". O agente local já envia o log final; o painel lê os pares nome e horário, na ordem em que aparecem." }
            } @else {
                @for (s, ini_pct, larg) in &barras_passos {
                    div class="rx-passo" {
                        span { (s.nome) " " span class="mudo" { (tempo::curto(s.inicio)) } }
                        span class="t" { i style=(format!("left:{ini_pct:.1}%;width:{larg:.1}%")) {} }
                        span class="v" { (fmt_dur(s.seg)) }
                    }
                }
            }
        }

        div class="painel" {
            h2 { "Replay " span class="selo planejado" { "Planejado" } }
            p class="mudo" { "Reexecutar esta execução num ambiente isolado exige rodar o código do fluxo, o que o painel não faz. Fica para quando houver sandbox." }
        }
    };
    pagina(Some(&p), &format!("Execução {}", x.id), "", corpo).into_response()
}

fn cod(c: Option<i32>) -> String {
    c.map(|c| c.to_string()).unwrap_or_else(|| "-".into())
}

/// Barra da duração contra mediana e p90 dos últimos 30 dias do fluxo.
fn barra_duracao(dur: Option<f64>, p50: Option<f64>, p90: Option<f64>) -> Markup {
    let Some(d) = dur else {
        return html! { p class="mudo" style="margin-top:12px" { "Execução sem fim registrado: não há duração para comparar com o normal do fluxo." } };
    };
    let escala = d.max(p90.unwrap_or(0.0)).max(p50.unwrap_or(0.0)).max(1.0) * 1.12;
    let pct = |v: f64| format!("{:.1}%", (v / escala * 100.0).clamp(0.0, 100.0));
    let lenta = p90.is_some_and(|p| d > p);
    let veredito = match (p50, p90) {
        (Some(_), Some(p9)) if d > p9 => "acima do p90: mais lenta que 9 em cada 10 execuções recentes",
        (Some(m), Some(_)) if d > m => "entre a mediana e o p90: dentro do normal",
        (Some(_), Some(_)) => "abaixo da mediana: dentro do normal",
        _ => "sem histórico de 30 dias para comparar",
    };
    html! {
        div class="rx-escala" role="img" aria-label=(format!("Duração {} contra mediana e p90; {veredito}", svg::formatar_dur(d))) {
            div class=(if lenta { "rx-barra lenta" } else { "rx-barra" }) style=(format!("width:{}", pct(d))) {}
            @if let Some(m) = p50 { div class="rx-marca" style=(format!("left:{}", pct(m))) title="mediana" {} }
            @if let Some(m) = p90 { div class="rx-marca p90" style=(format!("left:{}", pct(m))) title="p90" {} }
        }
        div class="rx-leg" {
            span { "Esta execução " b { (svg::formatar_dur(d)) } }
            span { "Mediana (linha cheia) " b { (fmt_dur(p50)) } }
            span { "p90 (linha tracejada) " b { (fmt_dur(p90)) } }
            span { b { (veredito) } }
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn passos_na_ordem_com_duracao() {
        let fim = DateTime::parse_from_rfc3339("2026-12-20T10:00:30Z").unwrap().with_timezone(&Utc);
        let log = "inicio\nTOWER_PASSO=baixar 2026-12-20T10:00:00Z\nruído\nTOWER_PASSO=processar 2026-12-20T10:00:10Z\nTOWER_PASSO=ruim\nTOWER_PASSO=publicar 2026-12-20T10:00:25Z\n";
        let v = passos(log, Some(fim));
        assert_eq!(v.iter().map(|p| p.nome.as_str()).collect::<Vec<_>>(), ["baixar", "processar", "publicar"]);
        assert_eq!(v.iter().map(|p| p.seg).collect::<Vec<_>>(), [Some(10.0), Some(15.0), Some(5.0)]);
        assert!(passos(log, None).last().unwrap().seg.is_none());
    }
}
