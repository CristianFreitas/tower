//! Especialista FinOps: custo. Tempo de execução por fluxo no mês, projeção, custo de IA informado pelos fluxos, uso da própria
//! Tower e comparação com o mês anterior. Roda uma vez por dia (ou a pedido), só lê e sugere. Custo do agente: US$ 0,00.

use super::*;
use chrono::{Datelike, TimeZone};
use chrono_tz::America::Sao_Paulo;

pub const PASSOS: [PassoDef; 7] = [
    ("Somar o tempo de execução por fluxo no mês", "tower.ler_execucoes", "leitura"),
    ("Projetar o mês", "calculo.local", "leitura, sem IA"),
    ("Ler o custo de IA informado pelos fluxos", "tower.ler_custos", "leitura"),
    ("Medir o uso da própria Tower", "tower.ler_ciclos", "leitura"),
    ("Comparar com o mês anterior", "tower.ler_execucoes", "leitura"),
    ("Comparar com o orçamento de cada fluxo", "tower.ler_orcamentos", "leitura"),
    ("Escrever o resumo", "analise.local", "leitura, sem IA"),
];

/// Mais ciclos que isto em 24 h é mais frequente que um a cada 5 minutos: o padrão "a cada minuto" que estourou a cota do Neon.
pub const CICLOS_MAX_24H: i64 = 288;
const MES_ACIMA: f64 = 1.5;

pub(crate) fn inicio_mes(d: DateTime<Utc>) -> DateTime<Utc> {
    let l = d.with_timezone(&Sao_Paulo);
    Sao_Paulo.with_ymd_and_hms(l.year(), l.month(), 1, 0, 0, 0).single().map(|x| x.with_timezone(&Utc)).unwrap_or(d)
}

/// Primeiro dia do mês seguinte ao de `ini` (que já é um início de mês).
pub(crate) fn proximo_mes(ini: DateTime<Utc>) -> DateTime<Utc> {
    let l = (ini + Duration::days(40)).with_timezone(&Sao_Paulo);
    Sao_Paulo.with_ymd_and_hms(l.year(), l.month(), 1, 0, 0, 0).single().map(|x| x.with_timezone(&Utc)).unwrap_or(ini + Duration::days(31))
}

fn mes_anterior(ini: DateTime<Utc>) -> DateTime<Utc> {
    inicio_mes(ini - Duration::days(1))
}

fn horas(s: f64) -> String {
    tempo::duracao_curta(s)
}

fn usd(v: f64) -> String {
    format!("US$ {v:.2}").replace('.', ",")
}

fn milhar(n: i64) -> String {
    let s = n.to_string();
    let mut r = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            r.push('.');
        }
        r.push(ch);
    }
    r
}

pub(crate) async fn passo(cli: &Client, org: Org, exec: i64, ordem: i32, c: &Contexto) -> Result<Saida, Falha> {
    match ordem {
        1 => por_fluxo(cli, org, c).await,
        2 => projecao(cli, org, c).await,
        3 => custo_ia(cli, org, c).await,
        4 => tower(cli, org, c).await,
        5 => comparacao(cli, org, c).await,
        6 => orcamento(cli, org, c).await,
        _ => passo_resumo(cli, org, exec, "FinOps", "Custo dos agentes da Tower: US$ 0,00 (sem IA). Medidas em segundos de execução; não há preço por hora.").await,
    }
}

/// Segundos de execução e quantidade de execuções com fim, entre `de` e `ate`.
async fn tempo_total(cli: &Client, org: Org, de: DateTime<Utc>, ate: DateTime<Utc>) -> Result<(f64, i64), Falha> {
    let r = cli
        .query_one(
            "SELECT COALESCE(sum(extract(epoch FROM fim - inicio)), 0)::float8, count(*) FROM execucoes
             WHERE org_id = $1 AND fluxo <> 'tower-teste' AND fim IS NOT NULL AND status IN ('sucesso','falha') AND inicio >= $2 AND inicio < $3",
            &[&org.0, &de, &ate],
        )
        .await
        .map_err(|x| banco(e(x)))?;
    Ok((r.get(0), r.get(1)))
}

