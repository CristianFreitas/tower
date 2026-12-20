//! Negativos do tester independente da tarefa 0012 (motor, falha, Reliability, DevOps, achados, mudanças).
//! Testes com `#[ignore = "defeito: ..."]` provam um defeito confirmado (rodar com `--ignored` para ver falhar).
mod comum;

use chrono::{DateTime, Duration, Utc};
use comum::*;
use serde_json::{Value, json};
use std::sync::Mutex;
use tower_panel::agentes::{self as ag, Deps};
use tower_panel::alertas::{self, Aviso, Entrega, Futuro, Notificador};
use tower_panel::conciliacao;
use tower_panel::dados::{self, Ingest, Org};
use tower_panel::ferramentas::github::Cliente;
use tower_panel::{Estado, router};

const JSON: &str = "application/json";

async fn direto(url: &str) -> tokio_postgres::Client {
    let (c, con) = tokio_postgres::connect(url, tokio_postgres::NoTls).await.expect("conexão de teste");
    tokio::spawn(con);
    c
}

fn sfx() -> String {
    format!("{}{}", std::process::id(), Utc::now().timestamp_micros())
}

#[derive(Default)]
struct Conta(Mutex<Vec<String>>);
impl Notificador for Conta {
    fn notificar<'a>(&'a self, a: &'a Aviso) -> Futuro<'a> {
        Box::pin(async move {
            self.0.lock().unwrap().push(format!("{:?}:{}:{}", a.evento, a.fluxo, a.tipo));
            Entrega::Enviado
        })
    }
}

async fn nova(url: &str, devops: bool, reliability: bool) -> (i64, i64) {
    garantir_base(url).await;
    let cli = direto(url).await;
    let org = nova_org(url, &format!("t12-{}", sfx())).await;
    let (_, uid) = sessao_com_papel(url, org, "operador").await;
    if reliability {
        ag::definir_ligado(&cli, Org(org), "reliability", true, uid).await.unwrap();
    }
    if devops {
        ag::definir_ligado(&cli, Org(org), "devops", true, uid).await.unwrap();
    }
    (org, uid)
}

fn iso(d: DateTime<Utc>) -> String {
    d.to_rfc3339()
}

fn fluxo(slug: &str, projeto: &str) -> Value {
    json!({"slug": slug, "nome": slug, "projeto": projeto, "agenda": "0 9 * * *", "comando": "x", "log_glob": "/x/*.log"})
}

fn exec(slug: &str, chave: &str, inicio: DateTime<Utc>, status: &str, cod: i64, log: &str) -> Value {
    json!({"chave": chave, "fluxo": slug, "inicio": iso(inicio), "fim": iso(inicio + Duration::seconds(30)), "status": status, "codigo_saida": cod, "log_final": log, "arquivo": "/x/a.log"})
}

async fn ingerir(cli: &mut tokio_postgres::Client, org: i64, j: Value) {
    let ing: Ingest = serde_json::from_value(j).unwrap();
    if let Err(dados::ErroIngest::Invalido(m) | dados::ErroIngest::Banco(m)) = dados::ingerir(cli, Org(org), &ing).await {
        panic!("ingest: {m}");
    }
}

async fn http_ingest(app: &axum::Router, token: &str, corpo: Value) -> Resp {
    chamar(app, "POST", "/api/ingest", Some(token), None, Some((JSON, &corpo.to_string()))).await
}

async fn processar(cli: &tokio_postgres::Client, org: i64) {
    let gh = Cliente::com_base("http://127.0.0.1:1");
    let d = Deps { chave: None, github: &gh };
    ag::processar_org(cli, Org(org), &d, Utc::now()).await.unwrap();
}

async fn n_falhou(cli: &tokio_postgres::Client, org: i64, fluxo: &str, estado: Option<&str>) -> i64 {
    match estado {
        Some(s) => cli.query_one("SELECT count(*) FROM incidentes WHERE org_id=$1 AND fluxo=$2 AND tipo='falhou' AND estado=$3", &[&org, &fluxo, &s]).await.unwrap().get(0),
        None => cli.query_one("SELECT count(*) FROM incidentes WHERE org_id=$1 AND fluxo=$2 AND tipo='falhou'", &[&org, &fluxo]).await.unwrap().get(0),
    }
}

// ---------- incidente de falha ----------

#[tokio::test]
async fn ingestoes_e_avaliacoes_concorrentes_da_mesma_falha_abrem_um_incidente_so() {
    let Some(u) = url() else { return };
    let (org, _) = nova(&u, false, true).await;
    let mut c0 = direto(&u).await;
    ingerir(&mut c0, org, json!({"fluxos": [fluxo("conc", "p")]})).await;
    let t = Utc::now() - Duration::minutes(10);
    let mut tarefas = vec![];
    for i in 0..6 {
        let u2 = u.clone();
        tarefas.push(tokio::spawn(async move {
            let mut c = direto(&u2).await;
            // mesma falha reenviada (mesma chave) por 3, e falhas diferentes do mesmo fluxo pelas outras 3
            let chave = if i % 2 == 0 { "k-igual".to_string() } else { format!("k-{i}") };
            ingerir(&mut c, org, json!({"execucoes": [exec("conc", &chave, t + Duration::seconds(i), "falha", 1, "Error: x")]})).await;
            alertas::avaliar_falhas(&mut c, Org(org), Utc::now()).await.unwrap();
        }));
    }
    for t in tarefas {
        t.await.unwrap();
    }
    assert_eq!(n_falhou(&c0, org, "conc", None).await, 1, "um incidente falhou por fluxo");
    assert_eq!(n_falhou(&c0, org, "conc", Some("aberto")).await, 1);
    // e-mail: duas notificações concorrentes mandam um único aviso
    let n = Conta::default();
    let (c1, c2) = (direto(&u).await, direto(&u).await);
    let (a, b) = tokio::join!(conciliacao::notificar_pendentes(&c1, Org(org), &n, Utc::now()), conciliacao::notificar_pendentes(&c2, Org(org), &n, Utc::now()));
    a.unwrap();
    b.unwrap();
    assert_eq!(n.0.lock().unwrap().len(), 1, "{:?}", n.0.lock().unwrap());
}

