//! 0014, modo demonstração: org `demo` semeada por `demo::semear` (idempotente; a migração 0010 só cria esquema), aberta a todo usuário como leitor virtual,
//! sem nenhuma escrita (403) e fora da verificação agendada e dos agentes.
mod comum;

use comum::*;
use tower_panel::auth;
use tower_panel::dados::{self, Org};
use tower_panel::{Estado, router};

async fn direto(url: &str) -> tokio_postgres::Client {
    let (c, con) = tokio_postgres::connect(url, tokio_postgres::NoTls).await.expect("conexão de teste");
    tokio::spawn(con);
    c
}

async fn org_demo(c: &tokio_postgres::Client) -> i64 {
    c.query_one("SELECT id FROM organizacoes WHERE slug = 'demo' AND demo", &[]).await.expect("org demo semeada").get(0)
}

/// Banco próprio com a demo semeada: a org demo aparece no seletor de todo usuário e não pode vazar para os testes antigos.
async fn base_com_demo(base: &str) -> String {
    let u = banco_novo(base).await;
    garantir_base(&u).await;
    let c = direto(&u).await;
    tower_panel::demo::semear(&c).await.expect("semear a demo");
    u
}

async fn contagens(c: &tokio_postgres::Client, org: i64) -> Vec<i64> {
    let mut v = Vec::new();
    for t in ["fluxos", "execucoes", "incidentes", "agente_execucoes", "agente_achados", "tokens", "credenciais", "mudancas"] {
        v.push(c.query_one(&format!("SELECT count(*) FROM {t} WHERE org_id = $1"), &[&org]).await.unwrap().get(0));
    }
    v
}

#[tokio::test]
async fn migracao_0010_so_cria_esquema_e_a_semente_e_idempotente_e_rejuvenesce() {
    let Some(u) = url() else { return };
    let nova = banco_novo(&u).await;
    let c = direto(&nova).await;
    let mut c2 = direto(&nova).await;
    tower_panel::db::migrar(&mut c2).await.expect("migrar banco novo");
    let n: i64 = c.query_one("SELECT count(*) FROM organizacoes WHERE slug = 'demo'", &[]).await.unwrap().get(0);
    assert_eq!(n, 0, "a migração não semeia a demo");
    tower_panel::demo::semear(&c).await.expect("semear");
    let org = org_demo(&c).await;
    let antes = contagens(&c, org).await;
    assert_eq!(antes[0], 11, "11 fluxos fictícios");
    assert!(antes[1] > 80 && antes[2] >= 5, "{antes:?}");
    let membros: i64 = c.query_one("SELECT count(*) FROM membros WHERE org_id = $1", &[&org]).await.unwrap().get(0);
    assert_eq!(membros, 0, "ninguém é membro da demo");
    let ligados: i64 = c.query_one("SELECT count(*) FROM agentes WHERE org_id = $1 AND ligado", &[&org]).await.unwrap().get(0);
    assert_eq!(ligados, 5);
    // semear de novo, e a migração reexecutada, não duplicam nem falham
    tower_panel::demo::semear(&c).await.expect("semear de novo");
    c.batch_execute(&std::fs::read_to_string(format!("{}/migrations/0010_demo.sql", env!("CARGO_MANIFEST_DIR"))).unwrap()).await.expect("0010 reexecutada");
    assert_eq!(org_demo(&c).await, org, "mesma organização");
    assert_eq!(contagens(&c, org).await, antes);
    // envelhecida (última execução com mais de 2 dias): refaz com horários novos
    c.execute("UPDATE execucoes SET inicio = inicio - interval '3 days', fim = fim - interval '3 days' WHERE org_id = $1", &[&org]).await.unwrap();
    tower_panel::demo::semear(&c).await.expect("semear envelhecida");
    let org2 = org_demo(&c).await;
    let recente: bool = c.query_one("SELECT max(inicio) > now() - interval '1 day' FROM execucoes WHERE org_id = $1", &[&org2]).await.unwrap().get(0);
    assert!(recente, "execuções refeitas relativas a agora");
    assert_eq!(contagens(&c, org2).await, antes);
    let n: i64 = c.query_one("SELECT count(*) FROM organizacoes WHERE slug = 'demo'", &[]).await.unwrap().get(0);
    assert_eq!(n, 1);
}

