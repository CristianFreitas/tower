//! Negativos do tester independente da tarefa 0008. Exige DATABASE_URL_TEST (Postgres descartável).
mod comum;
use axum::Router;
use chrono::{DateTime, Duration, TimeZone, Utc};
use comum::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex, atomic::{AtomicBool, AtomicU64, Ordering}};
use tower_panel::alertas::{Aviso, Entrega, Evento, Futuro, Notificador};

const JSON: &str = "application/json";
const FORM: &str = "application/x-www-form-urlencoded";

fn hash(fluxo: &str, id: &str) -> String {
    hex::encode(Sha256::digest(format!("{fluxo}:{id}").as_bytes()))
}
fn hashes(fluxo: &str, de: usize, ate: usize) -> Vec<String> {
    (de..ate).map(|i| hash(fluxo, &format!("ID-{i}"))).collect()
}

#[derive(Default)]
struct Falso {
    avisos: Mutex<Vec<Aviso>>,
    tentativas: AtomicU64,
    falhar: AtomicBool,
    atraso_ms: AtomicU64,
}
impl Falso {
    fn eventos(&self) -> Vec<Evento> {
        self.avisos.lock().unwrap().iter().map(|a| a.evento).collect()
    }
}
impl Notificador for Falso {
    fn notificar<'a>(&'a self, a: &'a Aviso) -> Futuro<'a> {
        Box::pin(async move {
            self.tentativas.fetch_add(1, Ordering::SeqCst);
            let d = self.atraso_ms.load(Ordering::SeqCst);
            if d > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(d)).await;
            }
            if self.falhar.load(Ordering::SeqCst) {
                return Entrega::Falhou("falso".into());
            }
            self.avisos.lock().unwrap().push(a.clone());
            Entrega::Enviado
        })
    }
}

struct Cena {
    url: String,
    app: Router,
    notif: Arc<Falso>,
    relogio: Arc<Mutex<DateTime<Utc>>>,
    db: tokio_postgres::Client,
}
impl Cena {
    fn avanca(&self, min: i64) {
        *self.relogio.lock().unwrap() += Duration::minutes(min);
    }
    fn avanca_s(&self, s: i64) {
        *self.relogio.lock().unwrap() += Duration::seconds(s);
    }
    async fn post(&self, uri: &str, token: &str, corpo: Value) -> Resp {
        chamar(&self.app, "POST", uri, Some(token), None, Some((JSON, &corpo.to_string()))).await
    }
    async fn lote(&self, tok: &str, fluxo: &str, lote: &str, hs: &[String], janela: i64) -> Resp {
        self.post("/api/lotes", tok, json!({ "fluxo": fluxo, "lote": lote, "ids_hash": hs, "janela_min": janela })).await
    }
    async fn confirma(&self, tok: &str, fluxo: &str, lote: &str, hs: &[String]) -> Resp {
        self.post("/api/confirmacoes", tok, json!({ "fluxo": fluxo, "lote": lote, "ids_hash": hs })).await
    }
    async fn cron(&self) -> Resp {
        chamar(&self.app, "GET", "/api/tarefas/verificar", Some(CRON), None, None).await
    }
    async fn n(&self, sql: &str) -> i64 {
        self.db.query_one(sql, &[]).await.unwrap().get(0)
    }
}