#[tokio::test]
async fn sucesso_anterior_a_falha_nao_recupera_nem_impede_a_abertura() {
    let Some(u) = url() else { return };
    let (org, _) = nova(&u, false, true).await;
    let mut cli = direto(&u).await;
    let t = Utc::now();
    ingerir(&mut cli, org, json!({"fluxos": [fluxo("ant", "p")], "execucoes": [
        exec("ant", "s0", t - Duration::hours(2), "sucesso", 0, "ok"),
        exec("ant", "f1", t - Duration::minutes(30), "falha", 1, "Error: y")]})).await;
    assert_eq!(alertas::avaliar_falhas(&mut cli, Org(org), Utc::now()).await.unwrap(), (1, 0));
    assert_eq!(alertas::avaliar_falhas(&mut cli, Org(org), Utc::now()).await.unwrap(), (0, 0), "sucesso de antes não recupera");
    assert_eq!(n_falhou(&cli, org, "ant", Some("aberto")).await, 1);
    // sucesso chegando ATRASADO no ingest mas com início anterior à falha: continua aberto
    ingerir(&mut cli, org, json!({"execucoes": [exec("ant", "s-tardio", t - Duration::minutes(45), "sucesso", 0, "ok")]})).await;
    assert_eq!(alertas::avaliar_falhas(&mut cli, Org(org), Utc::now()).await.unwrap(), (0, 0));
    assert_eq!(n_falhou(&cli, org, "ant", Some("aberto")).await, 1);
    // sucesso com mesmo instante de início da falha não é "depois"
    ingerir(&mut cli, org, json!({"execucoes": [exec("ant", "s-igual", t - Duration::minutes(30), "sucesso", 0, "ok")]})).await;
    assert_eq!(alertas::avaliar_falhas(&mut cli, Org(org), Utc::now()).await.unwrap(), (0, 0));
    // falha de execução "em andamento"/outro status não abre
    ingerir(&mut cli, org, json!({"execucoes": [exec("ant", "s-ok", t - Duration::minutes(1), "sucesso", 0, "ok")]})).await;
    assert_eq!(alertas::avaliar_falhas(&mut cli, Org(org), Utc::now()).await.unwrap(), (0, 1));
}

#[tokio::test]
async fn falha_antiga_ou_ja_recuperada_nao_reabre_e_nova_falha_abre_outro() {
    let Some(u) = url() else { return };
    let (org, _) = nova(&u, false, true).await;
    let mut cli = direto(&u).await;
    let t = Utc::now();
    ingerir(&mut cli, org, json!({"fluxos": [fluxo("vel", "p")], "execucoes": [exec("vel", "v1", t - Duration::days(8), "falha", 1, "Error")]})).await;
    assert_eq!(alertas::avaliar_falhas(&mut cli, Org(org), Utc::now()).await.unwrap(), (0, 0), "fora da janela de 7 dias");
    ingerir(&mut cli, org, json!({"execucoes": [exec("vel", "v2", t - Duration::hours(3), "falha", 1, "Error")]})).await;
    assert_eq!(alertas::avaliar_falhas(&mut cli, Org(org), Utc::now()).await.unwrap().0, 1);
    ingerir(&mut cli, org, json!({"execucoes": [exec("vel", "v3", t - Duration::hours(2), "sucesso", 0, "ok")]})).await;
    assert_eq!(alertas::avaliar_falhas(&mut cli, Org(org), Utc::now()).await.unwrap(), (0, 1));
    // falha mais antiga que o sucesso, chegando depois: não reabre
    ingerir(&mut cli, org, json!({"execucoes": [exec("vel", "v4", t - Duration::hours(2) - Duration::minutes(5), "falha", 1, "Error")]})).await;
    assert_eq!(alertas::avaliar_falhas(&mut cli, Org(org), Utc::now()).await.unwrap(), (0, 0));
    // falha realmente nova abre outro incidente
    ingerir(&mut cli, org, json!({"execucoes": [exec("vel", "v5", t - Duration::minutes(5), "falha", 1, "Error")]})).await;
    assert_eq!(alertas::avaliar_falhas(&mut cli, Org(org), Utc::now()).await.unwrap(), (1, 0));
    assert_eq!(n_falhou(&cli, org, "vel", None).await, 2);
    // incidente encerrado à mão + mesma falha: não reabre (já tem incidente para esta execução)
    cli.execute("UPDATE incidentes SET estado='encerrado' WHERE org_id=$1 AND fluxo='vel' AND estado='aberto'", &[&org]).await.ok();
    let _ = alertas::avaliar_falhas(&mut cli, Org(org), Utc::now()).await;
}

// ---------- segredo ----------

const SEGREDOS: &[&str] = &[
    "ghp_abcdefghijklmnopqrstuvwxyz0123456789",
    "hunter2hunter2",
    "s3cr3tP4ss",
    "abc.def.ghi-jkl",
    "AKIAABCDEFGHIJKLMNOP",
    "sk-abcdefghijklmnopqrstuv",
];

fn vaza(texto: &str) -> Vec<&'static str> {
    SEGREDOS.iter().copied().filter(|s| texto.contains(s)).collect()
}

