//! Negativos do tester independente da tarefa 0015 (raio-x, canário, mapa, orçamento). Banco real (`DATABASE_URL_TEST`).
mod comum;

use chrono::{DateTime, Duration, TimeZone, Utc};
use comum::*;
use std::time::Instant;
use tower_panel::agentes::{self as ag, Deps};
use tower_panel::alertas::{self, NotificadorLog};
use tower_panel::dados::{self, Ingest, Org};
use tower_panel::ferramentas::github::Cliente;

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

async fn nova(url: &str) -> i64 {
    garantir_base(url).await;
    nova_org(url, &format!("t15-{}", sfx())).await
}

async fn ingerir(cli: &mut tokio_postgres::Client, org: i64, j: serde_json::Value) -> Result<(), String> {
    let ing: Ingest = serde_json::from_value(j).map_err(|e| e.to_string())?;
    match dados::ingerir(cli, Org(org), &ing).await {
        Ok(_) => Ok(()),
        Err(dados::ErroIngest::Invalido(m)) | Err(dados::ErroIngest::Banco(m)) => Err(m),
    }
}

fn fl(slug: &str, projeto: &str, comando: &str, canario: Option<&str>) -> serde_json::Value {
    let mut f = serde_json::json!({"slug": slug, "nome": slug, "projeto": projeto, "agenda": "", "comando": comando, "log_glob": "/x/*.log"});
    if let Some(c) = canario {
        f["canario"] = serde_json::json!(c);
    }
    f
}

fn ex(slug: &str, chave: &str, inicio: DateTime<Utc>, dur_s: i64, status: &str, log: &str) -> serde_json::Value {
    serde_json::json!({"chave": chave, "fluxo": slug, "inicio": inicio.to_rfc3339(), "fim": (inicio + Duration::seconds(dur_s)).to_rfc3339(), "status": status,
        "codigo_saida": if status == "falha" { 1 } else { 0 }, "log_final": log, "arquivo": "/x/a.log"})
}

async fn id_exec(cli: &tokio_postgres::Client, org: i64, chave: &str) -> i64 {
    cli.query_one("SELECT id FROM execucoes WHERE org_id=$1 AND chave=$2", &[&org, &chave]).await.unwrap().get(0)
}

async fn verificar(cli: &mut tokio_postgres::Client, org: i64, agora: DateTime<Utc>) -> alertas::Resultado {
    alertas::verificar_org(cli, Org(org), agora, 90, &NotificadorLog).await.unwrap()
}

async fn abertos_canario(cli: &tokio_postgres::Client, org: i64, fluxo: &str) -> i64 {
    cli.query_one("SELECT count(*) FROM incidentes WHERE org_id=$1 AND fluxo=$2 AND tipo='canario' AND estado='aberto'", &[&org, &fluxo]).await.unwrap().get(0)
}

// ============================================================ raio-x

const SEGREDOS: [&str; 6] = [
    "S3nh4SuperSecreta99",
    "abcdef1234567890BEARERTOKENxyz",
    "hunter2hunter2hunter2",
    "sk-ant-api03-abcdefghijklmnopqrstuvwx",
    "AKIAIOSFODNN7EXAMPLE",
    "ghp_abcdefghijklmnopqrstuvwxyz0123456789",
];
const JWT: &str = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U";

fn log_com_segredos() -> String {
    format!(
        "inicio\nError: falha ao conectar em https://admin:{0}@db.exemplo.com/x\nAuthorization: Bearer {1}\npassword={2}\nANTHROPIC_API_KEY={3}\naws_access_key_id={4}\ngit push https://{5}@github.com/a/b.git\nfim EXIT=1",
        SEGREDOS[0], SEGREDOS[1], SEGREDOS[2], SEGREDOS[3], SEGREDOS[4], SEGREDOS[5]
    )
}

#[tokio::test]
async fn raiox_nao_vaza_segredo_nem_na_primeira_linha_de_erro_mesmo_com_log_gravado_sem_redacao() {
    let Some(u) = url() else { return };
    let org = nova(&u).await;
    let mut cli = direto(&u).await;
    let t = Utc::now() - Duration::hours(1);
    ingerir(&mut cli, org, serde_json::json!({"fluxos": [fl("f", "p", "x", None)], "execucoes": [ex("f", "k", t, 5, "falha", &log_com_segredos())]})).await.unwrap();
    // agente antigo/log gravado antes da redação: força o log cru no banco
    cli.execute("UPDATE execucoes SET log_final=$2 WHERE org_id=$1 AND chave='k'", &[&org, &log_com_segredos()]).await.unwrap();
    let id = id_exec(&cli, org, "k").await;
    let (ck, _) = sessao_com_papel(&u, org, "leitor").await;
    let app = app(&u);
    for rota in [format!("/execucoes/{id}"), "/mapa".into(), "/fluxos/f".into(), "/".into()] {
        let r = chamar(&app, "GET", &rota, None, Some(&ck), None).await;
        assert_eq!(r.status, 200, "{rota}");
        let vazou: Vec<&str> = SEGREDOS.iter().copied().filter(|s| r.corpo.contains(s)).collect();
        assert!(vazou.is_empty(), "segredos vazaram em {rota}: {vazou:?}");
    }
}

#[tokio::test]
async fn raiox_nao_vaza_segredo_em_chave_arquivo_mudanca_e_nome_de_passo() {
    let Some(u) = url() else { return };
    let org = nova(&u).await;
    let mut cli = direto(&u).await;
    let t = Utc::now() - Duration::hours(1);
    let seg = "tokenNaMensagemDeCommit123456";
    let e = ex("f", "k", t, 5, "falha", &format!("Error: x\nTOWER_PASSO=passo_token={seg} {}", t.to_rfc3339()));
    let mud = serde_json::json!([{"projeto": "p", "sha": "abc1234", "em": (t - Duration::hours(2)).to_rfc3339(), "mensagem": format!("usa password={seg} no deploy")}]);
    ingerir(&mut cli, org, serde_json::json!({"fluxos": [fl("f", "p", "x", None)], "execucoes": [e], "mudancas": mud})).await.unwrap();
    let id = id_exec(&cli, org, "k").await;
    let (ck, _) = sessao_com_papel(&u, org, "leitor").await;
    let r = chamar(&app(&u), "GET", &format!("/execucoes/{id}"), None, Some(&ck), None).await;
    assert_eq!(r.status, 200);
    let onde: Vec<String> = r.corpo.match_indices(seg).map(|(i, _)| r.corpo[i.saturating_sub(40)..i].replace('\n', " ")).collect();
    assert!(onde.is_empty(), "segredo vazou no raio-x; contextos: {onde:?}");
}

