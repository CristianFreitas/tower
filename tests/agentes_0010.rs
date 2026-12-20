//! Agente Reliability (0010): gatilho, 7 passos, GitHub falso, idempotência, pausa, isolamento e painel. Exige DATABASE_URL_TEST.
mod comum;
use chrono::{Duration, Utc};
use comum::*;
use serde_json::json;
use std::io::{Read, Write};
use std::net::TcpListener;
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

/// Servidor GitHub falso: um deploy criado há 12 minutos (dentro da janela do lote).
fn servidor() -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            std::thread::spawn(move || {
                let mut buf = vec![0u8; 8192];
                let _ = s.read(&mut buf);
                let quando = (Utc::now() - Duration::minutes(12)).to_rfc3339();
                let corpo = json!([{ "id": 1, "environment": "production", "ref": "main", "sha": "abcdef1234567", "created_at": quando }]).to_string();
                let r = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{corpo}", corpo.len());
                let _ = s.write_all(r.as_bytes());
            });
        }
    });
    base
}

fn hashes(n: usize, pre: &str) -> Vec<String> {
    use sha2::{Digest, Sha256};
    (0..n).map(|i| hex::encode(Sha256::digest(format!("{pre}:{i}").as_bytes()))).collect()
}

struct Cenario {
    org: i64,
    inc: i64,
    uid: i64,
}

/// Org nova com Reliability ligado, fluxo com repositório e lote 120/113 com janela vencida (incidente aberto).
async fn cenario(url: &str, com_cred: bool) -> Cenario {
    garantir_base(url).await;
    let cli = direto(url).await;
    let mut cli2 = direto(url).await;
    let org = nova_org(url, &format!("a10-{}", sfx())).await;
    let (_, uid) = sessao_com_papel(url, org, "operador").await;
    cli.execute("INSERT INTO fluxos (org_id, slug, nome, agenda, repositorio) VALUES ($1, 'sync-orders', 'sync-orders', '*/15 * * * *', 'o/r')", &[&org]).await.unwrap();
    ag::definir_ligado(&cli, Org(org), "reliability", true, uid).await.unwrap();
    if com_cred {
        let esc = vec!["leitura".to_string(), "repo:o/r".to_string()];
        let agentes = vec!["reliability".to_string()];
        cofre::criar(&cli, &CHAVE, Org(org), None, &NovaCredencial { nome: "github-leitura", tipo: "github", escopos: &esc, agentes: &agentes, segredo: "ghp_FALSOFALSOFALSO1234", expira_em: None }).await.unwrap();
    }
    let t0 = Utc::now() - Duration::minutes(15);
    let todos = hashes(120, &sfx());
    conciliacao::registrar_lote(&mut cli2, Org(org), "sync-orders", "L100", &todos, 5, t0).await.unwrap();
    conciliacao::confirmar(&mut cli2, Org(org), "sync-orders", "L100", &todos[..113], t0 + Duration::minutes(3)).await.unwrap();
    let t = conciliacao::avaliar(&mut cli2, Org(org), None, Utc::now()).await.unwrap();
    assert_eq!(t.abertos, 1);
    let inc: i64 = cli.query_one("SELECT id FROM incidentes WHERE org_id = $1", &[&org]).await.unwrap().get(0);
    Cenario { org, inc, uid }
}

fn deps(base: &str) -> (Cliente, Option<[u8; 32]>) {
    (Cliente::com_base(base), Some(CHAVE))
}

