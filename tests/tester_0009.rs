//! Negativos do tester independente da tarefa 0009 (cofre, GitHub só leitura, MCP). Exige DATABASE_URL_TEST (Postgres descartável).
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
/// Token fixo: o `grep` dos logs do teste procura exatamente esta cadeia.
const TOKEN_T: &str = "ghp_TESTER9SEGREDOFIXOQWERTY1234";

async fn direto(url: &str) -> tokio_postgres::Client {
    let (c, con) = tokio_postgres::connect(url, tokio_postgres::NoTls).await.expect("conexão de teste");
    tokio::spawn(con);
    c
}
fn sfx() -> String {
    format!("{}{}", std::process::id(), chrono::Utc::now().timestamp_micros())
}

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

/// Servidor falso. Com `redireciona`, responde 302 para o endereço dado em tudo.
fn servidor(redireciona: Option<String>) -> Falso {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let pedidos: Pedidos = Default::default();
    let p2 = pedidos.clone();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let (p3, red) = (p2.clone(), redireciona.clone());
            std::thread::spawn(move || {
                let mut buf = vec![0u8; 8192];
                let n = s.read(&mut buf).unwrap_or(0);
                let txt = String::from_utf8_lossy(&buf[..n]).to_string();
                let primeira = txt.lines().next().unwrap_or("").to_string();
                let mut it = primeira.split(' ');
                let (m, a) = (it.next().unwrap_or("").to_string(), it.next().unwrap_or("").to_string());
                let auth = txt.lines().find(|l| l.to_lowercase().starts_with("authorization:")).unwrap_or("").to_string();
                p3.lock().unwrap().push((m, a.clone(), auth));
                let r = if let Some(dest) = red {
                    format!("HTTP/1.1 302 Found\r\nLocation: {dest}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                } else {
                    let corpo = if a.starts_with("/user") { json!({ "login": "octocat" }) } else { json!({ "full_name": "o/r", "private": true }) }.to_string();
                    format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{corpo}", corpo.len())
                };
                let _ = s.write_all(r.as_bytes());
            });
        }
    });
    Falso { base, pedidos }
}

fn app_cofre(url: &str, base: &str) -> Router {
    let mut c = cfg(url);
    c.chave_cofre = Some(CHAVE);
    router(Estado::com_github(Ok(c), base))
}

async fn cred(cli: &tokio_postgres::Client, org: i64, tipo: &str, token: &str, repos: &[&str], agentes: &[&str]) -> i64 {
    let mut escopos = vec!["leitura".to_string()];
    escopos.extend(repos.iter().map(|r| format!("repo:{r}")));
    let ag: Vec<String> = agentes.iter().map(|a| a.to_string()).collect();
    cofre::criar(cli, &CHAVE, Org(org), None, &NovaCredencial { nome: "t9", tipo, escopos: &escopos, agentes: &ag, segredo: token, expira_em: None }).await.unwrap()
}

async fn rpc(app: &Router, t: Option<&str>, c: Value) -> Resp {
    chamar(app, "POST", "/mcp", t, None, Some((JSON, &c.to_string()))).await
}

// ---------- caminho, host, redirecionamento ----------

#[test]
fn traversal_e_caminhos_fora_da_lista_nao_tocam_a_rede() {
    let f = servidor(None);
    let c = Cliente::com_base(&f.base);
    let ruins = [
        "/repos/o/r/../../user", "/repos/o/r/%2e%2e/x", "/repos/o/%2e%2e/commits", "/repos/o/r/commits?access_token=x", "/repos/o/r/commits/../../../user",
        "/repos/o%2fx/r", "/repos/o/r/x/commits", "/repos/./r/commits", "/repos/../r/commits", "/repos/o/r/compare/a...b...c", "/repos/o/r/compare/a...b/../../x",
        "/repos/o/r/compare/..%2f..%2f...b", "/repos/o/r/compare/a...", "/repos/o/r/compare/...b", "/repos/o/r/compare/a..b", "/repos/o/r/compare/a...b?x=1",
        "/repos/o/r/compare/a...b#frag", "/repos/o/r/compare/a b...c", "//evil.example/user", "@evil.example/user", "/user/emails", "/user?x=1", "/user/", "/USER",
        "/repos/o/r/actions/runs/1/logs", "/repos/o/r/commits/", "/repos/o/r/contents/x", "/repos/o/r/git/refs", "/repos/o/r/issues", "/repos/o/r/deployments/1/statuses",
        "/repos/o/r/compare/a\r\nX-Y: 1...b", "/repos/o\\r/r", "/repos/o/r\0/commits", "/repos/o/r/compare/a%2e%2e%2fb...c", "/repos//r", "/repos/o/", "/repos", "/", "",
        "http://evil.example/user", "/repos/o/r/compare/a/../b...c",
    ];
    for r in ruins {
        let e = c.get("tok", r, &[]).unwrap_err();
        assert!(matches!(e, ErroGh::Recusado(_)), "caminho aceito: {r:?} -> {e:?}");
    }
    for q in ["access_token", "q", "ref", "per_page%26x"] {
        let e = c.get("tok", "/user", &[(q, "1")]).unwrap_err();
        assert!(matches!(e, ErroGh::Recusado(_)), "query aceita: {q}");
    }
    assert_eq!(f.total(), 0, "algo chegou à rede: {:?}", f.pedidos.lock().unwrap());
    // sanidade: o aceitável passa e é GET
    assert!(c.get("tok", "/repos/o/r/compare/main...feat/x", &[]).is_ok());
    assert!(c.get("tok", "/user", &[("per_page", "5")]).is_ok());
    let ps = f.pedidos.lock().unwrap().clone();
    assert!(ps.len() == 2 && ps.iter().all(|p| p.0 == "GET"));
}

