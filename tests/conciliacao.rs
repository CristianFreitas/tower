//! 0008: conciliação de lotes, incidentes e alerta. Exige Postgres: DATABASE_URL_TEST. Cada teste usa um banco novo
//! (a verificação agendada percorre todas as organizações e não pode roubar avisos de outro teste).
mod comum;
use axum::Router;
use chrono::{DateTime, Duration, TimeZone, Utc};
use comum::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}};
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
    tentativas: Mutex<usize>,
    falhar: AtomicBool,
}

impl Falso {
    fn eventos(&self) -> Vec<(Evento, String)> {
        self.avisos.lock().unwrap().iter().map(|a| (a.evento, a.fluxo.clone())).collect()
    }
}

impl Notificador for Falso {
    fn notificar<'a>(&'a self, a: &'a Aviso) -> Futuro<'a> {
        Box::pin(async move {
            *self.tentativas.lock().unwrap() += 1;
            if self.falhar.load(Ordering::SeqCst) {
                return Entrega::Falhou("falso: fora do ar".into());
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
    fn t(&self) -> DateTime<Utc> {
        *self.relogio.lock().unwrap()
    }
    fn avanca(&self, min: i64) {
        let mut r = self.relogio.lock().unwrap();
        *r += Duration::minutes(min);
    }
    async fn post(&self, uri: &str, token: &str, corpo: Value) -> Resp {
        chamar(&self.app, "POST", uri, Some(token), None, Some((JSON, &corpo.to_string()))).await
    }
    async fn lote(&self, fluxo: &str, lote: &str, hs: &[String], janela: Option<i64>) -> Resp {
        let mut c = json!({ "fluxo": fluxo, "lote": lote, "ids_hash": hs });
        if let Some(j) = janela {
            c["janela_min"] = json!(j);
        }
        self.post("/api/lotes", TOKEN, c).await
    }
    async fn confirma(&self, fluxo: &str, lote: &str, hs: &[String]) -> Resp {
        self.post("/api/confirmacoes", TOKEN, json!({ "fluxo": fluxo, "lote": lote, "ids_hash": hs })).await
    }
    async fn cron(&self) -> Value {
        let r = chamar(&self.app, "GET", "/api/tarefas/verificar", Some(CRON), None, None).await;
        assert_eq!(r.status, 200, "{}", r.corpo);
        serde_json::from_str(&r.corpo).unwrap()
    }
    async fn pagina(&self, ck: &str, uri: &str) -> Resp {
        chamar(&self.app, "GET", uri, None, Some(ck), None).await
    }
    async fn org_a(&self) -> i64 {
        self.db.query_one("SELECT id FROM organizacoes WHERE slug='axapps'", &[]).await.unwrap().get(0)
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
    let (db, con) = tokio_postgres::connect(&novo, tokio_postgres::NoTls).await.expect("conexão de teste");
    tokio::spawn(con);
    Some(Cena { url: novo, app, notif, relogio, db })
}

async fn incidente_do_lote(c: &Cena, lote: &str) -> (i64, String, i32, i32) {
    let r = c.db.query_one("SELECT id, estado, esperado, confirmado FROM incidentes WHERE lote=$1", &[&lote]).await.unwrap();
    (r.get(0), r.get(1), r.get(2), r.get(3))
}

// ---------- cenário de referência ----------

#[tokio::test]
async fn cenario_120_113_7_de_ponta_a_ponta() {
    let Some(c) = cena().await else { return };
    let ck = cookie_sessao(&c.url).await;
    let t0 = c.t();
    let todos = hashes("pedidos", 0, 120);
    let r = c.lote("pedidos", "L100", &todos, Some(5)).await;
    assert_eq!(r.status, 200, "{}", r.corpo);
    let j: Value = serde_json::from_str(&r.corpo).unwrap();
    assert_eq!((j["esperado"].as_i64(), j["novos"].as_i64(), j["criado"].as_bool()), (Some(120), Some(120), Some(true)));
    let r = c.confirma("pedidos", "L100", &todos[..113]).await;
    assert_eq!(r.status, 200, "{}", r.corpo);
    let j: Value = serde_json::from_str(&r.corpo).unwrap();
    assert_eq!((j["confirmados"].as_i64(), j["ignorados"].as_i64(), j["confirmado_total"].as_i64()), (Some(113), Some(0), Some(113)));

    // Dentro da janela: aguardando confirmação, sem incidente e sem e-mail.
    c.avanca(4);
    let v = c.cron().await;
    assert_eq!(v["lotes_abertos"], 0);
    assert_eq!(c.db.query_one("SELECT count(*) FROM incidentes", &[]).await.unwrap().get::<_, i64>(0), 0);
    let lista = c.pagina(&ck, "/incidentes").await;
    assert_eq!(lista.status, 200);
    assert!(lista.corpo.contains("Aguardando confirmação") && lista.corpo.contains("113 de 120"), "{}", lista.corpo);
    assert!(c.notif.eventos().is_empty());

    // Janela vencida (relógio injetado): incidente aberto com 7 faltando.
    c.avanca(2);
    let v = c.cron().await;
    assert_eq!(v["lotes_abertos"], 1);
    let (id, estado, esperado, confirmado) = incidente_do_lote(&c, "L100").await;
    assert_eq!((estado.as_str(), esperado, confirmado), ("aberto", 120, 113));
    let tipo: String = c.db.query_one("SELECT tipo FROM incidentes WHERE id=$1", &[&id]).await.unwrap().get(0);
    assert_eq!(tipo, "resultado_parcial");
    // Segunda verificação não duplica nem reenvia.
    assert_eq!(c.cron().await["lotes_abertos"], 0);
    assert_eq!(c.notif.eventos(), vec![(Evento::Aberto, "pedidos".to_string())]);
    {
        let a = &c.notif.avisos.lock().unwrap()[0];
        assert_eq!((a.esperado, a.confirmado, a.lote.as_deref()), (120, 113, Some("L100")));
        assert!(a.link.ends_with(&format!("/incidentes/{id}")));
    }
    let home = c.pagina(&ck, "/").await;
    assert!(home.corpo.contains("1 fluxo precisa de você") && home.corpo.contains(&format!("/incidentes/{id}")), "{}", home.corpo);

    // Tela do incidente: 7 de 120, só os 8 primeiros caracteres dos faltantes, nunca o ID nem o hash inteiro.
    let det = c.pagina(&ck, &format!("/incidentes/{id}")).await;
    assert_eq!(det.status, 200);
    assert!(det.corpo.contains("7 de 120 sem confirmação"), "{}", det.corpo);
    for h in &todos[113..] {
        assert!(det.corpo.contains(&h[..8]), "faltante {} ausente", &h[..8]);
        assert!(!det.corpo.contains(h.as_str()), "hash inteiro vazou");
    }
    assert!(!det.corpo.contains(&todos[0][..8]) && !det.corpo.contains("ID-119"));
    assert!(det.corpo.contains("Janela encerrada com 113 de 120"));

    // Chegam os 7: recuperação comprovada na hora, com e-mail único.
    c.avanca(2);
    let r = c.confirma("pedidos", "L100", &todos[113..]).await;
    let j: Value = serde_json::from_str(&r.corpo).unwrap();
    assert_eq!((r.status, j["confirmado_total"].as_i64()), (200, Some(120)), "{}", r.corpo);
    let (_, estado, _, confirmado) = incidente_do_lote(&c, "L100").await;
    assert_eq!((estado.as_str(), confirmado), ("recuperado", 120));
    let rec: DateTime<Utc> = c.db.query_one("SELECT recuperado_em FROM incidentes WHERE id=$1", &[&id]).await.unwrap().get(0);
    assert_eq!(rec, c.t());
    c.cron().await;
    c.cron().await;
    assert_eq!(c.notif.eventos(), vec![(Evento::Aberto, "pedidos".to_string()), (Evento::Recuperado, "pedidos".to_string())]);
    let det = c.pagina(&ck, &format!("/incidentes/{id}")).await;
    assert!(det.corpo.contains("7 confirmações tardias"), "as 7 confirmações tardias aparecem agrupadas em uma linha");
    assert!(det.corpo.contains("Recuperado: todos os itens confirmados") && det.corpo.contains("Lote aberto"));
    let lista = c.pagina(&ck, "/incidentes").await;
    assert!(lista.corpo.contains("Recuperado"), "{}", lista.corpo);
    assert_eq!(t0 + Duration::minutes(8), c.t());
}

#[tokio::test]
async fn lote_completo_dentro_da_janela_nao_vira_incidente() {
    let Some(c) = cena().await else { return };
    let hs = hashes("f", 0, 10);
    c.lote("f", "L1", &hs, None).await;
    c.confirma("f", "L1", &hs).await;
    c.avanca(30);
    assert_eq!(c.cron().await["lotes_abertos"], 0);
    assert_eq!(c.db.query_one("SELECT count(*) FROM incidentes", &[]).await.unwrap().get::<_, i64>(0), 0);
    assert!(c.notif.eventos().is_empty());
}

#[tokio::test]
async fn reenvio_do_lote_e_idempotente() {
    let Some(c) = cena().await else { return };
    let hs = hashes("f", 0, 50);
    let a: Value = serde_json::from_str(&c.lote("f", "L1", &hs, Some(10)).await.corpo).unwrap();
    c.avanca(3);
    let b: Value = serde_json::from_str(&c.lote("f", "L1", &hs, Some(60)).await.corpo).unwrap();
    assert_eq!((b["novos"].as_i64(), b["esperado"].as_i64(), b["criado"].as_bool()), (Some(0), Some(50), Some(false)));
    assert_eq!(a["janela_ate"], b["janela_ate"], "reenvio não mexe na janela original");
    let mais: Vec<String> = hs.iter().take(10).cloned().chain(hashes("f", 50, 53)).collect();
    let d: Value = serde_json::from_str(&c.lote("f", "L1", &mais, None).await.corpo).unwrap();
    assert_eq!((d["novos"].as_i64(), d["esperado"].as_i64()), (Some(3), Some(53)));
    let n: i64 = c.db.query_one("SELECT count(*) FROM lote_itens", &[]).await.unwrap().get(0);
    let l: i64 = c.db.query_one("SELECT count(*) FROM lotes", &[]).await.unwrap().get(0);
    assert_eq!((n, l), (53, 1));
    // Hash repetido no mesmo corpo conta uma vez.
    let dup = vec![hs[0].clone(), hs[0].clone().to_uppercase()];
    let e: Value = serde_json::from_str(&c.lote("f", "L2", &dup, None).await.corpo).unwrap();
    assert_eq!(e["esperado"], 1);
}

#[tokio::test]
async fn validacao_de_entrada_e_escopo() {
    let Some(c) = cena().await else { return };
    let ok = hashes("f", 0, 3);
    c.lote("f", "L1", &ok, None).await;
    let ruins: Vec<(&str, Value)> = vec![
        ("hash curto", json!({ "fluxo": "f", "lote": "L1", "ids_hash": ["abc"] })),
        ("hash não hex", json!({ "fluxo": "f", "lote": "L1", "ids_hash": ["z".repeat(64)] })),
        ("ID cru no lugar do hash", json!({ "fluxo": "f", "lote": "L1", "ids_hash": ["PED-123"] })),
        ("vazio", json!({ "fluxo": "f", "lote": "L1", "ids_hash": [] })),
        ("fluxo inválido", json!({ "fluxo": "F x", "lote": "L1", "ids_hash": ok })),
        ("lote vazio", json!({ "fluxo": "f", "lote": " ", "ids_hash": ok })),
        ("janela 0", json!({ "fluxo": "f", "lote": "L1", "ids_hash": ok, "janela_min": 0 })),
        ("janela 1441", json!({ "fluxo": "f", "lote": "L1", "ids_hash": ok, "janela_min": 1441 })),
        ("sem campo", json!({ "fluxo": "f", "lote": "L1" })),
    ];
    for (nome, corpo) in &ruins {
        let r = c.post("/api/lotes", TOKEN, corpo.clone()).await;
        assert_eq!(r.status, 400, "lotes {nome}: {}", r.corpo);
        let mut conf = corpo.clone();
        if let Some(o) = conf.as_object_mut() {
            o.remove("janela_min");
        }
        if !nome.starts_with("janela") {
            assert_eq!(c.post("/api/confirmacoes", TOKEN, conf).await.status, 400, "confirmacoes {nome}");
        }
    }
    assert_eq!(c.post("/api/lotes", TOKEN, json!("texto")).await.status, 400);
    // Limite: 5.000 passa, 5.001 não.
    assert_eq!(c.lote("f", "grande", &hashes("f", 0, 5000), None).await.status, 200);
    let r = c.lote("f", "grande2", &hashes("f", 0, 5001), None).await;
    assert_eq!(r.status, 400, "{}", r.corpo);
    assert!(r.corpo.contains("5000"));
    assert_eq!(c.db.query_one("SELECT count(*) FROM lotes WHERE lote='grande2'", &[]).await.unwrap().get::<_, i64>(0), 0);
    // Lote que não existe: 404.
    assert_eq!(c.confirma("f", "nao-existe", &ok).await.status, 404);
    // Escopo e token.
    let org = c.org_a().await;
    let so_leitura = token_org(&c.url, org, &["leitura"]).await;
    for uri in ["/api/lotes", "/api/confirmacoes"] {
        let corpo = json!({ "fluxo": "f", "lote": "L1", "ids_hash": ok });
        assert_eq!(c.post(uri, &so_leitura, corpo.clone()).await.status, 403, "{uri}");
        assert_eq!(c.post(uri, "errado", corpo.clone()).await.status, 401, "{uri}");
        assert_eq!(chamar(&c.app, "POST", uri, None, None, Some((JSON, &corpo.to_string()))).await.status, 401, "{uri}");
    }
}

#[tokio::test]
async fn hash_alheio_e_ignorado() {
    let Some(c) = cena().await else { return };
    let hs = hashes("f", 0, 3);
    c.lote("f", "L1", &hs, None).await;
    let intruso = hash("f", "intruso");
    let r = c.confirma("f", "L1", &[hs[0].clone(), intruso.clone()]).await;
    let j: Value = serde_json::from_str(&r.corpo).unwrap();
    assert_eq!((r.status, j["confirmados"].as_i64(), j["ignorados"].as_i64(), j["confirmado_total"].as_i64()), (200, Some(1), Some(1), Some(1)), "{}", r.corpo);
    let r = c.confirma("f", "L1", &[hs[0].clone()]).await;
    let j: Value = serde_json::from_str(&r.corpo).unwrap();
    assert_eq!((j["confirmados"].as_i64(), j["ja_confirmados"].as_i64(), j["ignorados"].as_i64()), (Some(0), Some(1), Some(0)));
    let n: i64 = c.db.query_one("SELECT count(*) FROM lote_confirmacoes WHERE id_hash=$1", &[&intruso]).await.unwrap().get(0);
    assert_eq!(n, 0);
    // Hash de outro lote do mesmo fluxo também é alheio.
    c.lote("f", "L2", &hashes("f", 10, 12), None).await;
    let r = c.confirma("f", "L2", &[hs[1].clone()]).await;
    assert_eq!(serde_json::from_str::<Value>(&r.corpo).unwrap()["ignorados"], 1);
}

#[tokio::test]
async fn organizacao_b_nao_ve_nem_confirma_lote_de_a() {
    let Some(c) = cena().await else { return };
    let ck_a = cookie_sessao(&c.url).await;
    let hs = hashes("f", 0, 5);
    c.lote("f", "L1", &hs, Some(1)).await;
    c.confirma("f", "L1", &hs[..2]).await;
    c.avanca(2);
    c.cron().await;
    let (id_a, _, _, _) = incidente_do_lote(&c, "L1").await;

    let org_b = nova_org(&c.url, "empresa-b").await;
    let tok_b = token_org(&c.url, org_b, &["ingest"]).await;
    let (ck_b, _) = sessao_com_papel(&c.url, org_b, "dono").await;
    // B não confirma o lote de A (nem o enxerga: 404), mesmo com os hashes certos.
    let r = c.post("/api/confirmacoes", &tok_b, json!({ "fluxo": "f", "lote": "L1", "ids_hash": hs })).await;
    assert_eq!(r.status, 404, "{}", r.corpo);
    let (_, estado, _, conf) = incidente_do_lote(&c, "L1").await;
    assert_eq!((estado.as_str(), conf), ("aberto", 2));
    // B pode ter um lote com o mesmo nome, separado do de A.
    let r = c.post("/api/lotes", &tok_b, json!({ "fluxo": "f", "lote": "L1", "ids_hash": hashes("f", 100, 102) })).await;
    assert_eq!(r.status, 200, "{}", r.corpo);
    assert_eq!(serde_json::from_str::<Value>(&r.corpo).unwrap()["criado"], true);
    // Telas: B não vê o incidente de A nem na lista, nem pelo id.
    assert_eq!(c.pagina(&ck_b, &format!("/incidentes/{id_a}")).await.status, 404);
    let lista_b = c.pagina(&ck_b, "/incidentes").await;
    assert!(!lista_b.corpo.contains(&format!("/incidentes/{id_a}")));
    // B não encerra o incidente de A.
    let r = painel_post(&c.app, &format!("/incidentes/{id_a}/encerrar"), &ck_b, Some((FORM, "nota=x"))).await;
    assert_eq!(r.status, 404);
    // A continua vendo o seu.
    assert_eq!(c.pagina(&ck_a, &format!("/incidentes/{id_a}")).await.status, 200);
}

#[tokio::test]
async fn email_uma_vez_por_transicao_e_reenvia_so_se_falhou() {
    let Some(c) = cena().await else { return };
    let hs = hashes("f", 0, 4);
    c.lote("f", "L1", &hs, Some(1)).await;
    c.confirma("f", "L1", &hs[..3]).await;
    c.avanca(2);
    // Provedor fora do ar: a rota segue 200 e nada fica marcado como enviado.
    c.notif.falhar.store(true, Ordering::SeqCst);
    c.cron().await;
    assert_eq!(*c.notif.tentativas.lock().unwrap(), 1);
    let nulo: bool = c.db.query_one("SELECT notificado_em IS NULL FROM incidentes", &[]).await.unwrap().get(0);
    assert!(nulo);
    // Voltou: envia uma vez e nunca mais.
    c.notif.falhar.store(false, Ordering::SeqCst);
    c.cron().await;
    c.cron().await;
    c.avanca(5);
    c.cron().await;
    assert_eq!(c.notif.eventos(), vec![(Evento::Aberto, "f".to_string())]);
    // Recupera: um e-mail de recuperação, só um (mesmo com várias verificações e confirmações repetidas).
    c.confirma("f", "L1", &hs[3..]).await;
    c.confirma("f", "L1", &hs[3..]).await;
    c.cron().await;
    c.cron().await;
    assert_eq!(c.notif.eventos(), vec![(Evento::Aberto, "f".to_string()), (Evento::Recuperado, "f".to_string())]);
    // O destino da organização chega ao notificador.
    c.db.execute("UPDATE organizacoes SET alerta_email='ops@cliente.test' WHERE slug='axapps'", &[]).await.unwrap();
    c.lote("f", "L2", &hashes("f", 20, 22), Some(1)).await;
    c.avanca(2);
    c.cron().await;
    assert_eq!(c.notif.avisos.lock().unwrap().last().unwrap().para.as_deref(), Some("ops@cliente.test"));
}

#[tokio::test]
async fn encerramento_manual_exige_nota_e_papel() {
    let Some(c) = cena().await else { return };
    let org = c.org_a().await;
    let (ck_op, uid) = sessao_com_papel(&c.url, org, "operador").await;
    let (ck_leitor, _) = sessao_com_papel(&c.url, org, "leitor").await;
    let hs = hashes("f", 0, 4);
    c.lote("f", "L1", &hs, Some(1)).await;
    c.confirma("f", "L1", &hs[..2]).await;
    c.avanca(2);
    c.cron().await;
    let (id, _, _, _) = incidente_do_lote(&c, "L1").await;
    let uri = format!("/incidentes/{id}/encerrar");
    for corpo in ["nota=", "nota=%20%20%20", ""] {
        let r = painel_post(&c.app, &uri, &ck_op, Some((FORM, corpo))).await;
        assert_eq!(r.status, 400, "corpo {corpo:?}: {}", r.corpo);
    }
    assert_eq!(incidente_do_lote(&c, "L1").await.1, "aberto");
    assert_eq!(painel_post(&c.app, &uri, &ck_leitor, Some((FORM, "nota=feito"))).await.status, 403);
    // A tela do leitor não oferece o botão.
    assert!(!c.pagina(&ck_leitor, &format!("/incidentes/{id}")).await.corpo.contains("Encerrar incidente"));
    assert!(c.pagina(&ck_op, &format!("/incidentes/{id}")).await.corpo.contains("Encerrar incidente"));

    let r = painel_post(&c.app, &uri, &ck_op, Some((FORM, "nota=Cliente%20reprocessou%20por%20fora"))).await;
    assert_eq!(r.status, 303, "{}", r.corpo);
    let l = c.db.query_one("SELECT estado, nota, encerrado_por, encerrado_em IS NOT NULL FROM incidentes WHERE id=$1", &[&id]).await.unwrap();
    assert_eq!((l.get::<_, String>(0), l.get::<_, Option<String>>(1).as_deref(), l.get::<_, Option<i64>>(2), l.get::<_, bool>(3)), ("encerrado_manual".into(), Some("Cliente reprocessou por fora"), Some(uid), true));
    let aud: i64 = c.db.query_one("SELECT count(*) FROM auditoria WHERE acao='incidente_encerrado' AND alvo=$1 AND usuario_id=$2", &[&id.to_string(), &uid]).await.unwrap().get(0);
    assert_eq!(aud, 1);
    // Encerrar de novo: 409. Confirmação tardia não "recupera" nem manda e-mail de um incidente encerrado.
    assert_eq!(painel_post(&c.app, &uri, &ck_op, Some((FORM, "nota=de%20novo"))).await.status, 409);
    c.confirma("f", "L1", &hs[2..]).await;
    c.cron().await;
    assert_eq!(incidente_do_lote(&c, "L1").await.1, "encerrado_manual");
    assert_eq!(c.notif.eventos(), vec![(Evento::Aberto, "f".to_string())]);
    assert_eq!(c.cron().await["lotes_abertos"], 0);
}

#[tokio::test]
async fn alertas_de_atraso_da_0005_viram_incidentes_sem_perder_nada_nem_reavisar() {
    let Some(u) = url() else { return };
    let novo = banco_novo(&u).await;
    let (d, con) = tokio_postgres::connect(&novo, tokio_postgres::NoTls).await.unwrap();
    tokio::spawn(con);
    for sql in [include_str!("../migrations/0001.sql"), include_str!("../migrations/0002_seguro.sql"), include_str!("../migrations/0003_multiempresa.sql")] {
        d.batch_execute(sql).await.unwrap();
    }
    d.batch_execute(
        "CREATE TABLE IF NOT EXISTS schema_migrations (versao text PRIMARY KEY, aplicada_em timestamptz NOT NULL DEFAULT now());
         INSERT INTO schema_migrations (versao) VALUES ('0001'), ('0002_seguro'), ('0003_multiempresa');
         INSERT INTO fluxos (org_id, slug, nome, agenda, criado_em) SELECT id, 'velho', 'Velho', '0 0 1 1 *', '2020-01-01T00:00:00Z' FROM organizacoes WHERE slug='axapps';
         INSERT INTO alertas (org_id, fluxo, tipo, aberto_em) SELECT id, 'velho', 'atrasado', '2026-12-01T10:00:00Z' FROM organizacoes WHERE slug='axapps';
         INSERT INTO alertas (org_id, fluxo, tipo, aberto_em, resolvido_em) SELECT id, 'velho', 'atrasado', '2026-11-01T10:00:00Z', '2026-11-02T10:00:00Z' FROM organizacoes WHERE slug='axapps';",
    )
    .await
    .unwrap();
    let mut cli = tower_panel::db::Db::new(&novo).client().await.expect("a partida aplica a 0004");
    let linhas = d.query("SELECT estado, tipo, notificado_em IS NOT NULL, aberto_em FROM incidentes ORDER BY aberto_em", &[]).await.unwrap();
    let v: Vec<(String, String, bool)> = linhas.iter().map(|r| (r.get(0), r.get(1), r.get(2))).collect();
    assert_eq!(v, vec![("recuperado".into(), "atrasado".into(), true), ("aberto".into(), "atrasado".into(), true)]);
    assert_eq!(d.query_one("SELECT count(*) FROM alertas", &[]).await.unwrap().get::<_, i64>(0), 2, "a tabela antiga fica intacta");
    // A verificação não abre outro nem avisa de novo o que já existia.
    let notif = Falso::default();
    let r = tower_panel::alertas::verificar(&mut cli, Utc::now(), 90, &notif).await.unwrap();
    assert_eq!((r.atrasados, r.abertos), (1, 0));
    assert!(notif.eventos().is_empty());
    // Reexecutar a 0004 à mão não duplica nada.
    d.batch_execute(include_str!("../migrations/0004_conciliacao.sql")).await.unwrap();
    assert_eq!(d.query_one("SELECT count(*) FROM incidentes", &[]).await.unwrap().get::<_, i64>(0), 2);
}

// ---------- Resend (HTTP real contra um servidor falso local) ----------

fn servidor_falso(status: &'static str) -> (String, std::sync::mpsc::Receiver<String>) {
    use std::io::{Read, Write};
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/emails", l.local_addr().unwrap());
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let mut s = s.unwrap();
            let mut buf = Vec::new();
            let mut tmp = [0u8; 4096];
            loop {
                let n = s.read(&mut tmp).unwrap();
                buf.extend_from_slice(&tmp[..n]);
                let txt = String::from_utf8_lossy(&buf).to_string();
                if let Some((cab, corpo)) = txt.split_once("\r\n\r\n") {
                    let len = cab.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap())).unwrap_or(0);
                    if corpo.len() >= len || n == 0 {
                        break;
                    }
                }
                if n == 0 {
                    break;
                }
            }
            let _ = tx.send(String::from_utf8_lossy(&buf).to_string());
            let _ = s.write_all(format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}").as_bytes());
        }
    });
    (url, rx)
}

