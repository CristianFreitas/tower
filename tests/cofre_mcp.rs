//! 0009: cofre, ferramentas GitHub só leitura e servidor MCP. Exige DATABASE_URL_TEST (Postgres descartável).
mod comum;
use axum::Router;
use comum::*;
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use tower_panel::cofre::{self, NovaCredencial};
use tower_panel::dados::Org;
use tower_panel::ferramentas::github::{self as gh, Cliente, ErroGh, Uso};
use tower_panel::{Estado, alertas, router};

const JSON: &str = "application/json";
const FORM: &str = "application/x-www-form-urlencoded";
const CHAVE: [u8; 32] = [9u8; 32];

async fn direto(url: &str) -> tokio_postgres::Client {
    let (c, con) = tokio_postgres::connect(url, tokio_postgres::NoTls).await.expect("conexão de teste");
    tokio::spawn(con);
    c
}

fn sfx() -> String {
    format!("{}{}", std::process::id(), chrono::Utc::now().timestamp_micros())
}

// ---------- GitHub falso ----------

type Pedidos = Arc<Mutex<Vec<(String, String, String)>>>;

struct Falso {
    base: String,
    pedidos: Pedidos,
}

impl Falso {
    fn total(&self) -> usize {
        self.pedidos.lock().unwrap().len()
    }
}

/// Servidor HTTP mínimo local. Token "ruim" recebe 401 em tudo; o resto responde dados fixos.
fn falso() -> Falso {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let pedidos: Pedidos = Default::default();
    let p2 = pedidos.clone();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let p3 = p2.clone();
            std::thread::spawn(move || {
                let mut buf = vec![0u8; 8192];
                let n = s.read(&mut buf).unwrap_or(0);
                let txt = String::from_utf8_lossy(&buf[..n]).to_string();
                let mut linhas = txt.lines();
                let primeira = linhas.next().unwrap_or("").to_string();
                let mut partes = primeira.split(' ');
                let (metodo, alvo) = (partes.next().unwrap_or("").to_string(), partes.next().unwrap_or("").to_string());
                let auth = txt.lines().find(|l| l.to_lowercase().starts_with("authorization:")).unwrap_or("").to_string();
                p3.lock().unwrap().push((metodo.clone(), alvo.clone(), auth.clone()));
                let caminho = alvo.split('?').next().unwrap_or("");
                let (status, corpo) = if auth.contains("ruim") {
                    ("401 Unauthorized", json!({ "message": "Bad credentials" }))
                } else if caminho == "/user" {
                    ("200 OK", json!({ "login": "octocat" }))
                } else if caminho.ends_with("/deployments") {
                    ("200 OK", json!([{ "id": 7, "environment": "production", "ref": "main", "sha": "abcdef1234567890", "created_at": "2026-12-01T10:00:00Z" }]))
                } else if caminho.contains("/compare/") {
                    ("200 OK", json!({ "status": "ahead", "ahead_by": 2, "behind_by": 0, "total_commits": 2,
                                        "commits": [{ "sha": "1111111aaaa", "commit": { "message": "primeira\ncorpo" } }, { "sha": "2222222bbbb", "commit": { "message": "segunda" } }] }))
                } else if caminho.ends_with("/actions/runs") {
                    ("200 OK", json!({ "workflow_runs": [{ "id": 9, "name": "ci", "status": "completed", "conclusion": "success", "head_branch": "main", "created_at": "2026-12-02T10:00:00Z" }] }))
                } else if caminho.starts_with("/repos/") {
                    ("200 OK", json!({ "full_name": caminho.trim_start_matches("/repos/"), "private": true }))
                } else {
                    ("404 Not Found", json!({}))
                };
                let corpo = corpo.to_string();
                let r = format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{corpo}", corpo.len());
                let _ = s.write_all(r.as_bytes());
            });
        }
    });
    Falso { base, pedidos }
}

fn app_cofre(url: &str, base: &str, com_chave: bool) -> Router {
    let mut c = cfg(url);
    c.chave_cofre = com_chave.then_some(CHAVE);
    router(Estado::com_github(Ok(c), base))
}

async fn credencial(cli: &tokio_postgres::Client, org: i64, token: &str, repos: &[&str], agentes: &[&str]) -> i64 {
    let mut escopos = vec!["leitura".to_string()];
    escopos.extend(repos.iter().map(|r| format!("repo:{r}")));
    let ag: Vec<String> = agentes.iter().map(|a| a.to_string()).collect();
    cofre::criar(cli, &CHAVE, Org(org), None, &NovaCredencial { nome: "gh teste", tipo: "github", escopos: &escopos, agentes: &ag, segredo: token, expira_em: None }).await.unwrap()
}

