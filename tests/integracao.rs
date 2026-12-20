//! Exige Postgres: DATABASE_URL_TEST (ex.: postgres://postgres:torre@127.0.0.1:55432/postgres?sslmode=disable).
mod comum;
use comum::*;
use serde_json::{Value, json};

type DateTimeAny = chrono::DateTime<chrono::Utc>;
const JSON: &str = "application/json";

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
    assert_eq!(v, json!({ "fluxos": 1, "execucoes": 1, "batimentos": 0, "mudancas": 0, "ignoradas": 0 }));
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
    let ck = cookie_sessao(&u).await;
    let f = |p: &str| format!("/fluxos/{slug}/{p}");
    assert_eq!(painel_post(&app, &f("pausar"), &ck, Some(("application/x-www-form-urlencoded", "pausado=true"))).await.status, 303);
    let r = painel_post(&app, &f("notas"), &ck, Some(("application/x-www-form-urlencoded", "notas=minha+nota"))).await;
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
    let ck = cookie_sessao(&u).await;
    let pz = |v: &str| format!("pausado={v}");
    painel_post(&app, &format!("/fluxos/{slug}/pausar"), &ck, Some(("application/x-www-form-urlencoded", &pz("true")))).await;
    // Enviar o mesmo alvo duas vezes não desfaz a pausa (não alterna).
    painel_post(&app, &format!("/fluxos/{slug}/pausar"), &ck, Some(("application/x-www-form-urlencoded", &pz("true")))).await;
    let r1 = painel_post(&app, &format!("/fluxos/{slug}/rodar"), &ck, None).await;
    assert!(r1.location.unwrap().contains("rodar_ok"));
    let r2 = painel_post(&app, &format!("/fluxos/{slug}/rodar"), &ck, None).await;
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
    let r3 = painel_post(&app, &format!("/fluxos/{slug}/rodar"), &ck, None).await;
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
    let ck = cookie_sessao(&u).await;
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
    let (app, db, s) = (app(&u), direto(&u).await, sufixo());
    let slug = format!("a b é {s}");
    // O ingest só aceita slug [a-z0-9-]; fluxos antigos ainda podem ter outro formato, então grava direto.
    ingest(&app, json!({ "fluxos": [fluxo_json(&format!("base-{s}"))] })).await;
    db.execute("INSERT INTO fluxos (org_id, slug, nome) VALUES ((SELECT id FROM organizacoes WHERE slug='axapps'), $1, 'Fluxo com nome estranho')", &[&slug]).await.unwrap();
    let cod = tower_panel::web::url_seg(&slug);
    assert!(!cod.contains(' ') && cod.contains("%20") && cod.contains("%C3%A9"));
    let ck = cookie_sessao(&u).await;
    let r = painel_post(&app, &format!("/fluxos/{cod}/notas"), &ck, Some(("application/x-www-form-urlencoded", "notas=x"))).await;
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
    let r = chamar(&app, "GET", "/", None, Some(&cookie_sessao(&u).await), None).await;
    let linha = r.corpo.split("class=\"fila-lin").find(|t| t.contains(&format!("NOVO-{s}"))).expect("linha do fluxo");
    assert!(!linha.contains("p-atrasado") && !linha.contains("Vencido"), "{linha}");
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
    let c = cookie_sessao(&u).await;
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
    let ck = cookie_sessao(&u).await;
    let r = chamar(&app, "GET", &format!("/fluxos/{slug}/rodar"), None, Some(&ck), None).await;
    assert_eq!(r.status, 200);
    assert!(r.corpo.contains(&format!("action=\"/fluxos/{slug}/rodar\"")) && r.corpo.contains("method=\"post\""));
    let n: i64 = db.query_one("SELECT count(*) FROM comandos WHERE fluxo=$1", &[&slug]).await.unwrap().get(0);
    assert_eq!(n, 0, "o GET não pode enfileirar nada");
    assert_eq!(chamar(&app, "GET", "/fluxos/nao-existe-x/rodar", None, Some(&ck), None).await.status, 404);
    assert_eq!(chamar(&app, "GET", &format!("/fluxos/{slug}/rodar"), None, None, None).await.status, 303);
}