#[test]
fn redirecionamento_nao_leva_o_token_para_outro_host() {
    let alvo = servidor(None);
    let red = servidor(Some(format!("{}/user", alvo.base)));
    let c = Cliente::com_base(&red.base);
    let r = c.get("segredo-redir", "/user", &[]);
    assert!(r.is_err() || r.as_ref().is_ok_and(|x| x.status >= 300), "{r:?}");
    assert_eq!(alvo.total(), 0, "o redirecionamento foi seguido");
    assert!(!red.pedidos.lock().unwrap().is_empty());
}

#[test]
fn base_oficial_e_fixa() {
    assert_eq!(gh::BASE_OFICIAL, "https://api.github.com");
}

#[tokio::test]
async fn ferramenta_recusa_repo_e_refs_maliciosos_antes_da_rede() {
    let Some(u) = url() else { return };
    garantir_base(&u).await;
    let db = direto(&u).await;
    let org = nova_org(&u, &format!("t9a-{}", sfx())).await;
    let id = cred(&db, org, "github", TOKEN_T, &["o/r"], &["tower"]).await;
    let f = servidor(None);
    let g = Cliente::com_base(&f.base);
    let uso = Uso { cli: &db, chave: Some(&CHAVE), github: &g, org: Org(org), agente: "tower", credencial: id };
    for (b, h) in [("a", "b...c"), ("../x", "y"), ("a", "../../user"), ("a%2e%2e", "b"), ("a?x=1", "b"), ("a/../b", "c"), ("", "b"), ("a", "")] {
        assert!(gh::comparar_commits(&uso, "o/r", b, h).await.is_err(), "{b} {h}");
    }
    for repo in ["o/r/../../user", "o/r/x", "o/../r", "o/r?x=1", "outro/repo", "O/R ", "o/r%2f"] {
        assert!(gh::listar_deploys(&uso, repo).await.is_err(), "{repo}");
        assert!(gh::listar_runs(&uso, repo).await.is_err(), "{repo}");
    }
    assert_eq!(f.total(), 0, "{:?}", f.pedidos.lock().unwrap());
    let nok: i64 = db.query_one("SELECT count(*) FROM chamadas_ferramenta WHERE org_id=$1 AND ok", &[&org]).await.unwrap().get(0);
    assert_eq!(nok, 0);
}

// ---------- cofre ----------

