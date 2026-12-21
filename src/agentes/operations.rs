//! Especialista Operations: gargalos. Duração dos fluxos, execuções além do normal, colisões de agenda, atrasos recorrentes e
//! execuções paradas. Roda uma vez por dia (ou a pedido), só lê e sugere.

use super::*;
use std::collections::HashSet;

pub const PASSOS: [PassoDef; 6] = [
    ("Medir a duração por fluxo (7 dias contra os 30 anteriores)", "tower.ler_execucoes", "leitura"),
    ("Procurar fluxos rodando além do normal agora", "tower.ler_execucoes", "leitura"),
    ("Procurar colisões de agenda", "tower.ler_contrato", "leitura"),
    ("Contar atrasos recorrentes", "tower.ler_incidentes", "leitura"),
    ("Procurar execuções paradas na fila", "tower.ler_execucoes", "leitura"),
    ("Escrever o resumo", "analise.local", "leitura, sem IA"),
];

/// p90 que subiu mais de 50% e mais de 1 minuto é gargalo; menos de 3 execuções numa das janelas é pouca amostra.
const MIN_AMOSTRA: i64 = 3;
const SUBIDA: f64 = 1.5;
const SUBIDA_MIN_S: f64 = 60.0;
/// Execução rodando há mais que isto vezes o p90 normal está parada na fila.
const PARADA_X: f64 = 3.0;
/// p90 normal abaixo disto (fluxo de 0 s) não serve de régua para "parado".
const PARADA_P90_MIN_S: f64 = 30.0;
/// Fluxo que dispara mais que isto por dia coincide com qualquer outro por acaso (ruído).
const COLISAO_MAX_DISPAROS_DIA: usize = 4;
/// Máximo de achados de colisão por organização (os de mais coincidências).
const COLISAO_MAX_ACHADOS: usize = 10;
/// Janela em que se procuram disparos coincidentes.
const JANELA_AGENDA_H: i64 = 24;

struct Dur {
    fluxo: String,
    n7: i64,
    p50_7: f64,
    p90_7: f64,
    n30: i64,
    p50_30: f64,
    p90_30: f64,
}

impl Dur {
    /// p90 de referência: o dos 30 dias anteriores, ou o dos 7 se só houver estes.
    fn normal(&self) -> Option<f64> {
        if self.n30 >= MIN_AMOSTRA {
            Some(self.p90_30)
        } else if self.n7 >= MIN_AMOSTRA {
            Some(self.p90_7)
        } else {
            None
        }
    }
}

fn dh(s: f64) -> String {
    tempo::duracao_curta(s)
}

async fn duracoes(cli: &Client, org: Org, agora: DateTime<Utc>) -> Result<Vec<Dur>, Falha> {
    let corte = agora - Duration::days(7);
    let r = cli
        .query(
            "SELECT fluxo,
                    count(*) FILTER (WHERE inicio >= $2), COALESCE(percentile_cont(0.5) WITHIN GROUP (ORDER BY d) FILTER (WHERE inicio >= $2), 0)::float8,
                    COALESCE(percentile_cont(0.9) WITHIN GROUP (ORDER BY d) FILTER (WHERE inicio >= $2), 0)::float8,
                    count(*) FILTER (WHERE inicio < $2), COALESCE(percentile_cont(0.5) WITHIN GROUP (ORDER BY d) FILTER (WHERE inicio < $2), 0)::float8,
                    COALESCE(percentile_cont(0.9) WITHIN GROUP (ORDER BY d) FILTER (WHERE inicio < $2), 0)::float8
             FROM (SELECT fluxo, inicio, extract(epoch FROM fim - inicio)::float8 AS d FROM execucoes
                   WHERE org_id = $1 AND fluxo <> 'tower-teste' AND fim IS NOT NULL AND status IN ('sucesso','falha') AND inicio >= $3 AND inicio <= $4) x
             GROUP BY fluxo ORDER BY fluxo",
            &[&org.0, &corte, &(agora - Duration::days(37)), &agora],
        )
        .await
        .map_err(|x| banco(e(x)))?;
    Ok(r.iter().map(|r| Dur { fluxo: r.get(0), n7: r.get(1), p50_7: r.get(2), p90_7: r.get(3), n30: r.get(4), p50_30: r.get(5), p90_30: r.get(6) }).collect())
}

pub(crate) async fn passo(cli: &Client, org: Org, exec: i64, ordem: i32, c: &Contexto) -> Result<Saida, Falha> {
    match ordem {
        1 => duracao(cli, org, c).await,
        2 => rodando(cli, org, c, false).await,
        3 => colisoes(cli, org, c).await,
        4 => atrasos(cli, org, c).await,
        5 => rodando(cli, org, c, true).await,
        _ => passo_resumo(cli, org, exec, "Operations", "").await,
    }
}

