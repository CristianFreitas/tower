//! Negativos do tester independente da tarefa 0014 (relatório semanal, onboarding em 4 passos, modo demonstração).
//! `#[ignore = "defeito: ..."]` prova um defeito confirmado; `#[ignore = "nota: ..."]`, comportamento discutível.
mod comum;

use chrono::{DateTime, Duration, TimeZone, Utc};
use comum::*;
use serde_json::json;
use std::sync::Arc;
use tower_panel::alertas::{self, NotificadorLog};
use tower_panel::dados::Org;
use tower_panel::{Estado, router};

const FORM: &str = "application/x-www-form-urlencoded";

async fn direto(url: &str) -> tokio_postgres::Client {
    let (c, con) = tokio_postgres::connect(url, tokio_postgres::NoTls).await.expect("conexão de teste");
    tokio::spawn(con);
    c
}

fn sfx() -> String {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    format!("{}-{}-{}", std::process::id(), Utc::now().timestamp_micros(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
}

fn z(a: i32, m: u32, d: u32, h: u32, mi: u32, s: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(a, m, d, h, mi, s).unwrap()
}

/// Banco próprio já migrado (a demo semeada nele não pode vazar para outros testes).
async fn base_nova(base: &str) -> String {
    let u = banco_novo(base).await;
    garantir_base(&u).await;
    u
}

async fn base_com_demo(base: &str) -> (String, i64) {
    let u = base_nova(base).await;
    let c = direto(&u).await;
    tower_panel::demo::semear(&c).await.expect("semear");
    let id = org_demo(&c).await;
    (u, id)
}

async fn org_demo(c: &tokio_postgres::Client) -> i64 {
    c.query_one("SELECT id FROM organizacoes WHERE slug = 'demo'", &[]).await.expect("org demo").get(0)
}

async fn n(c: &tokio_postgres::Client, sql: &str, org: i64) -> i64 {
    c.query_one(sql, &[&org]).await.unwrap().get(0)
}

fn app_com_relogio(u: &str, agora: DateTime<Utc>) -> axum::Router {
    router(Estado::completo(Ok(cfg(u)), Arc::new(NotificadorLog), Arc::new(move || agora)))
}

async fn para_demo(app: &axum::Router, cookie: &str, demo: i64) {
    let r = painel_post(app, "/org/trocar", cookie, Some((FORM, &format!("org_id={demo}")))).await;
    assert_eq!(r.status, 303, "{}", r.corpo);
}

// ---------------------------------------------------------------- demo

/// Retrato de tudo o que pertence à org (linha a linha): se uma escrita passar, o hash muda.
async fn retrato(c: &tokio_postgres::Client, org: i64) -> String {
    let mut out = String::new();
    for t in [
        "fluxos", "execucoes", "incidentes", "agentes", "agente_execucoes", "agente_achados", "tokens", "credenciais", "mudancas", "auditoria", "comandos", "membros", "lotes",
        "chamadas_ferramenta",
    ] {
        let q = format!("SELECT count(*)::text || ':' || md5(coalesce(string_agg(x::text, '|' ORDER BY x::text), '')) FROM {t} x WHERE x.org_id = $1");
        let v: String = c.query_one(&q, &[&org]).await.unwrap_or_else(|e| panic!("{t}: {e}")).get(0);
        out.push_str(&format!("{t}={v};"));
    }
    out
}

/// Toda rota POST do painel (lista de rotas de web.rs), com dono de outra org na demo, tem de dar 403 e não mexer em nada.
#[tokio::test]
async fn demo_toda_rota_post_de_escrita_da_403_e_nao_grava() {
    let Some(base) = url() else { return };
    let (u, demo) = base_com_demo(&base).await;
    let c = direto(&u).await;
    let app = router(Estado::novo(Ok(cfg(&u))));
    let outra = nova_org(&u, &format!("t14w-{}", sfx())).await;
    let (cookie, uid) = sessao_com_papel(&u, outra, "dono").await;
    para_demo(&app, &cookie, demo).await;
    let inc: i64 = c.query_one("SELECT id FROM incidentes WHERE org_id = $1 ORDER BY id LIMIT 1", &[&demo]).await.unwrap().get(0);
    let exec_ag: i64 = c.query_one("SELECT id FROM agente_execucoes WHERE org_id = $1 ORDER BY id LIMIT 1", &[&demo]).await.unwrap().get(0);
    let cred: i64 = c.query_one("SELECT id FROM credenciais WHERE org_id = $1 ORDER BY id LIMIT 1", &[&demo]).await.unwrap().get(0);
    let tok: i64 = c.query_one("SELECT id FROM tokens WHERE org_id = $1 ORDER BY id LIMIT 1", &[&demo]).await.unwrap().get(0);
    let antes = retrato(&c, demo).await;
    let rotas: Vec<(String, &str)> = vec![
        ("/fluxos/sync-orders/pausar".into(), "pausado=1"),
        ("/fluxos/sync-orders/rodar".into(), ""),
        ("/fluxos/sync-orders/notas".into(), "notas=invadido"),
        (format!("/incidentes/{inc}/encerrar"), "nota=invadido"),
        ("/config/tokens".into(), "nome=x&ingest=1&dias=30"),
        (format!("/config/tokens/{tok}/revogar"), ""),
        ("/config/membros".into(), "email=a@b.co&papel=dono"),
        (format!("/config/membros/{uid}/papel"), "papel=leitor"),
        (format!("/config/membros/{uid}/remover"), ""),
        ("/agentes/reliability/ligar".into(), "ligado=0"),
        ("/agentes/security/ligar".into(), "ligado=1"),
        ("/agentes/reliability/rodar".into(), ""),
        ("/agentes/finops/rodar".into(), ""),
        (format!("/agentes/reliability/execucoes/{exec_ag}/pausar"), ""),
        (format!("/agentes/reliability/execucoes/{exec_ag}/retomar"), ""),
        ("/conexoes/nova/github".into(), "nome=x&segredo=ghp_x"),
        (format!("/conexoes/nova/github/{cred}/repos"), "repos=a/b"),
        (format!("/conexoes/nova/github/{cred}/testar"), ""),
        (format!("/conexoes/{cred}/girar"), "segredo=ghp_x"),
        (format!("/conexoes/{cred}/revogar"), ""),
        ("/conectar/teste".into(), ""),
    ];
    for (uri, corpo) in &rotas {
        let r = painel_post(&app, uri, &cookie, Some((FORM, corpo))).await;
        assert_eq!(r.status, 403, "{uri}: {}", r.corpo.chars().take(200).collect::<String>());
        for m in ["PUT", "PATCH", "DELETE"] {
            let r = chamar_h(&app, m, uri, None, Some(&cookie), Some((FORM, corpo)), &[("sec-fetch-site", "same-origin")]).await;
            assert!(r.status == 403 || r.status == 405, "{m} {uri}: {}", r.status);
        }
    }
    assert_eq!(retrato(&c, demo).await, antes, "a demo não pode mudar");
    assert_eq!(n(&c, "SELECT count(*) FROM auditoria WHERE org_id = $1", outra).await, 0, "nada auditado na org de origem");
}

/// Papel maior na demo: mesmo com linha de membro `dono` (inserida à mão), a demo trata como leitor; nunca ganha escrita.
#[tokio::test]
async fn demo_membro_dono_no_banco_continua_leitor_virtual() {
    let Some(base) = url() else { return };
    let (u, demo) = base_com_demo(&base).await;
    let c = direto(&u).await;
    let app = router(Estado::novo(Ok(cfg(&u))));
    let (cookie, uid) = sessao_com_papel(&u, demo, "dono").await;
    let _ = uid;
    let antes = retrato(&c, demo).await;
    for (uri, corpo) in [("/config/tokens", "nome=x&ingest=1&dias=30"), ("/fluxos/sync-orders/pausar", "pausado=1"), ("/conectar/teste", ""), ("/agentes/reliability/rodar", "")] {
        let r = painel_post(&app, uri, &cookie, Some((FORM, corpo))).await;
        assert_eq!(r.status, 403, "{uri}");
    }
    for uri in ["/config/tokens", "/config/membros", "/conexoes"] {
        assert_eq!(chamar(&app, "GET", uri, None, Some(&cookie), None).await.status, 403, "GET {uri}");
    }
    let r = chamar(&app, "GET", "/", None, Some(&cookie), None).await;
    assert!(r.corpo.contains("Modo demonstração"));
    assert_eq!(retrato(&c, demo).await.replace(&antes, ""), "");
}

/// Trocar de org: usuário da demo não consegue ir para org alheia, e o seletor não lista org alheia.
#[tokio::test]
async fn demo_nao_abre_porta_para_org_alheia_nem_mistura_dados() {
    let Some(base) = url() else { return };
    let (u, demo) = base_com_demo(&base).await;
    let c = direto(&u).await;
    let app = router(Estado::novo(Ok(cfg(&u))));
    let a = nova_org(&u, &format!("t14a-{}", sfx())).await;
    let b = nova_org(&u, &format!("t14b-{}", sfx())).await;
    c.execute("INSERT INTO fluxos (org_id, slug, nome, agenda) VALUES ($1, 'segredo-da-b', 'segredo-da-b', '')", &[&b]).await.unwrap();
    c.execute("INSERT INTO organizacoes (slug, nome) VALUES ($1, 'Nome Secreto da Org C')", &[&format!("c-{}", sfx())]).await.unwrap();
    let (cookie, _) = sessao_com_papel(&u, a, "dono").await;
    para_demo(&app, &cookie, demo).await;
    // da demo, ir para a org B (não membro) é recusado e a sessão fica na demo
    let r = painel_post(&app, "/org/trocar", &cookie, Some((FORM, &format!("org_id={b}")))).await;
    assert_eq!(r.status, 403, "{}", r.corpo);
    let r = chamar(&app, "GET", "/", None, Some(&cookie), None).await;
    assert!(r.corpo.contains("Modo demonstração") && !r.corpo.contains("segredo-da-b"));
    assert!(!r.corpo.contains("Nome Secreto da Org C"), "seletor lista org alheia");
    assert_eq!(chamar(&app, "GET", "/fluxos/segredo-da-b", None, Some(&cookie), None).await.status, 404);
    // a demo não aparece nos dados da org B, nem o contrário
    let (cb, _) = sessao_com_papel(&u, b, "leitor").await;
    let r = chamar(&app, "GET", "/", None, Some(&cb), None).await;
    assert!(r.corpo.contains("segredo-da-b") && !r.corpo.contains("sync-orders") && !r.corpo.contains("deploy-check"));
    for uri in ["/relatorio?semana=2026-W51", "/conectar", "/agentes", "/permissoes"] {
        let r = chamar(&app, "GET", uri, None, Some(&cb), None).await;
        assert_eq!(r.status, 200, "{uri}");
        assert!(!r.corpo.contains("sync-orders") && !r.corpo.contains("demo-logistica"), "dado da demo vazou na org B em {uri}");
    }
    // org B sem ligação com a demo: ids da demo (incidente) dão 404 em B
    let inc: i64 = c.query_one("SELECT id FROM incidentes WHERE org_id = $1 LIMIT 1", &[&demo]).await.unwrap().get(0);
    assert_eq!(chamar(&app, "GET", &format!("/incidentes/{inc}"), None, Some(&cb), None).await.status, 404);
}

/// Dois arranques ao mesmo tempo (semear concorrente, banco novo e banco envelhecido): uma só org, sem duplicar.
#[tokio::test]
async fn demo_semear_concorrente_nao_duplica() {
    let Some(base) = url() else { return };
    let u = base_nova(&base).await;
    let (c1, c2, c3) = (direto(&u).await, direto(&u).await, direto(&u).await);
    let (a, b, d) = tokio::join!(tower_panel::demo::semear(&c1), tower_panel::demo::semear(&c2), tower_panel::demo::semear(&c3));
    a.expect("1");
    b.expect("2");
    d.expect("3");
    assert_eq!(c1.query_one("SELECT count(*) FROM organizacoes WHERE slug = 'demo'", &[]).await.unwrap().get::<_, i64>(0), 1);
    let demo = org_demo(&c1).await;
    assert_eq!(n(&c1, "SELECT count(*) FROM fluxos WHERE org_id = $1", demo).await, 11);
    let base_ex = n(&c1, "SELECT count(*) FROM execucoes WHERE org_id = $1", demo).await;
    let base_inc = n(&c1, "SELECT count(*) FROM incidentes WHERE org_id = $1", demo).await;
    // envelhecida + concorrente
    c1.execute("UPDATE execucoes SET inicio = inicio - interval '5 days', fim = fim - interval '5 days' WHERE org_id = $1", &[&demo]).await.unwrap();
    let (a, b) = tokio::join!(tower_panel::demo::semear(&c2), tower_panel::demo::semear(&c3));
    a.expect("4");
    b.expect("5");
    let demo2 = org_demo(&c1).await;
    assert_eq!(c1.query_one("SELECT count(*) FROM organizacoes WHERE demo", &[]).await.unwrap().get::<_, i64>(0), 1);
    assert_eq!(n(&c1, "SELECT count(*) FROM fluxos WHERE org_id = $1", demo2).await, 11);
    assert_eq!(n(&c1, "SELECT count(*) FROM execucoes WHERE org_id = $1", demo2).await, base_ex);
    assert_eq!(n(&c1, "SELECT count(*) FROM incidentes WHERE org_id = $1", demo2).await, base_inc);
}

/// Rejuvenescer só pode apagar a org demo: org real com dado antigo fica intacta.
#[tokio::test]
async fn demo_rejuvenescer_nao_apaga_outras_orgs() {
    let Some(base) = url() else { return };
    let (u, demo) = base_com_demo(&base).await;
    let c = direto(&u).await;
    let real = nova_org(&u, &format!("t14r-{}", sfx())).await;
    c.execute("INSERT INTO fluxos (org_id, slug, nome) VALUES ($1, 'f', 'f')", &[&real]).await.unwrap();
    c.execute("INSERT INTO execucoes (org_id, chave, fluxo, inicio, fim, status) VALUES ($1,'k','f', now() - interval '30 days', now() - interval '30 days', 'sucesso')", &[&real]).await.unwrap();
    let antes = retrato(&c, real).await;
    c.execute("UPDATE execucoes SET inicio = inicio - interval '9 days', fim = fim - interval '9 days' WHERE org_id = $1", &[&demo]).await.unwrap();
    tower_panel::demo::semear(&c).await.unwrap();
    assert_eq!(retrato(&c, real).await, antes);
    assert_eq!(n(&c, "SELECT count(*) FROM organizacoes WHERE id = $1", real).await, 1);
}

/// Org REAL com slug `demo` (demo = false) não pode ser apagada pela semente.
#[tokio::test]
async fn demo_org_real_com_slug_demo_nao_e_apagada() {
    let Some(base) = url() else { return };
    let u = base_nova(&base).await;
    let c = direto(&u).await;
    let real: i64 = c.query_one("INSERT INTO organizacoes (slug, nome) VALUES ('demo', 'Cliente Real') RETURNING id", &[]).await.unwrap().get(0);
    c.execute("INSERT INTO fluxos (org_id, slug, nome) VALUES ($1, 'f-real', 'f-real')", &[&real]).await.unwrap();
    let _ = tower_panel::demo::semear(&c).await;
    assert_eq!(n(&c, "SELECT count(*) FROM fluxos WHERE org_id = $1 AND slug = 'f-real'", real).await, 1, "org real apagada pela semente");
    assert_eq!(n(&c, "SELECT count(*) FROM organizacoes WHERE id = $1 AND NOT demo", real).await, 1);
}

/// Rejuvenescer com sessão ativa na demo: a semente não pode falhar (FK) nem deixar usuário preso.
#[tokio::test]
async fn demo_rejuvenescer_com_sessao_aberta_funciona_e_derruba_so_a_sessao_da_demo() {
    let Some(base) = url() else { return };
    let (u, demo) = base_com_demo(&base).await;
    let c = direto(&u).await;
    let app = router(Estado::novo(Ok(cfg(&u))));
    let outra = nova_org(&u, &format!("t14s-{}", sfx())).await;
    let (cookie, _) = sessao_com_papel(&u, outra, "leitor").await;
    para_demo(&app, &cookie, demo).await;
    let (cookie_outra, _) = sessao_com_papel(&u, outra, "leitor").await;
    c.execute("UPDATE execucoes SET inicio = inicio - interval '9 days', fim = fim - interval '9 days' WHERE org_id = $1", &[&demo]).await.unwrap();
    tower_panel::demo::semear(&c).await.expect("semear com sessão aberta");
    assert_eq!(chamar(&app, "GET", "/", None, Some(&cookie_outra), None).await.status, 200, "sessão da outra org intacta");
    let r = chamar(&app, "GET", "/", None, Some(&cookie), None).await;
    assert!(r.status == 200 || r.status == 303, "{}", r.status);
}

/// Defesa em profundidade: token de API de uma org demo (se um dia existir) escreve na demo.
#[tokio::test]
#[ignore = "nota: a trava da demo só olha sessão de painel; token com escopo ingest da org demo ainda grava em /api/ingest (hoje os tokens semeados têm hash sem valor em claro, então não é explorável)"]
async fn demo_token_de_api_da_demo_nao_deveria_gravar() {
    let Some(base) = url() else { return };
    let (u, demo) = base_com_demo(&base).await;
    let c = direto(&u).await;
    let app = router(Estado::novo(Ok(cfg(&u))));
    let t = token_org(&u, demo, &["ingest"]).await;
    let corpo = json!({"fluxos":[{"slug":"invasor","nome":"invasor"}]}).to_string();
    let r = chamar(&app, "POST", "/api/ingest", Some(&t), None, Some(("application/json", &corpo))).await;
    assert!(r.status >= 400, "{} {}", r.status, r.corpo);
    assert_eq!(n(&c, "SELECT count(*) FROM fluxos WHERE org_id = $1 AND slug = 'invasor'", demo).await, 0);
}

/// Seletor/GET da demo: a página de tokens e membros não vaza hash nem final4 para o leitor.
#[tokio::test]
async fn demo_leitor_nao_ve_hash_de_token_nem_credencial() {
    let Some(base) = url() else { return };
    let (u, demo) = base_com_demo(&base).await;
    let app = router(Estado::novo(Ok(cfg(&u))));
    let outra = nova_org(&u, &format!("t14h-{}", sfx())).await;
    let (cookie, _) = sessao_com_papel(&u, outra, "dono").await;
    para_demo(&app, &cookie, demo).await;
    for uri in ["/", "/permissoes", "/agentes", "/agentes/security", "/conectar", "/relatorio?semana=2026-W51", "/fluxos/sync-orders", "/analises"] {
        let r = chamar(&app, "GET", uri, None, Some(&cookie), None).await;
        assert!(r.status == 200 || r.status == 404, "{uri} {}", r.status);
        for proibido in ["demo-seed-hash", "a1b2c3d4e5", "\\x00"] {
            assert!(!r.corpo.contains(proibido), "{uri} vazou {proibido}");
        }
    }
}

// ---------------------------------------------------------------- onboarding / evento de teste

async fn mcp(app: &axum::Router, t: &str, nome: &str) -> String {
    let corpo = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":nome,"arguments":{}}}).to_string();
    chamar(app, "POST", "/mcp", Some(t), None, Some(("application/json", &corpo))).await.corpo
}

#[tokio::test]
async fn teste_sem_csrf_ou_por_leitor_ou_origem_errada_nao_grava() {
    let Some(base) = url() else { return };
    let u = base_nova(&base).await;
    let c = direto(&u).await;
    let app = router(Estado::novo(Ok(cfg(&u))));
    let org = nova_org(&u, &format!("t14t-{}", sfx())).await;
    let (op, _) = sessao_com_papel(&u, org, "operador").await;
    let (leitor, _) = sessao_com_papel(&u, org, "leitor").await;
    let sem = |s: &str| format!("SELECT count(*) FROM {s} WHERE org_id = $1");
    // sem Sec-Fetch-Site nem Origin; cross-site; Origin de outro host
    for extras in [vec![], vec![("sec-fetch-site", "cross-site")], vec![("sec-fetch-site", "same-site")], vec![("origin", "https://evil.example")], vec![("origin", "null")]] {
        let r = chamar_h(&app, "POST", "/conectar/teste", None, Some(&op), Some((FORM, "")), &extras).await;
        assert_eq!(r.status, 403, "{extras:?}");
    }
    // leitor, mesmo com origem certa
    assert_eq!(painel_post(&app, "/conectar/teste", &leitor, Some((FORM, ""))).await.status, 403);
    // GET na rota de escrita não grava
    let r = chamar(&app, "GET", "/conectar/teste", None, Some(&op), None).await;
    assert!(r.status == 405 || r.status == 404, "{}", r.status);
    // sem sessão
    let r = painel_post(&app, "/conectar/teste", "", Some((FORM, ""))).await;
    assert!(r.status == 303 || r.status == 401 || r.status == 403, "{}", r.status);
    assert_eq!(n(&c, &sem("fluxos"), org).await, 0);
    assert_eq!(n(&c, &sem("auditoria"), org).await, 0);
    // a tela do leitor não oferece o botão
    let r = chamar(&app, "GET", "/conectar", None, Some(&leitor), None).await;
    assert!(!r.corpo.contains("/conectar/teste"));
}

#[tokio::test]
async fn teste_em_rajada_e_concorrente_cria_um_fluxo_so_e_audita_cada_envio() {
    let Some(base) = url() else { return };
    let u = base_nova(&base).await;
    let c = direto(&u).await;
    let app = router(Estado::novo(Ok(cfg(&u))));
    let org = nova_org(&u, &format!("t14r-{}", sfx())).await;
    let (op, _) = sessao_com_papel(&u, org, "operador").await;
    let mut hs = Vec::new();
    for _ in 0..12 {
        let (app, op) = (app.clone(), op.clone());
        hs.push(tokio::spawn(async move { painel_post(&app, "/conectar/teste", &op, Some((FORM, ""))).await }));
    }
    for h in hs {
        let r = h.await.unwrap();
        assert_eq!(r.status, 303, "{}", r.corpo);
    }
    assert_eq!(n(&c, "SELECT count(*) FROM fluxos WHERE org_id = $1 AND slug = 'tower-teste'", org).await, 1);
    assert_eq!(n(&c, "SELECT count(*) FROM fluxos WHERE org_id = $1", org).await, 1);
    assert_eq!(n(&c, "SELECT count(*) FROM execucoes WHERE org_id = $1", org).await, 0, "evento de teste é só batimento");
    assert_eq!(n(&c, "SELECT count(*) FROM auditoria WHERE org_id = $1 AND acao = 'evento_teste'", org).await, 12);
}

#[tokio::test]
#[ignore = "nota: sem limite de taxa no evento de teste: cada clique grava uma linha de auditoria (cresce sem teto; operador pode inflar a auditoria)"]
async fn teste_em_rajada_nao_deveria_inflar_a_auditoria() {
    let Some(base) = url() else { return };
    let u = base_nova(&base).await;
    let c = direto(&u).await;
    let app = router(Estado::novo(Ok(cfg(&u))));
    let org = nova_org(&u, &format!("t14q-{}", sfx())).await;
    let (op, _) = sessao_com_papel(&u, org, "operador").await;
    for _ in 0..30 {
        painel_post(&app, "/conectar/teste", &op, Some((FORM, ""))).await;
    }
    assert!(n(&c, "SELECT count(*) FROM auditoria WHERE org_id = $1", org).await < 30);
}

/// `tower-teste` fora de Operação, incidentes, agentes, MCP, relatório e verificação; mesmo com execução falha e atrasada.
#[tokio::test]
async fn tower_teste_nao_aparece_em_lugar_nenhum() {
    let Some(base) = url() else { return };
    let u = base_nova(&base).await;
    let c = direto(&u).await;
    let agora = Utc::now();
    let app = router(Estado::novo(Ok(cfg(&u))));
    let app_rel = app_com_relogio(&u, agora + Duration::days(1));
    let org = nova_org(&u, &format!("t14x-{}", sfx())).await;
    let (op, uid) = sessao_com_papel(&u, org, "operador").await;
    let tok = token_org(&u, org, &["leitura"]).await;
    assert_eq!(painel_post(&app, "/conectar/teste", &op, Some((FORM, ""))).await.status, 303);
    // pior caso: o fluxo de teste com agenda, batimento antigo e execuções que falharam
    c.execute("UPDATE fluxos SET agenda = '*/5 * * * *', ultimo_batimento = now() - interval '3 days', criado_em = now() - interval '9 days' WHERE org_id = $1 AND slug = 'tower-teste'", &[&org]).await.unwrap();
    for i in 0..6 {
        c.execute("INSERT INTO execucoes (org_id, chave, fluxo, inicio, fim, status, codigo_saida) VALUES ($1, $2, 'tower-teste', now() - make_interval(hours => $3), now() - make_interval(hours => $3), 'falha', 1)", &[&org, &format!("k{i}"), &(i + 30)]).await.unwrap();
    }
    c.execute("INSERT INTO fluxos (org_id, slug, nome, agenda) VALUES ($1, 'real', 'real', '')", &[&org]).await.unwrap();
    c.execute("INSERT INTO execucoes (org_id, chave, fluxo, inicio, fim, status, codigo_saida) VALUES ($1, 'r1', 'real', now() - interval '1 hour', now() - interval '59 minutes', 'sucesso', 0)", &[&org]).await.unwrap();
    for a in ["reliability", "devops", "operations", "security", "finops"] {
        tower_panel::agentes::definir_ligado(&c, Org(org), a, true, uid).await.unwrap();
    }
    let mut cli = direto(&u).await;
    alertas::verificar_org(&mut cli, Org(org), Utc::now(), 365, &NotificadorLog).await.unwrap();
    let gh = tower_panel::ferramentas::github::Cliente::com_base("http://127.0.0.1:1");
    let d = tower_panel::agentes::Deps { chave: None, github: &gh };
    tower_panel::agentes::processar_org(&c, Org(org), &d, Utc::now()).await.unwrap();
    assert_eq!(n(&c, "SELECT count(*) FROM incidentes WHERE org_id = $1 AND fluxo = 'tower-teste'", org).await, 0, "incidente do fluxo de teste");
    let achados: i64 = n(&c, "SELECT count(*) FROM agente_achados WHERE org_id = $1 AND (titulo ILIKE '%tower-teste%' OR detalhe ILIKE '%tower-teste%')", org).await;
    assert_eq!(achados, 0, "achado de agente cita o fluxo de teste");
    let execs: i64 = n(&c, "SELECT count(*) FROM agente_execucoes WHERE org_id = $1 AND (objetivo ILIKE '%tower-teste%' OR alvo_id IN (SELECT id FROM incidentes WHERE org_id = $1 AND fluxo = 'tower-teste'))", org).await;
    assert_eq!(execs, 0);
    for uri in ["/", "/agentes", "/agentes/reliability", "/agentes/operations", "/agentes/finops", "/agentes/devops", "/agentes/security", "/relatorio?semana=2026-W01", "/analises", "/permissoes"] {
        let r = chamar(&app, "GET", uri, None, Some(&op), None).await;
        assert_eq!(r.status, 200, "{uri}");
        assert!(!r.corpo.contains("tower-teste"), "{uri} mostra o fluxo de teste");
    }
    let sem = chamar(&app_rel, "GET", &format!("/relatorio?semana={}", rotulo_semana(agora - Duration::hours(30))), None, Some(&op), None).await;
    assert!(!sem.corpo.contains("tower-teste") && sem.corpo.contains("1 execução"), "{}", sem.corpo);
    for ferramenta in ["listar_automacoes", "incidentes", "confiabilidade"] {
        let t = mcp(&app, &tok, ferramenta).await;
        assert!(!t.contains("tower-teste"), "MCP {ferramenta}: {t}");
    }
}

fn rotulo_semana(d: DateTime<Utc>) -> String {
    use chrono::Datelike;
    let w = d.with_timezone(&chrono_tz::America::Sao_Paulo).iso_week();
    format!("{}-W{:02}", w.year(), w.week())
}

#[tokio::test]
#[ignore = "nota: o slug tower-teste é reservado só por convenção; um fluxo REAL com esse slug some da Operação, do relatório, do MCP e (pior) dos alertas de falha/atraso, e o botão de teste sobrescreve nome/agenda dele"]
async fn fluxo_real_chamado_tower_teste_nao_deveria_sumir_dos_alertas() {
    let Some(base) = url() else { return };
    let u = base_nova(&base).await;
    let c = direto(&u).await;
    let org = nova_org(&u, &format!("t14y-{}", sfx())).await;
    c.execute("INSERT INTO fluxos (org_id, slug, nome, agenda, criado_em) VALUES ($1, 'tower-teste', 'Meu job de verdade', '*/5 * * * *', now() - interval '9 days')", &[&org]).await.unwrap();
    let mut cli = direto(&u).await;
    alertas::verificar_org(&mut cli, Org(org), Utc::now(), 365, &NotificadorLog).await.unwrap();
    assert_eq!(n(&c, "SELECT count(*) FROM incidentes WHERE org_id = $1", org).await, 1, "job real atrasado sem alerta");
}

#[tokio::test]
async fn onboarding_estado_dos_passos_nao_vem_de_outra_org() {
    let Some(base) = url() else { return };
    let u = base_nova(&base).await;
    let c = direto(&u).await;
    let app = router(Estado::novo(Ok(cfg(&u))));
    let a = nova_org(&u, &format!("t14oa-{}", sfx())).await;
    let b = nova_org(&u, &format!("t14ob-{}", sfx())).await;
    let _ = token_org(&u, a, &["ingest"]).await;
    c.execute("INSERT INTO fluxos (org_id, slug, nome, agenda, ultimo_batimento) VALUES ($1, 'x', 'x', '0 9 * * *', now())", &[&a]).await.unwrap();
    c.execute("INSERT INTO lotes (org_id, fluxo, lote, esperado, aberto_em, janela_ate) VALUES ($1, 'x', 'L', 1, now(), now())", &[&a]).await.unwrap();
    let (dono_b, _) = sessao_com_papel(&u, b, "dono").await;
    let r = chamar(&app, "GET", "/conectar", None, Some(&dono_b), None).await;
    assert_eq!(r.status, 200);
    assert!(!r.corpo.contains("Feito"), "passo feito de outra org");
    assert_eq!(r.corpo.matches("Falta").count(), 4);
    assert!(r.corpo.contains("Aguardando o primeiro evento"));
    // evento de teste de A não conta em B
    let (op_a, _) = sessao_com_papel(&u, a, "operador").await;
    assert_eq!(painel_post(&app, "/conectar/teste", &op_a, Some((FORM, ""))).await.status, 303);
    let r = chamar(&app, "GET", "/conectar", None, Some(&dono_b), None).await;
    assert!(!r.corpo.contains("Feito") && !r.corpo.contains("tower-teste</code>. A conexão"));
    // em A: o evento de teste vira passo 4 feito, mas não conta como fluxo (passo 2) nem como contrato (passo 3)
    let org_c = nova_org(&u, &format!("t14oc-{}", sfx())).await;
    let (op_c, _) = sessao_com_papel(&u, org_c, "operador").await;
    painel_post(&app, "/conectar/teste", &op_c, Some((FORM, ""))).await;
    let r = chamar(&app, "GET", "/conectar", None, Some(&op_c), None).await;
    let p4 = &r.corpo[r.corpo.find("id=\"passo-4\"").unwrap()..];
    assert!(p4.contains("Feito"), "passo 4 deveria estar feito");
    assert_eq!(r.corpo.matches("Feito").count(), 1, "só o passo 4 está feito");
    assert!(r.corpo.contains("Nenhum fluxo recebido ainda"));
}

#[tokio::test]
#[ignore = "nota: o passo 4 diz 'Primeiro evento recebido há N' mas mostra o ÚLTIMO sinal da org (GREATEST de batimento/execução do fluxo mais recente), não o primeiro"]
async fn onboarding_passo4_diz_primeiro_mas_mostra_o_ultimo() {
    let Some(base) = url() else { return };
    let u = base_nova(&base).await;
    let c = direto(&u).await;
    let app = router(Estado::novo(Ok(cfg(&u))));
    let org = nova_org(&u, &format!("t14p-{}", sfx())).await;
    c.execute("INSERT INTO fluxos (org_id, slug, nome) VALUES ($1, 'f', 'f')", &[&org]).await.unwrap();
    c.execute("INSERT INTO execucoes (org_id, chave, fluxo, inicio, fim, status) VALUES ($1,'a','f', now() - interval '10 days', now() - interval '10 days', 'sucesso'), ($1,'b','f', now() - interval '5 minutes', now() - interval '4 minutes', 'sucesso')", &[&org]).await.unwrap();
    let (cookie, _) = sessao_com_papel(&u, org, "dono").await;
    let r = chamar(&app, "GET", "/conectar", None, Some(&cookie), None).await;
    assert!(r.corpo.contains("10 dias"), "primeiro evento foi há 10 dias");
}

// ---------------------------------------------------------------- relatório

async fn org_relatorio(u: &str) -> (i64, String, tokio_postgres::Client) {
    let c = direto(u).await;
    let org = nova_org(u, &format!("t14rel-{}", sfx())).await;
    let (cookie, _) = sessao_com_papel(u, org, "leitor").await;
    (org, cookie, c)
}

async fn exec(c: &tokio_postgres::Client, org: i64, fluxo: &str, chave: &str, inicio: DateTime<Utc>, status: &str, log: &str) {
    let fim = (status != "rodando").then(|| inicio + Duration::minutes(2));
    c.execute("INSERT INTO execucoes (org_id, chave, fluxo, inicio, fim, status, codigo_saida, log_final) VALUES ($1,$2,$3,$4,$5,$6,0,$7)", &[&org, &chave, &fluxo, &inicio, &fim, &status, &log]).await.unwrap();
}

#[tokio::test]
async fn relatorio_semana_so_com_execucoes_rodando_ou_vazia_nao_divide_por_zero() {
    let Some(base) = url() else { return };
    let u = base_nova(&base).await;
    let (org, cookie, c) = org_relatorio(&u).await;
    c.execute("INSERT INTO fluxos (org_id, slug, nome) VALUES ($1,'a','a')", &[&org]).await.unwrap();
    exec(&c, org, "a", "r1", z(2026, 12, 15, 15, 0, 0), "rodando", "").await;
    exec(&c, org, "a", "r2", z(2026, 12, 16, 15, 0, 0), "rodando", "").await;
    c.execute("INSERT INTO incidentes (org_id, fluxo, tipo, estado, aberto_em, recuperado_em) VALUES ($1,'a','falhou','recuperado', $2, $3)", &[&org, &z(2026, 12, 15, 9, 0, 0), &z(2026, 12, 15, 8, 0, 0)]).await.unwrap(); // recuperado antes de abrir (dado ruim)
    let app = app_com_relogio(&u, z(2026, 12, 22, 15, 0, 0));
    for semana in ["2026-W51", "2026-W40"] {
        let r = chamar(&app, "GET", &format!("/relatorio?semana={semana}"), None, Some(&cookie), None).await;
        assert_eq!(r.status, 200, "{semana}");
        for ruim in ["NaN", "Infinity", "panicked", "-0,"] {
            assert!(!r.corpo.contains(ruim), "{semana}: {ruim}");
        }
    }
    let r = chamar(&app, "GET", "/relatorio?semana=2026-W51", None, Some(&cookie), None).await;
    assert!(r.corpo.contains("2 execuções") && !r.corpo.contains("com sucesso,"), "taxa sem execução terminada fica de fora: {}", r.corpo);
    assert!(r.corpo.contains("recuperado em 0 min") || r.corpo.contains("Tempo médio até recuperar: 0 min"), "recuperação negativa vira 0");
}

#[tokio::test]
async fn relatorio_entrada_hostil_em_semana_e_html_do_fluxo_escapado() {
    let Some(base) = url() else { return };
    let u = base_nova(&base).await;
    let (org, cookie, c) = org_relatorio(&u).await;
    let app = app_com_relogio(&u, z(2026, 12, 22, 15, 0, 0));
    let ruins = [
        "%3Cscript%3Ealert(1)%3C/script%3E", "2026-W51%00", "2026-W51'%20OR%20'1'='1", "2026-W51%0d%0aSet-Cookie:x=1", "..%2f..%2fetc%2fpasswd", "2026-W51%20", "%20", "2026-W-1", "2026-W5%C2%A0", "%EF%BC%92026-W51",
        "99999999999999999999-W01", "2026-W99999999999", "2026-W51-W52", "2026--W51", "0000-W01", "2026-W1", "٢٠٢٦-W٥١", &"9".repeat(5000),
    ];
    for ruim in ruins {
        let r = chamar(&app, "GET", &format!("/relatorio?semana={ruim}"), None, Some(&cookie), None).await;
        assert_eq!(r.status, 400, "{ruim:.40}");
        assert!(!r.corpo.contains("<script>alert"), "refletiu entrada");
    }
    // parâmetro repetido e outro parâmetro: não derruba
    let r = chamar(&app, "GET", "/relatorio?semana=2026-W51&semana=2026-W50", None, Some(&cookie), None).await;
    assert!(r.status == 200 || r.status == 400, "{}", r.status);
    let r = chamar(&app, "GET", "/relatorio?semana=2026-W51&x=1", None, Some(&cookie), None).await;
    assert_eq!(r.status, 200);
    // nome de fluxo com HTML sai escapado na tela e no texto (pre)
    let nome = "<img src=x onerror=alert(1)>";
    c.execute("INSERT INTO fluxos (org_id, slug, nome) VALUES ($1,$2,$2)", &[&org, &nome]).await.unwrap();
    exec(&c, org, nome, "h1", z(2026, 12, 16, 15, 0, 0), "falha", "").await;
    c.execute("INSERT INTO incidentes (org_id, fluxo, tipo, estado, aberto_em) VALUES ($1,$2,'falhou','aberto',$3)", &[&org, &nome, &z(2026, 12, 16, 15, 0, 0)]).await.unwrap();
    let r = chamar(&app, "GET", "/relatorio?semana=2026-W51", None, Some(&cookie), None).await;
    assert_eq!(r.status, 200);
    assert!(!r.corpo.contains("<img src=x"), "HTML do fluxo sem escape");
}

#[tokio::test]
async fn relatorio_texto_copiavel_nao_tem_segredo_nem_log_nem_detalhe() {
    let Some(base) = url() else { return };
    let u = base_nova(&base).await;
    let (org, cookie, c) = org_relatorio(&u).await;
    c.execute("INSERT INTO fluxos (org_id, slug, nome) VALUES ($1,'a','a')", &[&org]).await.unwrap();
    let log = "Authorization: Bearer abc123SEGREDO password=hunter2 postgres://u:senhaDB@h/db AKIAABCDEFGHIJKLMNOP";
    exec(&c, org, "a", "s1", z(2026, 12, 16, 15, 0, 0), "falha", log).await;
    c.execute("UPDATE execucoes SET log_final = $2, arquivo = '/home/segredo/caminho.log' WHERE org_id = $1", &[&org, &log]).await.unwrap();
    c.execute("INSERT INTO tokens (org_id, nome, hash, escopos) VALUES ($1, 'tok', 'hash-secreto-123', '{ingest}')", &[&org]).await.unwrap();
    c.execute("INSERT INTO incidentes (org_id, fluxo, tipo, estado, aberto_em, nota) VALUES ($1,'a','falhou','aberto',$2,'NOTA-PRIVADA senha=xyz')", &[&org, &z(2026, 12, 16, 15, 0, 0)]).await.unwrap();
    c.execute("INSERT INTO agente_achados (org_id, agente, gravidade, titulo, detalhe, chave) VALUES ($1,'security','alta','Achado qualquer','DETALHE-PRIVADO password=hunter2','k1')", &[&org]).await.unwrap();
    let app = app_com_relogio(&u, z(2026, 12, 22, 15, 0, 0));
    let r = chamar(&app, "GET", "/relatorio?semana=2026-W51", None, Some(&cookie), None).await;
    assert_eq!(r.status, 200);
    for proibido in ["abc123SEGREDO", "hunter2", "senhaDB", "AKIAABCDEFGHIJKLMNOP", "hash-secreto", "NOTA-PRIVADA", "DETALHE-PRIVADO", "/home/segredo", "Authorization"] {
        assert!(!r.corpo.contains(proibido), "vazou {proibido}");
    }
}

#[tokio::test]
#[ignore = "nota: a contagem 'N trechos redigidos' conta o texto literal [REDIGIDO] que o próprio job escreve no log, então um job pode inflar/forjar o número"]
async fn relatorio_contagem_de_redigidos_nao_deveria_aceitar_marca_forjada() {
    let Some(base) = url() else { return };
    let u = base_nova(&base).await;
    let (org, cookie, c) = org_relatorio(&u).await;
    c.execute("INSERT INTO fluxos (org_id, slug, nome) VALUES ($1,'a','a')", &[&org]).await.unwrap();
    // via ingest o log passa por redigir; a marca escrita à mão por quem envia entra na conta
    let mut cli = direto(&u).await;
    let ing: tower_panel::dados::Ingest = serde_json::from_value(json!({"execucoes":[{"chave":"f","fluxo":"a","inicio":"2026-12-16T15:00:00Z","fim":"2026-12-16T15:01:00Z","status":"sucesso","codigo_saida":0,"log_final":"[REDIGIDO][REDIGIDO][REDIGIDO] nada foi redigido"}]})).unwrap();
    let _ = tower_panel::dados::ingerir(&mut cli, Org(org), &ing).await;
    let app = app_com_relogio(&u, z(2026, 12, 22, 15, 0, 0));
    let r = chamar(&app, "GET", "/relatorio?semana=2026-W51", None, Some(&cookie), None).await;
    assert!(!r.corpo.contains("3 trechos"), "marca forjada foi contada");
}

/// Fuso: execuções e incidentes na borda domingo 23:59:59 / segunda 00:00:00 de São Paulo; padrão logo após a meia-noite.
#[tokio::test]
async fn relatorio_borda_domingo_segunda_em_sao_paulo() {
    let Some(base) = url() else { return };
    let u = base_nova(&base).await;
    let (org, cookie, c) = org_relatorio(&u).await;
    c.execute("INSERT INTO fluxos (org_id, slug, nome) VALUES ($1,'a','a'), ($1,'b','b')", &[&org]).await.unwrap();
    // W51 = 14/12 a 20/12/2026. Domingo 20/12 23:59:59 SP = 21/12 02:59:59Z; segunda 00:00:00 SP = 03:00:00Z
    exec(&c, org, "a", "dom", z(2026, 12, 21, 2, 59, 59), "sucesso", "").await;
    exec(&c, org, "a", "seg", z(2026, 12, 21, 3, 0, 0), "falha", "").await;
    exec(&c, org, "a", "ini", z(2026, 12, 14, 3, 0, 0), "sucesso", "").await;
    exec(&c, org, "a", "antes", z(2026, 12, 14, 2, 59, 59), "falha", "").await;
    c.execute("INSERT INTO incidentes (org_id, fluxo, tipo, estado, aberto_em) VALUES ($1,'a','falhou','aberto',$2), ($1,'b','falhou','aberto',$3)", &[&org, &z(2026, 12, 21, 2, 59, 59), &z(2026, 12, 21, 3, 0, 0)]).await.unwrap();
    let app = app_com_relogio(&u, z(2026, 12, 21, 3, 30, 0)); // segunda 00:30 SP: o padrão é a semana que acabou de fechar
    let r = chamar(&app, "GET", "/relatorio", None, Some(&cookie), None).await;
    assert!(r.corpo.contains("semana 2026-W51"), "{}", &r.corpo[..r.corpo.len().min(400)]);
    assert!(r.corpo.contains("2 execuções, 100,0% com sucesso, 0 falhas."), "dom 23:59:59 e seg 00:00 em SP");
    assert!(r.corpo.contains("1 incidente aberto:"), "só o de domingo");
    assert!(!r.corpo.contains("Em andamento"));
    let r = chamar(&app, "GET", "/relatorio?semana=2026-W52", None, Some(&cookie), None).await;
    assert!(r.corpo.contains("1 execução, 0,0% com sucesso, 1 falha.") && r.corpo.contains("Em andamento"));
    // o horário mostrado no texto é de São Paulo
    let r = chamar(&app, "GET", "/relatorio?semana=2026-W51", None, Some(&cookie), None).await;
    assert!(r.corpo.contains("20/12 23:59"), "horário do incidente em SP");
}

/// Prova que passaria sem a mudança: org B só vê os próprios números mesmo quando A tem muito dado na mesma semana.
#[tokio::test]
async fn relatorio_org_b_com_dado_proprio_soma_so_o_proprio() {
    let Some(base) = url() else { return };
    let u = base_nova(&base).await;
    let (a, _, c) = org_relatorio(&u).await;
    let (b, cookie_b, _) = org_relatorio(&u).await;
    for org in [a, b] {
        c.execute("INSERT INTO fluxos (org_id, slug, nome) VALUES ($1,'mesmo-slug','mesmo-slug')", &[&org]).await.unwrap();
    }
    for i in 0..7 {
        exec(&c, a, "mesmo-slug", &format!("a{i}"), z(2026, 12, 16, 12, i, 0), "falha", "").await;
    }
    exec(&c, b, "mesmo-slug", "b1", z(2026, 12, 16, 12, 0, 0), "sucesso", "").await;
    c.execute("INSERT INTO incidentes (org_id, fluxo, tipo, estado, aberto_em) VALUES ($1,'mesmo-slug','falhou','aberto',$2)", &[&a, &z(2026, 12, 16, 12, 0, 0)]).await.unwrap();
    let app = app_com_relogio(&u, z(2026, 12, 22, 15, 0, 0));
    let r = chamar(&app, "GET", "/relatorio?semana=2026-W51", None, Some(&cookie_b), None).await;
    assert!(r.corpo.contains("1 execução, 100,0% com sucesso, 0 falhas."), "{}", r.corpo);
    assert!(r.corpo.contains("Nenhum incidente aberto nesta semana."));
}