#[tokio::test]
async fn linha_de_a_copiada_para_b_nao_decifra_e_nonces_nao_repetem() {
    let Some(u) = url() else { return };
    garantir_base(&u).await;
    let db = direto(&u).await;
    let a = nova_org(&u, &format!("t9b-{}", sfx())).await;
    let b = nova_org(&u, &format!("t9c-{}", sfx())).await;
    let ia = cred(&db, a, "github", TOKEN_T, &["o/r"], &["tower"]).await;
    let ib = cred(&db, b, "github", "ghp_OUTROTOKENDEB0000", &["o/r"], &["tower"]).await;
    // sanidade antes do ataque
    assert_eq!(cofre::segredo(&db, &CHAVE, Org(a), ia).await.unwrap().as_deref(), Some(TOKEN_T));
    // atacante com acesso ao banco copia o segredo de A para a linha de B
    db.execute("UPDATE credenciais SET segredo=(SELECT segredo FROM credenciais WHERE id=$1), nonce=(SELECT nonce FROM credenciais WHERE id=$1) WHERE id=$2", &[&ia, &ib]).await.unwrap();
    assert_eq!(cofre::segredo(&db, &CHAVE, Org(b), ib).await.unwrap(), None, "segredo de A abriu como se fosse de B");
    // pedir a credencial de A com a org B
    assert_eq!(cofre::segredo(&db, &CHAVE, Org(b), ia).await.unwrap(), None);
    // adulteração de 1 bit
    let (mut ct, nonce) = cofre::cifrar(&CHAVE, Org(a), "x-segredo").unwrap();
    ct[0] ^= 1;
    assert_eq!(cofre::decifrar(&CHAVE, Org(a), &ct, &nonce), None);
    assert_eq!(cofre::decifrar(&CHAVE, Org(a), &ct, &nonce[..11]), None);
    assert_eq!(cofre::decifrar(&CHAVE, Org(a), &ct, &[]), None);
    // 300 cifragens do mesmo segredo: nonces todos diferentes, textos cifrados diferentes
    let mut ns = std::collections::HashSet::new();
    let mut cs = std::collections::HashSet::new();
    for _ in 0..300 {
        let (c, n) = cofre::cifrar(&CHAVE, Org(a), TOKEN_T).unwrap();
        assert!(ns.insert(n) && cs.insert(c), "nonce ou cifra repetidos");
    }
    // girar usa nonce novo
    let antes: Vec<u8> = db.query_one("SELECT nonce FROM credenciais WHERE id=$1", &[&ia]).await.unwrap().get(0);
    assert!(cofre::girar(&db, &CHAVE, Org(a), ia, TOKEN_T).await.unwrap());
    let depois: Vec<u8> = db.query_one("SELECT nonce FROM credenciais WHERE id=$1", &[&ia]).await.unwrap().get(0);
    assert_ne!(antes, depois);
}

#[test]
fn chave_mestra_invalida_e_recusada() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    for ruim in ["", "   ", "AAAA", &STANDARD.encode([1u8; 31]), &STANDARD.encode([1u8; 33]), &STANDARD.encode([1u8; 64]), "senha-fraca", "%%%"] {
        assert!(cofre::chave_de_base64(ruim).is_none(), "aceitou {ruim:?}");
    }
    assert!(cofre::chave_de_base64(&STANDARD.encode([1u8; 32])).is_some());
}

/// NOTA (sem bloqueio): a chave só é validada pelo tamanho; 32 bytes zero ou repetidos passam.
#[test]
fn nota_chave_de_32_bytes_zero_e_aceita() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    assert!(cofre::chave_de_base64(&STANDARD.encode([0u8; 32])).is_some(), "se isto falhar, a nota 'chave fraca aceita' deixou de valer");
}

// ---------- segredo em lugar nenhum ----------

async fn despejo(db: &tokio_postgres::Client) -> String {
    let tabs = db.query("SELECT tablename FROM pg_tables WHERE schemaname='public'", &[]).await.unwrap();
    let mut s = String::new();
    for t in tabs {
        let nome: String = t.get(0);
        let linhas = db.query(&format!("SELECT row_to_json(x)::text FROM \"{nome}\" x"), &[]).await.unwrap();
        for l in linhas {
            let j: String = l.get(0);
            s.push_str(&j);
            s.push('\n');
        }
    }
    s
}

