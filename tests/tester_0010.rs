//! Negativos do tester independente da tarefa 0010 (agente Reliability). Exige DATABASE_URL_TEST (Postgres descartável).
mod comum;
use chrono::{Duration, Utc};
use comum::*;
use std::io::Read;
use std::net::TcpListener;
use std::time::Instant;
use tower_panel::agentes::{self as ag, Deps};
use tower_panel::cofre::{self, NovaCredencial};
use tower_panel::conciliacao;
use tower_panel::dados::Org;
use tower_panel::ferramentas::github::Cliente;
use tower_panel::{Estado, router};

const CHAVE: [u8; 32] = [7u8; 32];

async fn direto(url: &str) -> tokio_postgres::Client {
    let (c, con) = tokio_postgres::connect(url, tokio_postgres::NoTls).await.expect("conexão de teste");
    tokio::spawn(con);
    c
}

fn sfx() -> String {
    format!("{}{}", std::process::id(), Utc::now().timestamp_micros())
}

/// GitHub falso que segura a conexão por `seg` segundos sem responder.
fn servidor_lento(seg: u64) -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            std::thread::spawn(move || {
                let mut b = vec![0u8; 4096];
                let _ = s.read(&mut b);
                std::thread::sleep(std::time::Duration::from_secs(seg));
            });
        }
    });
    base
}

fn hashes(n: usize, pre: &str) -> Vec<String> {
    use sha2::{Digest, Sha256};
    (0..n).map(|i| hex::encode(Sha256::digest(format!("{pre}:{i}").as_bytes()))).collect()
}

/// Org nova, Reliability ligado (se `ligar`), fluxo com repositório, credencial GitHub liberada a `agentes_cred` (se Some), lote 120/113 vencido.
async fn cenario(url: &str, ligar: bool, agentes_cred: Option<&str>) -> (i64, i64, i64) {
    garantir_base(url).await;
    let cli = direto(url).await;
    let mut cli2 = direto(url).await;
    let org = nova_org(url, &format!("t10-{}", sfx())).await;
    let (_, uid) = sessao_com_papel(url, org, "operador").await;
    cli.execute("INSERT INTO fluxos (org_id, slug, nome, agenda, repositorio) VALUES ($1, 'sync-orders', 'sync-orders', '*/15 * * * *', 'o/r')", &[&org]).await.unwrap();
    if ligar {
        ag::definir_ligado(&cli, Org(org), "reliability", true, uid).await.unwrap();
    }
    if let Some(a) = agentes_cred {
        let esc = vec!["leitura".to_string(), "repo:o/r".to_string()];
        let ags = vec![a.to_string()];
        cofre::criar(&cli, &CHAVE, Org(org), None, &NovaCredencial { nome: "gh", tipo: "github", escopos: &esc, agentes: &ags, segredo: "ghp_FALSOFALSOFALSO1234", expira_em: None }).await.unwrap();
    }
    let t0 = Utc::now() - Duration::minutes(15);
    let todos = hashes(120, &sfx());
    conciliacao::registrar_lote(&mut cli2, Org(org), "sync-orders", "L100", &todos, 5, t0).await.unwrap();
    conciliacao::confirmar(&mut cli2, Org(org), "sync-orders", "L100", &todos[..113], t0 + Duration::minutes(3)).await.unwrap();
    conciliacao::avaliar(&mut cli2, Org(org), None, Utc::now()).await.unwrap();
    let inc: i64 = cli.query_one("SELECT id FROM incidentes WHERE org_id = $1", &[&org]).await.unwrap().get(0);
    (org, inc, uid)
}