#[tokio::test]
async fn qualquer_usuario_entra_na_demo_como_leitor_e_nao_vira_membro() {
    let Some(u) = url() else { return };
    let u = base_com_demo(&u).await;
    let c = direto(&u).await;
    let demo = org_demo(&c).await;
    let app = router(Estado::novo(Ok(cfg(&u))));
    // dono de outra organização troca pelo seletor
    let outra = nova_org(&u, &format!("d14-{}", std::process::id())).await;
    let (cookie, uid) = sessao_com_papel(&u, outra, "dono").await;
    let r = painel_post(&app, "/org/trocar", &cookie, Some(("application/x-www-form-urlencoded", &format!("org_id={demo}")))).await;
    assert_eq!(r.status, 303, "{}", r.corpo);
    let r = chamar(&app, "GET", "/", None, Some(&cookie), None).await;
    assert_eq!(r.status, 200);
    assert!(r.corpo.contains("Modo demonstração") && r.corpo.contains("Dados fictícios") && r.corpo.contains("Cenário simulado"), "selos da demo");
    assert!(r.corpo.contains("Regras do modo demonstração"));
    assert!(r.corpo.contains("sync-orders") && r.corpo.contains("leitor"), "dados semeados, papel leitor");
    assert!(!r.corpo.contains("/config/tokens"), "nada de dono no menu da demo");
    let membro: i64 = c.query_one("SELECT count(*) FROM membros WHERE org_id = $1 AND usuario_id = $2", &[&demo, &uid]).await.unwrap().get(0);
    assert_eq!(membro, 0, "continua sem ser membro");
    // usuário sem nenhuma organização também entra (sessão direta na demo) e vê como leitor
    let email = format!("solto-{}@teste.local", chrono::Utc::now().timestamp_micros());
    let solto: i64 = c.query_one("INSERT INTO usuarios (email, senha_hash) VALUES ($1, 'x') RETURNING id", &[&email]).await.unwrap().get(0);
    let id = dados::criar_sessao(&c, solto, Org(demo), auth::VALIDADE_S).await.unwrap();
    let ck = format!("{}={}", auth::COOKIE, auth::assinar(SEGREDO, &id));
    let r = chamar(&app, "GET", "/fluxos/sync-orders", None, Some(&ck), None).await;
    assert_eq!(r.status, 200);
    // mas uma sessão numa organização comum sem ser membro continua inválida
    let id2 = dados::criar_sessao(&c, solto, Org(outra), auth::VALIDADE_S).await.unwrap();
    let ck2 = format!("{}={}", auth::COOKIE, auth::assinar(SEGREDO, &id2));
    let r = chamar(&app, "GET", "/", None, Some(&ck2), None).await;
    assert_eq!(r.status, 303);
    // voltar à própria organização funciona
    let r = painel_post(&app, "/org/trocar", &cookie, Some(("application/x-www-form-urlencoded", &format!("org_id={outra}")))).await;
    assert_eq!(r.status, 303);
    let r = chamar(&app, "GET", "/", None, Some(&cookie), None).await;
    assert!(!r.corpo.contains("Modo demonstração"));
}

#[tokio::test]
async fn escrita_na_demo_da_403_mesmo_para_dono_de_outra_org() {
    let Some(u) = url() else { return };
    let u = base_com_demo(&u).await;
    let c = direto(&u).await;
    let demo = org_demo(&c).await;
    let app = router(Estado::novo(Ok(cfg(&u))));
    let outra = nova_org(&u, &format!("d14w-{}", std::process::id())).await;
    let (cookie, _) = sessao_com_papel(&u, outra, "dono").await;
    let form = "application/x-www-form-urlencoded";
    let r = painel_post(&app, "/org/trocar", &cookie, Some((form, &format!("org_id={demo}")))).await;
    assert_eq!(r.status, 303);
    let antes = contagens(&c, demo).await;
    let audit_antes: i64 = c.query_one("SELECT count(*) FROM auditoria WHERE org_id = $1", &[&demo]).await.unwrap().get(0);
    for (uri, corpo) in [
        ("/fluxos/sync-orders/pausar", "pausado=1"),
        ("/fluxos/sync-orders/rodar", ""),
        ("/fluxos/sync-orders/notas", "notas=oi"),
        ("/config/tokens", "nome=x&validade=30&escopo_ingest=1"),
        ("/config/membros", "email=a@b.co&papel=leitor"),
        ("/agentes/reliability/rodar", ""),
        ("/agentes/reliability/ligar", "ligado=0"),
        ("/incidentes/1/encerrar", "nota=x"),
        ("/conectar/teste", ""),
    ] {
        let r = painel_post(&app, uri, &cookie, Some((form, corpo))).await;
        assert_eq!(r.status, 403, "{uri}: {}", r.corpo);
    }
    assert_eq!(contagens(&c, demo).await, antes, "nada mudou");
    let audit_depois: i64 = c.query_one("SELECT count(*) FROM auditoria WHERE org_id = $1", &[&demo]).await.unwrap().get(0);
    assert_eq!(audit_antes, audit_depois);
    let pausado: bool = c.query_one("SELECT pausado FROM fluxos WHERE org_id = $1 AND slug = 'sync-orders'", &[&demo]).await.unwrap().get(0);
    assert!(!pausado);
    // sair continua funcionando na demo
    let r = painel_post(&app, "/sair", &cookie, None).await;
    assert!(r.status == 303 || r.status == 302 || r.status == 200, "{}", r.status);
}

#[tokio::test]
async fn verificacao_agendada_nao_roda_agentes_nem_mexe_na_demo() {
    let Some(u) = url() else { return };
    let u = base_com_demo(&u).await;
    let c = direto(&u).await;
    let demo = org_demo(&c).await;
    // envelhece a última execução de cada agente da demo: numa org comum isso faria os periódicos rodarem de novo
    c.execute("UPDATE agente_execucoes SET iniciada_em = iniciada_em - interval '2 days' WHERE org_id = $1", &[&demo]).await.unwrap();
    let antes = contagens(&c, demo).await;
    let ex_antes: i64 = c.query_one("SELECT count(*) FROM execucoes WHERE org_id = $1", &[&demo]).await.unwrap().get(0);
    let app = router(Estado::com_github(Ok(cfg(&u)), "http://127.0.0.1:1"));
    let r = chamar_h(&app, "GET", "/api/tarefas/verificar", Some(CRON), None, None, &[]).await;
    assert_eq!(r.status, 200, "{}", r.corpo);
    assert_eq!(contagens(&c, demo).await, antes, "nenhum agente, incidente ou achado novo na demo");
    let ex_depois: i64 = c.query_one("SELECT count(*) FROM execucoes WHERE org_id = $1", &[&demo]).await.unwrap().get(0);
    assert_eq!(ex_antes, ex_depois);
}