#[test]
fn redigir_cobre_token_senha_bearer_e_formatos_comuns() {
    use tower_panel::redigir::redigir;
    let casos = [
        "Error: auth falhou token=ghp_abcdefghijklmnopqrstuvwxyz0123456789",
        "Error: HTTP 401 Authorization: Bearer abc.def.ghi-jkl",
        "Error: curl -H 'Authorization: Bearer abc.def.ghi-jkl' falhou",
        r#"Error: {"password":"hunter2hunter2","user":"a"}"#,
        "Error: DB_PASSWORD=hunter2hunter2 recusado",
        "Error: PGPASSWORD=hunter2hunter2",
        "Error: senha: s3cr3tP4ss",
        "Error: AWS key AKIAABCDEFGHIJKLMNOP",
        "Error: OPENAI sk-abcdefghijklmnopqrstuv",
        "Error: client_secret=s3cr3tP4ss&grant=x",
        "Error: x-api-key: s3cr3tP4ss",
        "Error: API_TOKEN: \"s3cr3tP4ss\"",
        "ERROR: BEARER abc.def.ghi-jkl",
        "Error: Token=ghp_abcdefghijklmnopqrstuvwxyz0123456789,outro",
    ];
    for c in casos {
        let r = redigir(c);
        assert!(vaza(&r).is_empty(), "vazou {:?} em: {c} -> {r}", vaza(&r));
    }
}

#[test]
#[ignore = "defeito: URL com credencial embutida (user:senha@host) não é redigida"]
fn redigir_cobre_url_com_credencial() {
    use tower_panel::redigir::redigir;
    for c in [
        "Error: connect postgres://app:hunter2hunter2@db.interno:5432/x refused",
        "Error: clone https://oauth2:ghp_abcdefghijklmnopqrstuvwxyz0123456789@github.com/o/r.git failed",
        "Error: GET https://user:s3cr3tP4ss@api.exemplo.com/v1 -> 500",
    ] {
        let r = redigir(c);
        assert!(vaza(&r).is_empty(), "vazou {:?} em: {c} -> {r}", vaza(&r));
    }
}

#[test]
#[ignore = "defeito: senha em prosa ('password is X', 'senha X', '-p X') e Basic auth não são redigidos"]
fn redigir_cobre_senha_em_prosa_e_basic() {
    use tower_panel::redigir::redigir;
    for c in ["Error: login failed, password is hunter2hunter2", "Error: mysql -u root -phunter2hunter2 refused", "Error: Authorization: Basic aHVudGVyMmh1bnRlcjI="] {
        let r = redigir(c);
        assert!(!r.contains("hunter2hunter2") && !r.contains("aHVudGVy"), "{c} -> {r}");
    }
}

#[test]
fn primeira_linha_de_erro_e_curta_e_sem_segredo_mesmo_com_linha_gigante() {
    use tower_panel::agentes::reliability::primeira_linha_de_erro;
    let gigante = format!("Error: {} token=ghp_abcdefghijklmnopqrstuvwxyz0123456789", "a".repeat(5000));
    let r = primeira_linha_de_erro(&gigante).unwrap();
    assert!(r.chars().count() <= 300);
    // segredo no limite do corte: nem o começo do token pode sobrar de forma utilizável
    let borda = format!("Error: {}token=ghp_abcdefghijklmnopqrstuvwxyz0123456789", "a".repeat(285));
    let r = primeira_linha_de_erro(&borda).unwrap();
    assert!(!r.contains("ghp_abcdefghijklmnopqr"), "{r}");
    assert!(primeira_linha_de_erro("tudo certo\nerrors=0\n0 errors").is_none());
    assert!(primeira_linha_de_erro("").is_none());
    let r = primeira_linha_de_erro("ok\r\n\r\n  Traceback (most recent call last):\r\nValueError: x").unwrap();
    assert!(r.starts_with("Traceback"), "{r}");
}

#[tokio::test]
async fn segredo_do_log_nao_chega_a_passo_evidencia_achado_nem_tela() {
    let Some(u) = url() else { return };
    let (org, _) = nova(&u, true, true).await;
    let mut cli = direto(&u).await;
    let t = Utc::now();
    let log = "inicio\nError: auth Authorization: Bearer abc.def.ghi-jkl password=hunter2hunter2 token=ghp_abcdefghijklmnopqrstuvwxyz0123456789 AKIAABCDEFGHIJKLMNOP\nfim";
    ingerir(&mut cli, org, json!({"fluxos": [fluxo("seg", "ps")], "execucoes": [exec("seg", "s1", t - Duration::minutes(5), "falha", 1, log)]})).await;
    alertas::avaliar_falhas(&mut cli, Org(org), Utc::now()).await.unwrap();
    processar(&cli, org).await;
    let inc: i64 = cli.query_one("SELECT id FROM incidentes WHERE org_id=$1 AND fluxo='seg'", &[&org]).await.unwrap().get(0);
    let app = router(Estado::com_github(Ok(cfg(&u)), "http://127.0.0.1:1"));
    let (ck, _) = sessao_com_papel(&u, org, "operador").await;
    let mut tudo = String::new();
    for rota in [format!("/incidentes/{inc}"), "/agentes/reliability".into(), "/agentes/devops".into(), "/agentes".into(), "/".into()] {
        tudo.push_str(&chamar(&app, "GET", &rota, None, Some(&ck), None).await.corpo);
    }
    for tabela in ["agente_passos", "agente_evidencias", "agente_achados", "agente_execucoes"] {
        let linhas = cli.query(&format!("SELECT t::text FROM {tabela} t"), &[]).await.unwrap();
        for l in linhas {
            let s: String = l.get(0);
            if tabela == "agente_achados" || tabela == "agente_evidencias" || tabela == "agente_passos" || tabela == "agente_execucoes" {
                assert!(vaza(&s).is_empty(), "{tabela}: vazou {:?}: {s}", vaza(&s));
            }
        }
    }
    assert!(vaza(&tudo).is_empty(), "telas vazaram {:?}", vaza(&tudo));
}