#[tokio::test]
async fn raiox_outra_org_com_mesmo_slug_e_projeto_nao_mistura_dados() {
    let Some(u) = url() else { return };
    let (a, b) = (nova(&u).await, nova(&u).await);
    let mut cli = direto(&u).await;
    let t = Utc::now() - Duration::hours(3);
    let mud = |m: &str| serde_json::json!([{"projeto": "p", "sha": "aaa1111", "em": (t - Duration::hours(1)).to_rfc3339(), "mensagem": m}]);
    // mesmo slug e mesmo projeto nas duas orgs
    ingerir(&mut cli, a, serde_json::json!({"fluxos": [fl("f", "p", "x", None)], "mudancas": mud("COMMIT-SO-DA-A"), "execucoes": [
        ex("f", "ka", t, 5, "falha", "Error: erro-so-da-a"), ex("f", "oka", t - Duration::days(1), 7, "sucesso", "LOG-SUCESSO-DA-A")]}))
    .await
    .unwrap();
    ingerir(&mut cli, b, serde_json::json!({"fluxos": [fl("f", "p", "x", None)], "mudancas": mud("COMMIT-SO-DA-B"), "execucoes": [ex("f", "kb", t, 5, "falha", "Error: erro-so-da-b")]})).await.unwrap();
    cli.execute("INSERT INTO agente_achados (org_id, agente, gravidade, titulo, detalhe, fluxo, chave, criado_em) VALUES ($1,'reliability','alta','ACHADO-SO-DA-A','d','f','x1',$2)", &[&a, &t]).await.unwrap();
    let ida = id_exec(&cli, a, "ka").await;
    let idb = id_exec(&cli, b, "kb").await;
    let oka = id_exec(&cli, a, "oka").await;
    let (ck, _) = sessao_com_papel(&u, b, "dono").await;
    let app = app(&u);
    let r = chamar(&app, "GET", &format!("/execucoes/{idb}"), None, Some(&ck), None).await;
    assert_eq!(r.status, 200);
    for x in ["COMMIT-SO-DA-A", "LOG-SUCESSO-DA-A", "ACHADO-SO-DA-A", "erro-so-da-a", &format!("/execucoes/{oka}\"")] {
        assert!(!r.corpo.contains(x), "dado da org A apareceu na B: {x}");
    }
    assert!(r.corpo.contains("COMMIT-SO-DA-B"));
    // execução de A pedida por B continua 404 em qualquer variante de caminho
    for rota in [format!("/execucoes/{ida}"), format!("/execucoes/{ida}/"), format!("/execucoes/{ida}?x=1"), format!("/execucoes/{ida}#l1")] {
        let r = chamar(&app, "GET", &rota, None, Some(&ck), None).await;
        assert!(r.status == 404 || r.status == 308 || r.status == 307, "{rota}: {}", r.status);
        assert!(!r.corpo.contains("erro-so-da-a"));
    }
    // ids não numéricos e negativos não derrubam
    for rota in ["/execucoes/abc", "/execucoes/-1", "/execucoes/0", "/execucoes/99999999999999999999"] {
        let s = chamar(&app, "GET", rota, None, Some(&ck), None).await.status;
        assert!((400..500).contains(&s), "{rota}: {s}");
    }
}

#[tokio::test]
async fn raiox_tower_passo_malformado_fora_de_ordem_html_e_datas_extremas() {
    let Some(u) = url() else { return };
    let org = nova(&u).await;
    let mut cli = direto(&u).await;
    let t = Utc::now() - Duration::hours(1);
    let log = format!(
        "TOWER_PASSO=\nTOWER_PASSO= 2026-12-20T10:00:00Z\nTOWER_PASSO=semhora\nTOWER_PASSO=x 2026-13-45T25:61:61Z\nTOWER_PASSO=x 2026-12-20\nTOWER_PASSO=<img/src=x/onerror=alert(1)> {t0}\nTOWER_PASSO=depois {t2}\nTOWER_PASSO=antes {t1}\nTOWER_PASSO=ancient 0001-01-01T00:00:00Z\nTOWER_PASSO=futuro 9999-12-31T23:59:59Z\nTOWER_PASSO=ç{nome_longo} {t0}\nTOWER_PASSO=mesmo {t0} extra lixo\nError: fim",
        t0 = t.to_rfc3339(),
        t1 = (t + Duration::seconds(5)).to_rfc3339(),
        t2 = (t + Duration::seconds(50)).to_rfc3339(),
        nome_longo = "n".repeat(500)
    );
    ingerir(&mut cli, org, serde_json::json!({"fluxos": [fl("f", "p", "x", None)], "execucoes": [ex("f", "k", t, 60, "falha", &log)]})).await.unwrap();
    let id = id_exec(&cli, org, "k").await;
    let (ck, _) = sessao_com_papel(&u, org, "leitor").await;
    let r = chamar(&app(&u), "GET", &format!("/execucoes/{id}"), None, Some(&ck), None).await;
    assert_eq!(r.status, 200, "{}", &r.corpo[..r.corpo.len().min(500)]);
    assert!(!r.corpo.contains("<img/src=x"), "nome de passo sem escape");
    assert!(!r.corpo.contains("NaN") && !r.corpo.contains("inf%") && !r.corpo.contains("width:-"), "valor numérico inválido na barra de passos");
    assert!(r.corpo.contains("antes") && r.corpo.contains("depois"), "passos válidos fora de ordem devem aparecer (na ordem do log)");
}

#[tokio::test]
async fn raiox_milhares_de_passos_e_log_enorme_respondem_rapido() {
    let Some(u) = url() else { return };
    let org = nova(&u).await;
    let mut cli = direto(&u).await;
    let t = Utc::now() - Duration::hours(1);
    let mut log = String::new();
    for i in 0..20_000 {
        log.push_str(&format!("TOWER_PASSO=p{i} {}\nlinha {i} Error: ruído\n", (t + Duration::milliseconds(i)).to_rfc3339()));
    }
    let r = ingerir(&mut cli, org, serde_json::json!({"fluxos": [fl("f", "p", "x", None)], "execucoes": [ex("f", "k", t, 60, "falha", &log)]})).await;
    // se o ingest recusa ou corta, tudo bem; se aceita, a página tem de responder
    if r.is_err() {
        eprintln!("ingest recusou log grande: {r:?}");
        return;
    }
    // uma linha só de 3 MB
    ingerir(&mut cli, org, serde_json::json!({"execucoes": [ex("f", "k2", t, 60, "falha", &format!("Error: {}", "x".repeat(3 << 20)))]})).await.ok();
    let (ck, _) = sessao_com_papel(&u, org, "leitor").await;
    let app = app(&u);
    for chave in ["k", "k2"] {
        let Ok(row) = cli.query_one("SELECT id FROM execucoes WHERE org_id=$1 AND chave=$2", &[&org, &chave]).await else { continue };
        let id: i64 = row.get(0);
        let ini = Instant::now();
        let r = chamar(&app, "GET", &format!("/execucoes/{id}"), None, Some(&ck), None).await;
        assert_eq!(r.status, 200, "{chave}");
        assert!(ini.elapsed().as_secs() < 5, "{chave} levou {:?}", ini.elapsed());
        assert!(r.corpo.len() < 6 << 20, "{chave}: página de {} bytes", r.corpo.len());
    }
}