#[tokio::test]
async fn token_nao_aparece_em_tabela_html_nem_erro() {
    let Some(u) = url() else { return };
    garantir_base(&u).await;
    let db = direto(&u).await;
    let org = nova_org(&u, &format!("t9d-{}", sfx())).await;
    let (ck, _) = sessao_com_papel(&u, org, "dono").await;
    let (ck_op, _) = sessao_com_papel(&u, org, "operador").await;
    let f = servidor(None);
    let app = app_cofre(&u, &f.base);
    let r = painel_post(&app, "/conexoes/nova/github", &ck, Some((FORM, &format!("nome=T9&segredo={TOKEN_T}&dias=10")))).await;
    assert_eq!(r.status, 303);
    let passo2 = r.location.unwrap();
    let id: i64 = passo2.split('/').rev().nth(1).unwrap().parse().unwrap();
    painel_post(&app, &passo2, &ck, Some((FORM, "repos=o%2Fr&agentes=tower"))).await;
    let mut corpos = vec![];
    corpos.push(painel_post(&app, &format!("/conexoes/nova/github/{id}/testar"), &ck, None).await.corpo);
    // formulários com erro não devolvem o que foi digitado
    let ruim = format!("nome=x&segredo={TOKEN_T}+com+espaco");
    let e1 = painel_post(&app, "/conexoes/nova/github", &ck, Some((FORM, &ruim))).await;
    assert_eq!(e1.status, 400);
    corpos.push(e1.corpo);
    let e2 = painel_post(&app, &format!("/conexoes/{id}/girar"), &ck, Some((FORM, &format!("segredo={TOKEN_T}+x")))).await;
    corpos.push(e2.corpo);
    let e3 = painel_post(&app, "/conexoes/nova/github", &ck, Some((FORM, &format!("nome=x&segredo={TOKEN_T}&dias=abc")))).await;
    assert_eq!(e3.status, 400);
    corpos.push(e3.corpo);
    // MCP e GET em tudo
    let tl = token_org(&u, org, &["leitura"]).await;
    for c in [json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"listar_automacoes"}}), json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":TOKEN_T}})] {
        corpos.push(rpc(&app, Some(&tl), c).await.corpo);
    }
    for uri in ["/conexoes".to_string(), format!("/conexoes/{id}"), "/auditoria".into(), "/".into(), "/config/tokens".into(), passo2.clone(), "/conexoes/nova/github".into()] {
        for c in [&ck, &ck_op] {
            corpos.push(chamar(&app, "GET", &uri, None, Some(c), None).await.corpo);
        }
    }
    corpos.push(painel_post(&app, &format!("/conexoes/{id}/girar"), &ck_op, Some((FORM, &format!("segredo={TOKEN_T}")))).await.corpo);
    let hex_t = hex::encode(TOKEN_T);
    let b64_t = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, TOKEN_T);
    for c in &corpos {
        assert!(!c.contains(TOKEN_T) && !c.contains("TESTER9SEGREDO") && !c.contains(&hex_t) && !c.contains(&b64_t), "vazou em resposta: {c}");
    }
    // depois de girar para um token novo, o antigo também não fica em lugar nenhum
    let novo = "ghp_NOVOTESTER9ZZZZZZ9876";
    painel_post(&app, &format!("/conexoes/{id}/girar"), &ck, Some((FORM, &format!("segredo={novo}")))).await;
    let dump = despejo(&db).await;
    for t in [TOKEN_T, "TESTER9SEGREDO", novo, "NOVOTESTER9", hex_t.as_str(), b64_t.as_str()] {
        assert!(!dump.contains(t), "{t} no dump das tabelas");
    }
    assert!(dump.contains("\"final4\":\"9876\""));
    // operador não gira nem revoga
    let rv = painel_post(&app, &format!("/conexoes/{id}/revogar"), &ck_op, None).await;
    assert_eq!(rv.status, 403);
    assert!(cofre::obter(&db, Org(org), id).await.unwrap().unwrap().revogado_em.is_none());
    assert_eq!(chamar(&app, "GET", "/conexoes/nova/github", None, Some(&ck_op), None).await.status, 403);
}

// ---------- credencial e agente ----------

