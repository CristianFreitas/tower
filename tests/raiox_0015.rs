//! 0015 frente B: raio-x da execução (`/execucoes/{id}`) e mapa de dependências (`/mapa`).
mod comum;

use chrono::{DateTime, Duration, Utc};
use comum::*;
use tower_panel::dados::{self, Ingest, Org};
use tower_panel::router;

async fn direto(url: &str) -> tokio_postgres::Client {
    let (c, con) = tokio_postgres::connect(url, tokio_postgres::NoTls).await.expect("conexão de teste");
    tokio::spawn(con);
    c
}

fn sfx() -> String {
    format!("{}{}", std::process::id(), Utc::now().timestamp_micros())
}

fn iso(d: DateTime<Utc>) -> String {
    d.to_rfc3339()
}

async fn ingerir(cli: &mut tokio_postgres::Client, org: i64, j: serde_json::Value) {
    let ing: Ingest = serde_json::from_value(j).unwrap();
    if let Err(dados::ErroIngest::Invalido(m) | dados::ErroIngest::Banco(m)) = dados::ingerir(cli, Org(org), &ing).await {
        panic!("ingest: {m}");
    }
}

fn fluxo(slug: &str, projeto: &str, comando: &str) -> serde_json::Value {
    serde_json::json!({"slug": slug, "nome": slug, "projeto": projeto, "agenda": "0 9 * * *", "comando": comando, "log_glob": "/x/*.log"})
}

fn exec(slug: &str, chave: &str, inicio: DateTime<Utc>, dur_s: i64, status: &str, cod: i64, log: &str) -> serde_json::Value {
    serde_json::json!({"chave": chave, "fluxo": slug, "inicio": iso(inicio), "fim": iso(inicio + Duration::seconds(dur_s)), "status": status, "codigo_saida": cod, "log_final": log, "arquivo": "/x/a.log"})
}

async fn id_exec(cli: &tokio_postgres::Client, org: i64, chave: &str) -> i64 {
    cli.query_one("SELECT id FROM execucoes WHERE org_id=$1 AND chave=$2", &[&org, &chave]).await.unwrap().get(0)
}

#[tokio::test]
async fn raiox_completo_log_redigido_passos_comparacao_mudancas_e_incidente() {
    let Some(u) = url() else { return };
    garantir_base(&u).await;
    let mut cli = direto(&u).await;
    let org = nova_org(&u, &format!("rx-{}", sfx())).await;
    let (ck, _) = sessao_com_papel(&u, org, "leitor").await;
    let t = Utc::now() - Duration::hours(2);
    let log = format!(
        "inicio\nTOWER_PASSO=baixar {}\nbaixando\nTOWER_PASSO=processar {}\nError: conexão recusada token=ghp_abcdefghijklmnopqrstuvwxyz0123456789\nTOWER_PASSO=publicar {}\nfim EXIT=2",
        iso(t),
        iso(t + Duration::seconds(10)),
        iso(t + Duration::seconds(40))
    );
    let mut execs = vec![exec("job-r", "falha1", t, 100, "falha", 2, &log), exec("job-r", "ok-antigo", t - Duration::days(1), 20, "sucesso", 0, "tudo certo\nfim")];
    for k in 0..6 {
        execs.push(exec("job-r", &format!("h{k}"), t - Duration::days(2 + k), 20 + k, "sucesso", 0, "ok"));
    }
    let mud = serde_json::json!([
        {"projeto": "pr", "sha": "abc1234", "em": iso(t - Duration::hours(3)), "mensagem": "troca o endpoint"},
        {"projeto": "pr", "sha": "fff9999", "em": iso(t - Duration::hours(40)), "mensagem": "velha demais"}
    ]);
    ingerir(&mut cli, org, serde_json::json!({"fluxos": [fluxo("job-r", "pr", "cd /home/x/pr && ./run.sh")], "execucoes": execs, "mudancas": mud})).await;
    let id = id_exec(&cli, org, "falha1").await;
    let id_ok = id_exec(&cli, org, "ok-antigo").await;
    cli.execute("INSERT INTO incidentes (org_id, fluxo, tipo, execucao_id) VALUES ($1, 'job-r', 'falhou', $2)", &[&org, &id]).await.unwrap();

    let app = router(tower_panel::Estado::novo(Ok(cfg(&u))));
    let r = chamar(&app, "GET", &format!("/execucoes/{id}"), None, Some(&ck), None).await;
    assert_eq!(r.status, 200, "{}", r.corpo);
    let c = &r.corpo;
    // segredo nunca sai
    assert!(!c.contains("ghp_abcdefghijklmnop"), "segredo no raio-x");
    assert!(c.contains("[REDIGIDO]"));
    // 1ª linha de erro destacada e linkada (a linha 5)
    assert!(c.contains("Primeira linha de erro") && c.contains("class=\"erro primeiro\""), "{c}");
    assert!(c.contains("href=\"#l5\""));
    // passos na ordem, com duração (10 s, 30 s e 60 s até o fim da execução)
    let (a, b, d) = (c.find("baixar").unwrap(), c.find("processar").unwrap(), c.rfind("publicar").unwrap());
    assert!(a < b && b < d);
    for dur in [10.0, 30.0, 60.0] {
        assert!(c.contains(&format!(">{}<", tower_panel::svg::formatar_dur(dur))), "duração {dur} ausente");
    }
    assert!(!c.contains("Este log não marca passos"));
    // comparação com o último sucesso
    assert!(c.contains("Contra o último sucesso") && c.contains(&format!("/execucoes/{id_ok}")));
    // mudanças só das 24 h antes
    assert!(c.contains("troca o endpoint") && !c.contains("velha demais"));
    // incidente ligado e replay planejado
    assert!(c.contains("Incidente #") && c.contains("/incidentes/"));
    assert!(c.contains("Replay") && c.contains("Planejado"));
    // barra contra p50/p90 (100 s é bem acima do p90 histórico)
    assert!(c.contains("acima do p90"), "{c}");

    // sem TOWER_PASSO a seção ensina a ativar
    let id2 = id_exec(&cli, org, "h0").await;
    let r2 = chamar(&app, "GET", &format!("/execucoes/{id2}"), None, Some(&ck), None).await;
    assert_eq!(r2.status, 200);
    assert!(r2.corpo.contains("Este log não marca passos") && r2.corpo.contains("TOWER_PASSO="));
}

