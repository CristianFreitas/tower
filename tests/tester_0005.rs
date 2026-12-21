//! Negativos do tester independente da tarefa 0005. Exige DATABASE_URL_TEST (Postgres descartável).
mod comum;
use comum::*;
use serde_json::{Value, json};

const JSON: &str = "application/json";
const FORM: &str = "application/x-www-form-urlencoded";

async fn direto(url: &str) -> tokio_postgres::Client {
    let (c, con) = tokio_postgres::connect(url, tokio_postgres::NoTls).await.expect("conexão de teste");
    tokio::spawn(con);
    c
}

fn sfx() -> String {
    format!("{}{}", std::process::id(), chrono::Utc::now().timestamp_micros())
}

fn fl(slug: &str) -> Value {
    json!({ "slug": slug, "nome": "T", "agenda": "0 9 * * *", "comando": "echo" })
}

fn ex(chave: &str, fluxo: &str, status: &str, log: &str) -> Value {
    let fim = if status == "rodando" { Value::Null } else { json!("2026-11-30T09:10:00-03:00") };
    json!({ "chave": chave, "fluxo": fluxo, "inicio": "2026-11-30T09:00:00-03:00", "fim": fim, "status": status, "log_final": log })
}

async fn ing(app: &axum::Router, c: Value) -> Resp {
    chamar(app, "POST", "/api/ingest", Some(TOKEN), None, Some((JSON, &c.to_string()))).await
}

#[tokio::test]
async fn t1_chave_repetida_entre_fluxos_nao_sobrescreve_nem_no_mesmo_lote() {
    let Some(u) = url() else { return };
    let (app, db, s) = (app(&u), direto(&u).await, sfx());
    let (a, b) = (format!("ta-{s}"), format!("tb-{s}"));
    let k = format!("k{s}");
    // mesmo lote, mesma chave, fluxos diferentes
    let r = ing(&app, json!({ "fluxos": [fl(&a), fl(&b)], "execucoes": [ex(&k, &a, "sucesso", "A"), ex(&k, &b, "falha", "B")] })).await;
    assert_eq!(r.status, 200, "{}", r.corpo);
    let rows = db.query("SELECT fluxo, status, log_final FROM execucoes WHERE chave=$1 ORDER BY fluxo", &[&k]).await.unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].get::<_, String>(2), "A");
    assert_eq!(rows[1].get::<_, String>(2), "B");
    // reenvio do fluxo B não toca o A
    ing(&app, json!({ "execucoes": [ex(&k, &b, "falha", "B2")] })).await;
    let la: String = db.query_one("SELECT log_final FROM execucoes WHERE chave=$1 AND fluxo=$2", &[&k, &a]).await.unwrap().get(0);
    assert_eq!(la, "A");
}

#[tokio::test]
async fn t2_rodando_atrasado_nao_rebaixa_final_nem_pulada() {
    let Some(u) = url() else { return };
    let (app, db, s) = (app(&u), direto(&u).await, sfx());
    let a = format!("tr-{s}");
    for fin in ["sucesso", "falha", "pulada"] {
        let k = format!("k{fin}{s}");
        ing(&app, json!({ "fluxos": [fl(&a)], "execucoes": [ex(&k, &a, fin, "x")] })).await;
        assert_eq!(ing(&app, json!({ "execucoes": [ex(&k, &a, "rodando", "y")] })).await.status, 200);
        let (st, lg): (String, String) = {
            let r = db.query_one("SELECT status, log_final FROM execucoes WHERE chave=$1", &[&k]).await.unwrap();
            (r.get(0), r.get(1))
        };
        assert_eq!((st.as_str(), lg.as_str()), (fin, "x"));
    }
    // e o caminho feliz continua: rodando -> sucesso
    let k = format!("kfeliz{s}");
    ing(&app, json!({ "execucoes": [ex(&k, &a, "rodando", "")] })).await;
    ing(&app, json!({ "execucoes": [ex(&k, &a, "sucesso", "ok")] })).await;
    let st: String = db.query_one("SELECT status FROM execucoes WHERE chave=$1", &[&k]).await.unwrap().get(0);
    assert_eq!(st, "sucesso");
}