#[tokio::test]
async fn duas_verificacoes_concorrentes_geram_uma_execucao_sem_erro() {
    let Some(u) = url() else { return };
    let mut erros = Vec::new();
    for _ in 0..8 {
        let (org, inc, _) = cenario(&u, true, None).await;
        let (a, b) = (direto(&u).await, direto(&u).await);
        let (gh, chave) = (Cliente::com_base("http://127.0.0.1:1"), Some(CHAVE));
        let d = Deps { chave: chave.as_ref(), github: &gh };
        let (r1, r2) = tokio::join!(ag::processar_org(&a, Org(org), &d, Utc::now()), ag::processar_org(&b, Org(org), &d, Utc::now()));
        for r in [r1, r2] {
            if let Err(m) = r {
                erros.push(m);
            }
        }
        let c = direto(&u).await;
        let n: i64 = c.query_one("SELECT count(*) FROM agente_execucoes WHERE org_id = $1 AND alvo_id = $2", &[&org, &inc]).await.unwrap().get(0);
        assert_eq!(n, 1);
        let x = ag::do_incidente(&c, Org(org), inc).await.unwrap().unwrap();
        assert_eq!(x.passos.len(), 7);
        assert_eq!(x.estado, "concluida", "{:?}", x.erro);
        let ev: i64 = c.query_one("SELECT count(*) FROM agente_evidencias WHERE execucao_id = $1", &[&x.id]).await.unwrap().get(0);
        assert!(ev <= 5, "evidências duplicadas: {ev}");
    }
    assert!(erros.is_empty(), "processar_org devolveu erro sob concorrência: {erros:?}");
}

#[tokio::test]
async fn github_lento_nao_segura_a_rota_alem_do_teto_e_o_passo_falha() {
    let Some(u) = url() else { return };
    let dbn = banco_novo(&u).await;
    let (org, inc, _) = cenario(&dbn, true, Some("reliability")).await;
    let base = servidor_lento(30);
    let mut c = cfg(&dbn);
    c.chave_cofre = Some(CHAVE);
    let app = router(Estado::com_github(Ok(c), &base));
    let t = Instant::now();
    let r = chamar(&app, "POST", "/api/tarefas/verificar", Some(CRON), None, None).await;
    let dt = t.elapsed().as_secs_f64();
    assert_eq!(r.status, 200, "{}", r.corpo);
    assert!(dt < 25.0, "rota demorou {dt:.1} s");
    let cli = direto(&dbn).await;
    let x = ag::do_incidente(&cli, Org(org), inc).await.unwrap().unwrap();
    assert_eq!(x.estado, "falhou", "{:?}", x.passos.iter().map(|p| (&p.estado, &p.resultado)).collect::<Vec<_>>());
    assert_eq!(x.passos[4].estado, "falhou");
    assert_eq!(x.passos[5].estado, "pendente");
}

#[tokio::test]
async fn credencial_liberada_so_para_outro_agente_pula_o_passo_5() {
    let Some(u) = url() else { return };
    let (org, inc, _) = cenario(&u, true, Some("devops")).await;
    let cli = direto(&u).await;
    let gh = Cliente::com_base("http://127.0.0.1:1");
    let d = Deps { chave: Some(&CHAVE), github: &gh };
    ag::processar_org(&cli, Org(org), &d, Utc::now()).await.unwrap();
    let x = ag::do_incidente(&cli, Org(org), inc).await.unwrap().unwrap();
    assert_eq!(x.estado, "concluida");
    assert_eq!(x.passos[4].estado, "pulado");
    assert!(x.passos[4].credencial_id.is_none());
    let n: i64 = cli.query_one("SELECT count(*) FROM chamadas_ferramenta WHERE org_id = $1", &[&org]).await.unwrap().get(0);
    assert_eq!(n, 0);
}

#[tokio::test]
async fn org_sem_reliability_ligado_nao_cria_execucao_nem_pela_rota() {
    let Some(u) = url() else { return };
    let dbn = banco_novo(&u).await;
    let (org, inc, _) = cenario(&dbn, false, Some("reliability")).await;
    let app = router(Estado::com_github(Ok(cfg(&dbn)), "http://127.0.0.1:1"));
    let r = chamar(&app, "POST", "/api/tarefas/verificar", Some(CRON), None, None).await;
    assert_eq!(r.status, 200);
    let cli = direto(&dbn).await;
    assert!(ag::do_incidente(&cli, Org(org), inc).await.unwrap().is_none());
    let n: i64 = cli.query_one("SELECT count(*) FROM agente_execucoes WHERE agente IN ('reliability', 'devops')", &[]).await.unwrap().get(0);
    assert_eq!(n, 0);
}