#[tokio::test]
async fn raiox_de_execucao_de_outra_organizacao_da_404() {
    let Some(u) = url() else { return };
    garantir_base(&u).await;
    let mut cli = direto(&u).await;
    let (a, b) = (nova_org(&u, &format!("rxa-{}", sfx())).await, nova_org(&u, &format!("rxb-{}", sfx())).await);
    let t = Utc::now() - Duration::hours(1);
    ingerir(&mut cli, a, serde_json::json!({"fluxos": [fluxo("so-da-a", "p", "x")], "execucoes": [exec("so-da-a", "k", t, 5, "sucesso", 0, "segredo-da-org-a")]})).await;
    let id = id_exec(&cli, a, "k").await;
    let (ck_b, _) = sessao_com_papel(&u, b, "dono").await;
    let (ck_a, _) = sessao_com_papel(&u, a, "leitor").await;
    let app = router(tower_panel::Estado::novo(Ok(cfg(&u))));
    let r = chamar(&app, "GET", &format!("/execucoes/{id}"), None, Some(&ck_b), None).await;
    assert_eq!(r.status, 404);
    assert!(!r.corpo.contains("segredo-da-org-a") && !r.corpo.contains("so-da-a"));
    assert_eq!(chamar(&app, "GET", &format!("/execucoes/{id}"), None, Some(&ck_a), None).await.status, 200);
    assert_eq!(chamar(&app, "GET", "/execucoes/999999999", None, Some(&ck_a), None).await.status, 404);
    assert_eq!(chamar(&app, "GET", &format!("/execucoes/{id}"), None, None, None).await.status, 303);
    // o mapa da org B não mostra o fluxo da A
    let m = chamar(&app, "GET", "/mapa", None, Some(&ck_b), None).await;
    assert_eq!(m.status, 200);
    assert!(!m.corpo.contains("so-da-a"));
}

/// Comandos reais do `agente/agent.example.toml`.
fn comandos_do_exemplo() -> Vec<String> {
    let t = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/agente/agent.example.toml")).expect("agent.example.toml");
    t.lines().filter_map(|l| l.strip_prefix("comando = \"").and_then(|r| r.strip_suffix('"'))).map(|s| s.replace("\\\"", "\"")).collect()
}

