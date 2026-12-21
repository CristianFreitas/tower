//! Especialista Reliability: confere lote parcial, falha de execução e atraso, sempre só lendo o que a Tower já recebeu.
//! Sem IA: cada passo é uma consulta ou um cálculo, e a análise separa fatos, hipóteses (baixa confiança) e incertezas.

use super::*;

/// Os 7 passos num lote de resultado parcial (piloto da 0010).
pub const PASSOS: [PassoDef; 7] = [
    ("Ler o contrato do fluxo", "tower.ler_contrato", "leitura"),
    ("Ler os eventos do lote", "tower.ler_eventos", "leitura"),
    ("Contar confirmações", "tower.contar_confirmacoes", "leitura"),
    ("Comparar os conjuntos e listar faltantes", "calculo.local", "leitura, sem IA"),
    ("Listar deploys na janela no GitHub", "github.listar_deploys", "leitura de deployments"),
    ("Escrever a análise", "analise.local", "leitura, sem IA"),
    ("Pedir revisão humana", "tower.pedir_revisao", "só registra"),
];

/// Execução que falhou.
pub const PASSOS_FALHA: [PassoDef; 7] = [
    ("Ler o contrato do fluxo", "tower.ler_contrato", "leitura"),
    ("Ler o log final da execução que falhou", "tower.ler_execucao", "leitura, log sem segredos"),
    ("Comparar com a última execução de sucesso", "calculo.local", "leitura, sem IA"),
    ("Contar as falhas do fluxo em 7 e 30 dias", "tower.ler_execucoes", "leitura"),
    ("Procurar mudanças de código nas 24 h antes da falha", "tower.ler_mudancas", "leitura"),
    ("Escrever a análise", "analise.local", "leitura, sem IA"),
    ("Pedir revisão humana", "tower.pedir_revisao", "só registra"),
];

/// Sucesso sem o resultado que o canário do fluxo declara.
pub const PASSOS_CANARIO: [PassoDef; 7] = [
    ("Ler o contrato do fluxo e o canário", "tower.ler_contrato", "leitura"),
    ("Procurar o padrão no log final da execução", "tower.ler_execucao", "leitura, log sem segredos"),
    ("Comparar com o último sucesso que tinha o resultado", "calculo.local", "leitura, sem IA"),
    ("Contar os sucessos sem resultado em 7 e 30 dias", "tower.ler_incidentes", "leitura"),
    ("Procurar mudanças de código nas 24 h antes da execução", "tower.ler_mudancas", "leitura"),
    ("Escrever a análise", "analise.local", "leitura, sem IA"),
    ("Pedir revisão humana", "tower.pedir_revisao", "só registra"),
];

/// Fluxo que não rodou no horário.
pub const PASSOS_ATRASO: [PassoDef; 7] = [
    ("Ler o contrato do fluxo", "tower.ler_contrato", "leitura"),
    ("Ver o último sinal e o horário esperado", "tower.ler_execucoes", "leitura"),
    ("Ver se o agente local manda sinal de outros fluxos", "tower.ler_batimentos", "leitura"),
    ("Contar os atrasos do fluxo em 7 e 30 dias", "tower.ler_incidentes", "leitura"),
    ("Procurar mudanças de código nas 24 h antes do atraso", "tower.ler_mudancas", "leitura"),
    ("Escrever a análise", "analise.local", "leitura, sem IA"),
    ("Pedir revisão humana", "tower.pedir_revisao", "só registra"),
];

const ERRO_MAX: usize = 300;
const JANELA_MUDANCAS_H: i64 = 24;
/// Sinal "vivo" de outro fluxo: batimento nos últimos 30 minutos.
const SINAL_VIVO_MIN: i64 = 30;

pub(crate) async fn passo(cli: &Client, org: Org, exec: i64, ordem: i32, c: &Contexto, d: &Deps<'_>) -> Result<Saida, Falha> {
    match c.tipo.as_str() {
        "falhou" => passo_falha(cli, org, ordem, c).await,
        "canario" => passo_canario(cli, org, ordem, c).await,
        "atrasado" => passo_atraso(cli, org, ordem, c).await,
        _ => passo_parcial(cli, org, exec, ordem, c, d).await,
    }
}

// ---------- linha de erro do log ----------