#[tokio::test]
async fn revogada_vencida_outro_agente_outra_org_outro_tipo_nao_usam() {
    let Some(u) = url() else { return };
    garantir_base(&u).await;
    let db = direto(&u).await;
    let a = nova_org(&u, &format!("t9e-{}", sfx())).await;
    let b = nova_org(&u, &format!("t9f-{}", sfx())).await;
    let f = servidor(None);
    let g = Cliente::com_base(&f.base);
    let uso = |org: i64, ag: &'static str, c: i64| Uso { cli: &db, chave: Some(&CHAVE), github: &g, org: Org(org), agente: ag, credencial: c };
    let boa = cred(&db, a, "github", TOKEN_T, &["o/r"], &["tower"]).await;
    // caminho feliz
    assert!(gh::listar_runs(&uso(a, "tower", boa), "o/r").await.is_ok());
    let base_n = f.total();
    // outro agente
    assert!(gh::listar_runs(&uso(a, "intruso", boa), "o/r").await.unwrap_err().contains("agente"));
    // repositório não liberado
    assert!(gh::listar_runs(&uso(a, "tower", boa), "o/outro").await.is_err());
    // org B pedindo a credencial de A
    assert!(gh::listar_runs(&uso(b, "tower", boa), "o/r").await.is_err());
    assert!(gh::testar_conexao(&uso(b, "painel", boa)).await.is_err());
    // tipo diferente
    let http = cred(&db, a, "http", "tok-http-1234", &["o/r"], &["tower"]).await;
    assert!(gh::listar_runs(&uso(a, "tower", http), "o/r").await.unwrap_err().contains("não é do GitHub"));
    // vencida
    let venc = cred(&db, a, "github", "ghp_vencida0000", &["o/r"], &["tower"]).await;
    db.execute("UPDATE credenciais SET expira_em=now()-interval '1 minute' WHERE id=$1", &[&venc]).await.unwrap();
    assert!(gh::listar_runs(&uso(a, "tower", venc), "o/r").await.is_err());
    // revogada: nem agente nem painel
    cofre::revogar(&db, Org(a), boa).await.unwrap();
    assert!(gh::listar_runs(&uso(a, "tower", boa), "o/r").await.is_err());
    assert!(gh::testar_conexao(&uso(a, "painel", boa)).await.is_err());
    assert!(!cofre::girar(&db, &CHAVE, Org(a), boa, "ghp_novo").await.unwrap(), "girou credencial revogada");
    assert_eq!(cofre::segredo(&db, &CHAVE, Org(a), boa).await.unwrap(), None);
    assert_eq!(f.total(), base_n, "houve chamada de rede por credencial recusada");
    // cofre desligado
    let ok2 = cred(&db, a, "github", "ghp_ok2_0000", &["o/r"], &["tower"]).await;
    let off = Uso { cli: &db, chave: None, github: &g, org: Org(a), agente: "tower", credencial: ok2 };
    assert!(gh::listar_runs(&off, "o/r").await.is_err());
    assert_eq!(f.total(), base_n);
    // trilha: nada de B contaminado e nenhuma linha ok com credencial de outra org
    let x: i64 = db.query_one("SELECT count(*) FROM chamadas_ferramenta WHERE org_id=$1 AND credencial_id IS NOT NULL", &[&b]).await.unwrap().get(0);
    assert_eq!(x, 0, "credencial de A apareceu na trilha de B");
    // revogar de B não afeta A e a tela de A é 404 para B
    let (ck_b, _) = sessao_com_papel(&u, b, "dono").await;
    let app = app_cofre(&u, &f.base);
    assert_eq!(chamar(&app, "GET", &format!("/conexoes/{ok2}"), None, Some(&ck_b), None).await.status, 404);
    painel_post(&app, &format!("/conexoes/{ok2}/revogar"), &ck_b, None).await;
    assert!(cofre::obter(&db, Org(a), ok2).await.unwrap().unwrap().revogado_em.is_none());
}

// ---------- MCP ----------

#[tokio::test]
async fn mcp_61_concorrentes_nao_passam_de_60() {
    let Some(u) = url() else { return };
    garantir_base(&u).await;
    let org = nova_org(&u, &format!("t9g-{}", sfx())).await;
    let t = token_org(&u, org, &["leitura"]).await;
    let fixo = chrono::DateTime::parse_from_rfc3339("2026-12-20T12:00:10Z").unwrap().with_timezone(&chrono::Utc);
    let app = router(Estado::completo(Ok(cfg(&u)), alertas::notificador_do_env(), Arc::new(move || fixo)));
    let mut hs = vec![];
    for i in 0..61 {
        let (app, t) = (app.clone(), t.clone());
        hs.push(tokio::spawn(async move { rpc(&app, Some(&t), json!({"jsonrpc":"2.0","id":i,"method":"ping"})).await.status }));
    }
    let mut ok = 0;
    let mut lim = 0;
    for h in hs {
        match h.await.unwrap() {
            200 => ok += 1,
            429 => lim += 1,
            s => panic!("status {s}"),
        }
    }
    assert_eq!((ok, lim), (60, 1));
    // 200 rajadas mais: todas 429 no mesmo minuto
    let mut hs = vec![];
    for i in 0..30 {
        let (app, t) = (app.clone(), t.clone());
        hs.push(tokio::spawn(async move { rpc(&app, Some(&t), json!({"jsonrpc":"2.0","id":i,"method":"tools/list"})).await.status }));
    }
    for h in hs {
        assert_eq!(h.await.unwrap(), 429);
    }
}