// ---------- mudanças: ingest ----------

fn mud(proj: &str, sha: &str, em: DateTime<Utc>, msg: &str) -> Value {
    json!({"projeto": proj, "sha": sha, "em": iso(em), "mensagem": msg})
}

#[tokio::test]
async fn ingest_de_mudancas_recusa_sha_invalido_mensagem_enorme_futuro_e_excesso() {
    let Some(u) = url() else { return };
    garantir_base(&u).await;
    let org = nova_org(&u, &format!("t12m-{}", sfx())).await;
    let tok = token_org(&u, org, &["ingest"]).await;
    let app = router(Estado::com_github(Ok(cfg(&u)), "http://127.0.0.1:1"));
    let t = Utc::now() - Duration::hours(1);
    for (rotulo, m) in [
        ("sha curto (6)", mud("p", "abc123", t, "x")),
        ("sha longo (41)", mud("p", &"a".repeat(41), t, "x")),
        ("sha não hexa", mud("p", "zzzzzzz", t, "x")),
        ("sha com espaço", mud("p", "abc 123", t, "x")),
        ("sha vazio", mud("p", "", t, "x")),
        ("sha unicode", mud("p", "abc123é", t, "x")),
        ("sha com ponto e vírgula", mud("p", "abc1234';--", t, "x")),
        ("mensagem 121", mud("p", "abc1234", t, &"m".repeat(121))),
        ("mensagem 100 mil", mud("p", "abc1234", t, &"m".repeat(100_000))),
        ("projeto vazio", mud("", "abc1234", t, "x")),
        ("projeto 129", mud(&"p".repeat(129), "abc1234", t, "x")),
        ("futuro", mud("p", "abc1234", Utc::now() + Duration::days(2), "x")),
    ] {
        let r = http_ingest(&app, &tok, json!({"mudancas": [m]})).await;
        assert_eq!(r.status, 400, "{rotulo}: {}", r.corpo);
    }
    // em sem fuso / formato inválido => 4xx, nunca 5xx
    let r = http_ingest(&app, &tok, json!({"mudancas": [{"projeto": "p", "sha": "abc1234", "em": "ontem", "mensagem": "x"}]})).await;
    assert!(r.status == 400 || r.status == 422, "{}", r.status);
    // exatamente no limite passa; 501 não
    let ok: Vec<Value> = (0..500).map(|i| mud("lim", &format!("{i:07x}"), t, "x")).collect();
    let r = http_ingest(&app, &tok, json!({"mudancas": ok})).await;
    assert_eq!(r.status, 200, "{}", r.corpo);
    let demais: Vec<Value> = (0..501).map(|i| mud("lim2", &format!("{i:07x}"), t, "x")).collect();
    let r = http_ingest(&app, &tok, json!({"mudancas": demais})).await;
    assert_eq!(r.status, 400, "{}", r.corpo);
    // o limite soma mudanças com execuções e batimentos
    let metade: Vec<Value> = (0..300).map(|i| mud("lim3", &format!("{i:07x}"), t, "x")).collect();
    let execs: Vec<Value> = (0..201).map(|i| exec("f", &format!("c{i}"), t, "sucesso", 0, "ok")).collect();
    let r = http_ingest(&app, &tok, json!({"fluxos": [fluxo("f", "p")], "execucoes": execs, "mudancas": metade})).await;
    assert_eq!(r.status, 400, "{}", r.corpo);
    let cli = direto(&u).await;
    let n: i64 = cli.query_one("SELECT count(*) FROM mudancas WHERE org_id=$1 AND projeto IN ('lim2','lim3','p')", &[&org]).await.unwrap().get(0);
    assert_eq!(n, 0, "requisição recusada não grava nada (atomicidade)");
    let n: i64 = cli.query_one("SELECT count(*) FROM mudancas WHERE org_id=$1 AND projeto='lim'", &[&org]).await.unwrap().get(0);
    assert_eq!(n, 500);
}

#[tokio::test]
async fn ingest_de_mudancas_aceita_120_multibyte_normaliza_sha_duplicata_e_ignora_autor() {
    let Some(u) = url() else { return };
    garantir_base(&u).await;
    let org = nova_org(&u, &format!("t12n-{}", sfx())).await;
    let tok = token_org(&u, org, &["ingest"]).await;
    let app = router(Estado::com_github(Ok(cfg(&u)), "http://127.0.0.1:1"));
    let t = Utc::now() - Duration::hours(1);
    let msg120 = "é".repeat(120);
    let corpo = json!({"mudancas": [
        {"projeto": "p", "sha": "ABC1234DEF5678", "em": iso(t), "mensagem": msg120, "autor": "Fulana Secreta", "email": "fulana@exemplo.com", "author": {"email": "x@y.z"}},
        {"projeto": "p", "sha": "abc1234", "em": iso(t), "mensagem": "duplicada no mesmo POST"},
        {"projeto": "p", "sha": "0123456789abcdef0123456789abcdef01234567", "em": iso(t), "mensagem": "sha de 40"}]});
    let r = http_ingest(&app, &tok, corpo.clone()).await;
    assert_eq!(r.status, 200, "{}", r.corpo);
    let r2 = http_ingest(&app, &tok, corpo).await;
    assert_eq!(r2.status, 200, "{}", r2.corpo);
    let cli = direto(&u).await;
    let rows = cli.query("SELECT sha, mensagem FROM mudancas WHERE org_id=$1 ORDER BY sha", &[&org]).await.unwrap();
    let shas: Vec<String> = rows.iter().map(|r| r.get(0)).collect();
    assert_eq!(shas, vec!["0123456", "abc1234"], "sha minúsculo de 7, duplicata não duplica");
    let colunas: Vec<String> = cli.query("SELECT column_name FROM information_schema.columns WHERE table_name='mudancas'", &[]).await.unwrap().iter().map(|r| r.get(0)).collect();
    assert!(!colunas.iter().any(|c| c.contains("autor") || c.contains("email") || c.contains("author")), "{colunas:?}");
    let dump: Vec<String> = cli.query("SELECT m::text FROM mudancas m WHERE org_id=$1", &[&org]).await.unwrap().iter().map(|r| r.get(0)).collect();
    assert!(dump.iter().all(|s| !s.contains("Fulana") && !s.contains("exemplo.com")), "{dump:?}");
    // NUL na mensagem não derruba o ingest
    let r = http_ingest(&app, &tok, json!({"mudancas": [mud("p", "dead000", t, "com\u{0}nul")]})).await;
    assert_eq!(r.status, 200, "{}", r.corpo);
}