fn linha_de_erro(t: &str) -> bool {
    let m = t.to_lowercase();
    if ["0 error", "0 erro", "no error", "sem erro", "errors=0", "errors: 0"].iter().any(|x| m.contains(x)) {
        return false;
    }
    const PALAVRAS: [&str; 12] = ["error", "erro", "exception", "traceback", "fatal", "panic", "failed", "falha", "denied", "refused", "timeout", "timed out"];
    if PALAVRAS.iter().any(|p| m.contains(p)) {
        return true;
    }
    ["exit=", "exit code ", "exit code: ", "exit status "].iter().any(|k| {
        m.find(k).is_some_and(|i| {
            let n: String = m[i + k.len()..].chars().take_while(|c| c.is_ascii_digit()).collect();
            n.parse::<u32>().is_ok_and(|n| n != 0)
        })
    })
}

/// Primeira linha do log que parece erro, já sem segredo (a mesma redação do agente local) e com até 300 caracteres.
pub fn primeira_linha_de_erro(log: &str) -> Option<String> {
    posicao_primeiro_erro(log).map(|(_, l)| l)
}

/// Posição (índice em `redigir(log).lines()`, a partir de 0) e texto da primeira linha de erro, já redigida.
pub fn posicao_primeiro_erro(log: &str) -> Option<(usize, String)> {
    let limpo = crate::redigir::redigir(log);
    limpo.lines().enumerate().find(|(_, l)| !l.trim().is_empty() && linha_de_erro(l.trim())).map(|(i, l)| (i, l.trim().chars().take(ERRO_MAX).collect()))
}

// ---------- leituras ----------

struct ExecInfo {
    id: i64,
    inicio: DateTime<Utc>,
    fim: Option<DateTime<Utc>>,
    codigo: Option<i32>,
    log: String,
}

impl ExecInfo {
    fn duracao(&self) -> Option<f64> {
        self.fim.map(|f| (f - self.inicio).num_milliseconds().max(0) as f64 / 1000.0)
    }
}

fn exec_de(r: &tokio_postgres::Row) -> ExecInfo {
    ExecInfo { id: r.get(0), inicio: r.get(1), fim: r.get(2), codigo: r.get(3), log: r.get(4) }
}

const COLS_EXEC: &str = "id, inicio, fim, codigo_saida, log_final";

struct Contrato {
    agenda: String,
    projeto: String,
    ultimo_sucesso: Option<DateTime<Utc>>,
    existe: bool,
}

async fn contrato(cli: &Client, org: Org, c: &Contexto) -> Result<Contrato, Falha> {
    let r = cli.query_opt("SELECT agenda FROM fluxos WHERE org_id = $1 AND slug = $2", &[&org.0, &c.fluxo]).await.map_err(|x| banco(e(x)))?;
    let ult: Option<DateTime<Utc>> = cli
        .query_one("SELECT max(inicio) FROM execucoes WHERE org_id = $1 AND fluxo = $2 AND status = 'sucesso'", &[&org.0, &c.fluxo])
        .await
        .map_err(|x| banco(e(x)))?
        .get(0);
    Ok(Contrato { agenda: r.as_ref().map(|r| r.get::<_, String>(0)).unwrap_or_default(), projeto: c.projeto.clone(), ultimo_sucesso: ult, existe: r.is_some() })
}

fn texto_contrato(k: &Contrato, c: &Contexto) -> String {
    if !k.existe {
        return format!("fluxo {} ainda não cadastrado: só o incidente existe", c.fluxo);
    }
    format!(
        "fluxo {} · agenda {} · projeto {} · {}",
        c.fluxo,
        if k.agenda.trim().is_empty() { "sem agenda".to_string() } else { k.agenda.clone() },
        k.projeto,
        k.ultimo_sucesso.map(|u| format!("último sucesso {}", dia_hora(u))).unwrap_or_else(|| "nenhum sucesso registrado".into())
    )
}

async fn contar_execucoes(cli: &Client, org: Org, fluxo: &str, status: &str, agora: DateTime<Utc>) -> Result<(i64, i64), Falha> {
    let r = cli
        .query_one(
            "SELECT count(*) FILTER (WHERE inicio >= $4), count(*) FROM execucoes WHERE org_id = $1 AND fluxo = $2 AND status = $3 AND inicio >= $5",
            &[&org.0, &fluxo, &status, &(agora - Duration::days(7)), &(agora - Duration::days(30))],
        )
        .await
        .map_err(|x| banco(e(x)))?;
    Ok((r.get(0), r.get(1)))
}