async fn cena() -> Option<Cena> {
    let u = url()?;
    let novo = banco_novo(&u).await;
    garantir_base(&novo).await;
    let notif = Arc::new(Falso::default());
    let relogio = Arc::new(Mutex::new(Utc.with_ymd_and_hms(2026, 12, 20, 12, 0, 0).unwrap()));
    let r2 = relogio.clone();
    let app = tower_panel::router(tower_panel::Estado::completo(Ok(cfg(&novo)), notif.clone(), Arc::new(move || *r2.lock().unwrap())));
    let (db, con) = tokio_postgres::connect(&novo, tokio_postgres::NoTls).await.expect("conexão");
    tokio::spawn(con);
    Some(Cena { url: novo, app, notif, relogio, db })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn verificacoes_concorrentes_abrem_um_incidente_e_um_email() {
    let Some(c) = cena().await else { return };
    for rodada in 0..5 {
        let lote = format!("LC{rodada}");
        let hs = hashes("conc", rodada * 100, rodada * 100 + 10);
        c.lote(TOKEN, "conc", &lote, &hs, 1).await;
        c.confirma(TOKEN, "conc", &lote, &hs[..6]).await;
    }
    c.avanca(2);
    let (a, b, d, e, f, g) = tokio::join!(c.cron(), c.cron(), c.cron(), c.cron(), c.cron(), c.cron());
    for r in [&a, &b, &d, &e, &f, &g] {
        assert_eq!(r.status, 200, "{}", r.corpo);
    }
    assert_eq!(c.n("SELECT count(*) FROM incidentes").await, 5);
    assert_eq!(c.notif.eventos().len(), 5, "um e-mail de abertura por lote, nunca mais");
    assert_eq!(c.n("SELECT count(*) FROM incidentes WHERE notificado_em IS NOT NULL").await, 5);
    let hs = hashes("conc", 0, 10);
    let (x, y, z) = tokio::join!(c.confirma(TOKEN, "conc", "LC0", &hs[6..]), c.confirma(TOKEN, "conc", "LC0", &hs[6..]), c.cron());
    assert_eq!((x.status, y.status, z.status), (200, 200, 200));
    c.cron().await;
    let rec = c.notif.eventos().iter().filter(|e| **e == Evento::Recuperado).count();
    assert_eq!(rec, 1, "recuperação avisada uma vez");
    assert_eq!(c.n("SELECT count(*) FROM incidentes WHERE lote='LC0' AND estado='recuperado'").await, 1);
}

#[tokio::test]
async fn confirmacao_no_instante_exato_do_fim_da_janela() {
    let Some(c) = cena().await else { return };
    let hs = hashes("lim", 0, 4);
    assert_eq!(c.lote(TOKEN, "lim", "L1", &hs, 5).await.status, 200);
    c.confirma(TOKEN, "lim", "L1", &hs[..3]).await;
    c.avanca(5);
    c.avanca_s(-1);
    c.cron().await;
    assert_eq!(c.n("SELECT count(*) FROM incidentes").await, 0, "um segundo antes do fim não é incidente");
    c.avanca_s(1);
    let r = c.confirma(TOKEN, "lim", "L1", &hs[3..]).await;
    assert_eq!(r.status, 200, "{}", r.corpo);
    c.cron().await;
    assert_eq!(c.n("SELECT count(*) FROM incidentes").await, 0, "completo no limite da janela não gera incidente");
    assert!(c.notif.eventos().is_empty());
    let hs2 = hashes("lim", 10, 14);
    c.lote(TOKEN, "lim", "L2", &hs2, 5).await;
    c.confirma(TOKEN, "lim", "L2", &hs2[..2]).await;
    c.avanca(5);
    c.cron().await;
    assert_eq!(c.n("SELECT count(*) FROM incidentes WHERE lote='L2'").await, 1);
    assert_eq!(c.notif.eventos(), vec![Evento::Aberto]);
}

#[tokio::test]
async fn tres_levas_parciais_ate_recuperar() {
    let Some(c) = cena().await else { return };
    let hs = hashes("lev", 0, 30);
    c.lote(TOKEN, "lev", "L1", &hs, 5).await;
    c.confirma(TOKEN, "lev", "L1", &hs[..10]).await;
    c.avanca(6);
    c.cron().await;
    assert_eq!(c.notif.eventos(), vec![Evento::Aberto]);
    c.avanca(1);
    c.confirma(TOKEN, "lev", "L1", &hs[10..20]).await;
    c.cron().await;
    let r = c.db.query_one("SELECT estado, confirmado FROM incidentes WHERE lote='L1'", &[]).await.unwrap();
    assert_eq!((r.get::<_, String>(0), r.get::<_, i32>(1)), ("aberto".to_string(), 20));
    assert_eq!(c.notif.eventos(), vec![Evento::Aberto], "leva parcial não manda e-mail");
    c.avanca(1);
    c.confirma(TOKEN, "lev", "L1", &hs[20..29]).await;
    c.cron().await;
    assert_eq!(c.notif.eventos(), vec![Evento::Aberto]);
    c.avanca(1);
    c.confirma(TOKEN, "lev", "L1", &hs[29..]).await;
    c.cron().await;
    c.cron().await;
    assert_eq!(c.notif.eventos(), vec![Evento::Aberto, Evento::Recuperado]);
    assert_eq!(c.n("SELECT count(*) FROM incidentes WHERE estado='recuperado' AND recuperado_em IS NOT NULL AND confirmado=30").await, 1);
    let up: Vec<String> = hs.iter().map(|h| h.to_uppercase()).collect();
    let r = c.confirma(TOKEN, "lev", "L1", &up).await;
    let j: Value = serde_json::from_str(&r.corpo).unwrap();
    assert_eq!((j["confirmados"].as_i64(), j["ja_confirmados"].as_i64(), j["ignorados"].as_i64()), (Some(0), Some(30), Some(0)), "{}", r.corpo);
}

#[tokio::test]
async fn org_b_com_lote_de_mesmo_nome_nao_toca_a() {
    let Some(c) = cena().await else { return };
    let hs = hashes("mesmo", 0, 5);
    c.lote(TOKEN, "mesmo", "L1", &hs, 5).await;
    let b = nova_org(&c.url, "orgb-t8").await;
    let tb = token_org(&c.url, b, &["ingest", "leitura"]).await;
    assert_eq!(c.confirma(&tb, "mesmo", "L1", &hs).await.status, 404);
    assert_eq!(c.lote(&tb, "mesmo", "L1", &hs, 5).await.status, 200);
    assert_eq!(c.confirma(&tb, "mesmo", "L1", &hs).await.status, 200);
    let conf_a = c.n("SELECT count(*) FROM lote_confirmacoes WHERE org_id=(SELECT id FROM organizacoes WHERE slug='axapps')").await;
    assert_eq!(conf_a, 0, "confirmação de B não pode contar em A");
    c.avanca(10);
    c.cron().await;
    let aa = c.n("SELECT count(*) FROM incidentes WHERE org_id=(SELECT id FROM organizacoes WHERE slug='axapps') AND lote='L1'").await;
    let bb: i64 = c.db.query_one("SELECT count(*) FROM incidentes WHERE org_id=$1", &[&b]).await.unwrap().get(0);
    assert_eq!((aa, bb), (1, 0), "A abre incidente; B está completo");
    let id: i64 = c.db.query_one("SELECT id FROM incidentes WHERE lote='L1'", &[]).await.unwrap().get(0);
    let (ck_b, _) = sessao_com_papel(&c.url, b, "operador").await;
    let r = painel_post(&c.app, &format!("/incidentes/{id}/encerrar"), &ck_b, Some((FORM, "nota=invasao"))).await;
    assert_eq!(r.status, 404, "{}", r.corpo);
    assert_eq!(chamar(&c.app, "GET", &format!("/incidentes/{id}"), None, Some(&ck_b), None).await.status, 404);
    assert_eq!(c.n("SELECT count(*) FROM incidentes WHERE estado='aberto'").await, 1);
}

#[tokio::test]
async fn escopo_leitura_nao_grava_lote_e_leitor_nao_encerra() {
    let Some(c) = cena().await else { return };
    let org: i64 = c.db.query_one("SELECT id FROM organizacoes WHERE slug='axapps'", &[]).await.unwrap().get(0);
    let leitura = token_org(&c.url, org, &["leitura"]).await;
    let hs = hashes("esc", 0, 3);
    assert_eq!(c.lote(&leitura, "esc", "L1", &hs, 1).await.status, 403);
    assert_eq!(c.n("SELECT count(*) FROM lotes").await, 0);
    c.lote(TOKEN, "esc", "L1", &hs, 1).await;
    c.avanca(2);
    c.cron().await;
    let id: i64 = c.db.query_one("SELECT id FROM incidentes", &[]).await.unwrap().get(0);
    let (ck_leitor, _) = sessao_com_papel(&c.url, org, "leitor").await;
    let (ck_op, uid) = sessao_com_papel(&c.url, org, "operador").await;
    let uri = format!("/incidentes/{id}/encerrar");
    assert_eq!(painel_post(&c.app, &uri, &ck_leitor, Some((FORM, "nota=x"))).await.status, 403);
    assert_eq!(c.n("SELECT count(*) FROM auditoria WHERE acao='incidente_encerrado'").await, 0);
    assert_eq!(painel_post(&c.app, &uri, &ck_op, Some((FORM, "nota=feito%20a%20mao"))).await.status, 303);
    let aud = c.db.query_one("SELECT usuario_id, detalhe::text FROM auditoria WHERE acao='incidente_encerrado' AND alvo=$1", &[&id.to_string()]).await.unwrap();
    assert_eq!(aud.get::<_, i64>(0), uid);
    assert!(aud.get::<_, String>(1).contains("feito a mao"));
    c.confirma(TOKEN, "esc", "L1", &hs).await;
    c.cron().await;
    assert_eq!(c.n("SELECT count(*) FROM incidentes WHERE estado='encerrado_manual'").await, 1);
    assert_eq!(c.notif.eventos(), vec![Evento::Aberto]);
}

#[tokio::test]
async fn notificador_falhando_nao_derruba_rota_e_reenvia() {
    let Some(c) = cena().await else { return };
    let hs = hashes("nf", 0, 4);
    c.lote(TOKEN, "nf", "L1", &hs, 1).await;
    c.confirma(TOKEN, "nf", "L1", &hs[..1]).await;
    c.avanca(2);
    c.notif.falhar.store(true, Ordering::SeqCst);
    let r = c.confirma(TOKEN, "nf", "L1", &hs[1..2]).await;
    assert_eq!(r.status, 200, "{}", r.corpo);
    assert_eq!(c.cron().await.status, 200);
    assert_eq!(c.n("SELECT count(*) FROM incidentes WHERE notificado_em IS NULL").await, 1);
    assert!(c.notif.tentativas.load(Ordering::SeqCst) >= 2, "tentou de novo a cada verificação");
    c.notif.falhar.store(false, Ordering::SeqCst);
    c.cron().await;
    c.cron().await;
    assert_eq!(c.notif.eventos(), vec![Evento::Aberto]);
    c.notif.falhar.store(true, Ordering::SeqCst);
    assert_eq!(c.confirma(TOKEN, "nf", "L1", &hs[2..]).await.status, 200);
    assert_eq!(c.notif.eventos(), vec![Evento::Aberto]);
    c.notif.falhar.store(false, Ordering::SeqCst);
    c.cron().await;
    c.cron().await;
    assert_eq!(c.notif.eventos(), vec![Evento::Aberto, Evento::Recuperado]);
}

/// Caracterização (achado): o envio é aguardado dentro da rota de confirmação; provedor lento atrasa a resposta.
#[tokio::test]
async fn caracterizacao_envio_lento_segura_a_resposta_da_confirmacao() {
    let Some(c) = cena().await else { return };
    let hs = hashes("lento", 0, 2);
    c.lote(TOKEN, "lento", "L1", &hs, 1).await;
    c.avanca(2);
    c.notif.atraso_ms.store(1200, Ordering::SeqCst);
    let ini = std::time::Instant::now();
    let r = c.confirma(TOKEN, "lento", "L1", &hs[..1]).await;
    let dur = ini.elapsed();
    assert_eq!(r.status, 200);
    eprintln!("TESTER0008 confirmacao com notificador de 1,2 s levou {dur:?}");
    assert!(dur >= std::time::Duration::from_millis(1200), "se falhar aqui o envio deixou de bloquear a rota (bom)");
}

/// Caracterização (achado): lote reenviado com itens novos depois de recuperado não reabre incidente.
#[tokio::test]
async fn caracterizacao_reenvio_apos_recuperado_nao_reabre() {
    let Some(c) = cena().await else { return };
    let hs = hashes("reab", 0, 4);
    c.lote(TOKEN, "reab", "L1", &hs, 1).await;
    c.confirma(TOKEN, "reab", "L1", &hs[..2]).await;
    c.avanca(2);
    c.cron().await;
    c.confirma(TOKEN, "reab", "L1", &hs[2..]).await;
    assert_eq!(c.notif.eventos(), vec![Evento::Aberto, Evento::Recuperado]);
    let mais = hashes("reab", 10, 13);
    assert_eq!(c.lote(TOKEN, "reab", "L1", &mais, 1).await.status, 200);
    c.avanca(30);
    c.cron().await;
    let r = c.db.query_one("SELECT estado, esperado FROM incidentes WHERE lote='L1'", &[]).await.unwrap();
    let (estado, esp): (String, i32) = (r.get(0), r.get(1));
    eprintln!("TESTER0008 apos reenvio: estado={estado} esperado_do_incidente={esp} lote.esperado={}", c.n("SELECT esperado::bigint FROM lotes").await);
    assert_eq!(estado, "recuperado", "hoje: itens novos órfãos ficam sem alerta (índice único por lote)");
    assert_eq!(c.notif.eventos().len(), 2);
}

#[tokio::test]
async fn migracao_0004_reexecutavel_sem_perder_nem_duplicar_alertas() {
    let Some(c) = cena().await else { return };
    c.db.batch_execute(
        "INSERT INTO fluxos (org_id, slug, nome, notas) SELECT id, 'x', 'X', '' FROM organizacoes WHERE slug='axapps';
         INSERT INTO alertas (org_id, fluxo, tipo, aberto_em, resolvido_em) SELECT id, 'x', 'atrasado', now() - interval '2 days', now() - interval '1 day' FROM organizacoes WHERE slug='axapps';
         INSERT INTO alertas (org_id, fluxo, tipo, aberto_em) SELECT id, 'x', 'atrasado', now() - interval '1 hour' FROM organizacoes WHERE slug='axapps';",
    )
    .await
    .unwrap();
    for _ in 0..2 {
        c.db.batch_execute(include_str!("../migrations/0004_conciliacao.sql")).await.unwrap();
    }
    let n = c.n("SELECT count(*) FROM incidentes WHERE tipo='atrasado'").await;
    let ab = c.n("SELECT count(*) FROM incidentes WHERE tipo='atrasado' AND estado='aberto' AND notificado_em IS NOT NULL").await;
    let rec = c.n("SELECT count(*) FROM incidentes WHERE tipo='atrasado' AND estado='recuperado' AND recuperacao_notificada_em IS NOT NULL").await;
    assert_eq!((n, ab, rec), (2, 1, 1), "sem duplicar na reexecução nem e-mail retroativo");
}

#[tokio::test]
async fn email_nao_carrega_hash_nem_id() {
    let Some(c) = cena().await else { return };
    let hs = hashes("priv", 0, 3);
    c.lote(TOKEN, "priv", "L1", &hs, 1).await;
    c.avanca(2);
    c.cron().await;
    let a = c.notif.avisos.lock().unwrap()[0].clone();
    let (assunto, texto) = tower_panel::alertas::montar_email(&a);
    let tudo = format!("{assunto}\n{texto}\n{a:?}");
    for h in &hs {
        assert!(!tudo.contains(&h[..8]), "hash vazou no aviso");
    }
    assert!(!tudo.contains("ID-0"));
}