async fn por_fluxo(cli: &Client, org: Org, c: &Contexto) -> Result<Saida, Falha> {
    let ini = inicio_mes(c.agora);
    let (total, n) = tempo_total(cli, org, ini, c.agora + Duration::seconds(1)).await?;
    let rs = cli
        .query(
            "SELECT fluxo, sum(extract(epoch FROM fim - inicio))::float8, count(*) FROM execucoes
             WHERE org_id = $1 AND fluxo <> 'tower-teste' AND fim IS NOT NULL AND status IN ('sucesso','falha') AND inicio >= $2 AND inicio <= $3
             GROUP BY fluxo ORDER BY 2 DESC, 1 LIMIT 5",
            &[&org.0, &ini, &c.agora],
        )
        .await
        .map_err(|x| banco(e(x)))?;
    let mut s = Saida::ok(format!("{} de execução em {} neste mês; os 5 que mais consomem somam {}", horas(total), plural(n, "execução", "execuções"), horas(rs.iter().map(|r| r.get::<_, f64>(1)).sum())));
    let mut linhas = Vec::new();
    for (i, r) in rs.iter().enumerate() {
        let (f, t, q): (String, f64, i64) = (r.get(0), r.get(1), r.get(2));
        let pct = if total > 0.0 { t / total * 100.0 } else { 0.0 };
        linhas.push(format!("{}. {f}: {} em {} ({pct:.0}% do total)", i + 1, horas(t), plural(q, "execução", "execuções")));
        s.evidencias.push((format!("{f} · {} no mês · {}", horas(t), plural(q, "execução", "execuções")), Some(format!("fluxo:{f}"))));
    }
    if !linhas.is_empty() {
        s.achados.push(NovoAchado {
            gravidade: "info",
            titulo: if linhas.len() == 1 { "O fluxo que mais consome tempo neste mês".to_string() } else { format!("Os {} fluxos que mais consomem tempo neste mês", linhas.len()) },
            detalhe: linhas.join("\n"),
            fluxo: rs.first().map(|r| r.get(0)),
            chave: "top5".into(),
        });
    }
    Ok(s)
}

async fn projecao(cli: &Client, org: Org, c: &Contexto) -> Result<Saida, Falha> {
    let ini = inicio_mes(c.agora);
    let fim = proximo_mes(ini);
    let (total, _) = tempo_total(cli, org, ini, c.agora + Duration::seconds(1)).await?;
    let corrido = (c.agora - ini).num_seconds().max(1) as f64;
    let mes = (fim - ini).num_seconds() as f64;
    let proj = total * mes / corrido;
    let dias = corrido / 86400.0;
    let mut s = Saida::ok(format!("{} em {dias:.1} dias; projeção do mês: {}", horas(total), horas(proj)));
    s.achados.push(NovoAchado {
        gravidade: "info",
        titulo: format!("Projeção do mês: {} de execução", horas(proj)),
        detalhe: format!(
            "Até agora {} em {dias:.1} de {:.0} dias.{}",
            horas(total),
            mes / 86400.0,
            if dias < 3.0 { " Mês ainda no começo: a projeção oscila muito." } else { "" }
        ),
        fluxo: None,
        chave: "projecao".into(),
    });
    Ok(s)
}