async fn n(db: &tokio_postgres::Client, sql: &str, org: i64) -> i64 {
    db.query_one(sql, &[&org]).await.unwrap().get(0)
}

// ---------- cofre ----------

#[tokio::test]
async fn segredo_cifrado_no_banco_e_decifra_igual() {
    let Some(u) = url() else { return };
    garantir_base(&u).await;
    let db = direto(&u).await;
    let org = nova_org(&u, &format!("cf-{}", sfx())).await;
    let token = format!("github_pat_SEGREDOUNICO{}", sfx());
    let id = credencial(&db, org, &token, &["o/r"], &["tower"]).await;
    let r = db.query_one("SELECT segredo, nonce, final4, encode(segredo,'escape') FROM credenciais WHERE id=$1", &[&id]).await.unwrap();
    let (ct, nonce, f4, texto): (Vec<u8>, Vec<u8>, String, String) = (r.get(0), r.get(1), r.get(2), r.get(3));
    assert!(!ct.windows(token.len()).any(|w| w == token.as_bytes()), "token em claro no bytea");
    assert!(!texto.contains("SEGREDOUNICO"));
    assert_eq!(nonce.len(), 12);
    assert_eq!(f4, token[token.len() - 4..]);
    assert_eq!(cofre::segredo(&db, &CHAVE, Org(org), id).await.unwrap().as_deref(), Some(token.as_str()));
    assert_eq!(cofre::segredo(&db, &CHAVE, Org(org + 1), id).await.unwrap(), None, "outra organização não decifra");
    assert_eq!(cofre::segredo(&db, &[1u8; 32], Org(org), id).await.unwrap(), None, "outra chave não decifra");
}

#[tokio::test]
async fn sem_chave_nao_salva() {
    let Some(u) = url() else { return };
    garantir_base(&u).await;
    let db = direto(&u).await;
    let org = nova_org(&u, &format!("sc-{}", sfx())).await;
    let (ck, _) = sessao_com_papel(&u, org, "dono").await;
    let falso = falso();
    let app = app_cofre(&u, &falso.base, false);
    let r = painel_post(&app, "/conexoes/nova/github", &ck, Some((FORM, "nome=x&segredo=ghp_semchave1234"))).await;
    assert_eq!(r.status, 503);
    assert_eq!(n(&db, "SELECT count(*) FROM credenciais WHERE org_id=$1", org).await, 0);
    let l = chamar(&app, "GET", "/conexoes", None, Some(&ck), None).await;
    assert_eq!(l.status, 200);
    assert!(l.corpo.contains("Cofre desligado"));
    let f = chamar(&app, "GET", "/conexoes/nova/github", None, Some(&ck), None).await;
    assert!(f.corpo.contains("Cofre desligado") && !f.corpo.contains("type=\"password\""));
    // Chave com tamanho errado não liga o cofre.
    assert!(cofre::chave_de_base64("curta").is_none());
    // Sem a chave, a ferramenta recusa, grava a falha e não toca a rede.
    let id = credencial(&db, org, "ghp_xyz1234", &["o/r"], &["tower"]).await;
    let uso = Uso { cli: &db, chave: None, github: &Cliente::com_base(&falso.base), org: Org(org), agente: "tower", credencial: id };
    assert!(gh::listar_runs(&uso, "o/r").await.is_err());
    assert_eq!(falso.total(), 0);
}