// ---------- 0005: ingest correto ----------

fn agora_rfc(menos_min: i64) -> String {
    (chrono::Utc::now() - chrono::Duration::minutes(menos_min)).to_rfc3339()
}

#[tokio::test]
async fn chave_igual_em_outro_fluxo_nao_sobrescreve() {
    let Some(u) = url() else { return };
    let (app, db, s) = (app(&u), direto(&u).await, sufixo());
    let (a, b, k) = (format!("fa-{s}"), format!("fb-{s}"), format!("mesma-{s}"));
    let mut xa = exec_json(&k, &a, "sucesso", json!("2026-11-30T09:12:40-03:00"));
    xa["log_final"] = json!("log do A");
    let r = ingest(&app, json!({ "fluxos": [fluxo_json(&a), fluxo_json(&b)], "execucoes": [xa] })).await;
    assert_eq!(r.status, 200, "{}", r.corpo);
    let mut xb = exec_json(&k, &b, "falha", json!("2026-11-30T09:12:40-03:00"));
    xb["log_final"] = json!("log do B");
    let r = ingest(&app, json!({ "execucoes": [xb] })).await;
    assert_eq!(r.status, 200, "{}", r.corpo);
    let linhas = db.query("SELECT fluxo, status, log_final FROM execucoes WHERE chave=$1 ORDER BY fluxo", &[&k]).await.unwrap();
    assert_eq!(linhas.len(), 2, "uma linha por fluxo");
    let da: Vec<_> = linhas.iter().filter(|r| r.get::<_, String>(0) == a).collect();
    assert_eq!((da[0].get::<_, String>(1), da[0].get::<_, String>(2)), ("sucesso".to_string(), "log do A".to_string()));
}

#[tokio::test]
async fn rodando_nao_rebaixa_estado_final() {
    let Some(u) = url() else { return };
    let (app, db, s) = (app(&u), direto(&u).await, sufixo());
    let (slug, k) = (format!("final-{s}"), format!("k-{s}"));
    ingest(&app, json!({ "fluxos": [fluxo_json(&slug)], "execucoes": [exec_json(&k, &slug, "falha", json!("2026-11-30T09:12:40-03:00"))] })).await;
    // Reenvio atrasado do estado antigo.
    let r = ingest(&app, json!({ "execucoes": [exec_json(&k, &slug, "rodando", Value::Null)] })).await;
    assert_eq!(r.status, 200, "{}", r.corpo);
    let r = db.query_one("SELECT status, fim IS NOT NULL, codigo_saida FROM execucoes WHERE chave=$1 AND fluxo=$2", &[&k, &slug]).await.unwrap();
    assert_eq!(r.get::<_, String>(0), "falha");
    assert!(r.get::<_, bool>(1));
    assert_eq!(r.get::<_, Option<i32>>(2), Some(0));
}

