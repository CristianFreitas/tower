//! Exige Postgres: DATABASE_URL_TEST (ex.: postgres://postgres:torre@127.0.0.1:55432/postgres?sslmode=disable).
mod comum;
use comum::*;
use serde_json::{Value, json};

const JSON: &str = "application/json";

fn url() -> Option<String> {
    let u = std::env::var("DATABASE_URL_TEST").ok();
    if u.is_none() {
        eprintln!("DATABASE_URL_TEST ausente: teste pulado");
    }
    u
}

async fn direto(url: &str) -> tokio_postgres::Client {
    let (c, con) = tokio_postgres::connect(url, tokio_postgres::NoTls).await.expect("conexão de teste");
    tokio::spawn(con);
    c
}

fn sufixo() -> String {
    format!("{}{}", std::process::id(), chrono::Utc::now().timestamp_micros())
}

fn fluxo_json(slug: &str) -> Value {
    json!({ "slug": slug, "nome": "Fluxo de teste", "projeto": "teste", "agenda": "0 9 * * *", "comando": "echo", "log_glob": "/tmp/*.log" })
}

async fn ingest(app: &axum::Router, corpo: Value) -> Resp {
    chamar(app, "POST", "/api/ingest", Some(TOKEN), None, Some((JSON, &corpo.to_string()))).await
}

fn exec_json(chave: &str, slug: &str, status: &str, fim: Value) -> Value {
    json!({ "chave": chave, "fluxo": slug, "inicio": "2026-11-30T09:00:07-03:00", "fim": fim, "status": status,
            "codigo_saida": if status == "rodando" { Value::Null } else { json!(0) }, "log_final": "linha <b>1</b>", "arquivo": "/tmp/a.log" })
}

#[tokio::test]
async fn ingest_idempotente_e_rodando_vira_sucesso() {
    let Some(u) = url() else { return };
    let (app, db, s) = (app(&u), direto(&u).await, sufixo());
    let slug = format!("idem-{s}");
    let chave = format!("chave-{s}");
    let corpo = json!({ "fluxos": [fluxo_json(&slug)], "execucoes": [exec_json(&chave, &slug, "rodando", Value::Null)], "batimentos": [] });
    let r = ingest(&app, corpo.clone()).await;
    assert_eq!(r.status, 200, "{}", r.corpo);
    let v: Value = serde_json::from_str(&r.corpo).unwrap();
    assert_eq!(v, json!({ "fluxos": 1, "execucoes": 1, "batimentos": 0 }));
    assert_eq!(ingest(&app, corpo).await.status, 200);
    let n: i64 = db.query_one("SELECT count(*) FROM execucoes WHERE chave=$1", &[&chave]).await.unwrap().get(0);
    assert_eq!(n, 1);

    let fim = ingest(&app, json!({ "execucoes": [exec_json(&chave, &slug, "sucesso", json!("2026-11-30T09:12:40-03:00"))] })).await;
    assert_eq!(fim.status, 200, "{}", fim.corpo);
    let r = db.query_one("SELECT status, fim IS NOT NULL, count(*) OVER () FROM execucoes WHERE chave=$1", &[&chave]).await.unwrap();
    assert_eq!(r.get::<_, String>(0), "sucesso");
    assert!(r.get::<_, bool>(1));
    assert_eq!(r.get::<_, i64>(2), 1);
}

#[tokio::test]
async fn ingest_invalido_400() {
    let Some(u) = url() else { return };
    let (app, s) = (app(&u), sufixo());
    let r = ingest(&app, json!({ "execucoes": [exec_json("c", &format!("nao-existe-{s}"), "sucesso", Value::Null)] })).await;
    assert_eq!(r.status, 400);
    let slug = format!("inv-{s}");
    let r = ingest(&app, json!({ "fluxos": [fluxo_json(&slug)], "execucoes": [exec_json("c", &slug, "quebrado", Value::Null)] })).await;
    assert_eq!(r.status, 400);
}

#[tokio::test]
async fn upsert_de_fluxo_preserva_pausado_e_notas() {
    let Some(u) = url() else { return };
    let (app, db, s) = (app(&u), direto(&u).await, sufixo());
    let slug = format!("pres-{s}");
    assert_eq!(ingest(&app, json!({ "fluxos": [fluxo_json(&slug)] })).await.status, 200);
    let ck = cookie_valido();
    let f = |p: &str| format!("/fluxos/{slug}/{p}");
    assert_eq!(chamar(&app, "POST", &f("pausar"), None, Some(&ck), None).await.status, 303);
    let r = chamar(&app, "POST", &f("notas"), None, Some(&ck), Some(("application/x-www-form-urlencoded", "notas=minha+nota"))).await;
    assert_eq!(r.status, 303);
    let mut novo = fluxo_json(&slug);
    novo["nome"] = json!("Nome novo");
    assert_eq!(ingest(&app, json!({ "fluxos": [novo] })).await.status, 200);
    let r = db.query_one("SELECT nome, pausado, notas FROM fluxos WHERE slug=$1", &[&slug]).await.unwrap();
    assert_eq!(r.get::<_, String>(0), "Nome novo");
    assert!(r.get::<_, bool>(1));
    assert_eq!(r.get::<_, String>(2), "minha nota");
}