#[tokio::test]
async fn assistente_de_tres_passos_e_segredo_nunca_aparece() {
    let Some(u) = url() else { return };
    garantir_base(&u).await;
    let db = direto(&u).await;
    let org = nova_org(&u, &format!("as-{}", sfx())).await;
    let (ck, _) = sessao_com_papel(&u, org, "dono").await;
    let falso = falso();
    let app = app_cofre(&u, &falso.base, true);
    let token = format!("ghp_SEGREDOFORTE{}", sfx());
    let r = painel_post(&app, "/conexoes/nova/github", &ck, Some((FORM, &format!("nome=Meu+GitHub&segredo={token}&dias=30")))).await;
    assert_eq!(r.status, 303, "{}", r.corpo);
    let passo2 = r.location.unwrap();
    assert!(passo2.ends_with("/repos"));
    let id: i64 = passo2.split('/').rev().nth(1).unwrap().parse().unwrap();
    let f2 = chamar(&app, "GET", &passo2, None, Some(&ck), None).await;
    assert_eq!(f2.status, 200);
    let r = painel_post(&app, &passo2, &ck, Some((FORM, "repos=octo%2Fhello%0D%0A&agentes=tower"))).await;
    assert_eq!(r.status, 303, "{}", r.corpo);
    let passo3 = r.location.unwrap();
    assert!(passo3.ends_with("/testar"));
    // repositório mal formado é recusado
    let ruim = painel_post(&app, &passo2, &ck, Some((FORM, "repos=nao-eh-repo"))).await;
    assert_eq!(ruim.status, 400);
    let t = painel_post(&app, &passo3, &ck, None).await;
    assert_eq!(t.status, 200, "{}", t.corpo);
    assert!(t.corpo.contains("Conexão ok") && t.corpo.contains("octocat"), "{}", t.corpo);
    // o falso viu /user e o repositório, ambos GET, com o token certo
    let ps = falso.pedidos.lock().unwrap().clone();
    assert_eq!(ps.len(), 2);
    assert!(ps.iter().all(|p| p.0 == "GET" && p.2.contains(&token)));
    assert_eq!(ps[0].1, "/user");
    assert_eq!(ps[1].1, "/repos/octo/hello");
    // o segredo não aparece em nenhuma tela, na auditoria nem na trilha
    for uri in ["/conexoes".to_string(), format!("/conexoes/{id}"), "/auditoria".to_string(), passo2.clone(), passo3.clone(), "/conexoes/nova/github".to_string()] {
        let p = chamar(&app, "GET", &uri, None, Some(&ck), None).await;
        assert_eq!(p.status, 200, "{uri}");
        assert!(!p.corpo.contains(&token), "token vazou em {uri}");
    }
    assert!(!t.corpo.contains(&token));
    let l = chamar(&app, "GET", "/conexoes", None, Some(&ck), None).await;
    assert!(l.corpo.contains("Meu GitHub") && l.corpo.contains(&token[token.len() - 4..]) && l.corpo.contains("expira em"), "{}", l.corpo);
    let aud: String = db.query_one("SELECT coalesce(string_agg(acao || alvo || detalhe::text, ' '), '') FROM auditoria WHERE org_id=$1", &[&org]).await.unwrap().get(0);
    assert!(aud.contains("conexao_criar") && aud.contains("conexao_acesso") && aud.contains("conexao_testar"));
    assert!(!aud.contains(&token) && !aud.contains("SEGREDOFORTE"));
    let ch: String = db.query_one("SELECT coalesce(string_agg(parametros::text || resultado, ' '), '') FROM chamadas_ferramenta WHERE org_id=$1", &[&org]).await.unwrap().get(0);
    assert!(!ch.contains("SEGREDOFORTE"));
    // a trilha da conexão mostra a chamada de teste
    let d = chamar(&app, "GET", &format!("/conexoes/{id}"), None, Some(&ck), None).await;
    assert!(d.corpo.contains("github.testar_conexao"));
    // girar troca o segredo e o novo vale; revogar bloqueia o uso
    let novo = format!("ghp_NOVOSEGREDO{}", sfx());
    let g = painel_post(&app, &format!("/conexoes/{id}/girar"), &ck, Some((FORM, &format!("segredo={novo}")))).await;
    assert_eq!(g.status, 303);
    assert_eq!(cofre::segredo(&db, &CHAVE, Org(org), id).await.unwrap().as_deref(), Some(novo.as_str()));
    let rv = painel_post(&app, &format!("/conexoes/{id}/revogar"), &ck, None).await;
    assert_eq!(rv.status, 303);
    let uso = Uso { cli: &db, chave: Some(&CHAVE), github: &Cliente::com_base(&falso.base), org: Org(org), agente: "tower", credencial: id };
    let antes = falso.total();
    assert!(gh::listar_runs(&uso, "octo/hello").await.unwrap_err().contains("revogada"));
    assert_eq!(falso.total(), antes);
    let aud2: String = db.query_one("SELECT string_agg(acao || detalhe::text, ' ') FROM auditoria WHERE org_id=$1", &[&org]).await.unwrap().get(0);
    assert!(aud2.contains("conexao_girar") && aud2.contains("conexao_revogar") && !aud2.contains("NOVOSEGREDO"));
}