#[tokio::test]
async fn cenario_120_113_7_gera_uma_execucao_de_7_passos_com_github() {
    let Some(u) = url() else { return };
    let c = cenario(&u, true).await;
    let cli = direto(&u).await;
    let base = servidor();
    let (gh, chave) = deps(&base);
    let d = Deps { chave: chave.as_ref(), github: &gh };
    assert_eq!(ag::processar_org(&cli, Org(c.org), &d, Utc::now()).await.unwrap(), 1);
    let x = ag::do_incidente(&cli, Org(c.org), c.inc).await.unwrap().expect("execução");
    assert_eq!(x.estado, "concluida", "{:?}", x.erro);
    assert_eq!(x.passos.len(), 7);
    assert_eq!(x.passos.iter().map(|p| p.ordem).collect::<Vec<_>>(), (1..=7).collect::<Vec<_>>());
    assert!(x.passos.iter().all(|p| p.estado == "ok"), "{:?}", x.passos.iter().map(|p| (&p.estado, &p.resultado)).collect::<Vec<_>>());
    assert_eq!(x.passos[4].ferramenta.as_deref(), Some("github.listar_deploys"));
    assert_eq!(x.passos[4].credencial_nome.as_deref(), Some("github-leitura"));
    assert!(x.passos[3].resultado.as_deref().unwrap().starts_with("7 ausentes"));
    let analise = x.passos[5].resultado.clone().unwrap();
    assert!(analise.contains("7 de 120"), "{analise}");
    assert!(analise.contains("Hipóteses (baixa confiança)") && analise.contains("deploy abcdef1"), "{analise}");
    assert!(analise.contains("não está comprovada"), "{analise}");
    assert_eq!((x.custo_usd, x.tokens), (0.0, 0));
    assert!(x.evidencias.iter().any(|e| e.codigo == "E1") && x.evidencias.iter().any(|e| e.descricao.contains("deploy abcdef1")));
    let n: i64 = cli.query_one("SELECT count(*) FROM chamadas_ferramenta WHERE org_id = $1 AND agente = 'reliability' AND credencial_id IS NOT NULL AND ok", &[&c.org]).await.unwrap().get(0);
    assert_eq!(n, 1);
    // idempotência: nova rodada não cria outra execução
    assert_eq!(ag::processar_org(&cli, Org(c.org), &d, Utc::now()).await.unwrap(), 0);
    let total: i64 = cli.query_one("SELECT count(*) FROM agente_execucoes WHERE org_id = $1", &[&c.org]).await.unwrap().get(0);
    assert_eq!(total, 1);
}

#[tokio::test]
async fn sem_credencial_o_passo_5_e_pulado_e_o_agente_nao_chama_a_rede() {
    let Some(u) = url() else { return };
    let c = cenario(&u, false).await;
    let cli = direto(&u).await;
    let (gh, chave) = deps("http://127.0.0.1:1");
    let d = Deps { chave: chave.as_ref(), github: &gh };
    ag::processar_org(&cli, Org(c.org), &d, Utc::now()).await.unwrap();
    let x = ag::do_incidente(&cli, Org(c.org), c.inc).await.unwrap().unwrap();
    assert_eq!(x.estado, "concluida");
    assert_eq!(x.passos[4].estado, "pulado");
    assert!(x.passos[4].resultado.as_deref().unwrap().contains("sem credencial"));
    assert!(x.passos[5].resultado.as_deref().unwrap().contains("7 de 120"));
    let n: i64 = cli.query_one("SELECT count(*) FROM chamadas_ferramenta WHERE org_id = $1", &[&c.org]).await.unwrap().get(0);
    assert_eq!(n, 0);
}

#[tokio::test]
async fn desligado_nao_cria_execucao() {
    let Some(u) = url() else { return };
    let c = cenario(&u, false).await;
    let cli = direto(&u).await;
    ag::definir_ligado(&cli, Org(c.org), "reliability", false, c.uid).await.unwrap();
    let (gh, chave) = deps("http://127.0.0.1:1");
    let d = Deps { chave: chave.as_ref(), github: &gh };
    assert_eq!(ag::processar_org(&cli, Org(c.org), &d, Utc::now()).await.unwrap(), 0);
    assert!(ag::do_incidente(&cli, Org(c.org), c.inc).await.unwrap().is_none());
    // só os cinco agentes conhecidos podem ser ligados
    assert!(!ag::definir_ligado(&cli, Org(c.org), "inexistente", true, c.uid).await.unwrap());
    assert!(cli.execute("UPDATE agentes SET ligado = true WHERE org_id = $1 AND slug = 'operations'", &[&c.org]).await.is_ok());
}

async fn exec_manual(cli: &tokio_postgres::Client, c: &Cenario, estado: &str) -> i64 {
    let id: i64 = cli
        .query_one(
            "INSERT INTO agente_execucoes (org_id, agente, objetivo, alvo_tipo, alvo_id, estado, passo_atual, passos_total) VALUES ($1,'reliability','OBJETIVO-SECRETO-A','incidente',$2,$3,1,7) RETURNING id",
            &[&c.org, &c.inc, &estado],
        )
        .await
        .unwrap()
        .get(0);
    for (n, (t, f, e)) in ag::PASSOS.iter().enumerate() {
        cli.execute("INSERT INTO agente_passos (execucao_id, ordem, titulo, ferramenta, escopo) VALUES ($1,$2,$3,$4,$5)", &[&id, &(n as i32 + 1), t, f, e]).await.unwrap();
    }
    id
}