async fn custo_ia(cli: &Client, org: Org, c: &Contexto) -> Result<Saida, Falha> {
    let ini = inicio_mes(c.agora);
    let r = cli
        .query_one(
            "SELECT count(*) FILTER (WHERE custo_usd IS NOT NULL OR tokens IS NOT NULL), COALESCE(sum(custo_usd), 0)::float8, COALESCE(sum(tokens), 0)::int8
             FROM execucoes WHERE org_id = $1 AND fluxo <> 'tower-teste' AND inicio >= $2 AND inicio <= $3",
            &[&org.0, &ini, &c.agora],
        )
        .await
        .map_err(|x| banco(e(x)))?;
    let (n, custo, tokens): (i64, f64, i64) = (r.get(0), r.get(1), r.get(2));
    let mut s;
    if n == 0 {
        s = Saida::ok("nenhum fluxo informou custo de IA neste mês".into());
        s.achados.push(NovoAchado {
            gravidade: "info",
            titulo: "Custo de IA: nenhum fluxo informa".into(),
            detalhe: "Para medir, o fluxo escreve TOWER_CUSTO_USD=<n> e TOWER_TOKENS=<n> no log; o agente local lê a última ocorrência e envia. Custo dos agentes da Tower: US$ 0,00 (sem IA).".into(),
            fluxo: None,
            chave: "custo_ia".into(),
        });
    } else {
        let top = cli
            .query(
                "SELECT fluxo, COALESCE(sum(custo_usd), 0)::float8, COALESCE(sum(tokens), 0)::int8 FROM execucoes
                 WHERE org_id = $1 AND fluxo <> 'tower-teste' AND inicio >= $2 AND inicio <= $3 AND (custo_usd IS NOT NULL OR tokens IS NOT NULL)
                 GROUP BY fluxo ORDER BY 2 DESC, 3 DESC, 1 LIMIT 3",
                &[&org.0, &ini, &c.agora],
            )
            .await
            .map_err(|x| banco(e(x)))?;
        s = Saida::ok(format!("{} e {} tokens em {} que informaram", usd(custo), milhar(tokens), plural(n, "execução", "execuções")));
        let linhas: Vec<String> = top.iter().map(|r| format!("{}: {} e {} tokens", r.get::<_, String>(0), usd(r.get(1)), milhar(r.get(2)))).collect();
        for (i, l) in linhas.iter().enumerate() {
            s.evidencias.push((l.clone(), Some(format!("custo:{i}"))));
        }
        s.achados.push(NovoAchado {
            gravidade: "info",
            titulo: format!("Custo de IA no mês: {} e {} tokens", usd(custo), milhar(tokens)),
            detalhe: format!("Informado por {}. Maiores: {}. Custo dos agentes da Tower: US$ 0,00 (sem IA).", plural(n, "execução", "execuções"), linhas.join("; ")),
            fluxo: top.first().map(|r| r.get(0)),
            chave: "custo_ia".into(),
        });
    }
    Ok(s)
}

async fn tower(cli: &Client, org: Org, c: &Contexto) -> Result<Saida, Falha> {
    let ciclos: i64 = cli
        .query_one("SELECT count(*) FROM ciclos_verificacao WHERE em >= $1 AND em <= $2", &[&(c.agora - Duration::hours(24)), &c.agora])
        .await
        .map_err(|x| banco(e(x)))?
        .get(0);
    let recebidas: i64 = cli
        .query_one("SELECT count(*) FROM execucoes WHERE org_id = $1 AND fluxo <> 'tower-teste' AND inicio >= $2 AND inicio <= $3", &[&org.0, &(c.agora - Duration::hours(24)), &c.agora])
        .await
        .map_err(|x| banco(e(x)))?
        .get(0);
    let intervalo = if ciclos > 0 { format!("um a cada {}", horas(86400.0 / ciclos as f64)) } else { "nenhum".into() };
    let mut s = Saida::ok(format!("{} de verificação em 24 h ({intervalo}); {} desta organização", plural(ciclos, "ciclo", "ciclos"), plural(recebidas, "execução recebida", "execuções recebidas")));
    s.achados.push(NovoAchado {
        gravidade: "info",
        titulo: format!("Uso da Tower: {} de verificação por dia", plural(ciclos, "ciclo", "ciclos")),
        detalhe: format!("Ciclos nas últimas 24 h: {ciclos} ({intervalo}). Execuções recebidas desta organização: {recebidas}. Cada ciclo e cada execução gravada acordam o banco, que é o que consome a cota."),
        fluxo: None,
        chave: "tower".into(),
    });
    if ciclos > CICLOS_MAX_24H {
        s.achados.push(NovoAchado {
            gravidade: "media",
            titulo: format!("A verificação roda demais: {} em 24 h", plural(ciclos, "ciclo", "ciclos")),
            detalhe: format!("Mais de um ciclo a cada 5 minutos ({ciclos} em 24 h, {intervalo}). Foi o padrão \"a cada minuto\" que esgotou a cota do banco gratuito (Neon) em 20/12. Volte o agendamento para a cada 15 minutos ou mais."),
            fluxo: None,
            chave: "tower_ciclos".into(),
        });
    }
    Ok(s)
}