#[tokio::test]
async fn papeis_e_isolamento_entre_organizacoes() {
    let Some(u) = url() else { return };
    garantir_base(&u).await;
    let db = direto(&u).await;
    let (a, b) = (nova_org(&u, &format!("ia-{}", sfx())).await, nova_org(&u, &format!("ib-{}", sfx())).await);
    let (ck_a, _) = sessao_com_papel(&u, a, "dono").await;
    let (ck_b, _) = sessao_com_papel(&u, b, "dono").await;
    let (ck_op, _) = sessao_com_papel(&u, a, "operador").await;
    let (ck_leitor, _) = sessao_com_papel(&u, a, "leitor").await;
    let falso = falso();
    let app = app_cofre(&u, &falso.base, true);
    let token = format!("ghp_ORGAA{}", sfx());
    let id = credencial(&db, a, &token, &["o/r"], &["tower"]).await;
    let uso_a = Uso { cli: &db, chave: Some(&CHAVE), github: &Cliente::com_base(&falso.base), org: Org(a), agente: "tower", credencial: id };
    gh::listar_runs(&uso_a, "o/r").await.unwrap();
    // org B: não vê, não abre, não gira, não revoga
    let lb = chamar(&app, "GET", "/conexoes", None, Some(&ck_b), None).await;
    assert!(!lb.corpo.contains("gh teste"));
    assert_eq!(chamar(&app, "GET", &format!("/conexoes/{id}"), None, Some(&ck_b), None).await.status, 404);
    painel_post(&app, &format!("/conexoes/{id}/girar"), &ck_b, Some((FORM, "segredo=ghp_invasor1234"))).await;
    painel_post(&app, &format!("/conexoes/{id}/revogar"), &ck_b, None).await;
    assert_eq!(painel_post(&app, &format!("/conexoes/nova/github/{id}/testar"), &ck_b, None).await.status, 404);
    assert_eq!(cofre::segredo(&db, &CHAVE, Org(a), id).await.unwrap().as_deref(), Some(token.as_str()));
    assert!(db.query_one("SELECT revogado_em IS NULL FROM credenciais WHERE id=$1", &[&id]).await.unwrap().get::<_, bool>(0));
    // ferramenta com a organização B e a credencial de A: recusada sem rede
    let antes = falso.total();
    let uso_b = Uso { cli: &db, chave: Some(&CHAVE), github: &Cliente::com_base(&falso.base), org: Org(b), agente: "tower", credencial: id };
    assert!(gh::listar_runs(&uso_b, "o/r").await.is_err());
    assert_eq!(falso.total(), antes);
    assert_eq!(n(&db, "SELECT count(*) FROM chamadas_ferramenta WHERE org_id=$1 AND credencial_id IS NOT NULL", b).await, 0, "a chamada de B não aponta para a credencial de A");
    // operador vê, mas não gerencia; leitor nem vê
    let lo = chamar(&app, "GET", "/conexoes", None, Some(&ck_op), None).await;
    assert_eq!(lo.status, 200);
    assert!(lo.corpo.contains("gh teste") && !lo.corpo.contains("Revogar") && !lo.corpo.contains("Nova conexão GitHub"));
    assert_eq!(chamar(&app, "GET", &format!("/conexoes/{id}"), None, Some(&ck_op), None).await.status, 200);
    assert_eq!(painel_post(&app, &format!("/conexoes/{id}/revogar"), &ck_op, None).await.status, 403);
    assert_eq!(chamar(&app, "GET", "/conexoes/nova/github", None, Some(&ck_op), None).await.status, 403);
    assert_eq!(chamar(&app, "GET", "/conexoes", None, Some(&ck_leitor), None).await.status, 403);
    // dono de A vê as ações
    let la = chamar(&app, "GET", "/conexoes", None, Some(&ck_a), None).await;
    assert!(la.corpo.contains("Revogar") && la.corpo.contains("Girar"));
}

#[tokio::test]
async fn whatsapp_web_tem_selo_de_conexao_nao_oficial() {
    let Some(u) = url() else { return };
    garantir_base(&u).await;
    let db = direto(&u).await;
    let org = nova_org(&u, &format!("wa-{}", sfx())).await;
    let (ck, _) = sessao_com_papel(&u, org, "dono").await;
    cofre::criar(&db, &CHAVE, Org(org), None, &NovaCredencial { nome: "zap", tipo: "whatsapp_web", escopos: &[], agentes: &[], segredo: "sessao-abcd", expira_em: None }).await.unwrap();
    let app = app_cofre(&u, "http://127.0.0.1:1", true);
    let l = chamar(&app, "GET", "/conexoes", None, Some(&ck), None).await;
    assert!(l.corpo.contains("WhatsApp Web") && l.corpo.contains("Conexão não oficial"));
}

// ---------- GitHub só leitura ----------

#[test]
fn caminhos_fora_da_lista_sao_recusados_antes_da_rede() {
    for ok in ["/user", "/repos/o/r", "/repos/o/r/commits", "/repos/o/r/compare/main...feat/x", "/repos/o/r/deployments", "/repos/o/r/actions/runs"] {
        assert_eq!(gh::validar_caminho(ok), Ok(()), "{ok}");
    }
    for ruim in [
        "/user/repos", "/repos/o/r/issues", "/repos/o/r/contents/x", "/repos/o/r/commits/abc", "/repos/o/r/actions/secrets", "/repos/o/r/hooks",
        "/repos/o", "/repos/o/r/", "/repos/o/r/compare/a..b", "/repos/o/r/compare/a...b...c", "/repos/o/r/compare/...b", "/repos/../r", "/repos/o/../commits",
        "/repos/o/r/commits?x=1", "/repos/o/r/actions/runs/1/rerun", "/graphql", "/orgs/o", "https://evil.test/user", "//evil.test/user", "",
    ] {
        assert!(matches!(gh::validar_caminho(ruim), Err(ErroGh::Recusado(_))), "{ruim}");
    }
}

