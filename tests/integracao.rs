//! Exige Postgres: DATABASE_URL_TEST (ex.: postgres://postgres:torre@127.0.0.1:55432/postgres?sslmode=disable).
mod comum;
use comum::*;
use serde_json::{Value, json};

type DateTimeAny = chrono::DateTime<chrono::Utc>;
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
    assert_eq!(v, json!({ "fluxos": 1, "execucoes": 1, "batimentos": 0, "ignoradas": 0 }));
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
async fn ingest_status_invalido_400_e_fluxo_desconhecido_ignorado() {
    let Some(u) = url() else { return };
    let (app, s) = (app(&u), sufixo());
    let slug = format!("inv-{s}");
    let r = ingest(&app, json!({ "fluxos": [fluxo_json(&slug)], "execucoes": [exec_json("c", &slug, "quebrado", Value::Null)] })).await;
    assert_eq!(r.status, 400);
    // Fluxo desconhecido não derruba o lote: a execução válida do mesmo lote é gravada.
    let corpo = json!({ "fluxos": [fluxo_json(&slug)], "execucoes": [
        exec_json(&format!("orf-{s}"), &format!("nao-existe-{s}"), "sucesso", Value::Null),
        exec_json(&format!("ok-{s}"), &slug, "sucesso", json!("2026-11-30T09:12:40-03:00")) ] });
    let r = ingest(&app, corpo).await;
    assert_eq!(r.status, 200, "{}", r.corpo);
    let v: Value = serde_json::from_str(&r.corpo).unwrap();
    assert_eq!((v["execucoes"].as_i64(), v["ignoradas"].as_i64()), (Some(1), Some(1)));
}

#[tokio::test]
async fn ingest_remove_nul_e_aceita_codigo_grande() {
    let Some(u) = url() else { return };
    let (app, db, s) = (app(&u), direto(&u).await, sufixo());
    let slug = format!("nul-{s}");
    let mut x = exec_json(&format!("n-{s}"), &slug, "falha", json!("2026-11-30T09:12:40-03:00"));
    x["log_final"] = json!("a\u{0}b");
    x["codigo_saida"] = json!(4_000_000_000_i64);
    let r = ingest(&app, json!({ "fluxos": [fluxo_json(&slug)], "execucoes": [x] })).await;
    assert_eq!(r.status, 200, "{}", r.corpo);
    let r = db.query_one("SELECT log_final, codigo_saida FROM execucoes WHERE chave=$1", &[&format!("n-{s}")]).await.unwrap();
    assert_eq!(r.get::<_, String>(0), "ab");
    assert_eq!(r.get::<_, i32>(1), i32::MAX);
}

#[tokio::test]
async fn lote_com_chaves_repetidas_nao_quebra() {
    let Some(u) = url() else { return };
    let (app, db, s) = (app(&u), direto(&u).await, sufixo());
    let slug = format!("dup-{s}");
    let k = format!("d-{s}");
    let corpo = json!({ "fluxos": [fluxo_json(&slug), fluxo_json(&slug)], "execucoes": [
        exec_json(&k, &slug, "rodando", Value::Null), exec_json(&k, &slug, "sucesso", json!("2026-11-30T09:12:40-03:00")) ] });
    assert_eq!(ingest(&app, corpo).await.status, 200);
    let st: String = db.query_one("SELECT status FROM execucoes WHERE chave=$1", &[&k]).await.unwrap().get(0);
    assert_eq!(st, "sucesso");
}

