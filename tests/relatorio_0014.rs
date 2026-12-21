//! 0014, relatório semanal: números certos numa semana montada (com virada de ano ISO e fuso de São Paulo), uma org não vê a outra,
//! leitor vê, o texto copiável não carrega segredo e a semana inválida é recusada.
mod comum;

use chrono::{DateTime, TimeZone, Utc};
use comum::*;
use std::sync::Arc;
use tower_panel::{Estado, alertas::NotificadorLog, router};

async fn direto(url: &str) -> tokio_postgres::Client {
    let (c, con) = tokio_postgres::connect(url, tokio_postgres::NoTls).await.expect("conexão de teste");
    tokio::spawn(con);
    c
}

fn z(a: i32, m: u32, d: u32, h: u32, mi: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(a, m, d, h, mi, 0).unwrap()
}

fn sfx() -> String {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    format!("{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
}

/// Relógio do painel: quarta 06/01/2027 12:00 em São Paulo (2027-W01), então a semana padrão é 2026-W53.
fn app_com_relogio(u: &str) -> axum::Router {
    let agora = z(2027, 1, 6, 15, 0);
    router(Estado::completo(Ok(cfg(u)), Arc::new(NotificadorLog), Arc::new(move || agora)))
}

async fn exec(c: &tokio_postgres::Client, org: i64, fluxo: &str, chave: &str, inicio: DateTime<Utc>, status: &str, log: &str) {
    let fim = (status != "rodando").then(|| inicio + chrono::Duration::minutes(2));
    c.execute(
        "INSERT INTO execucoes (org_id, chave, fluxo, inicio, fim, status, codigo_saida, log_final) VALUES ($1, $2, $3, $4, $5, $6, 0, $7)",
        &[&org, &chave, &fluxo, &inicio, &fim, &status, &log],
    )
    .await
    .unwrap();
}

async fn incidente(c: &tokio_postgres::Client, org: i64, fluxo: &str, tipo: &str, estado: &str, aberto: DateTime<Utc>, recuperado: Option<DateTime<Utc>>) {
    c.execute(
        "INSERT INTO incidentes (org_id, fluxo, tipo, estado, aberto_em, recuperado_em) VALUES ($1, $2, $3, $4, $5, $6)",
        &[&org, &fluxo, &tipo, &estado, &aberto, &recuperado],
    )
    .await
    .unwrap();
}

/// Semana 2026-W53 (28/12 a 03/01, que cruza o ano): 6 execuções (3 sucessos, 2 falhas, 1 rodando), mais as de fora dos limites.
async fn montar(u: &str) -> (i64, String) {
    garantir_base(u).await;
    let c = direto(u).await;
    let org = nova_org(u, &format!("r14-{}", sfx())).await;
    for (slug, agenda) in [("a", ""), ("b", ""), ("vencido-x", "0 6 * * *")] {
        c.execute("INSERT INTO fluxos (org_id, slug, nome, agenda, criado_em) VALUES ($1, $2, $2, $3, '2026-12-01T00:00:00Z')", &[&org, &slug, &agenda]).await.unwrap();
    }
    // dentro: o instante exato da segunda 00:00 em SP (03:00Z) e o último minuto antes da segunda seguinte
    exec(&c, org, "a", "w53-1", z(2026, 12, 28, 3, 0), "sucesso", "").await;
    exec(&c, org, "a", "w53-2", z(2026, 12, 31, 12, 0), "sucesso", "").await;
    exec(&c, org, "a", "w53-3", z(2027, 1, 1, 12, 0), "sucesso", "").await;
    exec(&c, org, "b", "w53-4", z(2027, 1, 1, 13, 0), "falha", "token=ghp_abcdefghijklmnopqrstuv123456 caiu [REDIGIDO] e [REDIGIDO]").await;
    exec(&c, org, "b", "w53-5", z(2027, 1, 4, 2, 59), "falha", "").await;
    exec(&c, org, "a", "w53-6", z(2027, 1, 3, 10, 0), "rodando", "").await;
    // fora: um minuto antes (W52) e o instante da W01
    exec(&c, org, "a", "w52-1", z(2026, 12, 28, 2, 59), "falha", "").await;
    exec(&c, org, "a", "w01-1", z(2027, 1, 4, 3, 0), "falha", "").await;
    incidente(&c, org, "b", "falhou", "recuperado", z(2026, 12, 30, 10, 0), Some(z(2026, 12, 30, 10, 35))).await;
    incidente(&c, org, "vencido-x", "atrasado", "aberto", z(2027, 1, 2, 8, 0), None).await;
    incidente(&c, org, "b", "falhou", "aberto", z(2027, 1, 4, 3, 0), None).await; // W01
    for (ag, g, t, resolvido) in [
        ("security", "alta", "Token de ingestão sem uso há 45 dias", false),
        ("finops", "media", "Custo do mês acima do anterior", false),
        ("devops", "baixa", "Resumo de mudanças do dia", false),
        ("security", "alta", "Achado já resolvido", true),
    ] {
        c.execute(
            "INSERT INTO agente_achados (org_id, agente, gravidade, titulo, detalhe, chave, resolvido_em) VALUES ($1, $2, $3, $4, 'DETALHE-SECRETO ghp_zzzzzzzzzzzzzzzzzzzz', $5, CASE WHEN $6 THEN now() END)",
            &[&org, &ag, &g, &t, &format!("k-{t}"), &resolvido],
        )
        .await
        .unwrap();
    }
    let (cookie, _) = sessao_com_papel(u, org, "leitor").await;
    (org, cookie)
}

#[tokio::test]
async fn semana_montada_tem_os_numeros_certos_e_o_leitor_ve() {
    let Some(u) = url() else { return };
    let (_, leitor) = montar(&u).await;
    let app = app_com_relogio(&u);
    // padrão: a semana anterior à do relógio (2027-W01) é 2026-W53, virada do ano incluída
    let r = chamar(&app, "GET", "/relatorio", None, Some(&leitor), None).await;
    assert_eq!(r.status, 200, "{}", r.corpo);
    let c = &r.corpo;
    assert!(c.contains("semana 2026-W53") && c.contains("28/12 a 03/01/2027"), "período da semana ISO");
    assert!(c.contains("6 execuções, 60,0% com sucesso, 2 falhas."), "só as 6 da semana, rodando fora da taxa");
    assert!(c.contains("2 incidentes abertos: 1 recuperado(s), 1 ainda aberto(s)."), "o da W01 não entra");
    assert!(c.contains("Tempo médio até recuperar: 35 min."));
    assert!(c.contains("Mais falhas: ") && c.contains("(2)"));
    assert!(c.contains("Token de ingestão sem uso há 45 dias") && c.contains("Custo do mês acima do anterior"));
    assert!(!c.contains("Resumo de mudanças do dia") && !c.contains("Achado já resolvido"), "só alta e média abertos");
    assert!(c.contains("1 fluxo vencido") && c.contains("vencido-x"));
    assert!(c.contains("2 trechos de log foram redigidos"), "contagem real dos marcadores");
    assert!(c.contains("Revise e copie") && c.contains("Relatório semanal da Tower"));
    assert!(c.contains("Semana anterior") && c.contains("2026-W52") && c.contains("Semana seguinte") && c.contains("2027-W01"));
    assert!(c.contains("href=\"/relatorio\""), "link no menu");
    assert!(c.contains("Planejado") && c.contains("Resend"));
    // sem segredo, nem na tela nem no texto para copiar
    for proibido in ["ghp_", "DETALHE-SECRETO", "token=", "tw_"] {
        assert!(!c.contains(proibido), "vazou {proibido}");
    }
    // a semana seguinte (a atual, em andamento): só a falha das 03:00Z, sem link para o futuro
    let r = chamar(&app, "GET", "/relatorio?semana=2027-W01", None, Some(&leitor), None).await;
    assert_eq!(r.status, 200);
    assert!(r.corpo.contains("1 execução, 0,0% com sucesso, 1 falha."), "{}", r.corpo);
    assert!(r.corpo.contains("Em andamento") && !r.corpo.contains("Semana seguinte") && !r.corpo.contains("trechos de log foram redigidos"));
    // a anterior pega só o minuto de antes
    let r = chamar(&app, "GET", "/relatorio?semana=2026-W52", None, Some(&leitor), None).await;
    assert!(r.corpo.contains("1 execução, 0,0% com sucesso, 1 falha."), "{}", r.corpo);
    assert!(r.corpo.contains("Nenhum incidente aberto nesta semana."));
    // semana sem nada
    let r = chamar(&app, "GET", "/relatorio?semana=2026-W10", None, Some(&leitor), None).await;
    assert!(r.corpo.contains("Nenhuma execução recebida nesta semana.") && r.corpo.contains("Nenhum incidente aberto nesta semana."));
}

#[tokio::test]
async fn organizacao_b_nao_ve_a_e_entrada_invalida_e_recusada() {
    let Some(u) = url() else { return };
    let (_, _) = montar(&u).await;
    let app = app_com_relogio(&u);
    let outra = nova_org(&u, &format!("r14b-{}", sfx())).await;
    let (cb, _) = sessao_com_papel(&u, outra, "dono").await;
    let r = chamar(&app, "GET", "/relatorio?semana=2026-W53", None, Some(&cb), None).await;
    assert_eq!(r.status, 200);
    assert!(r.corpo.contains("Nenhuma execução recebida nesta semana."), "{}", r.corpo);
    for de_a in ["vencido-x", "Token de ingestão sem uso", "Custo do mês", "0 incidentes", "trechos de log"] {
        assert!(!r.corpo.contains(de_a), "vazou da org A: {de_a}");
    }
    assert!(r.corpo.contains("Nada pendente"));
    for ruim in ["2026-W54", "2027-W53", "lixo", "2026-W5", "2026-W10'%20OR%201=1"] {
        let r = chamar(&app, "GET", &format!("/relatorio?semana={ruim}"), None, Some(&cb), None).await;
        assert_eq!(r.status, 400, "{ruim}");
    }
    let r = chamar(&app, "GET", "/relatorio", None, None, None).await;
    assert_eq!(r.status, 303, "sem sessão vai para o login");
}