#[tokio::test]
async fn mcp_org_b_nao_ve_a_e_borda_de_autenticacao() {
    let Some(u) = url() else { return };
    garantir_base(&u).await;
    let app = app(&u);
    let db = direto(&u).await;
    let a = nova_org(&u, &format!("t9h-{}", sfx())).await;
    let b = nova_org(&u, &format!("t9i-{}", sfx())).await;
    let (ta, tb) = (token_org(&u, a, &["leitura", "ingest"]).await, token_org(&u, b, &["leitura"]).await);
    let slug = format!("fxt9{}", sfx());
    let c = json!({ "fluxos": [{ "slug": slug, "nome": "Fluxo A secreto", "projeto": "p", "agenda": "0 9 * * *", "comando": "echo", "log_glob": "" }],
                    "execucoes": [{ "chave": "k-a-1", "fluxo": slug, "inicio": chrono::Utc::now().to_rfc3339(), "fim": chrono::Utc::now().to_rfc3339(), "status": "sucesso", "codigo_saida": 0, "log_final": "LOGSECRETO", "arquivo": "" }] });
    assert_eq!(chamar(&app, "POST", "/api/ingest", Some(&ta), None, Some((JSON, &c.to_string()))).await.status, 200);
    let ida: i64 = db.query_one("SELECT id FROM execucoes WHERE org_id=$1", &[&a]).await.unwrap().get(0);
    db.execute("INSERT INTO incidentes (org_id, fluxo, tipo, esperado, confirmado) VALUES ($1,$2,'falhou',10,4)", &[&a, &slug]).await.unwrap();
    let chamadas = [
        json!({"name":"listar_automacoes"}), json!({"name":"incidentes"}), json!({"name":"status_execucao","arguments":{"id":ida}}),
        json!({"name":"status_execucao","arguments":{"fluxo":slug,"chave":"k-a-1"}}), json!({"name":"confiabilidade","arguments":{"fluxo":slug}}), json!({"name":"confiabilidade"}),
    ];
    for (i, p) in chamadas.iter().enumerate() {
        let r = rpc(&app, Some(&tb), json!({"jsonrpc":"2.0","id":i,"method":"tools/call","params":p})).await;
        assert_eq!(r.status, 200);
        assert!(!r.corpo.contains(&slug) && !r.corpo.contains("Fluxo A") && !r.corpo.contains("LOGSECRETO") && !r.corpo.contains("k-a-1"), "B viu A: {}", r.corpo);
    }
    // A vê o seu, sem log_final
    let r = rpc(&app, Some(&ta), json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"status_execucao","arguments":{"id":ida}}})).await;
    assert!(r.corpo.contains(&slug) && !r.corpo.contains("LOGSECRETO"), "{}", r.corpo);
    // trilha do MCP gravada na org certa
    let nb: i64 = db.query_one("SELECT count(*) FROM chamadas_ferramenta WHERE org_id=$1 AND agente='mcp-externo'", &[&b]).await.unwrap().get(0);
    assert_eq!(nb, 6);
    // injeção em argumentos: tipos errados e SQL
    for args in [json!({"id":"1 OR 1=1"}), json!({"fluxo":["a"],"chave":"x"}), json!({"fluxo":"'; DROP TABLE fluxos;--","chave":"x"}), json!({"id":1.5})] {
        let r = rpc(&app, Some(&ta), json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"status_execucao","arguments":args}})).await;
        assert_eq!(r.status, 200);
        let v: Value = serde_json::from_str(&r.corpo).unwrap();
        assert!(v.get("error").is_some() || v["result"]["isError"] == true, "{v}");
    }
    assert_eq!(db.query_one("SELECT count(*) FROM fluxos WHERE org_id=$1", &[&a]).await.unwrap().get::<_, i64>(0), 1);
    // borda de autenticação
    let ping = json!({"jsonrpc":"2.0","id":1,"method":"ping"});
    assert_eq!(rpc(&app, None, ping.clone()).await.status, 401);
    assert_eq!(rpc(&app, Some("tw_inexistente"), ping.clone()).await.status, 401);
    let so_ingest = token_org(&u, a, &["ingest", "comandos"]).await;
    assert_eq!(rpc(&app, Some(&so_ingest), ping.clone()).await.status, 403);
    let ck = cookie_valido();
    assert_eq!(chamar(&app, "POST", "/mcp", None, Some(&ck), Some((JSON, &ping.to_string()))).await.status, 401, "cookie não vale como token");
    assert_eq!(chamar(&app, "GET", "/mcp", Some(&tb), None, None).await.status, 405);
    let grande = format!("{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\",\"params\":{{\"x\":\"{}\"}}}}", "a".repeat(70_000));
    assert_eq!(chamar(&app, "POST", "/mcp", Some(&tb), None, Some((JSON, &grande))).await.status, 413);
}
