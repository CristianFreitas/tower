//! 0006: multiempresa. Exige Postgres: DATABASE_URL_TEST. Cada teste usa slugs únicos no banco compartilhado ou um banco novo.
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

fn fluxo_json(slug: &str) -> Value {
    json!({ "slug": slug, "nome": "Fluxo", "projeto": "teste", "agenda": "0 9 * * *", "comando": "echo", "log_glob": "" })
}

fn exec_json(chave: &str, slug: &str, status: &str) -> Value {
    json!({ "chave": chave, "fluxo": slug, "inicio": "2026-11-30T09:00:07-03:00", "fim": "2026-11-30T09:12:40-03:00", "status": status,
            "codigo_saida": 0, "log_final": "ok", "arquivo": "/tmp/a.log" })
}

async fn ingest(app: &axum::Router, token: &str, corpo: Value) -> Resp {
    chamar(app, "POST", "/api/ingest", Some(token), None, Some((JSON, &corpo.to_string()))).await
}

async fn post_form(app: &axum::Router, uri: &str, ck: &str, corpo: &str) -> Resp {
    painel_post(app, uri, ck, Some((FORM, corpo))).await
}

async fn axapps(db: &tokio_postgres::Client) -> i64 {
    db.query_one("SELECT id FROM organizacoes WHERE slug='axapps'", &[]).await.unwrap().get(0)
}

// ---------- vazamento entre organizações ----------