async fn contar_incidentes(cli: &Client, org: Org, fluxo: &str, tipo: &str, agora: DateTime<Utc>) -> Result<(i64, i64), Falha> {
    let r = cli
        .query_one(
            "SELECT count(*) FILTER (WHERE aberto_em >= $4), count(*) FROM incidentes WHERE org_id = $1 AND fluxo = $2 AND tipo = $3 AND aberto_em >= $5",
            &[&org.0, &fluxo, &tipo, &(agora - Duration::days(7)), &(agora - Duration::days(30))],
        )
        .await
        .map_err(|x| banco(e(x)))?;
    Ok((r.get(0), r.get(1)))
}

async fn mudancas_da_janela(cli: &Client, org: Org, c: &Contexto) -> Result<Vec<Mudanca>, Falha> {
    mudancas_do_projeto(cli, org, &c.projeto, c.evento_em - Duration::hours(JANELA_MUDANCAS_H), c.evento_em).await.map_err(banco)
}

fn passo_mudancas(m: &[Mudanca], c: &Contexto) -> Saida {
    let mut s = Saida::ok(if m.is_empty() {
        format!("nenhuma mudança registrada no projeto {} nas {JANELA_MUDANCAS_H} h antes de {}", c.projeto, dia_hora(c.evento_em))
    } else {
        format!("{} no projeto {} nas {JANELA_MUDANCAS_H} h antes de {}", plural(m.len(), "mudança", "mudanças"), c.projeto, dia_hora(c.evento_em))
    });
    s.evidencias = m.iter().take(5).map(|x| (format!("commit {} · {} · {}", x.sha, x.mensagem, dia_hora(x.em)), Some(format!("mudanca:{}:{}", x.projeto, x.sha)))).collect();
    s
}

// ---------- falha de execução ----------

struct FatosFalha {
    falhou: Option<ExecInfo>,
    erro: Option<String>,
    ultimo_ok: Option<ExecInfo>,
    f7: i64,
    f30: i64,
    mudancas: Vec<Mudanca>,
}

async fn fatos_falha(cli: &Client, org: Org, c: &Contexto) -> Result<FatosFalha, Falha> {
    let falhou = match c.execucao_falha {
        Some(id) => cli.query_opt(&format!("SELECT {COLS_EXEC} FROM execucoes WHERE org_id = $1 AND id = $2"), &[&org.0, &id]).await.map_err(|x| banco(e(x)))?,
        None => None,
    };
    let falhou = match falhou {
        Some(r) => Some(exec_de(&r)),
        None => cli
            .query_opt(&format!("SELECT {COLS_EXEC} FROM execucoes WHERE org_id = $1 AND fluxo = $2 AND status = 'falha' ORDER BY inicio DESC LIMIT 1"), &[&org.0, &c.fluxo])
            .await
            .map_err(|x| banco(e(x)))?
            .map(|r| exec_de(&r)),
    };
    let erro = falhou.as_ref().and_then(|x| primeira_linha_de_erro(&x.log));
    let ate = falhou.as_ref().map(|x| x.inicio).unwrap_or(c.evento_em);
    let ultimo_ok = cli
        .query_opt(
            &format!("SELECT {COLS_EXEC} FROM execucoes WHERE org_id = $1 AND fluxo = $2 AND status = 'sucesso' AND inicio < $3 ORDER BY inicio DESC LIMIT 1"),
            &[&org.0, &c.fluxo, &ate],
        )
        .await
        .map_err(|x| banco(e(x)))?
        .map(|r| exec_de(&r));
    let (f7, f30) = contar_execucoes(cli, org, &c.fluxo, "falha", c.agora).await?;
    let mudancas = mudancas_da_janela(cli, org, c).await?;
    Ok(FatosFalha { falhou, erro, ultimo_ok, f7, f30, mudancas })
}

fn dur(x: Option<f64>) -> String {
    x.map(tempo::duracao_curta).unwrap_or_else(|| "duração desconhecida".into())
}

fn comparacao(f: &FatosFalha) -> String {
    let (Some(x), Some(ok)) = (&f.falhou, &f.ultimo_ok) else {
        return "sem execução de sucesso anterior para comparar".into();
    };
    let cod = |c: Option<i32>| c.map(|c| c.to_string()).unwrap_or_else(|| "sem código".into());
    format!(
        "duração {} contra {} na última de sucesso ({}); código de saída {} contra {}",
        dur(x.duracao()),
        dur(ok.duracao()),
        dia_hora(ok.inicio),
        cod(x.codigo),
        cod(ok.codigo)
    )
}