#[tokio::test]
async fn estado_comandos_e_confirmacao() {
    let Some(u) = url() else { return };
    let (app, db, s) = (app(&u), direto(&u).await, sufixo());
    let slug = format!("cmd-{s}");
    ingest(&app, json!({ "fluxos": [fluxo_json(&slug)], "batimentos": [{ "fluxo": slug, "visto_em": "2026-11-30T10:05:00-03:00" }] })).await;
    let ck = cookie_valido();
    chamar(&app, "POST", &format!("/fluxos/{slug}/pausar"), None, Some(&ck), None).await;
    let r1 = chamar(&app, "POST", &format!("/fluxos/{slug}/rodar"), None, Some(&ck), None).await;
    assert!(r1.location.unwrap().contains("rodar_ok"));
    let r2 = chamar(&app, "POST", &format!("/fluxos/{slug}/rodar"), None, Some(&ck), None).await;
    assert!(r2.location.unwrap().contains("rodar_ja"), "segundo comando deve ser recusado");
    let n: i64 = db.query_one("SELECT count(*) FROM comandos WHERE fluxo=$1", &[&slug]).await.unwrap().get(0);
    assert_eq!(n, 1);
    let bat: bool = db.query_one("SELECT ultimo_batimento IS NOT NULL FROM fluxos WHERE slug=$1", &[&slug]).await.unwrap().get(0);
    assert!(bat);

    let r = chamar(&app, "GET", "/api/agente/estado", Some(TOKEN), None, None).await;
    assert_eq!(r.status, 200);
    let v: Value = serde_json::from_str(&r.corpo).unwrap();
    assert!(v["pausados"].as_array().unwrap().contains(&json!(slug)));
    let cmd = v["comandos"].as_array().unwrap().iter().find(|c| c["fluxo"] == json!(slug)).expect("comando pendente");
    assert_eq!(cmd["acao"], "rodar_agora");
    let id = cmd["id"].as_i64().unwrap();

    let ok = chamar(&app, "POST", &format!("/api/agente/comandos/{id}/confirmar"), Some(TOKEN), None, Some((JSON, r#"{"ok":true,"detalhe":"pid 1234"}"#))).await;
    assert_eq!(ok.status, 200);
    assert_eq!(serde_json::from_str::<Value>(&ok.corpo).unwrap(), json!({ "id": id }));
    let r = db.query_one("SELECT entregue_em IS NOT NULL, ok, detalhe FROM comandos WHERE id=$1", &[&id]).await.unwrap();
    assert!(r.get::<_, bool>(0));
    assert_eq!(r.get::<_, Option<bool>>(1), Some(true));
    assert_eq!(r.get::<_, Option<String>>(2).as_deref(), Some("pid 1234"));

    let v: Value = serde_json::from_str(&chamar(&app, "GET", "/api/agente/estado", Some(TOKEN), None, None).await.corpo).unwrap();
    assert!(!v["comandos"].as_array().unwrap().iter().any(|c| c["id"].as_i64() == Some(id)));
    // Depois de entregue, um novo "rodar agora" é aceito de novo.
    let r3 = chamar(&app, "POST", &format!("/fluxos/{slug}/rodar"), None, Some(&ck), None).await;
    assert!(r3.location.unwrap().contains("rodar_ok"));
}

#[tokio::test]
async fn confirmar_id_inexistente_404() {
    let Some(u) = url() else { return };
    let r = chamar(&app(&u), "POST", "/api/agente/comandos/999999999/confirmar", Some(TOKEN), None, Some((JSON, r#"{"ok":true}"#))).await;
    assert_eq!(r.status, 404);
}

#[tokio::test]
async fn paginas_autenticadas_respondem_200_e_escapam_log() {
    let Some(u) = url() else { return };
    let (app, db, s) = (app(&u), direto(&u).await, sufixo());
    let slug = format!("tela-{s}");
    ingest(&app, json!({ "fluxos": [fluxo_json(&slug)], "execucoes": [exec_json(&format!("k{s}"), &slug, "falha", json!("2026-11-30T09:01:00-03:00"))] })).await;
    let id: i64 = db.query_one("SELECT id FROM execucoes WHERE chave=$1", &[&format!("k{s}")]).await.unwrap().get(0);
    let ck = cookie_valido();
    for uri in ["/".to_string(), format!("/fluxos/{slug}"), format!("/execucoes/{id}"), "/analises".into(), "/comandos".into()] {
        let r = chamar(&app, "GET", &uri, None, Some(&ck), None).await;
        assert_eq!(r.status, 200, "{uri}");
    }
    let r = chamar(&app, "GET", &format!("/execucoes/{id}"), None, Some(&ck), None).await;
    assert!(r.corpo.contains("linha &lt;b&gt;1&lt;/b&gt;"));
    assert_eq!(chamar(&app, "GET", "/execucoes/999999999", None, Some(&ck), None).await.status, 404);
    assert_eq!(chamar(&app, "GET", "/fluxos/nao-existe", None, Some(&ck), None).await.status, 404);
}