async fn duracao(cli: &Client, org: Org, c: &Contexto) -> Result<Saida, Falha> {
    let v = duracoes(cli, org, c.agora).await?;
    let mut s = Saida::ok(String::new());
    let mut medidos = 0;
    let mut acima = 0;
    for d in &v {
        if d.n7 < MIN_AMOSTRA || d.n30 < MIN_AMOSTRA {
            continue;
        }
        medidos += 1;
        if s.evidencias.len() < 5 {
            s.evidencias.push((format!("{} · p50 {} e p90 {} em 7 dias · p90 {} nos 30 anteriores", d.fluxo, dh(d.p50_7), dh(d.p90_7), dh(d.p90_30)), Some(format!("fluxo:{}", d.fluxo))));
        }
        if d.p90_7 > d.p90_30 * SUBIDA && d.p90_7 - d.p90_30 > SUBIDA_MIN_S {
            acima += 1;
            let x = d.p90_7 / d.p90_30.max(1.0);
            s.achados.push(NovoAchado {
                gravidade: if x >= 3.0 { "alta" } else { "media" },
                titulo: format!("{} ficou mais lento: p90 de {} para {}", d.fluxo, dh(d.p90_30), dh(d.p90_7)),
                detalhe: format!(
                    "Nos últimos 7 dias o p50 é {} e o p90 é {} ({}); nos 30 dias anteriores o p90 era {} ({}), {:.1}x mais.",
                    dh(d.p50_7), dh(d.p90_7), plural(d.n7, "execução", "execuções"), dh(d.p90_30), plural(d.n30, "execução", "execuções"), x
                ),
                fluxo: Some(d.fluxo.clone()),
                chave: format!("duracao:{}", d.fluxo),
            });
        }
        let _ = d.p50_30;
    }
    s.resultado = format!("{} (pelo menos {MIN_AMOSTRA} execuções em cada janela), {acima} com p90 acima do normal; {} sem amostra suficiente", plural(medidos, "fluxo medido", "fluxos medidos"), v.len() as i64 - medidos);
    Ok(s)
}

/// `parada = false`: além do p90 normal e até 3x (passo 2). `parada = true`: acima de 3x o p90, execução parada na fila (passo 5).
async fn rodando(cli: &Client, org: Org, c: &Contexto, parada: bool) -> Result<Saida, Falha> {
    let durs = duracoes(cli, org, c.agora).await?;
    let rs = cli
        .query("SELECT fluxo, inicio FROM execucoes WHERE org_id = $1 AND fluxo <> 'tower-teste' AND status = 'rodando' AND inicio <= $2 ORDER BY inicio", &[&org.0, &c.agora])
        .await
        .map_err(|x| banco(e(x)))?;
    let mut s = Saida::ok(String::new());
    let mut n = 0;
    for r in &rs {
        let (fluxo, inicio): (String, DateTime<Utc>) = (r.get(0), r.get(1));
        let Some(normal) = durs.iter().find(|d| d.fluxo == fluxo).and_then(Dur::normal) else { continue };
        let corrido = (c.agora - inicio).num_seconds() as f64;
        if corrido < 60.0 {
            continue;
        }
        if parada && normal >= PARADA_P90_MIN_S && corrido > normal * PARADA_X {
            n += 1;
            s.achados.push(NovoAchado {
                gravidade: "alta",
                titulo: format!("{fluxo} parece parado: rodando há {}", dh(corrido)),
                detalhe: format!("Começou às {} e ainda não terminou; o p90 normal é {}, então já passou de {:.0}x. Pode estar preso na fila ou ter morrido sem avisar.", dia_hora(inicio), dh(normal), PARADA_X),
                fluxo: Some(fluxo.clone()),
                chave: format!("fila:{fluxo}"),
            });
        } else if !parada && corrido > normal && corrido <= normal * PARADA_X {
            n += 1;
            s.achados.push(NovoAchado {
                gravidade: "baixa",
                titulo: format!("{fluxo} está além do normal: rodando há {}", dh(corrido)),
                detalhe: format!("Começou às {}; o p90 normal é {}.", dia_hora(inicio), dh(normal)),
                fluxo: Some(fluxo.clone()),
                chave: format!("alem:{fluxo}"),
            });
        }
    }
    s.resultado = if parada {
        format!("{} rodando; {n} há mais de {:.0}x o p90 normal", plural(rs.len(), "execução", "execuções"), PARADA_X)
    } else {
        format!("{} rodando; {n} além do p90 normal", plural(rs.len(), "execução", "execuções"))
    };
    Ok(s)
}

/// Disparos esperados do fluxo nas próximas `JANELA_AGENDA_H` horas.
fn disparos(agenda: &str, agora: DateTime<Utc>) -> Vec<DateTime<Utc>> {
    let fim = agora + Duration::hours(JANELA_AGENDA_H);
    let mut v = Vec::new();
    let mut t = agora;
    while let Some(p) = crate::agenda::proxima(agenda, t) {
        if p > fim || v.len() >= 100 {
            break;
        }
        v.push(p);
        t = p;
    }
    v
}

