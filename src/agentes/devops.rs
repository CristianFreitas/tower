//! Especialista DevOps: liga incidentes de falha e atraso a mudanças de código e deploys, e resume as mudanças do dia.
//! Só lê. A ligação com uma mudança é sempre hipótese de baixa confiança, nunca causa.

use super::*;

/// Incidente de falha ou atraso.
pub const PASSOS: [PassoDef; 6] = [
    ("Identificar o projeto do fluxo", "tower.ler_contrato", "leitura"),
    ("Ler as mudanças do projeto nas 24 h antes do incidente", "tower.ler_mudancas", "leitura"),
    ("Listar deploys no GitHub", "github.listar_deploys", "leitura de deployments"),
    ("Procurar falhas de outros fluxos do projeto na mesma janela", "tower.ler_execucoes", "leitura"),
    ("Escrever a análise", "analise.local", "leitura, sem IA"),
    ("Pedir revisão humana", "tower.pedir_revisao", "só registra"),
];

/// Resumo diário de mudanças.
pub const PASSOS_DIARIO: [PassoDef; 2] = [
    ("Ler as mudanças de todos os projetos nas últimas 24 h", "tower.ler_mudancas", "leitura"),
    ("Registrar o resumo por projeto", "analise.local", "leitura, sem IA"),
];

const JANELA_H: i64 = 24;
/// Falhas de outros fluxos "na mesma janela": uma hora para cada lado do evento.
const JANELA_CAUSA_COMUM_MIN: i64 = 60;

/// Cria a execução do resumo diário se houver mudança nas últimas 24 h (uma por dia).
pub(crate) async fn criar_diario(cli: &Client, org: Org, agora: DateTime<Utc>) -> Res<()> {
    let n: i64 = cli.query_one("SELECT count(*) FROM mudancas WHERE org_id = $1 AND em >= $2", &[&org.0, &(agora - Duration::hours(JANELA_H))]).await.map_err(e)?.get(0);
    if n == 0 {
        return Ok(());
    }
    let dia = agora.with_timezone(&chrono_tz::America::Sao_Paulo).date_naive();
    let alvo = dia.signed_duration_since(chrono::NaiveDate::from_ymd_opt(2026, 1, 1).expect("data")).num_days() + 1;
    criar_execucao(cli, org, DEVOPS, "Resumir as mudanças de código das últimas 24 h por projeto.", "diario", alvo, &PASSOS_DIARIO, agora).await?;
    Ok(())
}

pub(crate) async fn passo(cli: &Client, org: Org, exec: i64, ordem: i32, c: &Contexto, d: &Deps<'_>) -> Result<Saida, Falha> {
    let _ = exec;
    if c.tipo == "diario" {
        return passo_diario(cli, org, ordem, c).await;
    }
    let de = c.evento_em - Duration::hours(JANELA_H);
    match ordem {
        1 => {
            let r = cli.query_opt("SELECT agenda, repositorio FROM fluxos WHERE org_id = $1 AND slug = $2", &[&org.0, &c.fluxo]).await.map_err(|x| banco(e(x)))?;
            Ok(Saida::ok(match r {
                Some(r) => {
                    let repo: Option<String> = r.get(1);
                    format!("fluxo {} · projeto {} · {}", c.fluxo, c.projeto, repo.filter(|x| !x.is_empty()).map(|x| format!("repositório {x}")).unwrap_or_else(|| "sem repositório configurado".into()))
                }
                None => format!("fluxo {} ainda não cadastrado; projeto assumido: {}", c.fluxo, c.projeto),
            }))
        }
        2 => {
            let m = mudancas_do_projeto(cli, org, &c.projeto, de, c.evento_em).await.map_err(banco)?;
            let mut s = Saida::ok(if m.is_empty() {
                format!("nenhuma mudança registrada no projeto {} entre {} e {}", c.projeto, dia_hora(de), dia_hora(c.evento_em))
            } else {
                format!("{} no projeto {} entre {} e {}", plural(m.len(), "mudança", "mudanças"), c.projeto, dia_hora(de), dia_hora(c.evento_em))
            });
            s.evidencias = m.iter().take(5).map(|x| (format!("commit {} · {} · {}", x.sha, x.mensagem, dia_hora(x.em)), Some(format!("mudanca:{}:{}", x.projeto, x.sha)))).collect();
            Ok(s)
        }
        3 => passo_github(cli, org, c, d, DEVOPS, de, c.evento_em).await,
        4 => {
            let v = outros_falhos(cli, org, c).await?;
            Ok(Saida::ok(if v.is_empty() {
                format!("nenhum outro fluxo do projeto {} falhou na janela", c.projeto)
            } else {
                format!("{} do projeto {} {} na janela: {}", plural(v.len(), "outro fluxo", "outros fluxos"), c.projeto, if v.len() == 1 { "falhou" } else { "falharam" }, v.join(", "))
            }))
        }
        5 => analise(cli, org, exec, c).await,
        _ => Ok(Saida::ok("revisão humana pedida; nada foi executado nem alterado".into())),
    }
}

/// Outros fluxos do mesmo projeto com execução que falhou perto do evento (sinal de causa comum).
async fn outros_falhos(cli: &Client, org: Org, c: &Contexto) -> Result<Vec<String>, Falha> {
    let j = Duration::minutes(JANELA_CAUSA_COMUM_MIN);
    Ok(cli
        .query(
            "SELECT DISTINCT x.fluxo FROM execucoes x JOIN fluxos f ON f.org_id = x.org_id AND f.slug = x.fluxo
             WHERE x.org_id = $1 AND x.fluxo <> 'tower-teste' AND x.fluxo <> $2 AND COALESCE(NULLIF(f.projeto, ''), f.slug) = $3 AND x.status = 'falha' AND x.inicio BETWEEN $4 AND $5
             ORDER BY 1 LIMIT 10",
            &[&org.0, &c.fluxo, &c.projeto, &(c.evento_em - j), &(c.evento_em + j)],
        )
        .await
        .map_err(|x| banco(e(x)))?
        .iter()
        .map(|r| r.get(0))
        .collect())
}

