//! 0013: a rota agendada de verificação registra o ciclo e roda os agentes periódicos. Fica em arquivo próprio porque a rota
//! processa todas as organizações e atropelaria os cenários montados dos outros testes.
mod comum;

use comum::*;
use tower_panel::{Estado, router};

#[tokio::test]
async fn rota_de_verificacao_registra_o_ciclo_e_roda_os_periodicos() {
    let Some(u) = url() else { return };
    garantir_base(&u).await;
    let (c, con) = tokio_postgres::connect(&u, tokio_postgres::NoTls).await.unwrap();
    tokio::spawn(con);
    let org = nova_org(&u, &format!("r13-{}", std::process::id())).await;
    c.execute("UPDATE agentes SET ligado = true WHERE org_id = $1 AND slug = 'security'", &[&org]).await.unwrap();
    let antes: i64 = c.query_one("SELECT count(*) FROM ciclos_verificacao", &[]).await.unwrap().get(0);
    let app = router(Estado::com_github(Ok(cfg(&u)), "http://127.0.0.1:1"));
    let r = chamar_h(&app, "GET", "/api/tarefas/verificar", Some(CRON), None, None, &[]).await;
    assert_eq!(r.status, 200, "{}", r.corpo);
    let depois: i64 = c.query_one("SELECT count(*) FROM ciclos_verificacao", &[]).await.unwrap().get(0);
    assert!(depois > antes, "ciclo registrado");
    let n: i64 = c.query_one("SELECT count(*) FROM agente_execucoes WHERE org_id = $1 AND agente = 'security' AND estado = 'concluida'", &[&org]).await.unwrap().get(0);
    assert_eq!(n, 1);
    let r2 = chamar_h(&app, "GET", "/api/tarefas/verificar", Some(CRON), None, None, &[]).await;
    assert_eq!(r2.status, 200);
    let n: i64 = c.query_one("SELECT count(*) FROM agente_execucoes WHERE org_id = $1 AND agente = 'security'", &[&org]).await.unwrap().get(0);
    assert_eq!(n, 1, "segunda chamada no mesmo dia não cria outra");
}