#[tokio::test]
#[ignore = "defeito: o servidor não redige segredo na mensagem de commit (só o agente local redige); cliente antigo ou token vazado grava segredo e a tela do DevOps mostra"]
async fn servidor_redige_segredo_na_mensagem_de_commit_que_chega() {
    let Some(u) = url() else { return };
    let (org, _) = nova(&u, true, false).await;
    let tok = token_org(&u, org, &["ingest"]).await;
    let app = router(Estado::com_github(Ok(cfg(&u)), "http://127.0.0.1:1"));
    let t = Utc::now() - Duration::hours(2);
    let r = http_ingest(&app, &tok, json!({"fluxos": [fluxo("m", "pm")], "mudancas": [mud("pm", "abc1234", t, "fix token=ghp_abcdefghijklmnopqrstuvwxyz0123456789 Bearer abc.def.ghi-jkl")]})).await;
    assert_eq!(r.status, 200);
    let cli = direto(&u).await;
    let m: String = cli.query_one("SELECT mensagem FROM mudancas WHERE org_id=$1", &[&org]).await.unwrap().get(0);
    assert!(vaza(&m).is_empty(), "{m}");
}

// ---------- organização ----------

#[tokio::test]
async fn mudancas_e_achados_da_org_a_nao_aparecem_na_org_b() {
    let Some(u) = url() else { return };
    let (a, _) = nova(&u, true, true).await;
    let (b, _) = nova(&u, true, true).await;
    let mut cli = direto(&u).await;
    let t = Utc::now();
    let proj = format!("compartilhado-{}", sfx());
    // mesmo nome de projeto e mesmo fluxo nas duas; só A tem a mudança
    for (o, log) in [(a, "Error: so-da-org-a-xyz"), (b, "Error: so-da-org-b-xyz")] {
        ingerir(&mut cli, o, json!({"fluxos": [fluxo("job", &proj)], "execucoes": [exec("job", "f1", t - Duration::minutes(10), "falha", 1, log)]})).await;
        alertas::avaliar_falhas(&mut cli, Org(o), Utc::now()).await.unwrap();
    }
    ingerir(&mut cli, a, json!({"mudancas": [mud(&proj, "aaaaaaa", t - Duration::hours(1), "commit-secreto-da-org-a")]})).await;
    for o in [a, b] {
        processar(&cli, o).await;
    }
    let app = router(Estado::com_github(Ok(cfg(&u)), "http://127.0.0.1:1"));
    let (ca, _) = sessao_com_papel(&u, a, "operador").await;
    let (cb, _) = sessao_com_papel(&u, b, "operador").await;
    let ia: i64 = cli.query_one("SELECT id FROM incidentes WHERE org_id=$1 AND fluxo='job'", &[&a]).await.unwrap().get(0);
    let ib: i64 = cli.query_one("SELECT id FROM incidentes WHERE org_id=$1 AND fluxo='job'", &[&b]).await.unwrap().get(0);
    let xb = ag::do_incidente_de(&cli, Org(b), "devops", ib).await.unwrap().unwrap();
    assert!(xb.passos[1].resultado.as_deref().unwrap().starts_with("nenhuma mudança"), "{:?}", xb.passos[1].resultado);
    assert!(xb.evidencias.iter().all(|e| !e.descricao.contains("org-a")));
    let xa = ag::do_incidente_de(&cli, Org(a), "devops", ia).await.unwrap().unwrap();
    assert!(xa.evidencias.iter().any(|e| e.descricao.contains("commit-secreto-da-org-a")));
    // B tenta abrir o incidente de A e vê as telas: nada de A
    let r = chamar(&app, "GET", &format!("/incidentes/{ia}"), None, Some(&cb), None).await;
    assert_eq!(r.status, 404, "incidente de outra org");
    for rota in ["/agentes", "/agentes/reliability", "/agentes/devops", "/", "/incidentes"] {
        let r = chamar(&app, "GET", rota, None, Some(&cb), None).await;
        assert!(!r.corpo.contains("commit-secreto-da-org-a"), "{rota}");
    }
    let rb = chamar(&app, "GET", &format!("/incidentes/{ib}"), None, Some(&cb), None).await;
    assert!(!rb.corpo.contains("commit-secreto-da-org-a") && rb.status == 200);
    let ra = chamar(&app, "GET", &format!("/incidentes/{ia}"), None, Some(&ca), None).await;
    assert!(ra.corpo.contains("commit-secreto-da-org-a"));
    // B não pausa execução de A
    let exa = xa.id;
    let r = painel_post(&app, &format!("/agentes/devops/execucoes/{exa}/pausar"), &cb, None).await;
    let est: String = cli.query_one("SELECT estado FROM agente_execucoes WHERE id=$1", &[&exa]).await.unwrap().get(0);
    assert_ne!(est, "pausada", "status {}", r.status);
    // contagens de achados por org
    let ca_ = ag::contagem_achados(&cli, Org(a)).await.unwrap();
    let cb_ = ag::contagem_achados(&cli, Org(b)).await.unwrap();
    assert!(ca_.values().flatten().sum::<i64>() > 0 && cb_.values().flatten().sum::<i64>() > 0);
    assert!(ag::achados_abertos(&cli, Org(b), None).await.unwrap().iter().all(|x| !x.detalhe.contains("org-a")));
}