#[tokio::test]
async fn pausar_impede_avanco_leitor_nao_pausa_e_outra_org_nao_ve() {
    let Some(u) = url() else { return };
    let c = cenario(&u, false).await;
    let cli = direto(&u).await;
    let id = exec_manual(&cli, &c, "executando").await;
    let app = router(Estado::com_github(Ok({ let mut x = cfg(&u); x.chave_cofre = Some(CHAVE); x }), "http://127.0.0.1:1"));
    let (op, _) = sessao_com_papel(&u, c.org, "operador").await;
    let (leitor, _) = sessao_com_papel(&u, c.org, "leitor").await;
    // painel executando: passo, objetivo, nonce na CSP, fragmento
    let pg = comum::chamar(&app, "GET", &format!("/agentes/reliability?execucao={id}"), None, Some(&op), None).await;
    assert_eq!(pg.status, 200);
    assert!(pg.corpo.contains("OBJETIVO-SECRETO-A") && pg.corpo.contains("Passo 1 de 7") && pg.corpo.contains("sem IA"));
    let l = comum::chamar(&app, "POST", &format!("/agentes/reliability/execucoes/{id}/pausar"), None, Some(&leitor), None).await;
    assert_eq!(l.status, 403);
    let estado: String = cli.query_one("SELECT estado FROM agente_execucoes WHERE id = $1", &[&id]).await.unwrap().get(0);
    assert_eq!(estado, "executando");
    let p = painel_post(&app, &format!("/agentes/reliability/execucoes/{id}/pausar"), &op, None).await;
    assert_eq!(p.status, 303);
    let (gh, chave) = deps("http://127.0.0.1:1");
    let d = Deps { chave: chave.as_ref(), github: &gh };
    ag::processar_org(&cli, Org(c.org), &d, Utc::now()).await.unwrap();
    let r = cli.query("SELECT estado FROM agente_passos WHERE execucao_id = $1", &[&id]).await.unwrap();
    assert!(r.iter().all(|x| x.get::<_, String>(0) == "pendente"));
    let a: i64 = cli.query_one("SELECT count(*) FROM auditoria WHERE org_id = $1 AND acao = 'agente_pausado'", &[&c.org]).await.unwrap().get(0);
    assert_eq!(a, 1);
    // retomar roda até o fim
    let rt = painel_post(&app, &format!("/agentes/reliability/execucoes/{id}/retomar"), &op, None).await;
    assert_eq!(rt.status, 303);
    let estado: String = cli.query_one("SELECT estado FROM agente_execucoes WHERE id = $1", &[&id]).await.unwrap().get(0);
    assert_eq!(estado, "concluida");
    // org B não vê
    let b = nova_org(&u, &format!("b10-{}", sfx())).await;
    let (cb, _) = sessao_com_papel(&u, b, "dono").await;
    let pb = comum::chamar(&app, "GET", &format!("/agentes/reliability?execucao={id}"), None, Some(&cb), None).await;
    assert!(!pb.corpo.contains("OBJETIVO-SECRETO-A"));
    let fb = comum::chamar(&app, "GET", &format!("/agentes/reliability/fragmento?execucao={id}"), None, Some(&cb), None).await;
    assert_eq!(fb.status, 404);
    let pz = painel_post(&app, &format!("/agentes/reliability/execucoes/{id}/pausar"), &cb, None).await;
    let estado: String = cli.query_one("SELECT estado FROM agente_execucoes WHERE id = $1", &[&id]).await.unwrap().get(0);
    assert_eq!((estado.as_str(), pz.status), ("concluida", 303));
    // fragmento sem sessão: 401
    let sem = comum::chamar(&app, "GET", &format!("/agentes/reliability/fragmento?execucao={id}"), None, None, None).await;
    assert_eq!(sem.status, 401);
}

#[tokio::test]
async fn csp_com_nonce_so_quando_executando_e_pagina_do_incidente_mostra_o_agente() {
    let Some(u) = url() else { return };
    let c = cenario(&u, false).await;
    let cli = direto(&u).await;
    let id = exec_manual(&cli, &c, "executando").await;
    let app = router(Estado::com_github(Ok(cfg(&u)), "http://127.0.0.1:1"));
    let (op, _) = sessao_com_papel(&u, c.org, "operador").await;
    let inc = comum::chamar(&app, "GET", &format!("/incidentes/{}", c.inc), None, Some(&op), None).await;
    assert!(inc.corpo.contains("O agente Reliability trabalhando neste incidente") && inc.corpo.contains("<script nonce="));
    assert!(inc.corpo.contains("7 de 120 sem confirmação") || inc.corpo.contains("7 de 120"));
    cli.execute("UPDATE agente_execucoes SET estado = 'concluida' WHERE id = $1", &[&id]).await.unwrap();
    let fim = comum::chamar(&app, "GET", &format!("/incidentes/{}", c.inc), None, Some(&op), None).await;
    assert!(!fim.corpo.contains("<script"));
}