async fn passo_falha(cli: &Client, org: Org, ordem: i32, c: &Contexto) -> Result<Saida, Falha> {
    match ordem {
        1 => Ok(Saida::ok(texto_contrato(&contrato(cli, org, c).await?, c))),
        2 => {
            let f = fatos_falha(cli, org, c).await?;
            let Some(x) = &f.falhou else {
                return Ok(Saida::ok("nenhuma execução com falha encontrada para este fluxo".into()));
            };
            let cod = x.codigo.map(|c| c.to_string()).unwrap_or_else(|| "sem código".into());
            let mut s = Saida::ok(format!(
                "execução de {}: código de saída {cod}, {} · {}",
                dia_hora(x.inicio),
                dur(x.duracao()),
                f.erro.as_ref().map(|e| format!("primeira linha de erro: {e}")).unwrap_or_else(|| "nenhuma linha de erro reconhecida no log final".into())
            ));
            s.evidencias.push((format!("execução de {} falhou (código {cod})", dia_hora(x.inicio)), Some(format!("execucao:{}", x.id))));
            if let Some(er) = &f.erro {
                s.evidencias.push((format!("erro no log: {er}"), Some(format!("execucao:{}:log", x.id))));
            }
            Ok(s)
        }
        3 => Ok(Saida::ok(comparacao(&fatos_falha(cli, org, c).await?))),
        4 => {
            let (f7, f30) = contar_execucoes(cli, org, &c.fluxo, "falha", c.agora).await?;
            Ok(Saida::ok(format!("{} em 7 dias e {f30} em 30 dias", plural(f7, "falha", "falhas"))))
        }
        5 => Ok(passo_mudancas(&mudancas_da_janela(cli, org, c).await?, c)),
        6 => {
            let k = contrato(cli, org, c).await?;
            let f = fatos_falha(cli, org, c).await?;
            Ok(analise_falha(c, &k, &f))
        }
        _ => Ok(Saida::ok("revisão humana pedida; nada foi executado nem alterado".into())),
    }
}

fn analise_falha(c: &Contexto, k: &Contrato, f: &FatosFalha) -> Saida {
    let quando = f.falhou.as_ref().map(|x| dia_hora(x.inicio)).unwrap_or_else(|| dia_hora(c.evento_em));
    let cod = f.falhou.as_ref().and_then(|x| x.codigo).map(|c| format!("código de saída {c}")).unwrap_or_else(|| "sem código de saída".into());
    let mut t = format!("Fatos: {} falhou em {quando} ({cod}, {}).", c.fluxo, dur(f.falhou.as_ref().and_then(|x| x.duracao())));
    match &f.erro {
        Some(er) => t.push_str(&format!(" Primeira linha de erro no log final: {er}")),
        None => t.push_str(" O log final não tem linha de erro reconhecível."),
    }
    t.push_str(&format!("\nComparação com o último sucesso: {}.", comparacao(f)));
    t.push_str(&format!("\nRecorrência: {} em 7 dias e {} em 30 dias.", plural(f.f7, "falha", "falhas"), f.f30));
    t.push_str("\nHipóteses (baixa confiança): ");
    if f.mudancas.is_empty() {
        t.push_str(&format!("nenhuma mudança de código registrada no projeto {} nas {JANELA_MUDANCAS_H} h antes da falha; não há hipótese de mudança.", c.projeto));
    } else {
        t.push_str(&format!(
            "houve {} de código no projeto {} nas {JANELA_MUDANCAS_H} h antes da falha ({}). A coincidência de horário pode ter relação com a falha, mas não está comprovada e não é a causa.",
            plural(f.mudancas.len(), "mudança", "mudanças"),
            c.projeto,
            texto_mudancas(&f.mudancas)
        ));
    }
    t.push_str("\nIncertezas: a Tower só guarda o final do log (últimas 200 linhas, até 64 KiB), então a causa real pode estar antes dele; também não sabe o estado dos sistemas que o job chama.");
    let recorrente = f.f7 >= 3;
    let titulo = match &f.erro {
        Some(er) => format!("{} falhou: {}", c.fluxo, er.chars().take(120).collect::<String>()),
        None => format!("{} falhou", c.fluxo),
    };
    let detalhe = if recorrente { format!("Recorrente: {} em 7 dias. {}", plural(f.f7, "falha", "falhas"), t.lines().next().unwrap_or("")) } else { t.lines().next().unwrap_or("").to_string() };
    let _ = k;
    let mut s = Saida::ok(t);
    s.achados.push(NovoAchado { gravidade: if recorrente { "alta" } else { "media" }, titulo, detalhe, fluxo: Some(c.fluxo.clone()), chave: format!("incidente:{}", c.incidente) });
    s
}