#[test]
fn cliente_so_faz_get_e_so_a_lista_chega_a_rede() {
    let f = falso();
    let c = Cliente::com_base(&f.base);
    let r = c.get("ghp_ok", "/user", &[]).unwrap();
    assert_eq!(r.status, 200);
    assert!(r.corpo.contains("octocat"));
    c.get("ghp_ok", "/repos/o/r/commits", &[("per_page", "5")]).unwrap();
    let antes = f.total();
    for ruim in ["/repos/o/r/issues", "/user/repos", "/repos/o/r/commits/abc", "/x"] {
        assert!(matches!(c.get("ghp_ok", ruim, &[]), Err(ErroGh::Recusado(_))), "{ruim}");
    }
    assert!(matches!(c.get("ghp_ok", "/user", &[("access_token", "x")]), Err(ErroGh::Recusado(_))));
    assert_eq!(f.total(), antes, "recusa sem tocar a rede");
    let ps = f.pedidos.lock().unwrap();
    assert!(ps.iter().all(|p| p.0 == "GET"));
    assert_eq!(ps[1].1, "/repos/o/r/commits?per_page=5");
    assert!(matches!(Cliente::com_base("http://127.0.0.1:1").get("t", "/user", &[]), Err(ErroGh::Rede(_))));
}

#[tokio::test]
async fn ferramentas_gravam_chamada_e_respeitam_repositorio_e_agente() {
    let Some(u) = url() else { return };
    garantir_base(&u).await;
    let db = direto(&u).await;
    let org = nova_org(&u, &format!("fe-{}", sfx())).await;
    let falso = falso();
    let cli_gh = Cliente::com_base(&falso.base);
    let token = format!("ghp_FERRAMENTA{}", sfx());
    let id = credencial(&db, org, &token, &["o/r"], &["tower"]).await;
    let uso = Uso { cli: &db, chave: Some(&CHAVE), github: &cli_gh, org: Org(org), agente: "tower", credencial: id };
    let contar = || n(&db, "SELECT count(*) FROM chamadas_ferramenta WHERE org_id=$1", org);

    let t = gh::testar_conexao(&uso).await.unwrap();
    assert_eq!(t["login"], "octocat");
    assert_eq!(t["repositorios"][0]["repo"], "o/r");
    let d = gh::listar_deploys(&uso, "o/r").await.unwrap();
    assert_eq!(d["deploys"][0]["sha"], "abcdef1");
    assert_eq!(d["deploys"][0]["ambiente"], "production");
    let c = gh::comparar_commits(&uso, "o/r", "main", "feat/x").await.unwrap();
    assert_eq!(c["adiante"], 2);
    assert_eq!(c["commits"][0]["mensagem"], "primeira");
    let r = gh::listar_runs(&uso, "o/r").await.unwrap();
    assert_eq!(r["runs"][0]["conclusao"], "success");
    assert_eq!(contar().await, 4, "uma linha por chamada de ferramenta");
    let linhas = db
        .query("SELECT ferramenta, agente, credencial_id, ok, ms, length(resultado), parametros::text FROM chamadas_ferramenta WHERE org_id=$1 ORDER BY id", &[&org])
        .await
        .unwrap();
    let nomes: Vec<String> = linhas.iter().map(|l| l.get(0)).collect();
    assert_eq!(nomes, ["github.testar_conexao", "github.listar_deploys", "github.comparar_commits", "github.listar_runs"]);
    for l in &linhas {
        assert_eq!(l.get::<_, String>(1), "tower");
        assert_eq!(l.get::<_, Option<i64>>(2), Some(id));
        assert!(l.get::<_, bool>(3));
        assert!(l.get::<_, i32>(4) >= 0);
        assert!(l.get::<_, i32>(5) <= 500);
        assert!(!l.get::<_, String>(6).contains(&token));
    }
    // a chamada mandou o token certo, só GET
    assert!(falso.pedidos.lock().unwrap().iter().all(|p| p.0 == "GET" && p.2.contains(&token)));
    let cred = cofre::obter(&db, Org(org), id).await.unwrap().unwrap();
    assert!(cred.ultimo_uso.is_some() && cred.ultimo_erro.is_none());

    // repositório não liberado, repositório mal formado e agente não autorizado: recusados sem rede e gravados como falha
    let antes = falso.total();
    assert!(gh::listar_runs(&uso, "o/outro").await.unwrap_err().contains("não liberado"));
    assert!(gh::listar_deploys(&uso, "../x").await.is_err());
    let intruso = Uso { cli: &db, chave: Some(&CHAVE), github: &cli_gh, org: Org(org), agente: "outro-agente", credencial: id };
    assert!(gh::listar_runs(&intruso, "o/r").await.unwrap_err().contains("agente"));
    assert_eq!(falso.total(), antes);
    assert_eq!(contar().await, 7);
    assert_eq!(n(&db, "SELECT count(*) FROM chamadas_ferramenta WHERE org_id=$1 AND NOT ok", org).await, 3);
}