#[tokio::test]
async fn leitor_nao_liga_nem_desliga_e_org_b_nao_abre_painel_nem_fragmento() {
    let Some(u) = url() else { return };
    let (org, inc, _) = cenario(&u, true, None).await;
    let cli = direto(&u).await;
    let id: i64 = cli
        .query_one("INSERT INTO agente_execucoes (org_id, agente, objetivo, alvo_tipo, alvo_id, passos_total) VALUES ($1,'reliability','OBJ-T10-A','incidente',$2,7) RETURNING id", &[&org, &inc])
        .await
        .unwrap()
        .get(0);
    let app = router(Estado::com_github(Ok(cfg(&u)), "http://127.0.0.1:1"));
    let (leitor, _) = sessao_com_papel(&u, org, "leitor").await;
    for v in ["0", "1"] {
        let r = painel_post(&app, "/agentes/reliability/ligar", &leitor, Some(("application/x-www-form-urlencoded", &format!("ligado={v}")))).await;
        assert_eq!(r.status, 403);
    }
    let l: bool = cli.query_one("SELECT ligado FROM agentes WHERE org_id=$1 AND slug='reliability'", &[&org]).await.unwrap().get(0);
    assert!(l);
    let r = painel_post(&app, &format!("/agentes/reliability/execucoes/{id}/retomar"), &leitor, None).await;
    assert_eq!(r.status, 403);
    let b = nova_org(&u, &format!("t10b-{}", sfx())).await;
    let (cb, _) = sessao_com_papel(&u, b, "dono").await;
    for uri in [format!("/agentes/reliability?execucao={id}"), format!("/agentes/reliability/fragmento?execucao={id}"), "/agentes/reliability".to_string(), "/agentes".to_string(), "/".to_string()] {
        let r = chamar(&app, "GET", &uri, None, Some(&cb), None).await;
        assert!(!r.corpo.contains("OBJ-T10-A"), "vazou em {uri}");
    }
    let f = chamar(&app, "GET", &format!("/agentes/reliability/fragmento?execucao={id}"), None, Some(&cb), None).await;
    assert_eq!(f.status, 404);
    // org B não consegue ligar o de A nem pausar/retomar a execução de A
    let _ = painel_post(&app, &format!("/agentes/reliability/execucoes/{id}/pausar"), &cb, None).await;
    let e: String = cli.query_one("SELECT estado FROM agente_execucoes WHERE id=$1", &[&id]).await.unwrap().get(0);
    assert_eq!(e, "executando");
}

#[tokio::test]
async fn texto_da_falha_tem_ponto_antes_de_nada_foi_alterado() {
    let Some(u) = url() else { return };
    let (org, inc, _) = cenario(&u, true, None).await;
    let cli = direto(&u).await;
    let id: i64 = cli
        .query_one("INSERT INTO agente_execucoes (org_id, agente, objetivo, alvo_tipo, alvo_id, passos_total, estado, passo_atual) VALUES ($1,'reliability','o','incidente',$2,7,'falhou',5) RETURNING id", &[&org, &inc])
        .await
        .unwrap()
        .get(0);
    cli.execute("INSERT INTO agente_passos (execucao_id, ordem, titulo, ferramenta, estado, resultado) VALUES ($1,5,'Listar deploys','github.listar_deploys','falhou','github respondeu 401')", &[&id]).await.unwrap();
    let app = router(Estado::com_github(Ok(cfg(&u)), "http://127.0.0.1:1"));
    let (op, _) = sessao_com_papel(&u, org, "operador").await;
    let r = chamar(&app, "GET", &format!("/agentes/reliability?execucao={id}"), None, Some(&op), None).await;
    assert!(r.corpo.contains("github respondeu 401. Nada foi alterado."), "falta o ponto: {}", r.corpo.split("Por quê.").nth(1).unwrap_or("").chars().take(120).collect::<String>());
}

#[tokio::test]
async fn migracao_0007_reexecutavel_e_semeia_org_existente() {
    let Some(u) = url() else { return };
    garantir_base(&u).await;
    let cli = direto(&u).await;
    let sql = include_str!("../migrations/0007_agentes.sql");
    cli.batch_execute(sql).await.expect("segunda execução da 0007");
    cli.batch_execute(sql).await.expect("terceira execução da 0007");
    let n: i64 = cli.query_one("SELECT count(*) FROM agentes a JOIN organizacoes o ON o.id=a.org_id WHERE o.slug='axapps'", &[]).await.unwrap().get(0);
    assert_eq!(n, 5);
    let fluxos: i64 = cli.query_one("SELECT count(*) FROM fluxos", &[]).await.unwrap().get(0);
    assert!(fluxos >= 0);
}