#[tokio::test]
async fn ingest_rejeita_dado_invalido_com_motivo() {
    let Some(u) = url() else { return };
    let (app, s) = (app(&u), sufixo());
    let slug = format!("val-{s}");
    let casos: Vec<(&str, Value, &str)> = vec![
        ("inicio no futuro", json!({ "fluxos": [fluxo_json(&slug)], "execucoes": [{ "chave": "c", "fluxo": slug, "inicio": agora_rfc(-30), "fim": null, "status": "rodando" }] }), "futuro"),
        ("fim antes do inicio", json!({ "fluxos": [fluxo_json(&slug)], "execucoes": [{ "chave": "c", "fluxo": slug, "inicio": agora_rfc(10), "fim": agora_rfc(20), "status": "sucesso" }] }), "fim anterior"),
        ("visto_em no futuro", json!({ "fluxos": [fluxo_json(&slug)], "batimentos": [{ "fluxo": slug, "visto_em": agora_rfc(-30) }] }), "futuro"),
        ("slug com maiúscula", json!({ "fluxos": [fluxo_json("Maiusculo")] }), "slug inválido"),
        ("slug com espaço", json!({ "fluxos": [fluxo_json("com espaco")] }), "slug inválido"),
        ("slug vazio", json!({ "fluxos": [fluxo_json("")] }), "slug inválido"),
        ("slug de 129", json!({ "fluxos": [fluxo_json(&"a".repeat(129))] }), "slug inválido"),
        ("nome de 129", json!({ "fluxos": [{ "slug": slug, "nome": "n".repeat(129) }] }), "nome"),
        ("501 itens", json!({ "batimentos": (0..501).map(|_| json!({ "fluxo": slug, "visto_em": agora_rfc(1) })).collect::<Vec<_>>() }), "itens demais"),
    ];
    for (nome, corpo, motivo) in casos {
        let r = ingest(&app, corpo).await;
        assert_eq!(r.status, 400, "{nome}: {}", r.corpo);
        assert!(r.corpo.contains(motivo), "{nome}: {}", r.corpo);
    }
    // Dentro dos limites: 5 minutos de relógio adiantado e 128 caracteres passam.
    let slug128 = format!("{}{s}", "a".repeat(100));
    let corpo = json!({ "fluxos": [fluxo_json(&slug128)], "batimentos": [{ "fluxo": slug128, "visto_em": agora_rfc(-3) }] });
    assert_eq!(ingest(&app, corpo).await.status, 200);
    let quinhentos = json!({ "batimentos": (0..500).map(|_| json!({ "fluxo": slug128, "visto_em": agora_rfc(1) })).collect::<Vec<_>>() });
    assert_eq!(ingest(&app, quinhentos).await.status, 200);
}

#[tokio::test]
async fn log_final_e_truncado_em_64kib_mantendo_o_fim() {
    let Some(u) = url() else { return };
    let (app, db, s) = (app(&u), direto(&u).await, sufixo());
    let (slug, k) = (format!("log-{s}"), format!("k-{s}"));
    let mut x = exec_json(&k, &slug, "sucesso", json!("2026-11-30T09:12:40-03:00"));
    x["log_final"] = json!(format!("{}FIM", "é".repeat(100_000)));
    assert_eq!(ingest(&app, json!({ "fluxos": [fluxo_json(&slug)], "execucoes": [x] })).await.status, 200);
    let log: String = db.query_one("SELECT log_final FROM execucoes WHERE chave=$1", &[&k]).await.unwrap().get(0);
    assert!(log.len() <= 64 * 1024 && log.len() > 64 * 1024 - 4, "{}", log.len());
    assert!(log.ends_with("FIM"));
}

#[tokio::test]
async fn pagina_gigante_nao_estoura() {
    let Some(u) = url() else { return };
    let (app, s) = (app(&u), sufixo());
    let slug = format!("pag-{s}");
    ingest(&app, json!({ "fluxos": [fluxo_json(&slug)] })).await;
    let ck = cookie_sessao(&u).await;
    for p in ["9223372036854775807", "-5", "0", "100000000"] {
        let r = chamar(&app, "GET", &format!("/fluxos/{slug}?pagina={p}"), None, Some(&ck), None).await;
        assert_eq!(r.status, 200, "pagina={p}");
    }
}

#[tokio::test]
async fn home_sem_meta_refresh_e_com_link_atualizar() {
    let Some(u) = url() else { return };
    let r = chamar(&app(&u), "GET", "/", None, Some(&cookie_sessao(&u).await), None).await;
    assert_eq!(r.status, 200);
    assert!(!r.corpo.contains("http-equiv=\"refresh\""));
    assert!(r.corpo.contains(">Atualizar</a>"));
}

// ---------- 0005: login, sessão, origem ----------

const FORM: &str = "application/x-www-form-urlencoded";

fn ip_unico(s: &str) -> String {
    format!("ip-{s}")
}

fn cookie_do_login(r: &Resp) -> String {
    r.set_cookie.as_deref().expect("cookie").split(';').next().unwrap().to_string()
}