#[tokio::test]
async fn upsert_de_fluxo_preserva_pausado_e_notas() {
    let Some(u) = url() else { return };
    let (app, db, s) = (app(&u), direto(&u).await, sufixo());
    let slug = format!("pres-{s}");
    assert_eq!(ingest(&app, json!({ "fluxos": [fluxo_json(&slug)] })).await.status, 200);
    let ck = cookie_valido();
    let f = |p: &str| format!("/fluxos/{slug}/{p}");
    assert_eq!(chamar(&app, "POST", &f("pausar"), None, Some(&ck), Some(("application/x-www-form-urlencoded", "pausado=true"))).await.status, 303);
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
    let pz = |v: &str| format!("pausado={v}");
    chamar(&app, "POST", &format!("/fluxos/{slug}/pausar"), None, Some(&ck), Some(("application/x-www-form-urlencoded", &pz("true")))).await;
    // Enviar o mesmo alvo duas vezes não desfaz a pausa (não alterna).
    chamar(&app, "POST", &format!("/fluxos/{slug}/pausar"), None, Some(&ck), Some(("application/x-www-form-urlencoded", &pz("true")))).await;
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
    // Reconfirmar devolve 200 sem alterar.
    let de: DateTimeAny = db.query_one("SELECT entregue_em FROM comandos WHERE id=$1", &[&id]).await.unwrap().get(0);
    let outra = chamar(&app, "POST", &format!("/api/agente/comandos/{id}/confirmar"), Some(TOKEN), None, Some((JSON, r#"{"ok":false,"detalhe":"outro"}"#))).await;
    assert_eq!(outra.status, 200);
    let r = db.query_one("SELECT entregue_em, ok, detalhe FROM comandos WHERE id=$1", &[&id]).await.unwrap();
    assert_eq!(r.get::<_, DateTimeAny>(0), de);
    assert_eq!(r.get::<_, Option<bool>>(1), Some(true));
    assert_eq!(r.get::<_, Option<String>>(2).as_deref(), Some("pid 1234"));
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

#[tokio::test]
async fn slug_com_espaco_e_acento_e_codificado_no_redirect() {
    let Some(u) = url() else { return };
    let (app, s) = (app(&u), sufixo());
    let slug = format!("a b é {s}");
    ingest(&app, json!({ "fluxos": [fluxo_json(&slug)] })).await;
    let cod = tower_panel::web::url_seg(&slug);
    assert!(!cod.contains(' ') && cod.contains("%20") && cod.contains("%C3%A9"));
    let ck = cookie_valido();
    let r = chamar(&app, "POST", &format!("/fluxos/{cod}/notas"), None, Some(&ck), Some(("application/x-www-form-urlencoded", "notas=x"))).await;
    assert_eq!(r.status, 303);
    assert!(r.location.as_deref().unwrap().starts_with(&format!("/fluxos/{cod}?")), "{:?}", r.location);
    let pag = chamar(&app, "GET", &format!("/fluxos/{cod}"), None, Some(&ck), None).await;
    assert_eq!(pag.status, 200);
}

#[tokio::test]
async fn fluxo_recem_criado_nao_aparece_atrasado() {
    let Some(u) = url() else { return };
    let (app, s) = (app(&u), sufixo());
    let slug = format!("novo-{s}");
    // Agenda a cada minuto: a última ocorrência é sempre posterior à criação por menos de 30 min.
    let mut f = fluxo_json(&slug);
    f["agenda"] = json!("* * * * *");
    f["nome"] = json!(format!("NOVO-{s}"));
    ingest(&app, json!({ "fluxos": [f] })).await;
    let r = chamar(&app, "GET", "/", None, Some(&cookie_valido()), None).await;
    let linha = r.corpo.split("<article").find(|t| t.contains(&format!("NOVO-{s}"))).expect("linha do fluxo");
    assert!(!linha.contains("atrasado"));
}

#[tokio::test]
async fn ingest_grava_e_atualiza_descricao_e_ausente_preserva() {
    let Some(u) = url() else { return };
    let (app, db, s) = (app(&u), direto(&u).await, sufixo());
    let slug = format!("desc-{s}");
    async fn lê(db: &tokio_postgres::Client, slug: String) -> String {
        db.query_one("SELECT descricao FROM fluxos WHERE slug=$1", &[&slug]).await.unwrap().get::<_, String>(0)
    }
    let mut f = fluxo_json(&slug);
    f["descricao"] = json!("Faz a coisa <b>toda</b> dia.");
    assert_eq!(ingest(&app, json!({ "fluxos": [f] })).await.status, 200);
    assert_eq!(lê(&db, slug.clone()).await, "Faz a coisa <b>toda</b> dia.");
    // Nova descrição sobrescreve.
    let mut f = fluxo_json(&slug);
    f["descricao"] = json!("Versão nova.");
    assert_eq!(ingest(&app, json!({ "fluxos": [f] })).await.status, 200);
    assert_eq!(lê(&db, slug.clone()).await, "Versão nova.");
    // Sem o campo (ou vazio), mantém a existente.
    assert_eq!(ingest(&app, json!({ "fluxos": [fluxo_json(&slug)] })).await.status, 200);
    assert_eq!(lê(&db, slug.clone()).await, "Versão nova.");
    let mut f = fluxo_json(&slug);
    f["descricao"] = json!("  ");
    assert_eq!(ingest(&app, json!({ "fluxos": [f] })).await.status, 200);
    assert_eq!(lê(&db, slug.clone()).await, "Versão nova.");

    // A página mostra a descrição escapada; fluxo sem descrição renderiza sem buraco.
    let c = cookie_valido();
    let r = chamar(&app, "GET", &format!("/fluxos/{slug}"), None, Some(&c), None).await;
    assert_eq!(r.status, 200);
    assert!(r.corpo.contains("Versão nova."));
    let sem = format!("semdesc-{s}");
    assert_eq!(ingest(&app, json!({ "fluxos": [fluxo_json(&sem)] })).await.status, 200);
    let r = chamar(&app, "GET", &format!("/fluxos/{sem}"), None, Some(&c), None).await;
    assert_eq!(r.status, 200);
    assert!(!r.corpo.contains("class=\"descricao\""), "sem descrição não renderiza parágrafo vazio");
    let r = chamar(&app, "GET", "/", None, Some(&c), None).await;
    assert_eq!(r.status, 200);
    assert!(!r.corpo.contains("<script"));
}

#[tokio::test]
async fn rodar_agora_tem_pagina_de_confirmacao_get_sem_efeito() {
    let Some(u) = url() else { return };
    let (app, db, s) = (app(&u), direto(&u).await, sufixo());
    let slug = format!("conf-{s}");
    ingest(&app, json!({ "fluxos": [fluxo_json(&slug)] })).await;
    let ck = cookie_valido();
    let r = chamar(&app, "GET", &format!("/fluxos/{slug}/rodar"), None, Some(&ck), None).await;
    assert_eq!(r.status, 200);
    assert!(r.corpo.contains(&format!("action=\"/fluxos/{slug}/rodar\"")) && r.corpo.contains("method=\"post\""));
    let n: i64 = db.query_one("SELECT count(*) FROM comandos WHERE fluxo=$1", &[&slug]).await.unwrap().get(0);
    assert_eq!(n, 0, "o GET não pode enfileirar nada");
    assert_eq!(chamar(&app, "GET", "/fluxos/nao-existe-x/rodar", None, Some(&ck), None).await.status, 404);
    assert_eq!(chamar(&app, "GET", &format!("/fluxos/{slug}/rodar"), None, None, None).await.status, 303);
}