#[tokio::test]
async fn erro_401_marca_credencial_como_falhando() {
    let Some(u) = url() else { return };
    garantir_base(&u).await;
    let db = direto(&u).await;
    let org = nova_org(&u, &format!("e4-{}", sfx())).await;
    let (ck, _) = sessao_com_papel(&u, org, "dono").await;
    let falso = falso();
    let app = app_cofre(&u, &falso.base, true);
    let id = credencial(&db, org, "ghp_ruim9999", &["o/r"], &["tower"]).await;
    let uso = Uso { cli: &db, chave: Some(&CHAVE), github: &Cliente::com_base(&falso.base), org: Org(org), agente: "tower", credencial: id };
    let e = gh::listar_runs(&uso, "o/r").await.unwrap_err();
    assert!(e.contains("401"), "{e}");
    let c = cofre::obter(&db, Org(org), id).await.unwrap().unwrap();
    assert!(c.ultimo_erro.as_deref().is_some_and(|m| m.contains("401")) && c.ultimo_erro_em.is_some());
    assert_eq!(c.estado(chrono::Utc::now()), "falhando");
    let l = chamar(&app, "GET", "/conexoes", None, Some(&ck), None).await;
    assert!(l.corpo.contains("falhando"));
    let linha = db.query_one("SELECT ok, resultado FROM chamadas_ferramenta WHERE org_id=$1", &[&org]).await.unwrap();
    assert!(!linha.get::<_, bool>(0) && linha.get::<_, String>(1).contains("401") && !linha.get::<_, String>(1).contains("ruim9999"));
    // girar o token limpa o estado falhando
    let g = painel_post(&app, &format!("/conexoes/{id}/girar"), &ck, Some((FORM, "segredo=ghp_bom123456"))).await;
    assert_eq!(g.status, 303);
    assert_eq!(cofre::obter(&db, Org(org), id).await.unwrap().unwrap().estado(chrono::Utc::now()), "ok");
    gh::listar_runs(&uso, "o/r").await.unwrap();
}

// ---------- MCP ----------

async fn rpc(app: &Router, token: Option<&str>, corpo: Value) -> Resp {
    chamar(app, "POST", "/mcp", token, None, Some((JSON, &corpo.to_string()))).await
}

fn parse(r: &Resp) -> Value {
    serde_json::from_str(&r.corpo).unwrap_or_else(|_| panic!("não é JSON: {}", r.corpo))
}

async fn ingest(app: &Router, token: &str, slug: &str) {
    let c = json!({ "fluxos": [{ "slug": slug, "nome": format!("Fluxo {slug}"), "projeto": "p", "agenda": "0 9 * * *", "comando": "echo", "log_glob": "" }],
                    "execucoes": [{ "chave": format!("{slug}-1"), "fluxo": slug, "inicio": chrono::Utc::now().to_rfc3339(), "fim": chrono::Utc::now().to_rfc3339(),
                                    "status": "sucesso", "codigo_saida": 0, "log_final": "SEGREDO-DO-LOG", "arquivo": "" }] });
    assert_eq!(chamar(app, "POST", "/api/ingest", Some(token), None, Some((JSON, &c.to_string()))).await.status, 200);
}