// ---------- canário: sucesso sem o resultado esperado ----------

struct FatosCanario {
    padrao: String,
    exec: Option<ExecInfo>,
    casa: bool,
    ultimo_com_padrao: Option<ExecInfo>,
    c7: i64,
    c30: i64,
    mudancas: Vec<Mudanca>,
}

async fn fatos_canario(cli: &Client, org: Org, c: &Contexto) -> Result<FatosCanario, Falha> {
    let padrao: String = cli
        .query_opt("SELECT canario FROM fluxos WHERE org_id = $1 AND slug = $2", &[&org.0, &c.fluxo])
        .await
        .map_err(|x| banco(e(x)))?
        .and_then(|r| r.get::<_, Option<String>>(0))
        .unwrap_or_default();
    let exec = match c.execucao_falha {
        Some(id) => cli.query_opt(&format!("SELECT {COLS_EXEC} FROM execucoes WHERE org_id = $1 AND id = $2"), &[&org.0, &id]).await.map_err(|x| banco(e(x)))?,
        None => None,
    }
    .map(|r| exec_de(&r));
    let casa = exec.as_ref().is_some_and(|x| crate::canario::casa(&padrao, &x.log));
    let ate = exec.as_ref().map(|x| x.inicio).unwrap_or(c.evento_em);
    let anteriores = cli
        .query(&format!("SELECT {COLS_EXEC} FROM execucoes WHERE org_id = $1 AND fluxo = $2 AND status = 'sucesso' AND inicio < $3 ORDER BY inicio DESC LIMIT 50"), &[&org.0, &c.fluxo, &ate])
        .await
        .map_err(|x| banco(e(x)))?;
    let ultimo_com_padrao = anteriores.iter().map(exec_de).find(|x| crate::canario::casa(&padrao, &x.log));
    let (c7, c30) = contar_incidentes(cli, org, &c.fluxo, "canario", c.agora).await?;
    let mudancas = mudancas_da_janela(cli, org, c).await?;
    Ok(FatosCanario { padrao, exec, casa, ultimo_com_padrao, c7, c30, mudancas })
}

fn texto_padrao(p: &str) -> String {
    if p.trim().is_empty() { "o fluxo não declara mais canário".into() } else { format!("padrão esperado `{}`", p.chars().take(crate::canario::MAX_PADRAO).collect::<String>()) }
}

async fn passo_canario(cli: &Client, org: Org, ordem: i32, c: &Contexto) -> Result<Saida, Falha> {
    match ordem {
        1 => {
            let k = contrato(cli, org, c).await?;
            let f = fatos_canario(cli, org, c).await?;
            Ok(Saida::ok(format!("{} · {}", texto_contrato(&k, c), texto_padrao(&f.padrao))))
        }
        2 => {
            let f = fatos_canario(cli, org, c).await?;
            let Some(x) = &f.exec else { return Ok(Saida::ok("a execução do incidente não foi encontrada".into())) };
            let mut s = Saida::ok(format!(
                "execução de {} terminou com sucesso ({}) e o log final {} o padrão ({} bytes de log)",
                dia_hora(x.inicio),
                dur(x.duracao()),
                if f.casa { "tem" } else { "não tem" },
                x.log.len()
            ));
            s.evidencias.push((format!("execução de {} · {}", dia_hora(x.inicio), texto_padrao(&f.padrao)), Some(format!("execucao:{}", x.id))));
            Ok(s)
        }
        3 => {
            let f = fatos_canario(cli, org, c).await?;
            Ok(Saida::ok(match &f.ultimo_com_padrao {
                Some(ok) => format!("último sucesso com o resultado: {} ({}, código de saída {}); log atual com {} bytes contra {}", dia_hora(ok.inicio), dur(ok.duracao()), ok.codigo.map(|c| c.to_string()).unwrap_or_else(|| "sem código".into()), f.exec.as_ref().map(|x| x.log.len()).unwrap_or(0), ok.log.len()),
                None => "nenhum sucesso anterior tinha o resultado esperado (nas últimas 50 execuções de sucesso)".into(),
            }))
        }
        4 => {
            let (c7, c30) = contar_incidentes(cli, org, &c.fluxo, "canario", c.agora).await?;
            Ok(Saida::ok(format!("{} em 7 dias e {c30} em 30 dias", plural(c7, "sucesso sem resultado", "sucessos sem resultado"))))
        }
        5 => Ok(passo_mudancas(&mudancas_da_janela(cli, org, c).await?, c)),
        6 => {
            let f = fatos_canario(cli, org, c).await?;
            Ok(analise_canario(c, &f))
        }
        _ => Ok(Saida::ok("revisão humana pedida; nada foi executado nem alterado".into())),
    }
}