#[tokio::test]
async fn login_certo_cria_sessao_de_7_dias_e_errado_demora() {
    let Some(u) = url() else { return };
    let (app, db) = (app(&u), direto(&u).await);
    let ip = ip_unico(&sufixo());
    let h = [("x-forwarded-for", ip.as_str())];
    let t = std::time::Instant::now();
    let r = chamar_h(&app, "POST", "/login", None, None, Some((FORM, &format!("email={ADMIN}&senha=errada"))), &h).await;
    assert_eq!(r.status, 401);
    assert!(r.set_cookie.is_none());
    assert!(t.elapsed() >= std::time::Duration::from_millis(990));
    let r = chamar_h(&app, "POST", "/login", None, None, Some((FORM, &format!("email={ADMIN}&senha={SENHA}"))), &h).await;
    assert_eq!(r.status, 303);
    let c = r.set_cookie.clone().expect("cookie");
    for atributo in ["HttpOnly", "Secure", "SameSite=Lax", "Max-Age=604800"] {
        assert!(c.contains(atributo), "falta {atributo}");
    }
    let ck = cookie_do_login(&r);
    assert_eq!(chamar(&app, "GET", "/", None, Some(&ck), None).await.status, 200);
    let id = ck.split_once('=').unwrap().1.split('.').next().unwrap().to_string();
    let dias: f64 = db
        .query_one("SELECT EXTRACT(EPOCH FROM (expira_em - criada_em))::float8 / 86400 FROM sessoes WHERE id=$1", &[&id])
        .await
        .unwrap()
        .get(0);
    assert!((dias - 7.0).abs() < 0.01, "{dias}");
}

#[tokio::test]
async fn login_com_mais_de_10_falhas_em_15_min_da_429() {
    let Some(u) = url() else { return };
    let (app, db) = (app(&u), direto(&u).await);
    let ip = ip_unico(&sufixo());
    let tentativas: Vec<_> = (0..10)
        .map(|_| {
            let (app, ip) = (app.clone(), ip.clone());
            tokio::spawn(async move {
                chamar_h(&app, "POST", "/login", None, None, Some((FORM, &format!("email={ADMIN}&senha=errada"))), &[("x-forwarded-for", ip.as_str())]).await.status
            })
        })
        .collect();
    for t in tentativas {
        assert_eq!(t.await.unwrap(), 401);
    }
    // A 11ª é barrada mesmo com a senha certa, sem criar cookie.
    let h = [("x-forwarded-for", ip.as_str())];
    let r = chamar_h(&app, "POST", "/login", None, None, Some((FORM, &format!("email={ADMIN}&senha={SENHA}"))), &h).await;
    assert_eq!(r.status, 429);
    assert!(r.set_cookie.is_none());
    // Outro IP não é afetado.
    let outro = ip_unico(&format!("{}x", sufixo()));
    let r = chamar_h(&app, "POST", "/login", None, None, Some((FORM, &format!("email={ADMIN}&senha={SENHA}"))), &[("x-forwarded-for", outro.as_str())]).await;
    assert_eq!(r.status, 303);
    // Passada a janela de 15 minutos, volta a aceitar.
    db.execute("UPDATE login_tentativas SET em = now() - interval '16 minutes' WHERE ip=$1", &[&ip]).await.unwrap();
    let r = chamar_h(&app, "POST", "/login", None, None, Some((FORM, &format!("email={ADMIN}&senha={SENHA}"))), &h).await;
    assert_eq!(r.status, 303);
}

