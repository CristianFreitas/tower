//! 0014, onboarding em 4 passos: estado de cada passo pelos dados reais, evento de teste auditado, negado a leitor,
//! e o fluxo `tower-teste` fora da Operação, dos incidentes e dos agentes.
mod comum;

use chrono::Utc;
use comum::*;
use tower_panel::alertas::{self, NotificadorLog};
use tower_panel::dados::{self, Org};
use tower_panel::{Estado, router};

async fn direto(url: &str) -> tokio_postgres::Client {
    let (c, con) = tokio_postgres::connect(url, tokio_postgres::NoTls).await.expect("conexão de teste");
    tokio::spawn(con);
    c
}

fn sfx() -> String {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    format!("{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
}

async fn passo(app: &axum::Router, cookie: &str, n: u8) -> String {
    let r = chamar(app, "GET", "/conectar", None, Some(cookie), None).await;
    assert_eq!(r.status, 200);
    let ini = r.corpo.find(&format!("id=\"passo-{n}\"")).unwrap_or_else(|| panic!("sem passo {n}"));
    let resto = &r.corpo[ini..];
    let fim = resto[10..].find("class=\"passo\"").map(|i| i + 10).unwrap_or(resto.len().min(4000));
    resto[..fim].to_string()
}

async fn n_teste(c: &tokio_postgres::Client, org: i64) -> i64 {
    c.query_one("SELECT count(*) FROM fluxos WHERE org_id = $1 AND slug = 'tower-teste'", &[&org]).await.unwrap().get(0)
}

#[tokio::test]
async fn conectar_mostra_quatro_passos_com_estado_pelos_dados() {
    let Some(u) = url() else { return };
    garantir_base(&u).await;
    let org = nova_org(&u, &format!("o14a-{}", sfx())).await;
    let (cookie, _) = sessao_com_papel(&u, org, "dono").await;
    let app = router(Estado::novo(Ok(cfg(&u))));
    let r = chamar(&app, "GET", "/conectar", None, Some(&cookie), None).await;
    for n in 1..=4 {
        assert!(r.corpo.contains(&format!("id=\"passo-{n}\"")), "passo {n}");
    }
    assert!(r.corpo.contains("Agente local") && r.corpo.contains("Batimento de cron") && r.corpo.contains("Chamada direta"), "as 3 formas continuam");
    assert!(r.corpo.contains("script-src 'nonce-") == false, "CSP vai em cabeçalho, não no corpo");
    // org vazia: nada feito
    for n in 1..=4 {
        let t = passo(&app, &cookie, n).await;
        assert!(t.contains("Falta") && !t.contains("Feito"), "passo {n} vazio: {t}");
    }
    assert!(passo(&app, &cookie, 4).await.contains("Aguardando o primeiro evento"));
    // token de ingestão -> passo 1 feito; token só de leitura não conta
    let c = direto(&u).await;
    let _ = token_org(&u, org, &["leitura"]).await;
    assert!(passo(&app, &cookie, 1).await.contains("Falta"));
    let _ = token_org(&u, org, &["ingest"]).await;
    let t1 = passo(&app, &cookie, 1).await;
    assert!(t1.contains("Feito") && t1.contains("1 token de ingestão ativo"), "{t1}");
    // revogado deixa de contar
    c.execute("UPDATE tokens SET revogado_em = now() WHERE org_id = $1 AND 'ingest' = ANY(escopos)", &[&org]).await.unwrap();
    assert!(passo(&app, &cookie, 1).await.contains("Falta"));
    // fluxo real com agenda -> passos 2 e 3 feitos
    c.execute("INSERT INTO fluxos (org_id, slug, nome, agenda) VALUES ($1, 'real', 'real', '0 9 * * *')", &[&org]).await.unwrap();
    assert!(passo(&app, &cookie, 2).await.contains("Feito"));
    assert!(passo(&app, &cookie, 3).await.contains("Feito"));
    assert!(passo(&app, &cookie, 4).await.contains("Falta"), "sem sinal ainda");
    c.execute("UPDATE fluxos SET ultimo_batimento = now() - interval '5 minutes' WHERE org_id = $1 AND slug = 'real'", &[&org]).await.unwrap();
    let t4 = passo(&app, &cookie, 4).await;
    assert!(t4.contains("Feito") && t4.contains("Primeiro evento recebido há 5 min") && t4.contains("real"), "{t4}");
}

#[tokio::test]
async fn evento_de_teste_e_auditado_negado_a_leitor_e_some_da_operacao_e_dos_incidentes() {
    let Some(u) = url() else { return };
    garantir_base(&u).await;
    let c = direto(&u).await;
    let org = nova_org(&u, &format!("o14b-{}", sfx())).await;
    let (op, uid) = sessao_com_papel(&u, org, "operador").await;
    let (leitor, _) = sessao_com_papel(&u, org, "leitor").await;
    let app = router(Estado::novo(Ok(cfg(&u))));
    // leitor: 403, nada gravado
    let r = painel_post(&app, "/conectar/teste", &leitor, None).await;
    assert_eq!(r.status, 403, "{}", r.corpo);
    assert_eq!(n_teste(&c, org).await, 0);
    // sem origem do painel: 403 (CSRF)
    let r = chamar(&app, "POST", "/conectar/teste", None, Some(&op), None).await;
    assert_eq!(r.status, 403);
    assert_eq!(n_teste(&c, org).await, 0);
    // operador: grava batimento, audita e mostra
    let r = painel_post(&app, "/conectar/teste", &op, None).await;
    assert_eq!(r.status, 303, "{}", r.corpo);
    assert!(r.location.as_deref().unwrap_or("").starts_with("/conectar"));
    assert_eq!(n_teste(&c, org).await, 1);
    let bat: Option<chrono::DateTime<Utc>> = c.query_one("SELECT ultimo_batimento FROM fluxos WHERE org_id = $1 AND slug = 'tower-teste'", &[&org]).await.unwrap().get(0);
    assert!(bat.is_some_and(|b| (Utc::now() - b).num_seconds() < 30));
    let a = c.query("SELECT usuario_id, alvo FROM auditoria WHERE org_id = $1 AND acao = 'evento_teste'", &[&org]).await.unwrap();
    assert_eq!(a.len(), 1);
    assert_eq!(a[0].get::<_, i64>(0), uid);
    let r = chamar(&app, "GET", "/conectar?teste=ok", None, Some(&op), None).await;
    assert!(r.corpo.contains("Evento de teste enviado") && r.corpo.contains("Primeiro evento recebido") && r.corpo.contains("tower-teste"));
    // fora da Operação: título segue "Aguardando o primeiro evento" e o slug não aparece
    let r = chamar(&app, "GET", "/", None, Some(&op), None).await;
    assert!(r.corpo.contains("Aguardando o primeiro evento"), "Operação segue vazia");
    assert!(!r.corpo.contains("tower-teste"));
    assert!(dados::resumos(&c, Org(org)).await.unwrap().is_empty());
    // mesmo com agenda e sinal velho, não vira atrasado nem abre incidente
    c.execute("UPDATE fluxos SET agenda = '*/5 * * * *', criado_em = now() - interval '3 days', ultimo_batimento = now() - interval '2 days' WHERE org_id = $1 AND slug = 'tower-teste'", &[&org]).await.unwrap();
    let mut m = direto(&u).await;
    alertas::verificar_org(&mut m, Org(org), Utc::now(), 90, &NotificadorLog).await.unwrap();
    let inc: i64 = c.query_one("SELECT count(*) FROM incidentes WHERE org_id = $1", &[&org]).await.unwrap().get(0);
    assert_eq!(inc, 0, "tower-teste não gera incidente");
    // nem os agentes: Operations ligado não cita o fluxo de teste
    let gh = tower_panel::ferramentas::github::Cliente::com_base("http://127.0.0.1:1");
    for a in ["operations", "finops", "security"] {
        assert!(tower_panel::agentes::definir_ligado(&c, Org(org), a, true, uid).await.unwrap());
    }
    tower_panel::agentes::processar_org(&c, Org(org), &tower_panel::agentes::Deps { chave: None, github: &gh }, Utc::now()).await.unwrap();
    for ach in tower_panel::agentes::achados_abertos(&c, Org(org), None).await.unwrap() {
        assert!(!format!("{} {} {:?}", ach.titulo, ach.detalhe, ach.fluxo).contains("tower-teste"), "{}", ach.titulo);
    }
    let r = chamar(&app, "GET", "/agentes/operations", None, Some(&op), None).await;
    assert!(!r.corpo.contains("tower-teste"));
}