// ============================================================ canário

#[tokio::test]
async fn canario_regex_hostil_nunca_panica_nem_trava_ingest_nem_avaliacao() {
    let Some(u) = url() else { return };
    let org = nova(&u).await;
    let mut cli = direto(&u).await;
    let agora = Utc::now();
    let padroes = [
        "(a*)*b", "(a+)+$", "(?i)ç.*ã", r"\p{L}{100}", r"(\w+\s?)*$", ".*.*.*.*x", "(?s).{0,1000}x{0,1000}", r"\b(\w+)\b.*\1", "(?<=a)b", "[[:alpha:]]+",
        r"\x{10FFFF}", r"\d{1000}", r"(\p{L}){60}", "(?x) a b # c", "[", "\\", "(?P<n>", "日本語", "😀+", "\u{0}", "^$", "(?m)^$",
    ];
    let log_grande = format!("{}\nfim", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa ".repeat(30_000));
    for (i, p) in padroes.iter().enumerate() {
        let slug = format!("f{i}");
        let ini = Instant::now();
        let r = ingerir(&mut cli, org, serde_json::json!({"fluxos": [fl(&slug, "p", "x", Some(p))], "execucoes": []})).await;
        assert!(ini.elapsed().as_secs() < 3, "ingest de {p:?} levou {:?}", ini.elapsed());
        // o que passa na validação pode ser avaliado; o que não passa é forçado no banco (dado antigo/corrompido)
        if r.is_err() {
            ingerir(&mut cli, org, serde_json::json!({"fluxos": [fl(&slug, "p", "x", None)], "execucoes": []})).await.unwrap();
            cli.execute("UPDATE fluxos SET canario=$3 WHERE org_id=$1 AND slug=$2", &[&org, &slug, &p.replace('\0', "")]).await.unwrap();
        }
        ingerir(&mut cli, org, serde_json::json!({"execucoes": [ex(&slug, &format!("e{i}"), agora - Duration::hours(1), 5, "sucesso", &log_grande)]})).await.unwrap();
    }
    let ini = Instant::now();
    verificar(&mut cli, org, agora).await;
    assert!(ini.elapsed().as_secs() < 20, "avaliação com regex hostil levou {:?}", ini.elapsed());
}

#[tokio::test]
async fn canario_com_html_e_unicode_aparece_escapado_no_detalhe_do_fluxo() {
    let Some(u) = url() else { return };
    let org = nova(&u).await;
    let mut cli = direto(&u).await;
    let agora = Utc::now();
    ingerir(&mut cli, org, serde_json::json!({"fluxos": [fl("f", "p", "x", Some("<script>alert(1)</script>|enviados: ç"))],
        "execucoes": [ex("f", "a", agora - Duration::hours(1), 5, "sucesso", "nada")]})).await.unwrap();
    verificar(&mut cli, org, agora).await;
    let (ck, _) = sessao_com_papel(&u, org, "operador").await;
    let app = app(&u);
    for rota in ["/fluxos/f", "/"] {
        let r = chamar(&app, "GET", rota, None, Some(&ck), None).await;
        assert_eq!(r.status, 200);
        assert!(!r.corpo.contains("<script>alert(1)"), "canário sem escape em {rota}");
    }
}

#[tokio::test]
async fn canario_rajada_de_sucessos_sem_padrao_mantem_um_incidente_aberto_e_nao_reabre_o_recuperado() {
    let Some(u) = url() else { return };
    let org = nova(&u).await;
    let mut cli = direto(&u).await;
    let agora = Utc::now();
    ingerir(&mut cli, org, serde_json::json!({"fluxos": [fl("f", "p", "x", Some("ok=1"))], "execucoes": []})).await.unwrap();
    for i in 0..15 {
        ingerir(&mut cli, org, serde_json::json!({"execucoes": [ex("f", &format!("r{i}"), agora - Duration::minutes(100 - i), 5, "sucesso", "nada")]})).await.unwrap();
        verificar(&mut cli, org, agora).await;
        assert_eq!(abertos_canario(&cli, org, "f").await, 1, "rodada {i}");
    }
    // ordem de chegada trocada: execução mais antiga ingerida depois não muda quem decide (o mais recente por início)
    ingerir(&mut cli, org, serde_json::json!({"execucoes": [ex("f", "antiga-com-padrao", agora - Duration::days(3), 5, "sucesso", "ok=1")]})).await.unwrap();
    verificar(&mut cli, org, agora).await;
    assert_eq!(abertos_canario(&cli, org, "f").await, 1, "sucesso antigo com padrão não pode recuperar um incidente do sucesso mais recente");
    // recuperar e repetir: nunca dois abertos, e verificar de novo não reabre
    ingerir(&mut cli, org, serde_json::json!({"execucoes": [ex("f", "boa", agora - Duration::minutes(1), 5, "sucesso", "ok=1")]})).await.unwrap();
    verificar(&mut cli, org, agora).await;
    assert_eq!(abertos_canario(&cli, org, "f").await, 0);
    for _ in 0..3 {
        verificar(&mut cli, org, agora).await;
    }
    assert_eq!(abertos_canario(&cli, org, "f").await, 0);
}

#[tokio::test]
async fn canario_removido_com_incidente_aberto_encerra_e_agente_do_reliability_nao_quebra() {
    let Some(u) = url() else { return };
    garantir_base(&u).await;
    let org = nova(&u).await;
    let mut cli = direto(&u).await;
    let (_, uid) = sessao_com_papel(&u, org, "operador").await;
    ag::definir_ligado(&cli, Org(org), "reliability", true, uid).await.unwrap();
    let agora = Utc::now();
    ingerir(&mut cli, org, serde_json::json!({"fluxos": [fl("f", "p", "x", Some("ok=1"))], "execucoes": [ex("f", "a", agora - Duration::hours(1), 5, "sucesso", "nada")]})).await.unwrap();
    verificar(&mut cli, org, agora).await;
    assert_eq!(abertos_canario(&cli, org, "f").await, 1);
    // o canário some ANTES do Reliability processar o incidente aberto
    ingerir(&mut cli, org, serde_json::json!({"fluxos": [fl("f", "p", "x", None)], "execucoes": []})).await.unwrap();
    let gh = Cliente::com_base("http://127.0.0.1:1");
    ag::processar_org(&cli, Org(org), &Deps { chave: None, github: &gh }, agora).await.unwrap();
    verificar(&mut cli, org, agora).await;
    assert_eq!(abertos_canario(&cli, org, "f").await, 0);
    let falhas: i64 = cli.query_one("SELECT count(*) FROM agente_execucoes WHERE org_id=$1 AND estado='falhou'", &[&org]).await.unwrap().get(0);
    assert_eq!(falhas, 0, "o Reliability não pode falhar quando o canário some");
    // o fluxo é apagado/pausado com canário e incidente aberto: sem pânico
    ingerir(&mut cli, org, serde_json::json!({"fluxos": [fl("g", "p", "x", Some("ok=1"))], "execucoes": [ex("g", "a", agora - Duration::hours(1), 5, "sucesso", "nada")]})).await.unwrap();
    verificar(&mut cli, org, agora).await;
    cli.execute("UPDATE fluxos SET pausado=true WHERE org_id=$1 AND slug='g'", &[&org]).await.unwrap();
    verificar(&mut cli, org, agora).await;
}

#[tokio::test]
async fn canario_sucesso_fora_da_janela_ou_de_outra_org_nao_abre_incidente() {
    let Some(u) = url() else { return };
    let (a, b) = (nova(&u).await, nova(&u).await);
    let mut cli = direto(&u).await;
    let agora = Utc::now();
    ingerir(&mut cli, a, serde_json::json!({"fluxos": [fl("f", "p", "x", Some("ok=1"))], "execucoes": [ex("f", "velho", agora - Duration::days(30), 5, "sucesso", "nada")]})).await.unwrap();
    ingerir(&mut cli, b, serde_json::json!({"fluxos": [fl("f", "p", "x", None)], "execucoes": [ex("f", "novo", agora - Duration::hours(1), 5, "sucesso", "nada")]})).await.unwrap();
    verificar(&mut cli, a, agora).await;
    verificar(&mut cli, b, agora).await;
    assert_eq!((abertos_canario(&cli, a, "f").await, abertos_canario(&cli, b, "f").await), (0, 0));
    // sucesso de B (sem canário) com o canário de A: o sucesso "novo" de B não pode influenciar A
    ingerir(&mut cli, a, serde_json::json!({"execucoes": []})).await.unwrap();
    verificar(&mut cli, a, agora).await;
    assert_eq!(abertos_canario(&cli, a, "f").await, 0);
}

#[tokio::test]
async fn canario_do_agente_local_chega_ao_banco_e_a_tela() {
    let Some(u) = url() else { return };
    let org = nova(&u).await;
    let mut cli = direto(&u).await;
    // JSON exatamente como o agente local monta (agente/src/sync.rs::fluxos_json); aqui com campo unicode e espaços nas pontas
    ingerir(&mut cli, org, serde_json::json!({"fluxos": [fl("f", "p", "x", Some("  resultado: ç\\d+  "))], "execucoes": []})).await.unwrap();
    let c: Option<String> = cli.query_one("SELECT canario FROM fluxos WHERE org_id=$1 AND slug='f'", &[&org]).await.unwrap().get(0);
    assert_eq!(c.as_deref(), Some("resultado: ç\\d+"));
    let (ck, _) = sessao_com_papel(&u, org, "leitor").await;
    let r = chamar(&app(&u), "GET", "/fluxos/f", None, Some(&ck), None).await;
    assert!(r.corpo.contains("resultado: ç\\d+"), "o padrão não chegou à tela");
    // tipos errados no JSON (número, lista, null) não derrubam o ingest: erro ou vazio, nunca pânico
    for v in [serde_json::json!(5), serde_json::json!(["a"]), serde_json::Value::Null, serde_json::json!("")] {
        let mut f = fl("f", "p", "x", None);
        f["canario"] = v;
        let _ = ingerir(&mut cli, org, serde_json::json!({"fluxos": [f], "execucoes": []})).await;
    }
}

#[tokio::test]
#[ignore = "defeito (nota): um canario invalido no agente.toml faz o painel recusar o lote inteiro (todos os fluxos e execucoes do agente deixam de sincronizar)"]
async fn canario_invalido_em_um_fluxo_nao_derruba_os_outros_do_mesmo_lote() {
    let Some(u) = url() else { return };
    let org = nova(&u).await;
    let mut cli = direto(&u).await;
    let t = Utc::now() - Duration::hours(1);
    let r = ingerir(&mut cli, org, serde_json::json!({"fluxos": [fl("bom", "p", "x", None), fl("ruim", "p", "x", Some("(abc"))], "execucoes": [ex("bom", "k", t, 5, "sucesso", "ok")]})).await;
    // Hoje o lote inteiro é recusado (um canário ruim bloqueia a sincronização de todos os fluxos e execuções do agente).
    let gravou: i64 = cli.query_one("SELECT count(*) FROM fluxos WHERE org_id=$1", &[&org]).await.unwrap().get(0);
    assert!(r.is_ok() && gravou >= 1, "um canário inválido bloqueou o lote inteiro: {r:?}");
}

// ============================================================ mapa

#[tokio::test]
async fn mapa_comandos_estranhos_sem_pânico_e_sem_credencial_na_tela() {
    let Some(u) = url() else { return };
    let org = nova(&u).await;
    let mut cli = direto(&u).await;
    let cmds = [
        "curl https://user:PWDSECRETA1@Api.Exemplo.com:8443/v1?token=TOKSECRETO1 -o /tmp/x",
        "rsync -a deploy:PWDSECRETA2@host.exemplo.com:/srv/app/rodar.sh /tmp",
        "git clone https://TOKSECRETO3@github.com/a/b.git && cd b && ./build.sh",
        "psql postgres://app:PWDSECRETA4@db.exemplo.com:5432/x -f /home/x/proj/migra.sql",
        "node app.js --url=https://u:PWDSECRETA5@h.exemplo.com/x.sh",
        "PGPASSWORD=PWDSECRETA6 /home/x/proj/rodar.sh \"arg com espaço\"",
        "cd \"/home/x/meu projeto\" && ./run.sh; echo $(cat /etc/passwd) `id`",
        "cd '/home/x/o'\\''brien' && sh -c \"node a.js; node b.js | tee x\"",
        "flock -w 5 -E 9 /tmp/l.lock -c 'cd /home/x/p && ./a.sh'",
        "cd; cd -; cd ..; cd ../../..; ./x.sh",
        "'' \"\" ;;;; &&&& |||| > < >> 2>&1",
        "\u{1F600} ./ação.py ./日本.sh https://münchen.de/x.sh",
        "./a.sh \"<img src=x onerror=alert(1)>\" </dev/null",
    ];
    let t = Utc::now() - Duration::hours(2);
    let fluxos: Vec<_> = cmds.iter().enumerate().map(|(i, c)| fl(&format!("c{i}"), "p", c, None)).collect();
    let execs: Vec<_> = (0..cmds.len()).map(|i| ex(&format!("c{i}"), "e", t, 5, "falha", "x")).collect();
    ingerir(&mut cli, org, serde_json::json!({"fluxos": fluxos, "execucoes": execs})).await.unwrap();
    // um comando de 300 KB
    ingerir(&mut cli, org, serde_json::json!({"fluxos": [fl("gigante", "p", &"cd /a && ./b.sh ; ".repeat(20_000), None)], "execucoes": []})).await.unwrap();
    let (ck, _) = sessao_com_papel(&u, org, "leitor").await;
    let app = app(&u);
    let ini = Instant::now();
    let r = chamar(&app, "GET", "/mapa", None, Some(&ck), None).await;
    assert_eq!(r.status, 200);
    assert!(ini.elapsed().as_secs() < 10, "mapa levou {:?}", ini.elapsed());
    for s in ["PWDSECRETA", "TOKSECRETO"] {
        assert!(!r.corpo.contains(s), "credencial {s} apareceu no mapa");
    }
    assert!(!r.corpo.contains("<img src=x"), "HTML do comando sem escape");
    // clicar em cada estação (a chave inclui o texto cru) também não vaza nem quebra
    for q in ["script%3Auser%3A", "host%3Aapi.exemplo.com", "%3Cscript%3Ealert(1)%3C%2Fscript%3E", "dir%3A%2Fhome%2Fx", "%00", "a".repeat(5000).as_str()] {
        let s = chamar(&app, "GET", &format!("/mapa?estacao={q}"), None, Some(&ck), None).await;
        assert_eq!(s.status, 200, "{q}");
        assert!(!s.corpo.contains("<script>alert(1)"), "estacao refletida sem escape");
        assert!(!s.corpo.contains("PWDSECRETA") && !s.corpo.contains("TOKSECRETO"));
    }
}

#[tokio::test]
async fn mapa_nome_de_fluxo_com_html_e_org_b_nao_ve_estacoes_da_a() {
    let Some(u) = url() else { return };
    let (a, b) = (nova(&u).await, nova(&u).await);
    let mut cli = direto(&u).await;
    let nome = "</title></a><script>alert(1)</script><svg onload=alert(2)>";
    let mut f1 = fl("fa1", "proj-so-da-a", "cd /home/usuario/estacao-so-da-a && ./a.sh", None);
    f1["nome"] = serde_json::json!(nome);
    let f2 = fl("fa2", "proj-so-da-a", "cd /home/usuario/estacao-so-da-a && ./b.sh", None);
    let t = Utc::now() - Duration::hours(1);
    ingerir(&mut cli, a, serde_json::json!({"fluxos": [f1, f2], "execucoes": [ex("fa1", "k", t, 5, "falha", "x"), ex("fa2", "k", t, 5, "falha", "x")]})).await.unwrap();
    ingerir(&mut cli, b, serde_json::json!({"fluxos": [fl("fb", "pb", "echo oi", None)], "execucoes": []})).await.unwrap();
    let app = app(&u);
    let (cka, _) = sessao_com_papel(&u, a, "leitor").await;
    let (ckb, _) = sessao_com_papel(&u, b, "leitor").await;
    let ra = chamar(&app, "GET", "/mapa", None, Some(&cka), None).await;
    assert_eq!(ra.status, 200);
    assert!(!ra.corpo.contains("<script>alert(1)") && !ra.corpo.contains("<svg onload"), "nome do fluxo sem escape no SVG");
    assert!(ra.corpo.contains("estacao-so-da-a"));
    for rota in ["/mapa", "/mapa?estacao=dir%3A%2Fhome%2Fzatty%2Festacao-so-da-a"] {
        let rb = chamar(&app, "GET", rota, None, Some(&ckb), None).await;
        assert_eq!(rb.status, 200);
        for x in ["proj-so-da-a", "fa1", "fa2", "/fluxos/fa"] {
            assert!(!rb.corpo.contains(x), "org B viu {x} em {rota}");
        }
    }
    assert_eq!(chamar(&app, "GET", "/mapa", None, None, None).await.status, 303);
}

// ============================================================ orçamento

async fn lido(c: &tokio_postgres::Client, o: i64, slug: &str) -> (Option<f64>, Option<i32>) {
    let r = c.query_one("SELECT orcamento_usd_mes::float8, orcamento_min_mes FROM fluxos WHERE org_id=$1 AND slug=$2", &[&o, &slug]).await.unwrap();
    (r.get(0), r.get(1))
}

#[tokio::test]
async fn orcamento_entradas_hostis_origem_papel_outra_org_e_auditoria() {
    let Some(u) = url() else { return };
    let (a, b) = (nova(&u).await, nova(&u).await);
    let mut cli = direto(&u).await;
    for o in [a, b] {
        ingerir(&mut cli, o, serde_json::json!({"fluxos": [fl("f", "p", "x", None)], "execucoes": []})).await.unwrap();
    }
    let app = app(&u);
    let (op_a, _) = sessao_com_papel(&u, a, "operador").await;
    let (op_b, _) = sessao_com_papel(&u, b, "operador").await;
    let (leitor_a, _) = sessao_com_papel(&u, a, "leitor").await;
    let (dono_a, _) = sessao_com_papel(&u, a, "dono").await;
    for corpo in [
        "usd=-1&min=", "usd=NaN&min=", "usd=-inf&min=", "usd=Infinity&min=", "usd=1e400&min=", "usd=1e-400&min=", "usd=0x10&min=", "usd=%EF%BC%91&min=", "usd=%00&min=", "usd=1;DROP TABLE fluxos&min=",
        "usd=&min=-1", "usd=&min=2147483648", "usd=&min=10000001", "usd=&min=1e3", "usd=&min=%2B5x", "usd=10000000.01&min=", "usd=1&usd=2&min=", &format!("usd={}&min=", "9".repeat(5000)),
    ] {
        let r = painel_post(&app, "/fluxos/f/orcamento", &op_a, Some((FORM, corpo))).await;
        assert!((400..500).contains(&r.status) && r.status != 403, "{corpo:.60}: {}", r.status);
        assert_eq!(lido(&cli, a, "f").await, (None, None), "{corpo:.60} alterou o banco");
    }
    // Origin cruzada, sem Origin, leitor, outra org, sessão ausente
    let cruz = chamar_h(&app, "POST", "/fluxos/f/orcamento", None, Some(&op_a), Some((FORM, "usd=5&min=5")), &[("sec-fetch-site", "cross-site")]).await;
    assert_eq!(cruz.status, 403);
    let origem = chamar_h(&app, "POST", "/fluxos/f/orcamento", None, Some(&op_a), Some((FORM, "usd=5&min=5")), &[("origin", "https://evil.example")]).await;
    assert_eq!(origem.status, 403);
    assert_eq!(chamar(&app, "POST", "/fluxos/f/orcamento", None, Some(&op_a), Some((FORM, "usd=5&min=5"))).await.status, 403);
    assert_eq!(painel_post(&app, "/fluxos/f/orcamento", &leitor_a, Some((FORM, "usd=5&min=5"))).await.status, 403);
    assert_eq!(painel_post(&app, "/fluxos/f/orcamento", &cookie_valido(), Some((FORM, "usd=5&min=5"))).await.status, 303);
    assert_eq!(lido(&cli, a, "f").await, (None, None));
    // o operador da B só altera o f da B
    cli.execute("DELETE FROM fluxos WHERE org_id=$1", &[&b]).await.unwrap();
    assert_eq!(painel_post(&app, "/fluxos/f/orcamento", &op_b, Some((FORM, "usd=5&min=5"))).await.status, 404);
    assert_eq!(lido(&cli, a, "f").await, (None, None), "fluxo da org A foi alterado por operador da B");
    // nenhuma tentativa recusada foi auditada como sucesso
    let n: i64 = cli.query_one("SELECT count(*) FROM auditoria WHERE org_id IN ($1,$2) AND acao='orcamento'", &[&a, &b]).await.unwrap().get(0);
    assert_eq!(n, 0, "tentativa recusada auditada como edição");
    // dono grava; auditoria tem valor novo e usuário; remover o teto também é auditado
    assert_eq!(painel_post(&app, "/fluxos/f/orcamento", &dono_a, Some((FORM, "usd=1234,567&min=10000000"))).await.status, 303);
    assert_eq!(lido(&cli, a, "f").await, (Some(1234.57), Some(10_000_000)));
    assert_eq!(painel_post(&app, "/fluxos/f/orcamento", &dono_a, Some((FORM, "usd=&min="))).await.status, 303);
    assert_eq!(lido(&cli, a, "f").await, (None, None));
    let n: i64 = cli.query_one("SELECT count(*) FROM auditoria WHERE org_id=$1 AND acao='orcamento' AND alvo='f' AND usuario_id IS NOT NULL", &[&a]).await.unwrap().get(0);
    assert_eq!(n, 2);
}

/// "0,001" passa em `ler_usd` (> 0) mas arredonda para 0,00 e vira orçamento zero gravado.
#[tokio::test]
#[ignore = "defeito: orcamento::ler_usd aceita 0,001 e grava 0,00 (arredonda depois de validar > 0); orçamento zero é tratado como 'sem orçamento' sem o usuário saber"]
async fn orcamento_valor_que_arredonda_para_zero_deve_ser_recusado() {
    let Some(u) = url() else { return };
    let a = nova(&u).await;
    let mut cli = direto(&u).await;
    ingerir(&mut cli, a, serde_json::json!({"fluxos": [fl("f", "p", "x", None)], "execucoes": []})).await.unwrap();
    let (op, _) = sessao_com_papel(&u, a, "operador").await;
    let r = painel_post(&app(&u), "/fluxos/f/orcamento", &op, Some((FORM, "usd=0,001&min="))).await;
    assert!(r.status == 400 || lido(&cli, a, "f").await.0 != Some(0.0), "gravou orçamento 0,00 (status {})", r.status);
}

async fn rodar_finops(cli: &tokio_postgres::Client, org: i64, agora: DateTime<Utc>) {
    let gh = Cliente::com_base("http://127.0.0.1:1");
    ag::processar_org(cli, Org(org), &Deps { chave: None, github: &gh }, agora).await.unwrap();
}

async fn finops_pronto(u: &str) -> (i64, tokio_postgres::Client, String) {
    let org = nova(u).await;
    let cli = direto(u).await;
    let (ck, uid) = sessao_com_papel(u, org, "operador").await;
    ag::definir_ligado(&cli, Org(org), "finops", true, uid).await.unwrap();
    (org, cli, ck)
}

fn com_custo(slug: &str, chave: &str, quando: DateTime<Utc>, usd: f64, dur_s: i64) -> serde_json::Value {
    let mut e = ex(slug, chave, quando, dur_s, "sucesso", "ok");
    e["custo_usd"] = serde_json::json!(usd);
    e
}

#[tokio::test]
async fn finops_orcamento_zero_no_banco_nao_divide_por_zero_nem_gera_nan_na_tela() {
    let Some(u) = url() else { return };
    let (org, mut cli, ck) = finops_pronto(&u).await;
    let agora = Utc.with_ymd_and_hms(2026, 12, 10, 12, 0, 0).unwrap();
    ingerir(&mut cli, org, serde_json::json!({"fluxos": [fl("z", "pz", "x", None), fl("w", "pz", "x", None)], "execucoes": [com_custo("z", "1", agora - Duration::days(2), 5.0, 600), com_custo("w", "1", agora - Duration::days(2), 0.0, 0)]})).await.unwrap();
    // zero só é possível por dado antigo/SQL: a tela e o FinOps precisam sobreviver
    cli.execute("UPDATE fluxos SET orcamento_usd_mes=0, orcamento_min_mes=0 WHERE org_id=$1", &[&org]).await.unwrap();
    rodar_finops(&cli, org, agora).await;
    let x = ag::ultima(&cli, Org(org), "finops").await.unwrap().expect("execução");
    assert_eq!(x.estado, "concluida", "{:?}", x.erro);
    let a = ag::achados_abertos(&cli, Org(org), Some("finops")).await.unwrap();
    assert!(a.iter().all(|a| !a.chave.starts_with("orcamento")), "orçamento zero não pode gerar achado de orçamento");
    let app = app(&u);
    for rota in ["/agentes/finops", "/fluxos/z", "/fluxos/w"] {
        let r = chamar(&app, "GET", rota, None, Some(&ck), None).await;
        assert_eq!(r.status, 200, "{rota}");
        for ruim in ["NaN", "inf%", "Infinity", "width:inf", "width:NaN"] {
            assert!(!r.corpo.contains(ruim), "{rota} contém {ruim}");
        }
    }
}

#[tokio::test]
async fn finops_orcamento_primeiro_dia_do_mes_e_instante_zero_sem_panico_e_sem_numero_invalido() {
    let Some(u) = url() else { return };
    let (org, mut cli, ck) = finops_pronto(&u).await;
    // 01/12/2026 00:00:00 em São Paulo = 03:00 UTC: zero segundos corridos no mês
    let agora = Utc.with_ymd_and_hms(2026, 12, 1, 3, 0, 0).unwrap();
    ingerir(&mut cli, org, serde_json::json!({"fluxos": [fl("f", "p", "x", None)], "execucoes": [com_custo("f", "1", agora, 0.0, 0)]})).await.unwrap();
    cli.execute("UPDATE fluxos SET orcamento_usd_mes=100, orcamento_min_mes=60 WHERE org_id=$1", &[&org]).await.unwrap();
    rodar_finops(&cli, org, agora).await;
    let x = ag::ultima(&cli, Org(org), "finops").await.unwrap().expect("execução");
    assert_eq!(x.estado, "concluida", "{:?}", x.erro);
    let uso = tower_panel::orcamento::uso_do_mes(&cli, Org(org), agora).await.unwrap();
    assert!(uso.iter().all(|u| u.usd_proj.is_finite() && u.min_proj.is_finite()));
    assert_eq!(chamar(&app(&u), "GET", "/agentes/finops", None, Some(&ck), None).await.status, 200);
}

#[tokio::test]
#[ignore = "defeito (nota): projeção linear no começo do mês dá falso alerta 'media' (US$ 0,50 em 10 min projeta US$ 2.232 contra teto de US$ 100)"]
async fn finops_orcamento_nao_alerta_projecao_com_poucos_minutos_de_mes() {
    let Some(u) = url() else { return };
    let (org, mut cli, _) = finops_pronto(&u).await;
    let agora = Utc.with_ymd_and_hms(2026, 12, 1, 3, 10, 0).unwrap(); // 00:10 em São Paulo
    ingerir(&mut cli, org, serde_json::json!({"fluxos": [fl("f", "p", "x", None)], "execucoes": [com_custo("f", "1", agora - Duration::minutes(5), 0.5, 60)]})).await.unwrap();
    cli.execute("UPDATE fluxos SET orcamento_usd_mes=100 WHERE org_id=$1", &[&org]).await.unwrap();
    rodar_finops(&cli, org, agora).await;
    let a = ag::achados_abertos(&cli, Org(org), Some("finops")).await.unwrap();
    assert!(a.iter().all(|a| a.chave != "orcamento:f"), "alerta de projeção com 10 minutos de mês: {:?}", a.iter().map(|a| &a.titulo).collect::<Vec<_>>());
}

#[tokio::test]
async fn finops_achado_de_orcamento_resolve_quando_o_orcamento_sobe_e_ao_virar_o_mes() {
    let Some(u) = url() else { return };
    let (org, mut cli, _) = finops_pronto(&u).await;
    let agora = Utc.with_ymd_and_hms(2026, 12, 10, 12, 0, 0).unwrap();
    ingerir(&mut cli, org, serde_json::json!({"fluxos": [fl("f", "p", "x", None)], "execucoes": [com_custo("f", "1", agora - Duration::days(3), 50.0, 60)]})).await.unwrap();
    cli.execute("UPDATE fluxos SET orcamento_usd_mes=20 WHERE org_id=$1", &[&org]).await.unwrap();
    rodar_finops(&cli, org, agora).await;
    let tem = |a: &[ag::Achado]| a.iter().any(|a| a.chave == "orcamento:f");
    let a = ag::achados_abertos(&cli, Org(org), Some("finops")).await.unwrap();
    assert!(tem(&a), "estouro deveria gerar achado");
    assert!(a.iter().any(|a| a.chave == "orcamento:f" && a.gravidade == "alta"));
    // o dono sobe o teto; no próximo ciclo (20 h depois) o achado se resolve
    cli.execute("UPDATE fluxos SET orcamento_usd_mes=100000 WHERE org_id=$1", &[&org]).await.unwrap();
    let depois = agora + Duration::hours(21);
    rodar_finops(&cli, org, depois).await;
    let a = ag::achados_abertos(&cli, Org(org), Some("finops")).await.unwrap();
    assert!(!tem(&a), "achado de orçamento ficou aberto depois de o teto subir");
    // orçamento removido: idem
    cli.execute("UPDATE fluxos SET orcamento_usd_mes=20 WHERE org_id=$1", &[&org]).await.unwrap();
    rodar_finops(&cli, org, depois + Duration::hours(21)).await;
    assert!(tem(&ag::achados_abertos(&cli, Org(org), Some("finops")).await.unwrap()));
    cli.execute("UPDATE fluxos SET orcamento_usd_mes=NULL WHERE org_id=$1", &[&org]).await.unwrap();
    rodar_finops(&cli, org, depois + Duration::hours(42)).await;
    assert!(!tem(&ag::achados_abertos(&cli, Org(org), Some("finops")).await.unwrap()), "achado ficou aberto sem orçamento");
    // virada do mês: o gasto de dezembro não conta em janeiro
    cli.execute("UPDATE fluxos SET orcamento_usd_mes=20 WHERE org_id=$1", &[&org]).await.unwrap();
    let jan = Utc.with_ymd_and_hms(2027, 1, 15, 12, 0, 0).unwrap();
    rodar_finops(&cli, org, jan).await;
    assert!(!tem(&ag::achados_abertos(&cli, Org(org), Some("finops")).await.unwrap()), "gasto do mês anterior contado no novo mês");
}

#[tokio::test]
async fn finops_orcamento_isolado_por_org_mesmo_slug() {
    let Some(u) = url() else { return };
    let (a, mut cli, _) = finops_pronto(&u).await;
    let (b, _, ckb) = finops_pronto(&u).await;
    let agora = Utc.with_ymd_and_hms(2026, 12, 10, 12, 0, 0).unwrap();
    ingerir(&mut cli, a, serde_json::json!({"fluxos": [fl("f", "p-so-da-a", "x", None)], "execucoes": [com_custo("f", "1", agora - Duration::days(3), 500.0, 60)]})).await.unwrap();
    ingerir(&mut cli, b, serde_json::json!({"fluxos": [fl("f", "p-so-da-b", "x", None)], "execucoes": [com_custo("f", "1", agora - Duration::days(3), 1.0, 60)]})).await.unwrap();
    cli.execute("UPDATE fluxos SET orcamento_usd_mes=10 WHERE org_id=$1", &[&a]).await.unwrap();
    cli.execute("UPDATE fluxos SET orcamento_usd_mes=1000 WHERE org_id=$1", &[&b]).await.unwrap();
    rodar_finops(&cli, a, agora).await;
    rodar_finops(&cli, b, agora).await;
    let ab = ag::achados_abertos(&cli, Org(b), Some("finops")).await.unwrap();
    assert!(ab.iter().all(|x| x.chave != "orcamento:f"), "estouro da A apareceu na B");
    let r = chamar(&app(&u), "GET", "/agentes/finops", None, Some(&ckb), None).await;
    assert!(!r.corpo.contains("p-so-da-a"));
}

// ============================================================ prova que passaria sem a mudança

#[tokio::test]
async fn migracao_0011_cria_colunas_indice_e_constraint_e_e_reexecutavel() {
    let Some(u) = url() else { return };
    garantir_base(&u).await;
    let cli = direto(&u).await;
    for col in ["canario", "orcamento_usd_mes", "orcamento_min_mes"] {
        let n: i64 = cli.query_one("SELECT count(*) FROM information_schema.columns WHERE table_name='fluxos' AND column_name=$1", &[&col]).await.unwrap().get(0);
        assert_eq!(n, 1, "{col}");
    }
    let n: i64 = cli.query_one("SELECT count(*) FROM pg_indexes WHERE indexname='incidentes_um_canario_aberto'", &[]).await.unwrap().get(0);
    assert_eq!(n, 1);
    // a constraint aceita 'canario' e continua recusando tipo inventado; dois canários abertos no mesmo fluxo são recusados pelo banco
    let org = nova(&u).await;
    let ok = |tipo: &str| {
        let tipo = tipo.to_string();
        let cli = &cli;
        async move { cli.execute("INSERT INTO incidentes (org_id, fluxo, tipo, aberto_em) VALUES ($1,'f',$2,now())", &[&org, &tipo]).await }
    };
    assert!(ok("canario").await.is_ok());
    assert!(ok("canario").await.is_err(), "índice único de canário aberto ausente");
    assert!(ok("tipo_inventado").await.is_err(), "constraint de tipo aceitou valor inventado");
    // reexecutar o SQL da migração não pode falhar
    let sql = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/migrations/0011_canario_orcamento.sql")).unwrap();
    cli.batch_execute(&sql).await.expect("migração 0011 não é reexecutável");
    cli.batch_execute(&sql).await.expect("migração 0011 não é reexecutável (3ª vez)");
}

#[tokio::test]
async fn orcamento_e_canario_testes_da_frente_a_falhariam_sem_a_checagem_de_org() {
    // Guarda contra "prova que passaria sem a mudança": sem o filtro org_id, o fluxo de B com o mesmo slug seria afetado.
    let Some(u) = url() else { return };
    let (a, b) = (nova(&u).await, nova(&u).await);
    let mut cli = direto(&u).await;
    for o in [a, b] {
        ingerir(&mut cli, o, serde_json::json!({"fluxos": [fl("f", "p", "x", Some("ok=1"))], "execucoes": [ex("f", "k", Utc::now() - Duration::hours(1), 5, "sucesso", "nada")]})).await.unwrap();
    }
    let agora = Utc::now();
    cli.execute("UPDATE fluxos SET canario=NULL WHERE org_id=$1", &[&b]).await.unwrap();
    verificar(&mut cli, a, agora).await;
    verificar(&mut cli, b, agora).await;
    assert_eq!((abertos_canario(&cli, a, "f").await, abertos_canario(&cli, b, "f").await), (1, 0));
    // remover o canário de B não pode encerrar o incidente de A
    verificar(&mut cli, b, agora).await;
    assert_eq!(abertos_canario(&cli, a, "f").await, 1);
}

#[tokio::test]
#[ignore = "defeito: redigir() não pega JWT solto (jwt=eyJ..., Cookie) e o raio-x mostra o log com ele"]
async fn raiox_nao_vaza_jwt_no_log() {
    let Some(u) = url() else { return };
    let org = nova(&u).await;
    let mut cli = direto(&u).await;
    let t = Utc::now() - Duration::hours(1);
    ingerir(&mut cli, org, serde_json::json!({"fluxos": [fl("f", "p", "x", None)], "execucoes": [ex("f", "k", t, 5, "falha", &format!("Error: x\nCookie: sessao=abc; jwt={JWT}"))]})).await.unwrap();
    cli.execute("UPDATE execucoes SET log_final=$2 WHERE org_id=$1", &[&org, &format!("Error: x\nCookie: sessao=abc; jwt={JWT}")]).await.unwrap();
    let id = id_exec(&cli, org, "k").await;
    let (ck, _) = sessao_com_papel(&u, org, "leitor").await;
    let r = chamar(&app(&u), "GET", &format!("/execucoes/{id}"), None, Some(&ck), None).await;
    assert!(!r.corpo.contains(JWT));
}

#[tokio::test]
#[ignore = "defeito (nota): o campo 'Arquivo' do raio-x mostra execucoes.arquivo sem redigir (token em query string do caminho aparece)"]
async fn raiox_nao_vaza_token_no_caminho_do_arquivo() {
    let Some(u) = url() else { return };
    let org = nova(&u).await;
    let mut cli = direto(&u).await;
    let t = Utc::now() - Duration::hours(1);
    let mut e = ex("f", "k", t, 5, "falha", "Error: x");
    e["arquivo"] = serde_json::json!("/x/a.log?token=tokenNoArquivo123456");
    ingerir(&mut cli, org, serde_json::json!({"fluxos": [fl("f", "p", "x", None)], "execucoes": [e]})).await.unwrap();
    let id = id_exec(&cli, org, "k").await;
    let (ck, _) = sessao_com_papel(&u, org, "leitor").await;
    let r = chamar(&app(&u), "GET", &format!("/execucoes/{id}"), None, Some(&ck), None).await;
    assert!(!r.corpo.contains("tokenNoArquivo123456"));
}