#[tokio::test]
async fn sessao_revogada_ou_vencida_nao_entra() {
    let Some(u) = url() else { return };
    let (app, db) = (app(&u), direto(&u).await);
    let ip = ip_unico(&sufixo());
    let login = chamar_h(&app, "POST", "/login", None, None, Some((FORM, &format!("email={ADMIN}&senha={SENHA}"))), &[("x-forwarded-for", ip.as_str())]).await;
    let ck = cookie_do_login(&login);
    assert_eq!(chamar(&app, "GET", "/comandos", None, Some(&ck), None).await.status, 200);
    let r = painel_post(&app, "/sair", &ck, None).await;
    assert_eq!(r.status, 303);
    assert!(r.set_cookie.unwrap().contains("Max-Age=0"));
    let id = ck.split_once('=').unwrap().1.split('.').next().unwrap().to_string();
    let rev: bool = db.query_one("SELECT revogada_em IS NOT NULL FROM sessoes WHERE id=$1", &[&id]).await.unwrap().get(0);
    assert!(rev);
    // O mesmo cookie, com assinatura boa, já não vale.
    let r = chamar(&app, "GET", "/comandos", None, Some(&ck), None).await;
    assert_eq!((r.status, r.location.as_deref()), (303, Some("/login")));
    let r = painel_post(&app, "/fluxos/x/rodar", &ck, None).await;
    assert_eq!(r.status, 303);

    // Vencida no banco: também não entra.
    let ck2 = cookie_sessao(&u).await;
    assert_eq!(chamar(&app, "GET", "/comandos", None, Some(&ck2), None).await.status, 200);
    let id2 = ck2.split_once('=').unwrap().1.split('.').next().unwrap().to_string();
    db.execute("UPDATE sessoes SET expira_em = now() - interval '1 minute' WHERE id=$1", &[&id2]).await.unwrap();
    assert_eq!(chamar(&app, "GET", "/comandos", None, Some(&ck2), None).await.status, 303);
}

#[tokio::test]
async fn post_do_painel_exige_mesma_origem() {
    let Some(u) = url() else { return };
    let (app, db, s) = (app(&u), direto(&u).await, sufixo());
    let slug = format!("csrf-{s}");
    ingest(&app, json!({ "fluxos": [fluxo_json(&slug)] })).await;
    let ck = cookie_sessao(&u).await;
    let pausar = format!("/fluxos/{slug}/pausar");
    let pausado = || async { db.query_one("SELECT pausado FROM fluxos WHERE slug=$1", &[&slug]).await.unwrap().get::<_, bool>(0) };
    let corpo = Some((FORM, "pausado=true"));
    let tentativas: Vec<(&str, Vec<(&str, &str)>)> = vec![
        ("sem Origin nem Sec-Fetch-Site", vec![]),
        ("Origin de outro site", vec![("host", "tower.exemplo.com"), ("origin", "https://malvado.exemplo.com")]),
        ("Origin null", vec![("host", "tower.exemplo.com"), ("origin", "null")]),
        ("Sec-Fetch-Site cross-site", vec![("sec-fetch-site", "cross-site")]),
        ("Sec-Fetch-Site same-site", vec![("sec-fetch-site", "same-site")]),
        ("Origin sem Host", vec![("origin", "https://tower.exemplo.com")]),
    ];
    for (nome, h) in tentativas {
        let r = chamar_h(&app, "POST", &pausar, None, Some(&ck), corpo, &h).await;
        assert_eq!(r.status, 403, "{nome}");
        assert!(!pausado().await, "{nome}: o estado não pode mudar");
    }
    for uri in [format!("/fluxos/{slug}/rodar"), format!("/fluxos/{slug}/notas"), "/sair".to_string()] {
        assert_eq!(chamar_h(&app, "POST", &uri, None, Some(&ck), Some((FORM, "notas=x")), &[]).await.status, 403, "{uri}");
    }
    // Origin igual ao Host passa; Sec-Fetch-Site same-origin também.
    let h = [("host", "tower.exemplo.com"), ("origin", "https://tower.exemplo.com")];
    assert_eq!(chamar_h(&app, "POST", &pausar, None, Some(&ck), corpo, &h).await.status, 303);
    assert!(pausado().await);
    let r = painel_post(&app, &pausar, &ck, Some((FORM, "pausado=false"))).await;
    assert_eq!(r.status, 303);
    assert!(!pausado().await);
}

// ---------- 0005: comando que vence, retenção, alertas, migrações ----------