fn aviso_exemplo() -> Aviso {
    Aviso { org_id: 1, incidente_id: 9, evento: Evento::Aberto, fluxo: "pedidos".into(), lote: Some("L100".into()), tipo: "resultado_parcial".into(), esperado: 120, confirmado: 113, link: "https://t.test/incidentes/9".into(), para: None }
}

#[tokio::test]
async fn resend_envia_texto_sem_dado_sensivel_e_falha_sem_derrubar() {
    use tower_panel::alertas::NotificadorResend;
    let (url, rx) = servidor_falso("200 OK");
    let n = NotificadorResend::novo("re_chave", "tower@dominio.test", Some("padrao@cliente.test".into()), &url);
    assert_eq!(n.notificar(&aviso_exemplo()).await, Entrega::Enviado);
    let req = rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
    let low = req.to_ascii_lowercase();
    assert!(low.starts_with("post /emails") && low.contains("authorization: bearer re_chave"), "{req}");
    let corpo: Value = serde_json::from_str(req.split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!((corpo["from"].as_str(), corpo["to"][0].as_str()), (Some("tower@dominio.test"), Some("padrao@cliente.test")));
    let texto = format!("{} {}", corpo["subject"], corpo["text"]);
    for esperado in ["pedidos", "L100", "120", "113", "https://t.test/incidentes/9"] {
        assert!(texto.contains(esperado), "{esperado} ausente em {texto}");
    }
    // Destino da organização vence o padrão.
    let mut a = aviso_exemplo();
    a.para = Some("org@cliente.test".into());
    assert_eq!(n.notificar(&a).await, Entrega::Enviado);
    let corpo: Value = serde_json::from_str(rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap().split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(corpo["to"][0], "org@cliente.test");
    // Sem nenhum destino: só log.
    assert_eq!(NotificadorResend::novo("k", "d@x", None, &url).notificar(&aviso_exemplo()).await, Entrega::Registrado);
    // Provedor responde 500 ou está fora: Falhou, nunca pânico.
    let (url500, _rx) = servidor_falso("500 Internal Server Error");
    assert!(matches!(NotificadorResend::novo("k", "d@x", Some("p@x".into()), &url500).notificar(&aviso_exemplo()).await, Entrega::Falhou(_)));
    let fora = NotificadorResend::novo("k", "d@x", Some("p@x".into()), "http://127.0.0.1:1/emails");
    assert!(matches!(fora.notificar(&aviso_exemplo()).await, Entrega::Falhou(_)));
}