// ---------- agente desligado, execução travada, migração ----------

#[tokio::test]
async fn agente_desligado_nao_cria_execucao_e_so_reliability_e_devops_ligam() {
    let Some(u) = url() else { return };
    let (org, uid) = nova(&u, false, true).await; // só Reliability
    let mut cli = direto(&u).await;
    let t = Utc::now();
    ingerir(&mut cli, org, json!({"fluxos": [fluxo("des", "p")], "execucoes": [exec("des", "d1", t - Duration::minutes(5), "falha", 1, "Error")]})).await;
    alertas::avaliar_falhas(&mut cli, Org(org), Utc::now()).await.unwrap();
    processar(&cli, org).await;
    let por: Vec<(String, i64)> = cli.query("SELECT agente, count(*) FROM agente_execucoes WHERE org_id=$1 GROUP BY 1", &[&org]).await.unwrap().iter().map(|r| (r.get(0), r.get(1))).collect();
    assert_eq!(por, vec![("reliability".to_string(), 1)], "devops desligado não cria execução nem diário: {por:?}");
    let achados_devops: i64 = cli.query_one("SELECT count(*) FROM agente_achados WHERE org_id=$1 AND agente='devops'", &[&org]).await.unwrap().get(0);
    assert_eq!(achados_devops, 0);
    // ligar agente planejado é recusado no código e no banco
    for s in ["operations", "security", "finops", "inexistente", "reliability'; --"] {
        assert!(!ag::definir_ligado(&cli, Org(org), s, true, uid).await.unwrap(), "{s}");
    }
    let r = cli.execute("UPDATE agentes SET ligado = true WHERE org_id=$1 AND slug='finops'", &[&org]).await;
    assert!(r.is_err(), "constraint do banco deve recusar");
    // a org axapps ligada pela migração não é afetada em outra org
    let outra = nova_org(&u, &format!("t12o-{}", sfx())).await;
    cli.execute("SELECT agentes_semear($1)", &[&outra]).await.unwrap();
    let lig: i64 = cli.query_one("SELECT count(*) FROM agentes WHERE org_id=$1 AND ligado", &[&outra]).await.unwrap().get(0);
    assert_eq!(lig, 0, "org nova nasce com tudo desligado");
    // tudo desligado: nenhuma execução
    ag::definir_ligado(&cli, Org(org), "reliability", false, uid).await.unwrap();
    let (org2, _) = nova(&u, false, false).await;
    ingerir(&mut cli, org2, json!({"fluxos": [fluxo("des", "p")], "execucoes": [exec("des", "d1", t - Duration::minutes(5), "falha", 1, "Error")]})).await;
    alertas::avaliar_falhas(&mut cli, Org(org2), Utc::now()).await.unwrap();
    processar(&cli, org2).await;
    let n: i64 = cli.query_one("SELECT count(*) FROM agente_execucoes WHERE org_id=$1", &[&org2]).await.unwrap().get(0);
    assert_eq!(n, 0);
}

#[tokio::test]
async fn execucao_nao_fica_executando_para_sempre_nos_casos_de_borda_do_motor() {
    let Some(u) = url() else { return };
    let (org, _) = nova(&u, false, true).await;
    let mut cli = direto(&u).await;
    let t = Utc::now();
    ingerir(&mut cli, org, json!({"fluxos": [fluxo("tr1", "p"), fluxo("tr2", "p"), fluxo("tr3", "p")], "execucoes": [
        exec("tr1", "a", t - Duration::minutes(9), "falha", 1, "Error"), exec("tr2", "b", t - Duration::minutes(8), "falha", 1, "Error"),
        exec("tr3", "c", t - Duration::minutes(7), "falha", 1, "Error")]})).await;
    alertas::avaliar_falhas(&mut cli, Org(org), Utc::now()).await.unwrap();
    let gh = Cliente::com_base("http://127.0.0.1:1");
    let d = Deps { chave: None, github: &gh };
    ag::processar_org_com_teto(&cli, Org(org), &d, Utc::now(), std::time::Duration::ZERO, std::time::Instant::now()).await.unwrap();
    // (1) passo travado em 'executando' de um processo morto é refeito
    let ids: Vec<(i64, String)> = cli.query("SELECT x.id, i.fluxo FROM agente_execucoes x JOIN incidentes i ON i.id = x.alvo_id WHERE x.org_id=$1 ORDER BY x.id", &[&org]).await.unwrap().iter().map(|r| (r.get(0), r.get(1))).collect();
    assert_eq!(ids.len(), 3);
    cli.execute("UPDATE agente_passos SET estado='executando' WHERE execucao_id=$1 AND ordem=1", &[&ids[0].0]).await.unwrap();
    // (2) incidente sumiu (retenção/limpeza) no meio: termina como falhou, não trava
    cli.execute("DELETE FROM incidentes WHERE org_id=$1 AND fluxo=$2", &[&org, &ids[1].1]).await.unwrap();
    // (3) fluxo apagado
    cli.execute("DELETE FROM fluxos WHERE org_id=$1 AND slug=$2", &[&org, &ids[2].1]).await.unwrap();
    for _ in 0..3 {
        processar(&cli, org).await;
    }
    for (id, f) in &ids {
        let (est, term): (String, Option<DateTime<Utc>>) = {
            let r = cli.query_one("SELECT estado, terminada_em FROM agente_execucoes WHERE id=$1", &[id]).await.unwrap();
            (r.get(0), r.get(1))
        };
        assert_ne!(est, "executando", "{f} ficou executando");
        assert!(term.is_some(), "{f} sem terminada_em ({est})");
    }
}