#[tokio::test]
async fn org_b_nao_ve_nem_mexe_em_dados_da_org_a() {
    let Some(u) = url() else { return };
    let (app, db, s) = (app(&u), direto(&u).await, sfx());
    let slug = format!("vaza-{s}");
    let chave = format!("k-{s}");
    // A (axapps) ingere pelo TOKEN de teste.
    let r = ingest(&app, TOKEN, json!({ "fluxos": [fluxo_json(&slug)], "execucoes": [exec_json(&chave, &slug, "falha")] })).await;
    assert_eq!(r.status, 200, "{}", r.corpo);
    let id_exec: i64 = db.query_one("SELECT id FROM execucoes WHERE chave=$1", &[&chave]).await.unwrap().get(0);
    let cmd = chamar(&app, "GET", "/api/agente/estado", Some(TOKEN), None, None).await;
    assert_eq!(cmd.status, 200);
    let ck_a = cookie_sessao(&u).await;
    assert_eq!(painel_post(&app, &format!("/fluxos/{slug}/rodar"), &ck_a, None).await.status, 303);
    let id_cmd: i64 = db.query_one("SELECT id FROM comandos WHERE fluxo=$1", &[&slug]).await.unwrap().get(0);

    // B: organização e token próprios, dono e operador próprios.
    let org_b = nova_org(&u, &format!("b-{s}")).await;
    let tok_b = token_org(&u, org_b, &["ingest", "leitura", "comandos"]).await;
    let (ck_b, _) = sessao_com_papel(&u, org_b, "dono").await;

    // Painel de B: nada de A, por slug nem por id.
    let r = chamar(&app, "GET", "/", None, Some(&ck_b), None).await;
    assert_eq!(r.status, 200);
    assert!(!r.corpo.contains(&slug), "visão geral vazou o fluxo de A");
    assert_eq!(chamar(&app, "GET", &format!("/fluxos/{slug}"), None, Some(&ck_b), None).await.status, 404);
    assert_eq!(chamar(&app, "GET", &format!("/execucoes/{id_exec}"), None, Some(&ck_b), None).await.status, 404);
    assert_eq!(chamar(&app, "GET", &format!("/fluxos/{slug}/rodar"), None, Some(&ck_b), None).await.status, 404);
    let r = chamar(&app, "GET", "/comandos", None, Some(&ck_b), None).await;
    assert!(!r.corpo.contains(&slug));
    let r = chamar(&app, "GET", "/analises", None, Some(&ck_b), None).await;
    assert_eq!(r.status, 200);
    assert!(!r.corpo.contains(&slug));
    // Ações de B sobre o slug de A: 404 e nada muda em A.
    assert_eq!(post_form(&app, &format!("/fluxos/{slug}/pausar"), &ck_b, "pausado=true").await.status, 404);
    assert_eq!(post_form(&app, &format!("/fluxos/{slug}/notas"), &ck_b, "notas=invasao").await.status, 404);
    assert_eq!(painel_post(&app, &format!("/fluxos/{slug}/rodar"), &ck_b, None).await.status, 404);
    let f = db.query_one("SELECT pausado, notas FROM fluxos WHERE slug=$1", &[&slug]).await.unwrap();
    assert!(!f.get::<_, bool>(0));
    assert_eq!(f.get::<_, String>(1), "");
    let n: i64 = db.query_one("SELECT count(*) FROM comandos WHERE fluxo=$1", &[&slug]).await.unwrap().get(0);
    assert_eq!(n, 1, "B enfileirou comando no fluxo de A");

    // API com o token de B: não vê pausados nem comandos de A, não confirma comando de A, e ingest de execução de A é ignorado.
    let r = chamar(&app, "GET", "/api/agente/estado", Some(&tok_b), None, None).await;
    let v: Value = serde_json::from_str(&r.corpo).unwrap();
    assert_eq!(v, json!({ "pausados": [], "comandos": [] }), "estado de B mostrou algo de A");
    let r = chamar(&app, "POST", &format!("/api/agente/comandos/{id_cmd}/confirmar"), Some(&tok_b), None, Some((JSON, r#"{"ok":true}"#))).await;
    assert_eq!(r.status, 404);
    let pend: bool = db.query_one("SELECT entregue_em IS NULL FROM comandos WHERE id=$1", &[&id_cmd]).await.unwrap().get(0);
    assert!(pend);
    let r = ingest(&app, &tok_b, json!({ "execucoes": [exec_json(&format!("outra-{s}"), &slug, "sucesso")], "batimentos": [{ "fluxo": slug, "visto_em": "2026-11-30T10:05:00-03:00" }] })).await;
    let v: Value = serde_json::from_str(&r.corpo).unwrap();
    assert_eq!((v["execucoes"].as_i64(), v["ignoradas"].as_i64(), v["batimentos"].as_i64()), (Some(0), Some(1), Some(0)), "{}", r.corpo);
    let bat: bool = db.query_one("SELECT ultimo_batimento IS NULL FROM fluxos WHERE slug=$1 AND org_id=$2", &[&slug, &axapps(&db).await]).await.unwrap().get(0);
    assert!(bat, "batimento de B tocou o fluxo de A");

    // Mesmo slug e mesma chave em B são dados de B, separados.
    let r = ingest(&app, &tok_b, json!({ "fluxos": [fluxo_json(&slug)], "execucoes": [exec_json(&chave, &slug, "sucesso")] })).await;
    assert_eq!(r.status, 200, "{}", r.corpo);
    let linhas = db.query("SELECT org_id, status FROM execucoes WHERE chave=$1 ORDER BY org_id", &[&chave]).await.unwrap();
    assert_eq!(linhas.len(), 2);
    assert_eq!(linhas[0].get::<_, String>(1), "falha", "a execução de A foi sobrescrita");
    assert_eq!(linhas[1].get::<_, String>(1), "sucesso");
    // E agora B vê o próprio, A continua vendo o seu.
    assert!(chamar(&app, "GET", &format!("/fluxos/{slug}"), None, Some(&ck_b), None).await.corpo.contains("Fluxo"));
    assert_eq!(chamar(&app, "GET", &format!("/execucoes/{id_exec}"), None, Some(&ck_a), None).await.status, 200);
}

// ---------- tokens ----------

#[tokio::test]
async fn token_revogado_vencido_ou_desconhecido_da_401() {
    let Some(u) = url() else { return };
    let (app, db, s) = (app(&u), direto(&u).await, sfx());
    let org = nova_org(&u, &format!("tok-{s}")).await;
    let (ck, _) = sessao_com_papel(&u, org, "dono").await;
    let tok = token_org(&u, org, &["ingest", "leitura", "comandos"]).await;
    assert_eq!(chamar(&app, "GET", "/api/agente/estado", Some(&tok), None, None).await.status, 200);
    let id: i64 = db.query_one("SELECT id FROM tokens WHERE org_id=$1", &[&org]).await.unwrap().get(0);
    // Revoga pela tela, como o dono faria.
    let r = painel_post(&app, &format!("/config/tokens/{id}/revogar"), &ck, None).await;
    assert_eq!(r.status, 303);
    assert_eq!(chamar(&app, "GET", "/api/agente/estado", Some(&tok), None, None).await.status, 401);
    assert_eq!(ingest(&app, &tok, json!({})).await.status, 401);
    // Vencido.
    let tok2 = token_org(&u, org, &["leitura"]).await;
    db.execute("UPDATE tokens SET expira_em = now() - interval '1 minute' WHERE hash = $1", &[&tower_panel::auth::hash_token(&tok2)]).await.unwrap();
    assert_eq!(chamar(&app, "GET", "/api/agente/estado", Some(&tok2), None, None).await.status, 401);
    // Desconhecido e o valor em claro nunca fica no banco.
    assert_eq!(chamar(&app, "GET", "/api/agente/estado", Some("tw_nao_existe"), None, None).await.status, 401);
    let achou: i64 = db.query_one("SELECT count(*) FROM tokens WHERE hash = $1", &[&tok]).await.unwrap().get(0);
    assert_eq!(achou, 0);
    // A revogação ficou na auditoria.
    let a: i64 = db.query_one("SELECT count(*) FROM auditoria WHERE org_id=$1 AND acao='token_revogar'", &[&org]).await.unwrap().get(0);
    assert_eq!(a, 1);
}

#[tokio::test]
async fn escopos_do_token_valem_por_rota() {
    let Some(u) = url() else { return };
    let (app, s) = (app(&u), sfx());
    let org = nova_org(&u, &format!("esc-{s}")).await;
    let so_ingest = token_org(&u, org, &["ingest"]).await;
    let so_leitura = token_org(&u, org, &["leitura"]).await;
    let so_comandos = token_org(&u, org, &["comandos"]).await;
    let slug = format!("esc-{s}");
    assert_eq!(ingest(&app, &so_ingest, json!({ "fluxos": [fluxo_json(&slug)] })).await.status, 200);
    // Só ingest não lê estado nem confirma comando.
    assert_eq!(chamar(&app, "GET", "/api/agente/estado", Some(&so_ingest), None, None).await.status, 403);
    let r = chamar(&app, "POST", "/api/agente/comandos/1/confirmar", Some(&so_ingest), None, Some((JSON, r#"{"ok":true}"#))).await;
    assert_eq!(r.status, 403);
    // Só leitura não ingere.
    assert_eq!(chamar(&app, "GET", "/api/agente/estado", Some(&so_leitura), None, None).await.status, 200);
    assert_eq!(ingest(&app, &so_leitura, json!({})).await.status, 403);
    // Só comandos confirma (404: o id não existe nesta org), mas não lê nem ingere.
    let r = chamar(&app, "POST", "/api/agente/comandos/1/confirmar", Some(&so_comandos), None, Some((JSON, r#"{"ok":true}"#))).await;
    assert_eq!(r.status, 404);
    assert_eq!(chamar(&app, "GET", "/api/agente/estado", Some(&so_comandos), None, None).await.status, 403);
    assert_eq!(ingest(&app, &so_comandos, json!({})).await.status, 403);
    // Escopo fora da lista não existe.
    let db = direto(&u).await;
    let e = db.execute("INSERT INTO tokens (org_id, nome, hash, escopos) VALUES ($1, 'x', 'h-ruim', ARRAY['admin'])", &[&org]).await;
    assert!(e.is_err());
}

#[tokio::test]
async fn ultimo_uso_atualiza_no_maximo_uma_vez_por_minuto() {
    let Some(u) = url() else { return };
    let (app, db, s) = (app(&u), direto(&u).await, sfx());
    let org = nova_org(&u, &format!("uso-{s}")).await;
    let tok = token_org(&u, org, &["leitura"]).await;
    let uso = || async { db.query_one("SELECT ultimo_uso FROM tokens WHERE org_id=$1", &[&org]).await.unwrap().get::<_, Option<chrono::DateTime<chrono::Utc>>>(0) };
    assert!(uso().await.is_none());
    chamar(&app, "GET", "/api/agente/estado", Some(&tok), None, None).await;
    let primeiro = uso().await.expect("primeiro uso grava");
    chamar(&app, "GET", "/api/agente/estado", Some(&tok), None, None).await;
    assert_eq!(uso().await, Some(primeiro), "segunda chamada no mesmo minuto não escreve");
    db.execute("UPDATE tokens SET ultimo_uso = ultimo_uso - interval '2 minutes' WHERE org_id=$1", &[&org]).await.unwrap();
    chamar(&app, "GET", "/api/agente/estado", Some(&tok), None, None).await;
    assert!(uso().await.unwrap() > primeiro - chrono::Duration::minutes(1));
}

#[tokio::test]
async fn tela_de_tokens_mostra_o_valor_uma_vez() {
    let Some(u) = url() else { return };
    let (app, db, s) = (app(&u), direto(&u).await, sfx());
    let org = nova_org(&u, &format!("tela-{s}")).await;
    let (ck, _) = sessao_com_papel(&u, org, "dono").await;
    let r = post_form(&app, "/config/tokens", &ck, "nome=Agente+novo&ingest=1&leitura=1").await;
    assert_eq!(r.status, 200, "{}", r.corpo);
    let ini = r.corpo.find("tw_").expect("valor do token na resposta");
    let valor: String = r.corpo[ini..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
    assert_eq!(valor.len(), 3 + 48);
    // O token criado funciona com os escopos marcados, e só eles.
    assert_eq!(chamar(&app, "GET", "/api/agente/estado", Some(&valor), None, None).await.status, 200);
    assert_eq!(chamar(&app, "POST", "/api/agente/comandos/1/confirmar", Some(&valor), None, Some((JSON, r#"{"ok":true}"#))).await.status, 403);
    // Listar de novo não mostra o valor.
    let l = chamar(&app, "GET", "/config/tokens", None, Some(&ck), None).await;
    assert_eq!(l.status, 200);
    assert!(!l.corpo.contains(&valor));
    assert!(l.corpo.contains("Agente novo") && l.corpo.contains("ingest, leitura"));
    // Sem escopo ou sem nome: 400.
    assert_eq!(post_form(&app, "/config/tokens", &ck, "nome=x").await.status, 400);
    assert_eq!(post_form(&app, "/config/tokens", &ck, "nome=&ingest=1").await.status, 400);
    let a: i64 = db.query_one("SELECT count(*) FROM auditoria WHERE org_id=$1 AND acao='token_criar'", &[&org]).await.unwrap().get(0);
    assert_eq!(a, 1);
}

// ---------- papéis ----------

#[tokio::test]
async fn papeis_leitor_operador_dono() {
    let Some(u) = url() else { return };
    let (app, db, s) = (app(&u), direto(&u).await, sfx());
    let org = nova_org(&u, &format!("pap-{s}")).await;
    let tok = token_org(&u, org, &["ingest"]).await;
    let slug = format!("pap-{s}");
    assert_eq!(ingest(&app, &tok, json!({ "fluxos": [fluxo_json(&slug)] })).await.status, 200);
    let (leitor, _) = sessao_com_papel(&u, org, "leitor").await;
    let (operador, _) = sessao_com_papel(&u, org, "operador").await;
    let (dono, _) = sessao_com_papel(&u, org, "dono").await;
    let f = |p: &str| format!("/fluxos/{slug}/{p}");

    // Leitor só vê.
    assert_eq!(chamar(&app, "GET", &format!("/fluxos/{slug}"), None, Some(&leitor), None).await.status, 200);
    assert!(!chamar(&app, "GET", &format!("/fluxos/{slug}"), None, Some(&leitor), None).await.corpo.contains("Rodar agora"));
    assert_eq!(post_form(&app, &f("pausar"), &leitor, "pausado=true").await.status, 403);
    assert_eq!(painel_post(&app, &f("rodar"), &leitor, None).await.status, 403);
    assert_eq!(chamar(&app, "GET", &f("rodar"), None, Some(&leitor), None).await.status, 403);
    assert_eq!(post_form(&app, &f("notas"), &leitor, "notas=x").await.status, 403);
    let pausado: bool = db.query_one("SELECT pausado FROM fluxos WHERE slug=$1 AND org_id=$2", &[&slug, &org]).await.unwrap().get(0);
    assert!(!pausado);
    // Leitor e operador não gerenciam nada.
    for ck in [&leitor, &operador] {
        for uri in ["/config/tokens", "/config/membros", "/auditoria"] {
            assert_eq!(chamar(&app, "GET", uri, None, Some(ck), None).await.status, 403, "{uri}");
        }
        assert_eq!(post_form(&app, "/config/tokens", ck, "nome=x&ingest=1").await.status, 403);
        assert_eq!(post_form(&app, "/config/membros", ck, "email=a@b.co&papel=dono").await.status, 403);
        assert_eq!(painel_post(&app, "/config/tokens/1/revogar", ck, None).await.status, 403);
    }
    // Operador pausa, roda e anota.
    assert_eq!(post_form(&app, &f("pausar"), &operador, "pausado=true").await.status, 303);
    assert_eq!(post_form(&app, &f("notas"), &operador, "notas=oi").await.status, 303);
    assert_eq!(painel_post(&app, &f("rodar"), &operador, None).await.status, 303);
    // Dono vê tudo.
    for uri in ["/config/tokens", "/config/membros", "/auditoria"] {
        assert_eq!(chamar(&app, "GET", uri, None, Some(&dono), None).await.status, 200, "{uri}");
    }
    let acoes: Vec<String> = db.query("SELECT acao FROM auditoria WHERE org_id=$1 ORDER BY id", &[&org]).await.unwrap().iter().map(|r| r.get(0)).collect();
    assert_eq!(acoes, vec!["pausar", "nota", "rodar"]);
    let aud = chamar(&app, "GET", "/auditoria", None, Some(&dono), None).await;
    assert!(aud.corpo.contains("pausar") && aud.corpo.contains("nota") && aud.corpo.contains(&slug));
}

// ---------- membros e seletor de organização ----------

#[tokio::test]
async fn convite_gera_senha_uma_vez_e_papeis_mudam() {
    let Some(u) = url() else { return };
    let (app, db, s) = (app(&u), direto(&u).await, sfx());
    let org = nova_org(&u, &format!("mem-{s}")).await;
    let (dono, dono_id) = sessao_com_papel(&u, org, "dono").await;
    let email = format!("Novo-{s}@Teste.Local");
    let r = post_form(&app, "/config/membros", &dono, &format!("email={}&papel=operador", email.replace('@', "%40"))).await;
    assert_eq!(r.status, 200, "{}", r.corpo);
    let ini = r.corpo.find("Senha inicial").expect("senha na resposta");
    let senha: String = r.corpo[ini..].split("<code>").nth(1).unwrap().split("</code>").next().unwrap().to_string();
    assert_eq!(senha.len(), 20);
    // A senha entra (e-mail em minúsculas) e a tela de membros não a mostra de novo.
    let email_min = email.to_lowercase();
    let ip = format!("ip-{s}");
    let login = chamar_h(&app, "POST", "/login", None, None, Some((FORM, &format!("email={}&senha={senha}", email.replace('@', "%40")))), &[("x-real-ip", ip.as_str())]).await;
    assert_eq!(login.status, 303, "{}", login.corpo);
    assert!(!chamar(&app, "GET", "/config/membros", None, Some(&dono), None).await.corpo.contains(&senha));
    let (uid, papel): (i64, String) = {
        let r = db.query_one("SELECT u.id, m.papel FROM usuarios u JOIN membros m ON m.usuario_id=u.id WHERE u.email=$1 AND m.org_id=$2", &[&email_min, &org]).await.unwrap();
        (r.get(0), r.get(1))
    };
    assert_eq!(papel, "operador");
    // Convidar de novo: já é membro, sem senha nova.
    let r = post_form(&app, "/config/membros", &dono, &format!("email={}&papel=leitor", email.replace('@', "%40"))).await;
    assert!(r.corpo.contains("já é membro") && !r.corpo.contains("Senha inicial"));
    // Muda o papel e remove.
    assert_eq!(post_form(&app, &format!("/config/membros/{uid}/papel"), &dono, "papel=leitor").await.status, 303);
    let p: String = db.query_one("SELECT papel FROM membros WHERE usuario_id=$1 AND org_id=$2", &[&uid, &org]).await.unwrap().get(0);
    assert_eq!(p, "leitor");
    assert_eq!(painel_post(&app, &format!("/config/membros/{uid}/remover"), &dono, None).await.status, 303);
    let n: i64 = db.query_one("SELECT count(*) FROM membros WHERE usuario_id=$1 AND org_id=$2", &[&uid, &org]).await.unwrap().get(0);
    assert_eq!(n, 0);
    // O último dono não sai nem rebaixa a si mesmo.
    let r = painel_post(&app, &format!("/config/membros/{dono_id}/remover"), &dono, None).await;
    assert!(r.corpo.contains("ao menos um dono"), "{}", r.corpo);
    let r = post_form(&app, &format!("/config/membros/{dono_id}/papel"), &dono, "papel=leitor").await;
    assert!(r.corpo.contains("ao menos um dono"));
    // Papel e e-mail inválidos.
    assert!(post_form(&app, "/config/membros", &dono, "email=sem-arroba&papel=leitor").await.corpo.contains("E-mail inválido"));
    assert!(post_form(&app, "/config/membros", &dono, "email=a%40b.co&papel=chefe").await.corpo.contains("Papel inválido"));
    // Membro de outra organização não é mexido por este dono.
    let outra = nova_org(&u, &format!("mem2-{s}")).await;
    let (_, alheio) = sessao_com_papel(&u, outra, "dono").await;
    assert_eq!(post_form(&app, &format!("/config/membros/{alheio}/papel"), &dono, "papel=leitor").await.status, 200);
    let p: String = db.query_one("SELECT papel FROM membros WHERE usuario_id=$1 AND org_id=$2", &[&alheio, &outra]).await.unwrap().get(0);
    assert_eq!(p, "dono");
    let acoes: i64 = db.query_one("SELECT count(*) FROM auditoria WHERE org_id=$1 AND acao LIKE 'membro_%'", &[&org]).await.unwrap().get(0);
    assert_eq!(acoes, 3);
}

#[tokio::test]
async fn usuario_com_duas_organizacoes_troca_pelo_seletor() {
    let Some(u) = url() else { return };
    let (app, db, s) = (app(&u), direto(&u).await, sfx());
    let (a, b) = (nova_org(&u, &format!("sa-{s}")).await, nova_org(&u, &format!("sb-{s}")).await);
    let (ck, uid) = sessao_com_papel(&u, a, "dono").await;
    let fora = nova_org(&u, &format!("sc-{s}")).await;
    for (org, slug) in [(a, format!("fa-{s}")), (b, format!("fb-{s}"))] {
        let t = token_org(&u, org, &["ingest"]).await;
        assert_eq!(ingest(&app, &t, json!({ "fluxos": [fluxo_json(&slug)] })).await.status, 200);
    }
    let home = chamar(&app, "GET", "/", None, Some(&ck), None).await;
    assert!(home.corpo.contains(&format!("fa-{s}")) && !home.corpo.contains(&format!("fb-{s}")));
    assert!(!home.corpo.contains("Trocar de organização"), "seletor só com 2+ organizações");
    db.execute("INSERT INTO membros (org_id, usuario_id, papel) VALUES ($1, $2, 'leitor')", &[&b, &uid]).await.unwrap();
    let home = chamar(&app, "GET", "/", None, Some(&ck), None).await;
    assert!(home.corpo.contains("Trocar de organização"));
    // Troca para B: passa a ver B, com o papel de B (leitor: 403 em tokens).
    assert_eq!(post_form(&app, "/org/trocar", &ck, &format!("org_id={b}")).await.status, 303);
    let home = chamar(&app, "GET", "/", None, Some(&ck), None).await;
    assert!(home.corpo.contains(&format!("fb-{s}")) && !home.corpo.contains(&format!("fa-{s}")));
    assert_eq!(chamar(&app, "GET", "/config/tokens", None, Some(&ck), None).await.status, 403);
    // Organização onde não é membro: negado, e a sessão continua em B.
    assert_eq!(post_form(&app, "/org/trocar", &ck, &format!("org_id={fora}")).await.status, 403);
    assert!(chamar(&app, "GET", "/", None, Some(&ck), None).await.corpo.contains(&format!("fb-{s}")));
    // Removido da organização ativa: a sessão deixa de valer.
    db.execute("DELETE FROM membros WHERE org_id=$1 AND usuario_id=$2", &[&b, &uid]).await.unwrap();
    assert_eq!(chamar(&app, "GET", "/", None, Some(&ck), None).await.status, 303);
}

// ---------- login e auditoria ----------

#[tokio::test]
async fn login_por_email_audita_ok_falho_e_sair() {
    let Some(u) = url() else { return };
    let (app, db) = (app(&u), direto(&u).await);
    let s = sfx();
    let org = nova_org(&u, &format!("log-{s}")).await;
    // Usuário com senha real.
    let senha = "senha-do-teste-login";
    let email = format!("login-{s}@teste.local");
    let hash = tower_panel::auth::hash_senha(senha);
    let uid: i64 = db.query_one("INSERT INTO usuarios (email, senha_hash) VALUES ($1, $2) RETURNING id", &[&email, &hash]).await.unwrap().get(0);
    db.execute("INSERT INTO membros (org_id, usuario_id, papel) VALUES ($1, $2, 'dono')", &[&org, &uid]).await.unwrap();
    assert!(hash.starts_with("$argon2id$"), "{hash}");
    let ip = format!("ip-{s}");
    let h = [("x-real-ip", ip.as_str())];
    let corpo = |e: &str, p: &str| format!("email={}&senha={p}", e.replace('@', "%40"));
    // Senha errada, e-mail errado, senha única antiga sem e-mail: 401 sem cookie.
    for c in [corpo(&email, "errada"), corpo(&format!("outro-{s}@teste.local"), senha), format!("senha={SENHA}")] {
        let r = chamar_h(&app, "POST", "/login", None, None, Some((FORM, &c)), &h).await;
        assert_eq!(r.status, 401, "{c}");
        assert!(r.set_cookie.is_none());
    }
    let r = chamar_h(&app, "POST", "/login", None, None, Some((FORM, &corpo(&email, senha))), &h).await;
    assert_eq!(r.status, 303);
    let ck = r.set_cookie.unwrap().split(';').next().unwrap().to_string();
    // A sessão guarda usuário e organização.
    let id = ck.split_once('=').unwrap().1.split('.').next().unwrap().to_string();
    let sess = db.query_one("SELECT usuario_id, org_id FROM sessoes WHERE id=$1", &[&id]).await.unwrap();
    assert_eq!((sess.get::<_, i64>(0), sess.get::<_, i64>(1)), (uid, org));
    assert_eq!(painel_post(&app, "/sair", &ck, None).await.status, 303);
    let acoes: Vec<String> = db.query("SELECT acao FROM auditoria WHERE org_id=$1 ORDER BY id", &[&org]).await.unwrap().iter().map(|r| r.get(0)).collect();
    assert_eq!(acoes, vec!["login_falho", "login_ok", "sair"]);
}

#[tokio::test]
async fn comando_confirmado_pelo_agente_vai_para_a_auditoria() {
    let Some(u) = url() else { return };
    let (app, db, s) = (app(&u), direto(&u).await, sfx());
    let org = nova_org(&u, &format!("cmd-{s}")).await;
    let tok = token_org(&u, org, &["ingest", "comandos"]).await;
    let (ck, _) = sessao_com_papel(&u, org, "operador").await;
    let slug = format!("c-{s}");
    ingest(&app, &tok, json!({ "fluxos": [fluxo_json(&slug)] })).await;
    painel_post(&app, &format!("/fluxos/{slug}/rodar"), &ck, None).await;
    let id: i64 = db.query_one("SELECT id FROM comandos WHERE org_id=$1", &[&org]).await.unwrap().get(0);
    let r = chamar(&app, "POST", &format!("/api/agente/comandos/{id}/confirmar"), Some(&tok), None, Some((JSON, r#"{"ok":true,"detalhe":"pid 7"}"#))).await;
    assert_eq!(r.status, 200);
    let l = db.query_one("SELECT token_id, usuario_id, alvo FROM auditoria WHERE org_id=$1 AND acao='comando_confirmado'", &[&org]).await.unwrap();
    let tid: i64 = db.query_one("SELECT id FROM tokens WHERE org_id=$1", &[&org]).await.unwrap().get(0);
    assert_eq!(l.get::<_, Option<i64>>(0), Some(tid));
    assert_eq!(l.get::<_, Option<i64>>(1), None);
    assert_eq!(l.get::<_, String>(2), id.to_string());
}

// ---------- ingest: lote e CSRF ----------

#[tokio::test]
async fn lote_sucesso_depois_rodando_fica_sucesso() {
    let Some(u) = url() else { return };
    let (app, db, s) = (app(&u), direto(&u).await, sfx());
    let slug = format!("lote-{s}");
    let k = format!("k-{s}");
    let mut rodando = exec_json(&k, &slug, "rodando");
    rodando["fim"] = Value::Null;
    rodando["codigo_saida"] = Value::Null;
    let r = ingest(&app, TOKEN, json!({ "fluxos": [fluxo_json(&slug)], "execucoes": [exec_json(&k, &slug, "sucesso"), rodando] })).await;
    assert_eq!(r.status, 200, "{}", r.corpo);
    let (st, fim): (String, bool) = {
        let r = db.query_one("SELECT status, fim IS NOT NULL FROM execucoes WHERE chave=$1", &[&k]).await.unwrap();
        (r.get(0), r.get(1))
    };
    assert_eq!((st.as_str(), fim), ("sucesso", true));
    // Falha depois de sucesso no mesmo lote continua valendo a última.
    let k2 = format!("k2-{s}");
    ingest(&app, TOKEN, json!({ "execucoes": [exec_json(&k2, &slug, "sucesso"), exec_json(&k2, &slug, "falha")] })).await;
    let st: String = db.query_one("SELECT status FROM execucoes WHERE chave=$1", &[&k2]).await.unwrap().get(0);
    assert_eq!(st, "falha");
}

#[tokio::test]
async fn csrf_aceita_x_forwarded_host() {
    let Some(u) = url() else { return };
    let app = app(&u);
    let ck = cookie_sessao(&u).await;
    let post = |extras: Vec<(&'static str, &'static str)>| {
        let (app, ck) = (app.clone(), ck.clone());
        async move { chamar_h(&app, "POST", "/fluxos/nao-existe/pausar", None, Some(&ck), Some((FORM, "pausado=true")), &extras).await.status }
    };
    // Atrás do proxy: Host interno, domínio público em x-forwarded-host.
    assert_eq!(post(vec![("origin", "https://torre.exemplo.app"), ("host", "interno:3000"), ("x-forwarded-host", "torre.exemplo.app")]).await, 404);
    assert_eq!(post(vec![("origin", "https://torre.exemplo.app"), ("x-forwarded-host", "torre.exemplo.app")]).await, 404);
    // Origem diferente de ambos, ou sem nada: 403.
    assert_eq!(post(vec![("origin", "https://malvado.exemplo"), ("host", "interno:3000"), ("x-forwarded-host", "torre.exemplo.app")]).await, 403);
    assert_eq!(post(vec![("origin", "https://torre.exemplo.app"), ("host", "interno:3000")]).await, 403);
    assert_eq!(post(vec![("x-forwarded-host", "torre.exemplo.app")]).await, 403);
    // Sec-Fetch-Site continua valendo, e cross-site continua barrado mesmo com host igual.
    assert_eq!(post(vec![("sec-fetch-site", "same-origin")]).await, 404);
    assert_eq!(post(vec![("sec-fetch-site", "cross-site"), ("origin", "https://torre.exemplo.app"), ("x-forwarded-host", "torre.exemplo.app")]).await, 403);
}

// ---------- banco novo: bootstrap, migração, torre-admin, verificação ----------

#[tokio::test]
async fn bootstrap_e_idempotente_em_duas_partidas() {
    let Some(u) = url() else { return };
    let novo = banco_novo(&u).await;
    let db = direto(&novo).await;
    let uma_partida = || async {
        let app = app(&novo);
        // Qualquer chamada que abra o banco dispara migração e bootstrap.
        let r = chamar(&app, "GET", "/api/agente/estado", Some(TOKEN), None, None).await;
        assert_eq!(r.status, 200, "{}", r.corpo);
        app
    };
    let app1 = uma_partida().await;
    let _app2 = uma_partida().await;
    let n = |t: &'static str| {
        let db = &db;
        async move { db.query_one(&format!("SELECT count(*) FROM {t}"), &[]).await.unwrap().get::<_, i64>(0) }
    };
    assert_eq!((n("usuarios").await, n("tokens").await, n("membros").await), (1, 1, 1));
    // Duas partidas simultâneas também não duplicam.
    let (a, b) = (app(&novo), app(&novo));
    let (r1, r2) = tokio::join!(chamar(&a, "GET", "/api/agente/estado", Some(TOKEN), None, None), chamar(&b, "GET", "/api/agente/estado", Some(TOKEN), None, None));
    assert_eq!((r1.status, r2.status), (200, 200));
    assert_eq!((n("usuarios").await, n("tokens").await), (1, 1));
    // O administrador é dono de axapps, com a senha atual e o e-mail configurado; o token tem os 3 escopos e só o hash fica guardado.
    let r = db.query_one("SELECT u.email, m.papel, o.slug FROM usuarios u JOIN membros m ON m.usuario_id=u.id JOIN organizacoes o ON o.id=m.org_id", &[]).await.unwrap();
    assert_eq!((r.get::<_, String>(0), r.get::<_, String>(1), r.get::<_, String>(2)), (ADMIN.to_string(), "dono".into(), "axapps".into()));
    let t = db.query_one("SELECT hash, escopos FROM tokens", &[]).await.unwrap();
    assert_eq!(t.get::<_, String>(0), tower_panel::auth::hash_token(TOKEN));
    assert_eq!(t.get::<_, Vec<String>>(1), vec!["ingest", "leitura", "comandos"]);
    let l = chamar_h(&app1, "POST", "/login", None, None, Some((FORM, &format!("email={ADMIN}&senha={SENHA}"))), &[("x-real-ip", "boot")]).await;
    assert_eq!(l.status, 303);
    // Depois de criar o usuário real, outro token e outro usuário, a partida não recria nada.
    db.execute("DELETE FROM tokens", &[]).await.unwrap();
    let _app3 = app(&novo);
    let r = chamar(&_app3, "GET", "/api/agente/estado", Some(TOKEN), None, None).await;
    assert_eq!(r.status, 200, "token ausente com usuário existente: o bootstrap registra o atual uma vez");
    assert_eq!(n("tokens").await, 1);
    assert_eq!(n("usuarios").await, 1);
}

#[tokio::test]
async fn migracao_0003_preserva_contagens_e_e_reexecutavel() {
    let Some(u) = url() else { return };
    let novo = banco_novo(&u).await;
    let d = direto(&novo).await;
    d.batch_execute(include_str!("../migrations/0001.sql")).await.unwrap();
    d.batch_execute(include_str!("../migrations/0002_seguro.sql")).await.unwrap();
    d.batch_execute(
        "CREATE TABLE IF NOT EXISTS schema_migrations (versao text PRIMARY KEY, aplicada_em timestamptz NOT NULL DEFAULT now());
         INSERT INTO schema_migrations (versao) VALUES ('0001'), ('0002_seguro');
         INSERT INTO fluxos (slug, nome) SELECT 'f' || g, 'F' || g FROM generate_series(1, 7) g;
         INSERT INTO execucoes (chave, fluxo, inicio, status) SELECT 'k' || g, 'f' || (g % 7 + 1), now(), 'sucesso' FROM generate_series(1, 30) g;
         INSERT INTO comandos (fluxo, acao) VALUES ('f1', 'rodar_agora'), ('f2', 'rodar_agora');
         INSERT INTO alertas (fluxo, tipo) VALUES ('f3', 'atrasado');
         INSERT INTO sessoes (id, expira_em) VALUES ('antiga', now() + interval '1 day');",
    )
    .await
    .unwrap();
    let contar = |t: &'static str| {
        let d = &d;
        async move { d.query_one(&format!("SELECT count(*) FROM {t}"), &[]).await.unwrap().get::<_, i64>(0) }
    };
    let antes = (contar("fluxos").await, contar("execucoes").await, contar("comandos").await, contar("alertas").await);
    assert_eq!(antes, (7, 30, 2, 1));
    drop(tower_panel::db::Db::new(&novo).client().await.expect("partida aplica a 0003"));
    let depois = (contar("fluxos").await, contar("execucoes").await, contar("comandos").await, contar("alertas").await);
    assert_eq!(antes, depois);
    // Tudo caiu em axapps, e a organização existe uma vez.
    for t in ["fluxos", "execucoes", "comandos", "alertas"] {
        let fora: i64 = d.query_one(&format!("SELECT count(*) FROM {t} WHERE org_id <> (SELECT id FROM organizacoes WHERE slug='axapps')"), &[]).await.unwrap().get(0);
        assert_eq!(fora, 0, "{t}");
    }
    assert_eq!(contar("organizacoes").await, 1);
    // Sessão antiga (sem usuário) foi revogada.
    let rev: bool = d.query_one("SELECT revogada_em IS NOT NULL FROM sessoes WHERE id='antiga'", &[]).await.unwrap().get(0);
    assert!(rev);
    // Reexecutar o SQL da 0003 à mão não muda contagens nem falha.
    d.batch_execute(include_str!("../migrations/0003_multiempresa.sql")).await.unwrap();
    let de_novo = (contar("fluxos").await, contar("execucoes").await, contar("comandos").await, contar("alertas").await, contar("organizacoes").await);
    assert_eq!(de_novo, (7, 30, 2, 1, 1));
    // Nada sem org_id: a coluna é NOT NULL e o slug vale por organização.
    assert!(d.batch_execute("INSERT INTO fluxos (slug, nome) VALUES ('sem-org', 'x')").await.is_err());
    d.batch_execute("INSERT INTO organizacoes (slug, nome) VALUES ('outra', 'Outra')").await.unwrap();
    d.batch_execute("INSERT INTO fluxos (org_id, slug, nome) VALUES ((SELECT id FROM organizacoes WHERE slug='outra'), 'f1', 'F1 da outra')").await.unwrap();
    assert!(d.batch_execute("INSERT INTO fluxos (org_id, slug, nome) VALUES ((SELECT id FROM organizacoes WHERE slug='outra'), 'f1', 'duplicado')").await.is_err());
}

#[tokio::test]
async fn torre_admin_cria_org_e_imprime_a_senha() {
    let Some(u) = url() else { return };
    let novo = banco_novo(&u).await;
    let s = sfx();
    let rodar = |args: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_torre-admin")).args(args).env("DATABASE_URL", &novo).output().expect("torre-admin")
    };
    let email = format!("Dona-{s}@Cliente.Com");
    let o = rodar(&["criar-org", "cliente", "Cliente SA", &email]);
    let saida = String::from_utf8_lossy(&o.stdout).to_string();
    assert!(o.status.success(), "{saida} {}", String::from_utf8_lossy(&o.stderr));
    let senha = saida.split("senha inicial (mostrada só agora): ").nth(1).expect("senha impressa").trim().to_string();
    assert_eq!(senha.len(), 20);
    // Repetir o slug ou passar slug/e-mail ruim falha sem mudar nada.
    assert!(!rodar(&["criar-org", "cliente", "Outra", "x@y.co"]).status.success());
    assert!(!rodar(&["criar-org", "Cliente Ruim", "X", "x@y.co"]).status.success());
    assert!(!rodar(&["criar-org", "ok", "X", "sem-arroba"]).status.success());
    assert!(!rodar(&["criar-org"]).status.success());
    // Usuário existente vira dono da nova org, sem senha nova.
    let o = rodar(&["criar-org", "segunda", "Segunda", &email]);
    assert!(o.status.success());
    assert!(!String::from_utf8_lossy(&o.stdout).contains("senha inicial"));
    // O dono entra com e-mail e senha e cai na própria organização, vazia.
    let app = app(&novo);
    let l = chamar_h(&app, "POST", "/login", None, None, Some((FORM, &format!("email={}&senha={senha}", email.replace('@', "%40")))), &[("x-real-ip", "adm")]).await;
    assert_eq!(l.status, 303, "{}", l.corpo);
    let ck = l.set_cookie.unwrap().split(';').next().unwrap().to_string();
    let home = chamar(&app, "GET", "/", None, Some(&ck), None).await;
    assert_eq!(home.status, 200);
    assert!(home.corpo.contains("Cliente SA") && home.corpo.contains("Trocar de organização"));
    let n: i64 = direto(&novo).await.query_one("SELECT count(*) FROM organizacoes", &[]).await.unwrap().get(0);
    assert_eq!(n, 3, "axapps + cliente + segunda");
}

#[derive(Default)]
struct Aviso(std::sync::Mutex<Vec<(i64, String)>>);
impl tower_panel::alertas::Notificador for Aviso {
    fn notificar<'a>(&'a self, a: &'a tower_panel::alertas::Aviso) -> tower_panel::alertas::Futuro<'a> {
        Box::pin(async move {
            if a.evento == tower_panel::alertas::Evento::Aberto {
                self.0.lock().unwrap().push((a.org_id, a.fluxo.clone()));
            }
            tower_panel::alertas::Entrega::Enviado
        })
    }
}

#[tokio::test]
async fn verificacao_agendada_percorre_cada_organizacao() {
    let Some(u) = url() else { return };
    let novo = banco_novo(&u).await;
    let mut cli = tower_panel::db::Db::new(&novo).client().await.unwrap();
    let d = direto(&novo).await;
    let a = axapps(&d).await;
    let b: i64 = d.query_one("INSERT INTO organizacoes (slug, nome) VALUES ('b', 'B') RETURNING id", &[]).await.unwrap().get(0);
    for org in [a, b] {
        d.execute("INSERT INTO fluxos (org_id, slug, nome, agenda, criado_em) VALUES ($1, 'mesmo-slug', 'x', '0 0 1 1 *', '2020-01-01T00:00:00Z')", &[&org]).await.unwrap();
    }
    let notif = Aviso::default();
    let r = tower_panel::alertas::verificar(&mut cli, chrono::Utc::now(), 90, &notif).await.unwrap();
    assert_eq!((r.atrasados, r.abertos), (2, 2));
    let mut avisos = notif.0.lock().unwrap().clone();
    avisos.sort();
    assert_eq!(avisos, vec![(a, "mesmo-slug".to_string()), (b, "mesmo-slug".to_string())]);
    let por_org: Vec<i64> = d.query("SELECT org_id FROM incidentes WHERE tipo='atrasado' ORDER BY org_id", &[]).await.unwrap().iter().map(|r| r.get(0)).collect();
    assert_eq!(por_org, vec![a, b]);
    // Segunda passada: nada novo. A retenção de uma organização não apaga a da outra.
    d.execute("INSERT INTO execucoes (org_id, chave, fluxo, inicio, status) VALUES ($1, 'velha', 'mesmo-slug', now() - interval '400 days', 'sucesso'), ($2, 'nova', 'mesmo-slug', now(), 'sucesso')", &[&a, &b]).await.unwrap();
    let r = tower_panel::alertas::verificar(&mut cli, chrono::Utc::now(), 90, &notif).await.unwrap();
    assert_eq!((r.abertos, r.execucoes_apagadas), (0, 1));
    let resta: i64 = d.query_one("SELECT count(*) FROM execucoes", &[]).await.unwrap().get(0);
    assert_eq!(resta, 1);
}