async fn comparacao(cli: &Client, org: Org, c: &Contexto) -> Result<Saida, Falha> {
    let ini = inicio_mes(c.agora);
    let ant = mes_anterior(ini);
    let corrido = c.agora - ini;
    let (atual, _) = tempo_total(cli, org, ini, c.agora + Duration::seconds(1)).await?;
    let (antes, na) = tempo_total(cli, org, ant, (ant + corrido).min(ini)).await?;
    let mut s;
    // Com menos de 10 execuções no mesmo período do mês anterior o percentual não diz nada (ex.: Tower recém-ligada).
    if na < 10 || antes <= 0.0 {
        s = Saida::ok("sem base de comparação no mês anterior".into());
        s.achados.push(NovoAchado {
            gravidade: "info",
            titulo: "Comparação com o mês anterior: sem base de comparação".into(),
            detalhe: format!("Este mês: {} de execução. O mês anterior não tem tempo de execução registrado no mesmo período, então não há percentual a calcular.", horas(atual)),
            fluxo: None,
            chave: "comparacao".into(),
        });
        return Ok(s);
    }
    let x = atual / antes;
    let variacao = (x - 1.0) * 100.0;
    s = Saida::ok(format!("{} neste mês contra {} no mesmo período do mês anterior ({variacao:+.0}%)", horas(atual), horas(antes)));
    let sobe = x >= MES_ACIMA && atual - antes > 3600.0;
    s.achados.push(NovoAchado {
        gravidade: if sobe { "media" } else { "info" },
        titulo: format!("Comparação com o mês anterior: {variacao:+.0}%").replace('.', ","),
        detalhe: format!("Até este ponto do mês: {} de execução; no mesmo período do mês anterior: {} ({variacao:+.0}%).{}", horas(atual), horas(antes), if sobe { " O consumo subiu mais de 50% e mais de 1 hora: veja os fluxos que mais consomem." } else { "" }),
        fluxo: None,
        chave: "comparacao".into(),
    });
    Ok(s)
}

fn texto_dimensao(nome: &str, real: String, proj: String, teto: String) -> String {
    format!("{nome}: {real} até agora, projeção {proj}, orçamento {teto}")
}

/// Passo 6: cada fluxo com orçamento. `media` quando a projeção do mês chega a 80% do teto, `alta` quando o gasto real já passou dele.
async fn orcamento(cli: &Client, org: Org, c: &Contexto) -> Result<Saida, Falha> {
    let usos = crate::orcamento::uso_do_mes(cli, org, c.agora).await.map_err(banco)?;
    if usos.is_empty() {
        return Ok(Saida::ok("nenhum fluxo tem orçamento definido".into()));
    }
    let (mut estourou, mut atencao) = (0, 0);
    let mut s = Saida::ok(String::new());
    // Com menos de 3 dias de mês a projeção linear oscila demais: só o estouro real vale como achado.
    let dias_do_mes = (c.agora - inicio_mes(c.agora)).num_seconds() as f64 / 86400.0;
    for u in &usos {
        let mut partes = Vec::new();
        if let Some(t) = u.orc_usd {
            partes.push((u.nivel_usd(), texto_dimensao("custo de IA", usd(u.usd), usd(u.usd_proj), usd(t))));
        }
        if let Some(t) = u.orc_min {
            partes.push((u.nivel_min(), texto_dimensao("tempo de execução", horas(u.min * 60.0), horas(u.min_proj * 60.0), horas(f64::from(t) * 60.0))));
        }
        let mut pior = u.nivel();
        if pior == crate::orcamento::Nivel::Atencao && dias_do_mes < 3.0 {
            pior = crate::orcamento::Nivel::Ok;
        }
        match pior {
            crate::orcamento::Nivel::Estourou => estourou += 1,
            crate::orcamento::Nivel::Atencao => atencao += 1,
            _ => {}
        }
        let Some(g) = pior.gravidade() else { continue };
        let detalhe: Vec<String> = partes.iter().filter(|p| p.0.gravidade().is_some()).map(|p| p.1.clone()).collect();
        s.evidencias.push((format!("{} · {}", u.slug, detalhe.join("; ")), Some(format!("fluxo:{}", u.slug))));
        s.achados.push(NovoAchado {
            gravidade: g,
            titulo: if g == "alta" { format!("{} estourou o orçamento do mês", u.slug) } else { format!("{} deve passar de 80% do orçamento do mês", u.slug) },
            detalhe: format!("{}.", detalhe.join("; ")),
            fluxo: Some(u.slug.clone()),
            chave: format!("orcamento:{}", u.slug),
        });
    }
    s.resultado = format!("{} com orçamento: {} estourado(s), {} acima de 80% da projeção", plural(usos.len() as i64, "fluxo", "fluxos"), estourou, atencao);
    Ok(s)
}