fn analise_canario(c: &Contexto, f: &FatosCanario) -> Saida {
    let quando = f.exec.as_ref().map(|x| dia_hora(x.inicio)).unwrap_or_else(|| dia_hora(c.evento_em));
    let mut t = format!("Fatos: {} terminou com sucesso em {quando}, mas o log final {} ({}).", c.fluxo, if f.casa { "agora tem o padrão" } else { "não tem o resultado esperado" }, texto_padrao(&f.padrao));
    match &f.ultimo_com_padrao {
        Some(ok) => t.push_str(&format!("\nO último sucesso com o resultado foi em {}.", dia_hora(ok.inicio))),
        None => t.push_str("\nNenhum dos sucessos anteriores lidos tinha o resultado; o padrão pode estar errado."),
    }
    t.push_str(&format!("\nRecorrência: {} em 7 dias e {} em 30 dias.", plural(f.c7, "ocorrência", "ocorrências"), f.c30));
    t.push_str("\nHipóteses (baixa confiança): ");
    if f.mudancas.is_empty() {
        t.push_str(&format!("nenhuma mudança de código registrada no projeto {} nas {JANELA_MUDANCAS_H} h antes; o job pode ter rodado sem fazer o trabalho (entrada vazia, destino fora do ar) ou o padrão estar desatualizado.", c.projeto));
    } else {
        t.push_str(&format!("houve {} de código no projeto {} nas {JANELA_MUDANCAS_H} h antes ({}); pode ter mudado a mensagem do log, mas não está comprovado.", plural(f.mudancas.len(), "mudança", "mudanças"), c.projeto, texto_mudancas(&f.mudancas)));
    }
    t.push_str("\nIncertezas: a Tower só guarda o final do log (últimas 200 linhas, até 64 KiB); o resultado pode ter ficado antes dele.");
    let mut s = Saida::ok(t.clone());
    s.achados.push(NovoAchado {
        gravidade: if f.c7 >= 3 { "alta" } else { "media" },
        titulo: format!("{} terminou com sucesso, mas sem o resultado esperado", c.fluxo),
        detalhe: t.lines().next().unwrap_or("").to_string(),
        fluxo: Some(c.fluxo.clone()),
        chave: format!("incidente:{}", c.incidente),
    });
    s
}

// ---------- atraso ----------

struct FatosAtraso {
    ultimo_sinal: Option<DateTime<Utc>>,
    outros_batimentos: i64,
    outras_execucoes: i64,
    a7: i64,
    a30: i64,
    mudancas: Vec<Mudanca>,
}