#[tokio::test]
async fn mapa_extrai_estacoes_dos_comandos_reais_e_aponta_causa_comum() {
    let Some(u) = url() else { return };
    garantir_base(&u).await;
    let cmds = comandos_do_exemplo();
    assert!(cmds.len() >= 10, "{cmds:?}");
    let rodar: Vec<usize> = cmds.iter().enumerate().filter(|(_, c)| c.starts_with("/home/usuario/axapps/ops/cron/rodar.sh")).map(|(i, _)| i).collect();
    assert!(rodar.len() >= 4);
    let t = Utc::now() - Duration::hours(2);
    let nomes: Vec<String> = (0..cmds.len()).map(|i| format!("f{i}")).collect();
    let fluxos: Vec<_> = cmds.iter().enumerate().map(|(i, c)| fluxo(&nomes[i], if c.contains("canal-animado") { "canal" } else { "axapps" }, c)).collect();
    let app = router(tower_panel::Estado::novo(Ok(cfg(&u))));

    // cenário 1: dois fluxos do mesmo script falharam nas últimas 24 h
    let mut cli = direto(&u).await;
    let org1 = nova_org(&u, &format!("mp1-{}", sfx())).await;
    let (ck1, _) = sessao_com_papel(&u, org1, "leitor").await;
    let mut ex: Vec<_> = vec![];
    for (n, i) in rodar.iter().enumerate() {
        ex.push(exec(&nomes[*i], &format!("e{n}"), t, 5, if n < 2 { "falha" } else { "sucesso" }, if n < 2 { 1 } else { 0 }, "x"));
    }
    ingerir(&mut cli, org1, serde_json::json!({"fluxos": fluxos, "execucoes": ex})).await;
    let r = chamar(&app, "GET", "/mapa", None, Some(&ck1), None).await;
    assert_eq!(r.status, 200, "{}", r.corpo);
    let c = r.corpo.to_lowercase();
    assert!(r.corpo.contains("/home/usuario/axapps/ops/cron/rodar.sh"), "script compartilhado ausente");
    assert!(r.corpo.contains("/home/usuario/axapps"), "diretório do projeto ausente");
    assert!(c.contains("causa comum provável"), "{}", r.corpo);
    // clicar na estação lista os fluxos afetados com o estado de cada um
    let q = format!("/mapa?estacao={}", "script%3A%2Fhome%2Fzatty%2Faxapps%2Fops%2Fcron%2Frodar.sh");
    let s = chamar(&app, "GET", &q, None, Some(&ck1), None).await;
    assert_eq!(s.status, 200);
    assert!(s.corpo.contains("Fluxos afetados por") && s.corpo.contains(&format!("/fluxos/{}", nomes[rodar[0]])) && s.corpo.contains(&format!("/fluxos/{}", nomes[rodar[3]])));
    let afetados = &s.corpo[s.corpo.find("id=\"afetados\"").expect("painel de afetados")..];
    let canal = cmds.iter().position(|c| c.contains("canal-animado/ops/rodar.sh diario")).unwrap();
    assert!(!afetados.contains(&format!("/fluxos/{}\"", nomes[canal])), "fluxo de outro script não é afetado");
    let nao = chamar(&app, "GET", "/mapa?estacao=script%3A%2Fnada", None, Some(&ck1), None).await;
    assert_eq!(nao.status, 200);
    assert!(nao.corpo.contains("Estação não encontrada"));

    // cenário 2: só um fluxo falhou, ou as falhas são antigas: sem causa comum
    let org2 = nova_org(&u, &format!("mp2-{}", sfx())).await;
    let (ck2, _) = sessao_com_papel(&u, org2, "leitor").await;
    let ex2 = vec![
        exec(&nomes[rodar[0]], "a", t, 5, "falha", 1, "x"),
        exec(&nomes[rodar[1]], "b", Utc::now() - Duration::hours(30), 5, "falha", 1, "x"),
        exec(&nomes[rodar[1]], "c", t, 5, "sucesso", 0, "x"),
    ];
    ingerir(&mut cli, org2, serde_json::json!({"fluxos": fluxos, "execucoes": ex2})).await;
    let r2 = chamar(&app, "GET", "/mapa", None, Some(&ck2), None).await;
    assert_eq!(r2.status, 200);
    assert!(!r2.corpo.to_lowercase().contains("causa comum provável"), "falha única/antiga não é causa comum");
}