#[tokio::test]
async fn t3_validacoes_400() {
    let Some(u) = url() else { return };
    let (app, s) = (app(&u), sfx());
    let a = format!("tv-{s}");
    ing(&app, json!({ "fluxos": [fl(&a)] })).await;
    let futuro = (chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339();
    let quase = (chrono::Utc::now() + chrono::Duration::minutes(4)).to_rfc3339();
    let mut x = ex("c1", &a, "rodando", "");
    x["inicio"] = json!(futuro);
    assert_eq!(ing(&app, json!({ "execucoes": [x] })).await.status, 400);
    let mut x = ex("c1", &a, "rodando", "");
    x["inicio"] = json!(quase);
    assert_eq!(ing(&app, json!({ "execucoes": [x] })).await.status, 200, "4 min de tolerância");
    let mut x = ex("c2", &a, "sucesso", "");
    x["fim"] = json!("2026-11-30T08:00:00-03:00");
    let r = ing(&app, json!({ "execucoes": [x] })).await;
    assert_eq!(r.status, 400);
    assert!(r.corpo.contains("erro"));
    assert_eq!(ing(&app, json!({ "batimentos": [{ "fluxo": a, "visto_em": futuro }] })).await.status, 400);
    // 501 itens somando os três tipos
    let bs: Vec<Value> = (0..501).map(|_| json!({ "fluxo": a, "visto_em": "2026-11-30T09:00:00-03:00" })).collect();
    assert_eq!(ing(&app, json!({ "batimentos": bs })).await.status, 400);
    let mix = json!({ "fluxos": [fl(&a)], "execucoes": (0..250).map(|i| ex(&format!("m{i}"), &a, "sucesso", "")).collect::<Vec<_>>(),
        "batimentos": (0..250).map(|_| json!({ "fluxo": a, "visto_em": "2026-11-30T09:00:00-03:00" })).collect::<Vec<_>>() });
    assert_eq!(ing(&app, mix).await.status, 400, "501 somando tipos");
    // slugs ruins
    for ruim in ["Maiusc", "com_underscore", "com espaco", "a.b", "../x", &"a".repeat(129)] {
        assert_eq!(ing(&app, json!({ "fluxos": [fl(ruim)] })).await.status, 400, "slug {ruim}");
    }
    let mut f = fl(&a);
    f["nome"] = json!("n".repeat(129));
    assert_eq!(ing(&app, json!({ "fluxos": [f] })).await.status, 400);
    // 400 não grava nada do lote (transação/validação antes)
    let db = direto(&u).await;
    let novo = format!("tnaograva-{s}");
    let mut ruim = ex("c9", &a, "sucesso", "");
    ruim["fim"] = json!("2000-01-01T00:00:00Z");
    ing(&app, json!({ "fluxos": [fl(&novo)], "execucoes": [ruim] })).await;
    let n: i64 = db.query_one("SELECT count(*) FROM fluxos WHERE slug=$1", &[&novo]).await.unwrap().get(0);
    assert_eq!(n, 0);
}

#[tokio::test]
async fn t4_login_429_e_sessao_antiga() {
    let Some(u) = url() else { return };
    let (app, db, s) = (app(&u), direto(&u).await, sfx());
    let ip = format!("t4-{s}");
    let h = [("x-real-ip", ip.as_str())];
    for i in 0..10 {
        let r = chamar_h(&app, "POST", "/login", None, None, Some((FORM, &format!("email={ADMIN}&senha=errada"))), &h).await;
        assert_eq!(r.status, 401, "{i}");
    }
    let r = chamar_h(&app, "POST", "/login", None, None, Some((FORM, &format!("email={ADMIN}&senha=errada"))), &h).await;
    assert_eq!(r.status, 429, "11ª");
    assert!(!r.corpo.is_empty());
    // forjar x-forwarded-for não ajuda quando x-real-ip existe (Vercel põe x-real-ip)
    let h2 = [("x-real-ip", ip.as_str()), ("x-forwarded-for", "9.9.9.9")];
    assert_eq!(chamar_h(&app, "POST", "/login", None, None, Some((FORM, &format!("email={ADMIN}&senha=errada"))), &h2).await.status, 429);
    // cookie antigo (formato <unix>.<hmac>) não dá 500 e vai ao login
    let antigo = format!("{}={}", tower_panel::auth::COOKIE, tower_panel::auth::assinar(SEGREDO, "1999999999"));
    let r = chamar(&app, "GET", "/", None, Some(&antigo), None).await;
    assert_eq!((r.status, r.location.as_deref()), (303, Some("/login")));
    // cookie com assinatura de outro segredo, lixo, e vazio
    for c in [format!("{}={}", tower_panel::auth::COOKIE, tower_panel::auth::assinar("outro", "x")), format!("{}=lixo", tower_panel::auth::COOKIE), format!("{}=", tower_panel::auth::COOKIE)] {
        let r = chamar(&app, "GET", "/", None, Some(&c), None).await;
        assert_eq!(r.status, 303, "{c}");
    }
    // id com aspas / SQL no cookie não quebra
    let inj = format!("{}={}", tower_panel::auth::COOKIE, tower_panel::auth::assinar(SEGREDO, "x' OR '1'='1"));
    assert_eq!(chamar(&app, "GET", "/", None, Some(&inj), None).await.status, 303);
    // sessão revogada: sai e o mesmo cookie deixa de valer
    let ck = cookie_sessao(&u).await;
    assert_eq!(chamar(&app, "GET", "/", None, Some(&ck), None).await.status, 200);
    let r = painel_post(&app, "/sair", &ck, None).await;
    assert_eq!(r.status, 303);
    let r = chamar(&app, "GET", "/", None, Some(&ck), None).await;
    assert_eq!((r.status, r.location.as_deref()), (303, Some("/login")));
    // vencida no banco
    let ck2 = cookie_sessao(&u).await;
    let id = ck2.split_once('=').unwrap().1.split('.').next().unwrap().to_string();
    db.execute("UPDATE sessoes SET expira_em = now() - interval '1 second' WHERE id=$1", &[&id]).await.unwrap();
    assert_eq!(chamar(&app, "GET", "/", None, Some(&ck2), None).await.status, 303);
}

#[tokio::test]
async fn t5_csrf_origin() {
    let Some(u) = url() else { return };
    let (app, s) = (app(&u), sfx());
    let slug = format!("tc-{s}");
    ing(&app, json!({ "fluxos": [fl(&slug)] })).await;
    let ck = cookie_sessao(&u).await;
    let uri = format!("/fluxos/{slug}/pausar");
    let c = Some((FORM, "pausado=true"));
    let r = chamar_h(&app, "POST", &uri, None, Some(&ck), c, &[("host", "painel.vercel.app"), ("origin", "https://evil.example")]).await;
    assert_eq!(r.status, 403);
    // Origin prefixado com o host não pode passar (host.evil)
    let r = chamar_h(&app, "POST", &uri, None, Some(&ck), c, &[("host", "painel.vercel.app"), ("origin", "https://painel.vercel.app.evil.example")]).await;
    assert_eq!(r.status, 403);
    // Sec-Fetch-Site cross-site vence Origin igual (browser não mente)
    let r = chamar_h(&app, "POST", &uri, None, Some(&ck), c, &[("host", "p.app"), ("origin", "https://p.app"), ("sec-fetch-site", "cross-site")]).await;
    assert_eq!(r.status, 403);
    // atrás de proxy que reescreve o Host: sem Sec-Fetch-Site, Origin público != host interno
    let r = chamar_h(&app, "POST", &uri, None, Some(&ck), c, &[("host", "interno.local"), ("origin", "https://painel.vercel.app"), ("x-forwarded-host", "painel.vercel.app")]).await;
    eprintln!("NOTA proxy reescrevendo Host sem Sec-Fetch-Site: {}", r.status);
    // legítimo
    let r = chamar_h(&app, "POST", &uri, None, Some(&ck), c, &[("host", "painel.vercel.app"), ("origin", "https://painel.vercel.app")]).await;
    assert_eq!(r.status, 303);
    // login POST segue sem exigir origem (necessário), GET nunca é bloqueado
    assert_eq!(chamar(&app, "GET", &format!("/fluxos/{slug}"), None, Some(&ck), None).await.status, 200);
    // CSP
    let r = chamar(&app, "GET", "/login", None, None, None).await;
    assert!(r.status == 200);
}

#[tokio::test]
async fn t6_verificacao_agendada() {
    let Some(u) = url() else { return };
    let (app, db, s) = (app(&u), direto(&u).await, sfx());
    let slug = format!("tz-{s}");
    let mut f = fl(&slug);
    f["agenda"] = json!("0 0 * * *");
    ing(&app, json!({ "fluxos": [f] })).await;
    db.execute("UPDATE fluxos SET criado_em = now() - interval '3 days' WHERE slug=$1", &[&slug]).await.unwrap();
    for (b, nome) in [(None, "sem header"), (Some(TOKEN), "token do agente"), (Some("errado"), "errado"), (Some(""), "vazio")] {
        for m in ["GET", "POST"] {
            let r = chamar(&app, m, "/api/tarefas/verificar", b, None, None).await;
            assert_eq!(r.status, 401, "{m} {nome}");
        }
    }
    let n0: i64 = db.query_one("SELECT count(*) FROM incidentes WHERE fluxo=$1 AND tipo='atrasado'", &[&slug]).await.unwrap().get(0);
    assert_eq!(n0, 0, "sem segredo não roda");
    // cookie de sessão não substitui o segredo
    let ck = cookie_sessao(&u).await;
    assert_eq!(chamar(&app, "POST", "/api/tarefas/verificar", None, Some(&ck), None).await.status, 401);
    // 8 rodadas simultâneas
    let hs: Vec<_> = (0..8)
        .map(|_| {
            let a = app.clone();
            tokio::spawn(async move { chamar(&a, "POST", "/api/tarefas/verificar", Some(CRON), None, None).await.status })
        })
        .collect();
    for h in hs {
        assert_eq!(h.await.unwrap(), 200);
    }
    assert_eq!(chamar(&app, "GET", "/api/tarefas/verificar", Some(CRON), None, None).await.status, 200);
    let n: i64 = db.query_one("SELECT count(*) FROM incidentes WHERE fluxo=$1 AND tipo='atrasado' AND estado='aberto'", &[&slug]).await.unwrap().get(0);
    assert_eq!(n, 1, "alerta duplicado");
    let t: i64 = db.query_one("SELECT count(*) FROM incidentes WHERE fluxo=$1 AND tipo='atrasado'", &[&slug]).await.unwrap().get(0);
    assert_eq!(t, 1);
    // fluxo pausado resolve
    db.execute("UPDATE fluxos SET pausado=true WHERE slug=$1", &[&slug]).await.unwrap();
    chamar(&app, "POST", "/api/tarefas/verificar", Some(CRON), None, None).await;
    let n: i64 = db.query_one("SELECT count(*) FROM incidentes WHERE fluxo=$1 AND tipo='atrasado' AND estado='aberto'", &[&slug]).await.unwrap().get(0);
    assert_eq!(n, 0);
    // pausa de novo atrasa: reabre (novo registro), ainda no máximo 1 aberto
    db.execute("UPDATE fluxos SET pausado=false WHERE slug=$1", &[&slug]).await.unwrap();
    chamar(&app, "POST", "/api/tarefas/verificar", Some(CRON), None, None).await;
    let n: i64 = db.query_one("SELECT count(*) FROM incidentes WHERE fluxo=$1 AND tipo='atrasado' AND estado='aberto'", &[&slug]).await.unwrap().get(0);
    assert_eq!(n, 1);
}

#[tokio::test]
async fn t7_comando_vencido_e_confirmacao() {
    let Some(u) = url() else { return };
    let (app, db, s) = (app(&u), direto(&u).await, sfx());
    let slug = format!("tq-{s}");
    ing(&app, json!({ "fluxos": [fl(&slug)] })).await;
    let ck = cookie_sessao(&u).await;
    painel_post(&app, &format!("/fluxos/{slug}/rodar"), &ck, None).await;
    db.execute("UPDATE comandos SET expira_em = now() - interval '1 second' WHERE fluxo=$1", &[&slug]).await.unwrap();
    let v: Value = serde_json::from_str(&chamar(&app, "GET", "/api/agente/estado", Some(TOKEN), None, None).await.corpo).unwrap();
    assert!(!v["comandos"].as_array().unwrap().iter().any(|c| c["fluxo"] == json!(slug)));
    // a rota agendada encerra como expirado
    chamar(&app, "POST", "/api/tarefas/verificar", Some(CRON), None, None).await;
    let d: Option<String> = db.query_one("SELECT detalhe FROM comandos WHERE fluxo=$1", &[&slug]).await.unwrap().get(0);
    assert!(d.unwrap_or_default().contains("expirado"));
    // retenção: execução de 100 dias some, a de 10 fica
    ing(&app, json!({ "execucoes": [ex(&format!("old{s}"), &slug, "sucesso", ""), ex(&format!("new{s}"), &slug, "sucesso", "")] })).await;
    db.execute("UPDATE execucoes SET inicio = now() - interval '100 days' WHERE chave=$1", &[&format!("old{s}")]).await.unwrap();
    db.execute("UPDATE execucoes SET inicio = now() - interval '10 days' WHERE chave=$1", &[&format!("new{s}")]).await.unwrap();
    chamar(&app, "POST", "/api/tarefas/verificar", Some(CRON), None, None).await;
    let n: i64 = db.query_one("SELECT count(*) FROM execucoes WHERE fluxo=$1", &[&slug]).await.unwrap().get(0);
    assert_eq!(n, 1);
}

#[tokio::test]
async fn t8_corpo_login_e_erro_generico() {
    let Some(u) = url() else { return };
    let app = app(&u);
    let grande = format!("senha={}", "a".repeat(5000));
    assert_eq!(chamar_h(&app, "POST", "/login", None, None, Some((FORM, &grande)), &[("x-real-ip", "t8")]).await.status, 413);
    // ingest continua aceitando corpo grande (> 4 KB)
    let s = sfx();
    let a = format!("tg-{s}");
    let r = ing(&app, json!({ "fluxos": [fl(&a)], "execucoes": [ex(&format!("g{s}"), &a, "sucesso", &"z".repeat(100_000))] })).await;
    assert_eq!(r.status, 200, "{}", r.corpo);
    // erro de banco nunca vaza: aponta para porta morta
    let ruim = tower_panel::router(tower_panel::Estado::novo(Ok(cfg("postgres://postgres:t@127.0.0.1:1/x?sslmode=disable"))));
    let r = chamar(&ruim, "GET", "/api/agente/estado", Some(TOKEN), None, None).await;
    assert_eq!(r.status, 500);
    assert!(!r.corpo.contains("127.0.0.1") && !r.corpo.contains("postgres") && r.corpo.contains("id"), "{}", r.corpo);
    let ck = format!("{}={}", tower_panel::auth::COOKIE, tower_panel::auth::assinar(SEGREDO, "abc"));
    let r = chamar(&ruim, "GET", "/", None, Some(&ck), None).await;
    assert_eq!(r.status, 500);
    assert!(!r.corpo.contains("127.0.0.1") && !r.corpo.contains("Connection refused"), "{}", r.corpo);
}

/// 0001 aplicada à mão com dados reais, depois a partida a frio aplica a 0002 sem perder nada.
#[tokio::test]
async fn t9_migracao_sobre_banco_de_producao() {
    let Some(u) = url() else { return };
    let adm = direto(&u).await;
    let nome = format!("t9_{}", sfx());
    adm.execute(&format!("CREATE DATABASE {nome}"), &[]).await.unwrap();
    let base = u.rsplit_once('/').unwrap().0;
    let sufq = u.split_once('?').map(|(_, q)| format!("?{q}")).unwrap_or_default();
    let url2 = format!("{base}/{nome}{sufq}");
    let d = direto(&url2).await;
    d.batch_execute(include_str!("../migrations/0001.sql")).await.unwrap();
    d.batch_execute("INSERT INTO fluxos (slug,nome) VALUES ('a','A'),('b','B');
        INSERT INTO execucoes (chave,fluxo,inicio,status) VALUES ('k1','a',now(),'sucesso'),('k2','b',now(),'falha');
        INSERT INTO comandos (fluxo,acao) VALUES ('a','rodar_agora');").await.unwrap();
    // pré-condição: 0001 não permite chave repetida, então a 0002 não pode colidir
    assert!(d.batch_execute("INSERT INTO execucoes (chave,fluxo,inicio,status) VALUES ('k1','b',now(),'sucesso')").await.is_err());
    // partida a frio duas vezes em paralelo
    let (p1, p2) = (tower_panel::db::Db::new(&url2), tower_panel::db::Db::new(&url2));
    let (r1, r2) = tokio::join!(async { p1.client().await.map(|_| ()) }, async { p2.client().await.map(|_| ()) });
    r1.expect("partida 1");
    r2.expect("partida 2");
    let n: i64 = d.query_one("SELECT count(*) FROM execucoes", &[]).await.unwrap().get(0);
    assert_eq!(n, 2);
    let e: bool = d.query_one("SELECT expira_em > now() FROM comandos", &[]).await.unwrap().get(0);
    assert!(e, "comando antigo pendente ganha 1 h de validade");
    let v: Vec<String> = d.query("SELECT versao FROM schema_migrations ORDER BY versao", &[]).await.unwrap().iter().map(|r| r.get(0)).collect();
    assert_eq!(v, vec!["0001", "0002_seguro", "0003_multiempresa", "0004_conciliacao", "0005_cofre", "0006_demo", "0007_agentes", "0008_achados", "0009_especialistas", "0010_demo", "0011_canario_orcamento"]);
    // chave repetida entre fluxos agora vale; no mesmo fluxo não
    let axa = "(SELECT id FROM organizacoes WHERE slug='axapps')";
    d.batch_execute(&format!("INSERT INTO execucoes (org_id,chave,fluxo,inicio,status) VALUES ({axa},'k1','b',now(),'sucesso')")).await.unwrap();
    assert!(d.batch_execute(&format!("INSERT INTO execucoes (org_id,chave,fluxo,inicio,status) VALUES ({axa},'k1','a',now(),'sucesso')")).await.is_err());
    // cookie antigo e login funcionam no banco migrado
    let app = tower_panel::router(tower_panel::Estado::novo(Ok(cfg(&url2))));
    let antigo = format!("{}={}", tower_panel::auth::COOKIE, tower_panel::auth::assinar(SEGREDO, "1999999999"));
    assert_eq!(chamar(&app, "GET", "/", None, Some(&antigo), None).await.status, 303);
    let r = chamar_h(&app, "POST", "/login", None, None, Some((FORM, &format!("email={ADMIN}&senha={SENHA}"))), &[("x-real-ip", "t9")]).await;
    assert_eq!(r.status, 303);
    drop(d);
    let _ = adm.execute(&format!("DROP DATABASE {nome} WITH (FORCE)"), &[]).await;
}