#[tokio::test]
#[ignore = "nota: desligar o agente deixa as execuções em andamento em 'executando' para sempre (nada as pausa nem conclui)"]
async fn desligar_o_agente_no_meio_nao_deixa_execucao_presa() {
    let Some(u) = url() else { return };
    let (org, uid) = nova(&u, false, true).await;
    let mut cli = direto(&u).await;
    ingerir(&mut cli, org, json!({"fluxos": [fluxo("off", "p")], "execucoes": [exec("off", "o", Utc::now() - Duration::minutes(5), "falha", 1, "Error")]})).await;
    alertas::avaliar_falhas(&mut cli, Org(org), Utc::now()).await.unwrap();
    let gh = Cliente::com_base("http://127.0.0.1:1");
    let d = Deps { chave: None, github: &gh };
    ag::processar_org_com_teto(&cli, Org(org), &d, Utc::now(), std::time::Duration::ZERO, std::time::Instant::now()).await.unwrap();
    ag::definir_ligado(&cli, Org(org), "reliability", false, uid).await.unwrap();
    processar(&cli, org).await;
    let est: String = cli.query_one("SELECT estado FROM agente_execucoes WHERE org_id=$1", &[&org]).await.unwrap().get(0);
    assert_ne!(est, "executando", "execução presa depois de desligar");
}

#[tokio::test]
async fn migracao_0008_pode_rodar_duas_vezes_sem_perder_dado() {
    let Some(u) = url() else { return };
    let (org, _) = nova(&u, true, true).await;
    let mut cli = direto(&u).await;
    ingerir(&mut cli, org, json!({"mudancas": [mud("mig", "abc1234", Utc::now() - Duration::hours(1), "x")]})).await;
    let nov = ag::NovoAchado { gravidade: "info", titulo: "t".into(), detalhe: "d".into(), fluxo: None, chave: "k-mig".into() };
    assert!(ag::registrar_achado(&cli, Org(org), "devops", None, &nov, Utc::now()).await.unwrap());
    let sql = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/migrations/0008_achados.sql")).unwrap();
    cli.batch_execute(&sql).await.expect("2ª execução da 0008");
    cli.batch_execute(&sql).await.expect("3ª execução da 0008");
    let n: i64 = cli.query_one("SELECT count(*) FROM mudancas WHERE org_id=$1", &[&org]).await.unwrap().get(0);
    assert_eq!(n, 1);
    let n: i64 = cli.query_one("SELECT count(*) FROM agente_achados WHERE org_id=$1", &[&org]).await.unwrap().get(0);
    assert_eq!(n, 1);
    // a constraint continua recusando o que deve e aceitando o que deve
    assert!(cli.execute("UPDATE agentes SET ligado=true WHERE org_id=$1 AND slug='security'", &[&org]).await.is_err());
    assert!(cli.execute("UPDATE agentes SET ligado=true WHERE org_id=$1 AND slug='devops'", &[&org]).await.is_ok());
    let n: i64 = cli.query_one("SELECT count(*) FROM pg_constraint WHERE conrelid='agentes'::regclass AND contype='c' AND pg_get_constraintdef(oid) LIKE '%ligado = false%'", &[]).await.unwrap().get(0);
    assert_eq!(n, 1, "uma única constraint de ligável");
    // índice parcial de achado aberto único e achado repetido não duplica
    let r = cli.execute("INSERT INTO agente_achados (org_id, agente, gravidade, titulo, chave) VALUES ($1,'devops','info','t','k-mig')", &[&org]).await;
    assert!(r.is_err());
    // gravidade fora do enum
    assert!(cli.execute("INSERT INTO agente_achados (org_id, agente, gravidade, titulo, chave) VALUES ($1,'devops','critica','t','k2')", &[&org]).await.is_err());
}

#[tokio::test]
#[ignore = "nota: re-executar a 0008 religa Reliability/DevOps da org axapps mesmo se o dono os desligou (só o schema_migrations impede)"]
async fn reexecutar_a_0008_nao_religa_o_que_o_dono_desligou() {
    let Some(u) = url() else { return };
    garantir_base(&u).await;
    let cli = direto(&u).await;
    cli.execute("UPDATE agentes SET ligado=false WHERE slug='devops' AND org_id=(SELECT id FROM organizacoes WHERE slug='axapps')", &[]).await.unwrap();
    let sql = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/migrations/0008_achados.sql")).unwrap();
    cli.batch_execute(&sql).await.unwrap();
    let l: bool = cli.query_one("SELECT ligado FROM agentes WHERE slug='devops' AND org_id=(SELECT id FROM organizacoes WHERE slug='axapps')", &[]).await.unwrap().get(0);
    assert!(!l);
}

// ---------- campo que morre entre camadas (agente -> ingest -> banco -> tela) ----------