async fn fatos_atraso(cli: &Client, org: Org, c: &Contexto) -> Result<FatosAtraso, Falha> {
    let r = cli
        .query_one(
            "SELECT GREATEST((SELECT max(inicio) FROM execucoes WHERE org_id = $1 AND fluxo = $2), f.ultimo_batimento) FROM fluxos f WHERE f.org_id = $1 AND f.slug = $2",
            &[&org.0, &c.fluxo],
        )
        .await;
    // Fluxo ainda não cadastrado: não há sinal.
    let ultimo_sinal: Option<DateTime<Utc>> = r.ok().and_then(|r| r.get(0));
    let outros_batimentos: i64 = cli
        .query_one("SELECT count(*) FROM fluxos WHERE org_id = $1 AND slug <> $2 AND slug <> 'tower-teste' AND ultimo_batimento >= $3", &[&org.0, &c.fluxo, &(c.agora - Duration::minutes(SINAL_VIVO_MIN))])
        .await
        .map_err(|x| banco(e(x)))?
        .get(0);
    let outras_execucoes: i64 = cli
        .query_one("SELECT count(*) FROM execucoes WHERE org_id = $1 AND fluxo <> $2 AND inicio >= $3", &[&org.0, &c.fluxo, &(c.agora - Duration::hours(1))])
        .await
        .map_err(|x| banco(e(x)))?
        .get(0);
    let (a7, a30) = contar_incidentes(cli, org, &c.fluxo, "atrasado", c.agora).await?;
    let mudancas = mudancas_da_janela(cli, org, c).await?;
    Ok(FatosAtraso { ultimo_sinal, outros_batimentos, outras_execucoes, a7, a30, mudancas })
}

fn texto_sinais(f: &FatosAtraso) -> String {
    if f.outros_batimentos > 0 {
        format!("agente local vivo: {} nos últimos {SINAL_VIVO_MIN} min (e {} na última hora)", if f.outros_batimentos == 1 { "1 outro fluxo mandou batimento".to_string() } else { format!("{} outros fluxos mandaram batimento", f.outros_batimentos) }, if f.outras_execucoes == 1 { "1 execução começou".to_string() } else { format!("{} execuções começaram", f.outras_execucoes) })
    } else {
        format!("nenhum outro fluxo mandou batimento nos últimos {SINAL_VIVO_MIN} min ({} na última hora)", if f.outras_execucoes == 1 { "1 execução começou".to_string() } else { format!("{} execuções começaram", f.outras_execucoes) })
    }
}

async fn passo_atraso(cli: &Client, org: Org, ordem: i32, c: &Contexto) -> Result<Saida, Falha> {
    match ordem {
        1 => Ok(Saida::ok(texto_contrato(&contrato(cli, org, c).await?, c))),
        2 => {
            let f = fatos_atraso(cli, org, c).await?;
            let mut s = Saida::ok(format!(
                "esperado às {}; último sinal {}",
                dia_hora(c.evento_em),
                f.ultimo_sinal.map(|u| format!("{} (execução ou batimento)", dia_hora(u))).unwrap_or_else(|| "nenhum (o fluxo nunca mandou execução nem batimento)".into())
            ));
            s.evidencias.push((format!("esperado às {} · último sinal {}", dia_hora(c.evento_em), f.ultimo_sinal.map(dia_hora).unwrap_or_else(|| "nenhum".into())), Some(format!("incidente:{}", c.incidente))));
            Ok(s)
        }
        3 => {
            let f = fatos_atraso(cli, org, c).await?;
            let mut s = Saida::ok(texto_sinais(&f));
            s.evidencias.push((texto_sinais(&f), Some(format!("batimentos:{}", c.fluxo))));
            Ok(s)
        }
        4 => {
            let (a7, a30) = contar_incidentes(cli, org, &c.fluxo, "atrasado", c.agora).await?;
            Ok(Saida::ok(format!("{} em 7 dias e {a30} em 30 dias", plural(a7, "atraso", "atrasos"))))
        }
        5 => Ok(passo_mudancas(&mudancas_da_janela(cli, org, c).await?, c)),
        6 => {
            let k = contrato(cli, org, c).await?;
            let f = fatos_atraso(cli, org, c).await?;
            Ok(analise_atraso(c, &k, &f))
        }
        _ => Ok(Saida::ok("revisão humana pedida; nada foi executado nem alterado".into())),
    }
}