async fn colisoes(cli: &Client, org: Org, c: &Contexto) -> Result<Saida, Falha> {
    let fluxos = cli
        .query(
            "SELECT slug, COALESCE(NULLIF(projeto, ''), slug), agenda FROM fluxos WHERE org_id = $1 AND slug <> 'tower-teste' AND NOT pausado AND agenda <> '' ORDER BY slug",
            &[&org.0],
        )
        .await
        .map_err(|x| banco(e(x)))?;
    let durs = duracoes(cli, org, c.agora).await?;
    let lista: Vec<(String, String, Vec<DateTime<Utc>>)> = fluxos.iter().map(|r| (r.get::<_, String>(0), r.get::<_, String>(1), disparos(&r.get::<_, String>(2), c.agora))).collect();
    let mut s = Saida::ok(String::new());
    let (mut col, mut inv) = (0, 0);
    // (coincidências, achado): só pares em que ao menos um fluxo dispara até 4x/dia; ficam os 10 com mais coincidências.
    let mut cand: Vec<(usize, NovoAchado)> = Vec::new();
    for (i, a) in lista.iter().enumerate() {
        let sa: HashSet<i64> = a.2.iter().map(|d| d.timestamp() / 60).collect();
        for b in &lista[i + 1..] {
            if a.1 != b.1 || (a.2.len() > COLISAO_MAX_DISPAROS_DIA && b.2.len() > COLISAO_MAX_DISPAROS_DIA) {
                continue;
            }
            let comuns: Vec<i64> = b.2.iter().map(|d| d.timestamp() / 60).filter(|m| sa.contains(m)).collect();
            if let Some(primeiro) = comuns.first() {
                col += 1;
                let quando = DateTime::from_timestamp(primeiro * 60, 0).unwrap_or(c.agora);
                cand.push((
                    comuns.len(),
                    NovoAchado {
                        gravidade: "media",
                        titulo: format!("{} e {} disparam juntos no projeto {}", a.0, b.0, a.1),
                        detalhe: format!("Os dois coincidem no mesmo minuto {} nas próximas {JANELA_AGENDA_H} h, a primeira às {}. Rodando juntos disputam a mesma máquina e os mesmos recursos.", plural(comuns.len(), "vez", "vezes"), hora(quando)),
                        fluxo: Some(a.0.clone()),
                        chave: format!("colisao:{}:{}", a.0, b.0),
                    },
                ));
            }
        }
        // Duração que invade o próximo disparo do mesmo fluxo.
        let menor_intervalo = a.2.windows(2).map(|w| (w[1] - w[0]).num_seconds()).min();
        if let (Some(gap), Some(d)) = (menor_intervalo, durs.iter().find(|d| d.fluxo == a.0).filter(|d| d.n7 >= MIN_AMOSTRA))
            && d.p90_7 > gap as f64
        {
            {
                inv += 1;
                s.achados.push(NovoAchado {
                    gravidade: "media",
                    titulo: format!("{} dura mais que o intervalo entre disparos", a.0),
                    detalhe: format!("O p90 da duração é {} e o menor intervalo entre disparos é {}: uma execução pode invadir a próxima.", dh(d.p90_7), dh(gap as f64)),
                    fluxo: Some(a.0.clone()),
                    chave: format!("invade:{}", a.0),
                });
            }
        }
    }
    cand.sort_by(|x, y| y.0.cmp(&x.0).then_with(|| x.1.chave.cmp(&y.1.chave)));
    s.achados.extend(cand.into_iter().take(COLISAO_MAX_ACHADOS).map(|x| x.1));
    s.resultado = format!("{} com agenda; {} no mesmo projeto, {inv} com duração que invade o próximo disparo", plural(lista.len(), "fluxo", "fluxos"), plural(col, "colisão", "colisões"));
    Ok(s)
}

async fn atrasos(cli: &Client, org: Org, c: &Contexto) -> Result<Saida, Falha> {
    let rs = cli
        .query(
            "SELECT fluxo, count(*), max(aberto_em) FROM incidentes WHERE org_id = $1 AND tipo = 'atrasado' AND aberto_em >= $2 AND aberto_em <= $3
             GROUP BY fluxo HAVING count(*) >= 2 ORDER BY 2 DESC, 1",
            &[&org.0, &(c.agora - Duration::days(7)), &c.agora],
        )
        .await
        .map_err(|x| banco(e(x)))?;
    let mut s = Saida::ok(format!("{} com 2 ou mais atrasos em 7 dias", plural(rs.len(), "fluxo", "fluxos")));
    for r in &rs {
        let (fluxo, n, ultimo): (String, i64, DateTime<Utc>) = (r.get(0), r.get(1), r.get(2));
        s.achados.push(NovoAchado {
            gravidade: if n >= 4 { "alta" } else { "media" },
            titulo: format!("{fluxo} atrasou {} em 7 dias", plural(n, "vez", "vezes")),
            detalhe: format!("O último atraso foi em {}. Atraso repetido costuma ser agenda apertada, máquina parada ou job que morre sem avisar.", dia_hora(ultimo)),
            fluxo: Some(fluxo.clone()),
            chave: format!("atrasos:{fluxo}"),
        });
    }
    Ok(s)
}