#[tokio::test]
async fn comando_vencido_nao_e_entregue_e_nao_trava_um_novo() {
    let Some(u) = url() else { return };
    let (app, db, s) = (app(&u), direto(&u).await, sufixo());
    let slug = format!("venc-{s}");
    ingest(&app, json!({ "fluxos": [fluxo_json(&slug)] })).await;
    let ck = cookie_sessao(&u).await;
    let r = painel_post(&app, &format!("/fluxos/{slug}/rodar"), &ck, None).await;
    assert!(r.location.unwrap().contains("rodar_ok"));
    // O estado traz o comando com expira_em, cerca de 1 h à frente.
    let v: Value = serde_json::from_str(&chamar(&app, "GET", "/api/agente/estado", Some(TOKEN), None, None).await.corpo).unwrap();
    let cmd = v["comandos"].as_array().unwrap().iter().find(|c| c["fluxo"] == json!(slug)).expect("pendente").clone();
    assert!(cmd["expira_em"].is_string());
    let horas: f64 = db
        .query_one("SELECT EXTRACT(EPOCH FROM (expira_em - criado_em))::float8 / 3600 FROM comandos WHERE id=$1", &[&cmd["id"].as_i64().unwrap()])
        .await
        .unwrap()
        .get(0);
    assert!((horas - 1.0).abs() < 0.01, "{horas}");
    // Vencido: some do estado.
    db.execute("UPDATE comandos SET expira_em = now() - interval '1 minute' WHERE fluxo=$1", &[&slug]).await.unwrap();
    let v: Value = serde_json::from_str(&chamar(&app, "GET", "/api/agente/estado", Some(TOKEN), None, None).await.corpo).unwrap();
    assert!(!v["comandos"].as_array().unwrap().iter().any(|c| c["fluxo"] == json!(slug)), "comando vencido entregue");
    // E não bloqueia um novo pedido.
    let r = painel_post(&app, &format!("/fluxos/{slug}/rodar"), &ck, None).await;
    assert!(r.location.unwrap().contains("rodar_ok"));
    let n: i64 = db.query_one("SELECT count(*) FROM comandos WHERE fluxo=$1 AND entregue_em IS NULL", &[&slug]).await.unwrap().get(0);
    assert_eq!(n, 1);
}

struct Contador(std::sync::Mutex<Vec<String>>);

impl tower_panel::alertas::Notificador for Contador {
    fn notificar<'a>(&'a self, a: &'a tower_panel::alertas::Aviso) -> tower_panel::alertas::Futuro<'a> {
        Box::pin(async move {
            if a.evento == tower_panel::alertas::Evento::Aberto {
                self.0.lock().unwrap().push(a.fluxo.clone());
            }
            tower_panel::alertas::Entrega::Enviado
        })
    }
}