#[tokio::test]
async fn mcp_protocolo_e_ferramentas() {
    let Some(u) = url() else { return };
    let app = app(&u);
    let db = direto(&u).await;
    let (a, b) = (nova_org(&u, &format!("ma-{}", sfx())).await, nova_org(&u, &format!("mb-{}", sfx())).await);
    let (leit_a, ing_a) = (token_org(&u, a, &["leitura", "ingest"]).await, token_org(&u, a, &["ingest"]).await);
    let leit_b = token_org(&u, b, &["leitura"]).await;
    let slug = format!("fx{}", sfx());
    ingest(&app, &leit_a, &slug).await;
    db.execute("INSERT INTO incidentes (org_id, fluxo, tipo, esperado, confirmado) VALUES ($1,$2,'falhou',10,4)", &[&a, &slug]).await.unwrap();

    // autenticação: sem token 401, token sem leitura 403, token inválido 401
    assert_eq!(rpc(&app, None, json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })).await.status, 401);
    assert_eq!(rpc(&app, Some("nao-existe"), json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })).await.status, 401);
    assert_eq!(rpc(&app, Some(&ing_a), json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })).await.status, 403);
    assert_eq!(chamar(&app, "GET", "/mcp", Some(&leit_a), None, None).await.status, 405);

    // initialize
    let i = rpc(&app, Some(&leit_a), json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": { "name": "t", "version": "1" } } })).await;
    assert_eq!(i.status, 200);
    let iv = parse(&i);
    assert_eq!(iv["id"], 1);
    assert_eq!(iv["result"]["protocolVersion"], "2025-03-26");
    assert!(iv["result"]["capabilities"]["tools"].is_object());
    assert_eq!(iv["result"]["serverInfo"]["name"], "tower");
    // notificação: 202 sem corpo
    let nt = rpc(&app, Some(&leit_a), json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).await;
    assert_eq!((nt.status, nt.corpo.as_str()), (202, ""));
    // tools/list
    let l = parse(&rpc(&app, Some(&leit_a), json!({ "jsonrpc": "2.0", "id": "x", "method": "tools/list" })).await);
    assert_eq!(l["id"], "x");
    let nomes: Vec<&str> = l["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(nomes, ["listar_automacoes", "incidentes", "status_execucao", "confiabilidade"]);
    assert!(l["result"]["tools"][0]["inputSchema"].is_object());

    let chamada = |nome: &str, args: Value| json!({ "jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": { "name": nome, "arguments": args } });
    let texto = |v: &Value| serde_json::from_str::<Value>(v["result"]["content"][0]["text"].as_str().unwrap()).unwrap();

    // listar_automacoes: só a organização do token
    let la = parse(&rpc(&app, Some(&leit_a), chamada("listar_automacoes", json!({}))).await);
    assert_eq!(la["result"]["isError"], false);
    let auts = texto(&la);
    let f = auts["automacoes"].as_array().unwrap();
    assert_eq!(f.len(), 1);
    assert_eq!(f[0]["slug"], slug.as_str());
    assert_eq!(f[0]["estado"], "ativo");
    assert_eq!(f[0]["ultima_execucao"]["status"], "sucesso");
    let lb = texto(&parse(&rpc(&app, Some(&leit_b), chamada("listar_automacoes", json!({}))).await));
    assert_eq!(lb["automacoes"].as_array().unwrap().len(), 0, "org B não vê fluxos de A");
    // incidentes
    let inc = texto(&parse(&rpc(&app, Some(&leit_a), chamada("incidentes", json!({}))).await));
    assert_eq!(inc["abertos"][0]["esperado"], 10);
    assert_eq!(inc["abertos"][0]["confirmado"], 4);
    assert_eq!(texto(&parse(&rpc(&app, Some(&leit_b), chamada("incidentes", json!({}))).await))["abertos"].as_array().unwrap().len(), 0);
    // status_execucao por fluxo+chave e por id; B não alcança
    let se = parse(&rpc(&app, Some(&leit_a), chamada("status_execucao", json!({ "fluxo": slug, "chave": format!("{slug}-1") }))).await);
    let sev = texto(&se);
    assert_eq!(sev["status"], "sucesso");
    assert!(!se.to_string().contains("SEGREDO-DO-LOG"), "log da execução não sai pelo MCP");
    let id = sev["id"].as_i64().unwrap();
    assert_eq!(texto(&parse(&rpc(&app, Some(&leit_a), chamada("status_execucao", json!({ "id": id }))).await))["fluxo"], slug.as_str());
    let sb = parse(&rpc(&app, Some(&leit_b), chamada("status_execucao", json!({ "id": id }))).await);
    assert_eq!(sb["result"]["isError"], true);
    let sem = parse(&rpc(&app, Some(&leit_a), chamada("status_execucao", json!({}))).await);
    assert_eq!(sem["result"]["isError"], true);
    // confiabilidade
    let cf = texto(&parse(&rpc(&app, Some(&leit_a), chamada("confiabilidade", json!({ "fluxo": slug }))).await));
    let c0 = &cf["fluxos"][0];
    assert_eq!(c0["fluxo"], slug.as_str());
    assert_eq!(c0["ultimos_7_dias"]["execucoes"], 1);
    assert_eq!(c0["ultimos_7_dias"]["sucesso_pct"], 100.0);
    assert_eq!(c0["ultimos_30_dias"]["incidentes"], 1);
    let cb = parse(&rpc(&app, Some(&leit_b), chamada("confiabilidade", json!({ "fluxo": slug }))).await);
    assert_eq!(cb["result"]["isError"], true);

    // cada tools/call gravou na trilha com agente mcp-externo
    let linhas = db.query("SELECT ferramenta, ok, credencial_id IS NULL FROM chamadas_ferramenta WHERE org_id=$1 AND agente='mcp-externo' ORDER BY id", &[&a]).await.unwrap();
    let nomes: Vec<String> = linhas.iter().map(|l| l.get(0)).collect();
    assert_eq!(nomes, ["listar_automacoes", "incidentes", "status_execucao", "status_execucao", "status_execucao", "confiabilidade"]);
    assert!(!linhas[4].get::<_, bool>(1), "chamada sem argumentos gravada como falha");
    assert_eq!(n(&db, "SELECT count(*) FROM chamadas_ferramenta WHERE org_id=$1 AND agente='mcp-externo'", b).await, 4);

    // ferramenta desconhecida e argumentos inválidos: erro JSON-RPC -32602
    assert_eq!(parse(&rpc(&app, Some(&leit_a), chamada("apagar_tudo", json!({}))).await)["error"]["code"], -32602);
    assert_eq!(parse(&rpc(&app, Some(&leit_a), json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {} })).await)["error"]["code"], -32602);
}