#[tokio::test]
async fn mudanca_no_formato_do_agente_local_chega_ate_a_tela_do_devops() {
    let Some(u) = url() else { return };
    let (org, _) = nova(&u, true, true).await;
    let tok = token_org(&u, org, &["ingest"]).await;
    let app = router(Estado::com_github(Ok(cfg(&u)), "http://127.0.0.1:1"));
    let agora = Utc::now();
    // exatamente o formato que `tower-agent` serializa: sha 7, `em` RFC 3339 com fuso -03:00, mensagem curta
    let em_local = (agora - Duration::hours(2)).with_timezone(&chrono::FixedOffset::west_opt(3 * 3600).unwrap()).to_rfc3339();
    assert!(em_local.ends_with("-03:00"));
    let r = http_ingest(&app, &tok, json!({"fluxos": [fluxo("ponta", "pponta")], "execucoes": [exec("ponta", "x1", agora - Duration::minutes(5), "falha", 3, "x\nError: boom")],
        "batimentos": [], "mudancas": [{"projeto": "pponta", "sha": "c0ffee1", "em": em_local, "mensagem": "troca o cliente http"}]})).await;
    assert_eq!(r.status, 200, "{}", r.corpo);
    let v: Value = serde_json::from_str(&r.corpo).unwrap();
    assert_eq!(v["mudancas"], 1, "resposta do ingest conta as mudanças: {}", r.corpo);
    let cli = direto(&u).await;
    let em_db: DateTime<Utc> = cli.query_one("SELECT em FROM mudancas WHERE org_id=$1", &[&org]).await.unwrap().get(0);
    assert_eq!(em_db.timestamp(), (agora - Duration::hours(2)).timestamp(), "fuso respeitado");
    let mut c2 = direto(&u).await;
    alertas::avaliar_falhas(&mut c2, Org(org), Utc::now()).await.unwrap();
    processar(&cli, org).await;
    let (ck, _) = sessao_com_papel(&u, org, "operador").await;
    let inc: i64 = cli.query_one("SELECT id FROM incidentes WHERE org_id=$1 AND fluxo='ponta'", &[&org]).await.unwrap().get(0);
    let pg = chamar(&app, "GET", &format!("/incidentes/{inc}"), None, Some(&ck), None).await;
    for esperado in ["c0ffee1", "troca o cliente http", "Error: boom"] {
        assert!(pg.corpo.contains(esperado), "a tela do incidente perdeu {esperado:?}");
    }
    let pd = chamar(&app, "GET", "/agentes/devops", None, Some(&ck), None).await;
    assert!(pd.corpo.contains("pponta"), "painel do DevOps perdeu o projeto");
    // Mesma entrega SEM a mudança: a hipótese não pode aparecer (prova que o teste não passa por acaso)
    let (org2, _) = nova(&u, true, true).await;
    let tok2 = token_org(&u, org2, &["ingest"]).await;
    http_ingest(&app, &tok2, json!({"fluxos": [fluxo("ponta", "pponta")], "execucoes": [exec("ponta", "x1", agora - Duration::minutes(5), "falha", 3, "x\nError: boom")]})).await;
    alertas::avaliar_falhas(&mut c2, Org(org2), Utc::now()).await.unwrap();
    processar(&cli, org2).await;
    let (ck2, _) = sessao_com_papel(&u, org2, "operador").await;
    let inc2: i64 = cli.query_one("SELECT id FROM incidentes WHERE org_id=$1 AND fluxo='ponta'", &[&org2]).await.unwrap().get(0);
    let pg2 = chamar(&app, "GET", &format!("/incidentes/{inc2}"), None, Some(&ck2), None).await;
    assert!(!pg2.corpo.contains("c0ffee1") && !pg2.corpo.contains("troca o cliente"));
}

#[tokio::test]
async fn mudanca_fora_da_janela_ou_depois_da_falha_nao_vira_hipotese() {
    let Some(u) = url() else { return };
    let (org, _) = nova(&u, true, true).await;
    let mut cli = direto(&u).await;
    let t = Utc::now();
    ingerir(&mut cli, org, json!({"fluxos": [fluxo("jan", "pj")], "execucoes": [exec("jan", "j1", t - Duration::hours(2), "falha", 1, "Error: z")], "mudancas": [
        mud("pj", "1111111", t - Duration::hours(30), "antiga demais"), mud("pj", "2222222", t - Duration::hours(1), "depois da falha")]})).await;
    alertas::avaliar_falhas(&mut cli, Org(org), Utc::now()).await.unwrap();
    processar(&cli, org).await;
    let inc: i64 = cli.query_one("SELECT id FROM incidentes WHERE org_id=$1", &[&org]).await.unwrap().get(0);
    for ag_ in ["reliability", "devops"] {
        let x = ag::do_incidente_de(&cli, Org(org), ag_, inc).await.unwrap().unwrap();
        let txt = format!("{:?} {:?}", x.passos.iter().map(|p| &p.resultado).collect::<Vec<_>>(), x.evidencias.iter().map(|e| &e.descricao).collect::<Vec<_>>());
        assert!(!txt.contains("1111111") && !txt.contains("2222222"), "{ag_}: {txt}");
        assert!(!txt.to_lowercase().contains("causa:") || txt.contains("não é a causa") || txt.contains("não está comprovada"), "{ag_}");
    }
}

#[tokio::test]
async fn atrasado_sem_agenda_ou_sem_fluxo_cadastrado_nao_quebra_nem_trava() {
    let Some(u) = url() else { return };
    let (org, _) = nova(&u, true, true).await;
    let cli = direto(&u).await;
    cli.execute("INSERT INTO fluxos (org_id, slug, nome, agenda, projeto) VALUES ($1,'sem-agenda','x','','')", &[&org]).await.unwrap();
    for f in ["sem-agenda", "fantasma"] {
        cli.execute("INSERT INTO incidentes (org_id, fluxo, tipo, aberto_em) VALUES ($1,$2,'atrasado', now() - interval '1 hour')", &[&org, &f]).await.unwrap();
    }
    for _ in 0..3 {
        processar(&cli, org).await;
    }
    let abertas: i64 = cli.query_one("SELECT count(*) FROM agente_execucoes WHERE org_id=$1 AND estado='executando'", &[&org]).await.unwrap().get(0);
    assert_eq!(abertas, 0, "nada fica executando");
    let n: i64 = cli.query_one("SELECT count(*) FROM agente_execucoes WHERE org_id=$1", &[&org]).await.unwrap().get(0);
    assert_eq!(n, 4, "2 incidentes x 2 agentes");
}