/// Um teste só chama a verificação (ela mexe no banco todo), para a contagem de avisos ser exata.
#[tokio::test]
async fn verificacao_agendada_alerta_uma_vez_resolve_e_aplica_retencao() {
    let Some(u) = url() else { return };
    let (app, db, s) = (app(&u), direto(&u).await, sufixo());
    let (slug, ok) = (format!("atras-{s}"), format!("emdia-{s}"));
    // Agenda anual com criação antiga e nenhuma atividade: atrasado. O outro bate agora: em dia.
    for (sl, criado) in [(&slug, "2020-01-01T00:00:00Z"), (&ok, "2020-01-01T00:00:00Z")] {
        db.execute(
            "INSERT INTO fluxos (org_id, slug, nome, agenda, criado_em) VALUES ((SELECT id FROM organizacoes WHERE slug='axapps'), $1, $1, '0 0 1 1 *', $2::text::timestamptz)",
            &[sl, &criado],
        )
        .await
        .unwrap();
    }
    ingest(&app, json!({ "batimentos": [{ "fluxo": ok, "visto_em": agora_rfc(0) }] })).await;
    let antiga = ("a", format!("velha-{s}"));
    db.execute(
        "INSERT INTO execucoes (org_id, chave, fluxo, inicio, fim, status) VALUES ((SELECT id FROM organizacoes WHERE slug='axapps'), $1, $2, now() - interval '400 days', now() - interval '400 days', 'sucesso')",
        &[&antiga.1, &slug],
    )
    .await
    .unwrap();

    let mut cli = tower_panel::db::Db::new(&u).client().await.unwrap();
    let notif = Contador(Default::default());
    let r1 = tower_panel::alertas::verificar(&mut cli, chrono::Utc::now(), 90, &notif).await.unwrap();
    assert!(r1.execucoes_apagadas >= 1, "retenção não apagou a execução de 400 dias");
    let r2 = tower_panel::alertas::verificar(&mut cli, chrono::Utc::now(), 90, &notif).await.unwrap();
    assert_eq!(r2.abertos, 0, "{:?} a segunda verificação não abre alerta de novo", notif.0.lock().unwrap());
    let avisos = notif.0.lock().unwrap().iter().filter(|f| **f == slug).count();
    assert_eq!(avisos, 1, "avisou {avisos} vezes");
    assert!(!notif.0.lock().unwrap().contains(&ok));
    let abertos: i64 = db.query_one("SELECT count(*) FROM incidentes WHERE fluxo=$1 AND tipo='atrasado' AND estado='aberto'", &[&slug]).await.unwrap().get(0);
    assert_eq!(abertos, 1);
    let velha: i64 = db.query_one("SELECT count(*) FROM execucoes WHERE chave=$1", &[&antiga.1]).await.unwrap().get(0);
    assert_eq!(velha, 0);

    // Chegou atividade: o alerta é resolvido e não reabre.
    ingest(&app, json!({ "batimentos": [{ "fluxo": slug, "visto_em": agora_rfc(0) }] })).await;
    tower_panel::alertas::verificar(&mut cli, chrono::Utc::now(), 90, &notif).await.unwrap();
    let r = db.query_one("SELECT count(*) FILTER (WHERE estado='aberto'), count(*) FROM incidentes WHERE fluxo=$1 AND tipo='atrasado'", &[&slug]).await.unwrap();
    assert_eq!((r.get::<_, i64>(0), r.get::<_, i64>(1)), (0, 1));

    // Pela rota: o CRON_SECRET abre (GET do cron do Vercel e POST manual), o token do agente não.
    for metodo in ["POST", "GET"] {
        let r = chamar(&app, metodo, "/api/tarefas/verificar", Some(CRON), None, None).await;
        assert_eq!(r.status, 200, "{metodo}: {}", r.corpo);
        let v: Value = serde_json::from_str(&r.corpo).unwrap();
        for k in ["atrasados", "abertos", "resolvidos", "comandos_expirados", "execucoes_apagadas"] {
            assert!(v[k].is_number(), "{k}");
        }
    }
    assert_eq!(chamar(&app, "POST", "/api/tarefas/verificar", Some(TOKEN), None, None).await.status, 401);
}

#[tokio::test]
async fn migracoes_aplicam_so_o_que_falta() {
    let Some(u) = url() else { return };
    let _ = app(&u);
    let mut cli = tower_panel::db::Db::new(&u).client().await.unwrap();
    let antes = cli.query("SELECT versao, aplicada_em FROM schema_migrations ORDER BY versao", &[]).await.unwrap();
    let versoes: Vec<String> = antes.iter().map(|r| r.get(0)).collect();
    assert!(versoes.starts_with(&["0001".to_string(), "0002_seguro".to_string()]), "{versoes:?}");
    tower_panel::db::migrar(&mut cli).await.unwrap();
    let depois = cli.query("SELECT versao, aplicada_em FROM schema_migrations ORDER BY versao", &[]).await.unwrap();
    assert_eq!(antes.len(), depois.len());
    for (a, d) in antes.iter().zip(&depois) {
        assert_eq!(a.get::<_, DateTimeAny>(1), d.get::<_, DateTimeAny>(1), "migração reaplicada");
    }
}