#[tokio::test]
async fn mcp_json_rpc_invalido() {
    let Some(u) = url() else { return };
    let app = app(&u);
    let org = nova_org(&u, &format!("mi-{}", sfx())).await;
    let t = token_org(&u, org, &["leitura"]).await;
    let codigo = |r: &Resp| parse(r)["error"]["code"].as_i64().unwrap();
    // -32601: método inexistente (e o id volta)
    let r = rpc(&app, Some(&t), json!({ "jsonrpc": "2.0", "id": 9, "method": "recursos/apagar" })).await;
    assert_eq!((r.status, codigo(&r), parse(&r)["id"].clone()), (200, -32601, json!(9)));
    // -32600: versão errada, sem method, method não texto, id de tipo errado, lote, valor solto
    for ruim in [
        json!({ "jsonrpc": "1.0", "id": 1, "method": "ping" }),
        json!({ "id": 1, "method": "ping" }),
        json!({ "jsonrpc": "2.0", "id": 1 }),
        json!({ "jsonrpc": "2.0", "id": 1, "method": 7 }),
        json!({ "jsonrpc": "2.0", "id": [1], "method": "ping" }),
        json!([{ "jsonrpc": "2.0", "id": 1, "method": "ping" }]),
        json!("oi"),
        json!(42),
    ] {
        let r = rpc(&app, Some(&t), ruim.clone()).await;
        assert_eq!(codigo(&r), -32600, "{ruim}");
        assert_eq!(r.status, 200);
    }
    // -32700: JSON quebrado
    let r = chamar(&app, "POST", "/mcp", Some(&t), None, Some((JSON, "{nao eh json"))).await;
    assert_eq!(codigo(&r), -32700);
    // ping válido
    assert_eq!(parse(&rpc(&app, Some(&t), json!({ "jsonrpc": "2.0", "id": 2, "method": "ping" })).await)["result"], json!({}));
}

#[tokio::test]
async fn mcp_limite_de_60_por_minuto_por_token() {
    let Some(u) = url() else { return };
    garantir_base(&u).await;
    let org = nova_org(&u, &format!("ml-{}", sfx())).await;
    let t1 = token_org(&u, org, &["leitura"]).await;
    let t2 = token_org(&u, org, &["leitura"]).await;
    // relógio manual: a janela de um minuto não vira no meio do teste
    let fixo = chrono::DateTime::parse_from_rfc3339("2026-12-20T12:00:30Z").unwrap().with_timezone(&chrono::Utc);
    let agora = Arc::new(Mutex::new(fixo));
    let a2 = agora.clone();
    let app = router(Estado::completo(Ok(cfg(&u)), alertas::notificador_do_env(), Arc::new(move || *a2.lock().unwrap())));
    let ping = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" });
    for i in 1..=60 {
        let r = rpc(&app, Some(&t1), ping.clone()).await;
        assert_eq!(r.status, 200, "chamada {i}");
    }
    let r = rpc(&app, Some(&t1), ping.clone()).await;
    assert_eq!(r.status, 429, "a 61ª chamada no minuto");
    assert!(r.corpo.contains("limite"));
    assert_eq!(rpc(&app, Some(&t1), ping.clone()).await.status, 429);
    // outro token da mesma organização tem o seu próprio contador
    assert_eq!(rpc(&app, Some(&t2), ping.clone()).await.status, 200);
    // minuto seguinte: libera
    *agora.lock().unwrap() = fixo + chrono::Duration::seconds(40);
    assert_eq!(rpc(&app, Some(&t1), ping.clone()).await.status, 200);
}