async fn analise(cli: &Client, org: Org, exec: i64, c: &Contexto) -> Result<Saida, Falha> {
    let de = c.evento_em - Duration::hours(JANELA_H);
    let m = mudancas_do_projeto(cli, org, &c.projeto, de, c.evento_em).await.map_err(banco)?;
    let outros = outros_falhos(cli, org, c).await?;
    let deploys: Vec<String> = cli
        .query("SELECT descricao FROM agente_evidencias WHERE execucao_id = $1 AND ref LIKE 'github:%' ORDER BY codigo", &[&exec])
        .await
        .map_err(|x| banco(e(x)))?
        .iter()
        .map(|r| r.get(0))
        .collect();
    let p3: Option<(String, Option<String>)> = cli
        .query_opt("SELECT estado, resultado FROM agente_passos WHERE execucao_id = $1 AND ordem = 3", &[&exec])
        .await
        .map_err(|x| banco(e(x)))?
        .map(|r| (r.get(0), r.get(1)));
    let o_que = if c.tipo == "falhou" { "falhou" } else { "não rodou no horário" };
    let mut t = format!("Fatos: {} {o_que} (evento às {}); o projeto é {}.", c.fluxo, dia_hora(c.evento_em), c.projeto);
    t.push_str(&format!("\nMudanças do projeto nas {JANELA_H} h antes: {}.", if m.is_empty() { "nenhuma registrada".to_string() } else { texto_mudancas(&m) }));
    t.push_str(&format!(
        "\nDeploys: {}.",
        if !deploys.is_empty() {
            deploys.join("; ")
        } else if p3.as_ref().is_some_and(|p| p.0 == "pulado") {
            format!("GitHub não consultado ({})", p3.and_then(|p| p.1).unwrap_or_default())
        } else {
            "nenhum na janela".into()
        }
    ));
    t.push_str(&format!(
        "\nOutros fluxos do projeto com falha na mesma janela: {}.",
        if outros.is_empty() { "nenhum".to_string() } else { outros.join(", ") }
    ));
    t.push_str("\nHipóteses (baixa confiança): ");
    let mut hip = Vec::new();
    if !outros.is_empty() {
        hip.push(format!("{} fluxos do mesmo projeto falharam juntos, o que sugere causa comum (dependência ou ambiente compartilhado)", outros.len() + 1));
    }
    if !m.is_empty() {
        hip.push(format!("houve {} de código antes do evento; a coincidência de horário pode ter relação, mas não está comprovada", plural(m.len(), "mudança", "mudanças")));
    }
    if !deploys.is_empty() {
        hip.push("houve deploy na janela, com a mesma ressalva".into());
    }
    if hip.is_empty() {
        t.push_str("nenhuma mudança, deploy ou falha em outro fluxo explica o evento.");
    } else {
        t.push_str(&format!("{}.", hip.join("; ")));
    }
    t.push_str("\nIncertezas: a Tower só recebe os commits dos últimos 30 dias dos diretórios dos fluxos e não sabe o que cada commit alterou; ausência de mudança não prova que o código está certo.");
    let (grav, titulo) = if !outros.is_empty() {
        ("alta", format!("{} e mais {} de {} falharam juntos: causa comum provável", c.fluxo, plural(outros.len(), "fluxo", "fluxos"), c.projeto))
    } else if !m.is_empty() || !deploys.is_empty() {
        ("media", format!("{} {o_que} depois de mudança em {}: possível relação", c.fluxo, c.projeto))
    } else {
        ("baixa", format!("{} {o_que} sem mudança nem deploy na janela", c.fluxo))
    };
    let mut s = Saida::ok(t.clone());
    s.achados.push(NovoAchado { gravidade: grav, titulo, detalhe: t.lines().nth(1).unwrap_or("").to_string(), fluxo: Some(c.fluxo.clone()), chave: format!("incidente:{}", c.incidente) });
    Ok(s)
}

async fn passo_diario(cli: &Client, org: Org, ordem: i32, c: &Contexto) -> Result<Saida, Falha> {
    let linhas = cli
        .query(
            "SELECT projeto, count(*), max(em) FROM mudancas WHERE org_id = $1 AND em >= $2 AND em <= $3 GROUP BY projeto ORDER BY projeto",
            &[&org.0, &(c.agora - Duration::hours(JANELA_H)), &c.agora],
        )
        .await
        .map_err(|x| banco(e(x)))?;
    let resumo: Vec<(String, i64, DateTime<Utc>)> = linhas.iter().map(|r| (r.get(0), r.get(1), r.get(2))).collect();
    if ordem == 1 {
        let total: i64 = resumo.iter().map(|r| r.1).sum();
        return Ok(Saida::ok(format!("{} em {} nas últimas {JANELA_H} h", plural(total, "mudança", "mudanças"), plural(resumo.len(), "projeto", "projetos"))));
    }
    let mut s = Saida::ok(format!("{} resumos por projeto gravados", resumo.len()));
    for (projeto, n, ultima) in resumo {
        s.achados.push(NovoAchado {
            gravidade: "info",
            titulo: format!("{projeto}: {} nas últimas {JANELA_H} h", plural(n, "mudança", "mudanças")),
            detalhe: format!("Última às {}.", dia_hora(ultima)),
            fluxo: None,
            chave: format!("mudancas:{projeto}"),
        });
    }
    Ok(s)
}