fn analise_atraso(c: &Contexto, k: &Contrato, f: &FatosAtraso) -> Saida {
    let mut t = format!(
        "Fatos: {} deveria ter rodado às {} (agenda {}) e o último sinal é {}. {}.",
        c.fluxo,
        dia_hora(c.evento_em),
        if k.agenda.trim().is_empty() { "não informada" } else { &k.agenda },
        f.ultimo_sinal.map(dia_hora).unwrap_or_else(|| "inexistente".into()),
        texto_sinais(f)
    );
    t.push_str(&format!("\nRecorrência: {} em 7 dias e {} em 30 dias.", plural(f.a7, "atraso", "atrasos"), f.a30));
    t.push_str("\nHipóteses (baixa confiança): ");
    let parada = f.outros_batimentos == 0;
    if parada {
        t.push_str("a máquina ou o agente local pode estar parado, já que nenhum outro fluxo mandou sinal; também pode não haver outro fluxo ativo neste horário.");
    } else {
        t.push_str("o agente local está mandando sinal, então o provável é que só este job não rodou (cron, comando ou permissão); não está comprovado.");
    }
    if !f.mudancas.is_empty() {
        t.push_str(&format!(" Houve {} de código no projeto {} nas {JANELA_MUDANCAS_H} h antes ({}); coincidência de horário, não causa.", plural(f.mudancas.len(), "mudança", "mudanças"), c.projeto, texto_mudancas(&f.mudancas)));
    }
    t.push_str("\nIncertezas: a Tower só vê execuções e batimentos enviados pelo agente local; um job que rodou mas não foi lido pelo agente parece atrasado.");
    let titulo = if parada { format!("{} atrasado e sem sinal de outros fluxos (máquina ou agente parado?)", c.fluxo) } else { format!("{} atrasado: o job não rodou, o agente local está vivo", c.fluxo) };
    let mut s = Saida::ok(t.clone());
    s.achados.push(NovoAchado {
        gravidade: if parada || f.a7 >= 3 { "alta" } else { "media" },
        titulo,
        detalhe: t.lines().next().unwrap_or("").to_string(),
        fluxo: Some(c.fluxo.clone()),
        chave: format!("incidente:{}", c.incidente),
    });
    s
}

// ---------- lote parcial (piloto da 0010, sem mudança de comportamento) ----------

struct Contagem {
    confirmados: i64,
    na_janela: i64,
    faltam: i64,
    faltantes: Vec<String>,
}

const MAX_FALTANTES_ANALISE: i64 = 10;
/// Deploys que contam como "na janela": de 1 h antes de o lote abrir até o fim da janela.
pub const ANTES_DO_LOTE_MIN: i64 = 60;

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

async fn passo_parcial(cli: &Client, org: Org, exec: i64, ordem: i32, c: &Contexto, d: &Deps<'_>) -> Result<Saida, Falha> {
    let pronto = Saida::ok;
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
            evidencias: vec![(format!("lote {} · {} · aberto {}", c.lote, plural(c.esperado, "item esperado", "itens esperados"), hora(c.aberto_em)), Some(format!("lote:{}:{}", c.fluxo, c.lote)))],
            ..pronto(format!("{} no lote {} · janela até {}", plural(c.esperado, "ID esperado", "IDs esperados"), c.lote, hora(c.janela_ate)))
        }),
        3 => {
            let n = contar(cli, org, c).await.map_err(banco)?;
            Ok(Saida {
                evidencias: vec![(format!("{} · janela até {}", plural(n.confirmados, "confirmação", "confirmações"), hora(c.janela_ate)), Some(format!("confirmacoes:{}:{}", c.fluxo, c.lote)))],
                ..pronto(format!("{} confirmados ({} dentro da janela)", n.confirmados, n.na_janela))
            })
        }
        4 => {
            let n = contar(cli, org, c).await.map_err(banco)?;
            let lista = if n.faltantes.is_empty() { String::new() } else { format!(": {}", n.faltantes.join(", ")) };
            Ok(Saida {
                evidencias: if n.faltam > 0 { vec![(format!("{} (hashes curtos)", plural(n.faltam, "item sem confirmação", "itens sem confirmação")), Some(format!("incidente:{}", c.incidente)))] } else { vec![] },
                ..pronto(format!("{} ausentes{lista}", n.faltam))
            })
        }
        5 => passo_github(cli, org, c, d, RELIABILITY, c.aberto_em - Duration::minutes(ANTES_DO_LOTE_MIN), c.janela_ate).await,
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
                "Fatos: o lote {} de {} esperava {}. {} e {} de {} {} sem confirmação (janela encerrada às {}, {} dentro dela).",
                c.lote, c.fluxo, plural(c.esperado, "item", "itens"), if n.confirmados == 1 { "1 foi confirmado".to_string() } else { format!("{} foram confirmados", n.confirmados) }, n.faltam, c.esperado, if n.faltam == 1 { "item segue" } else { "itens seguem" }, hora(c.janela_ate), if n.na_janela == 1 { "1 confirmado".to_string() } else { format!("{} confirmados", n.na_janela) }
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
