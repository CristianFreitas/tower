//! 0015 frente A: canário de resultado (ingest, incidente, recuperação, Reliability, Operação) e orçamento por fluxo (edição,
//! auditoria, papéis, FinOps a 80% e no estouro). Banco real (`DATABASE_URL_TEST`).
mod comum;

use chrono::{DateTime, Duration, TimeZone, Utc};
use comum::*;
use tower_panel::agentes::{self as ag, Deps};
use tower_panel::alertas::{self, NotificadorLog};
use tower_panel::dados::{self, Ingest, Org};
use tower_panel::ferramentas::github::Cliente;
use tower_panel::orcamento::{self, Nivel};

async fn direto(url: &str) -> tokio_postgres::Client {
    let (c, con) = tokio_postgres::connect(url, tokio_postgres::NoTls).await.expect("conexão de teste");
    tokio::spawn(con);
    c
}

fn sfx() -> String {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    format!("{}-{}-{}", std::process::id(), Utc::now().timestamp_micros(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
}

async fn ingerir(cli: &mut tokio_postgres::Client, org: i64, j: serde_json::Value) -> Result<(), String> {
    let ing: Ingest = serde_json::from_value(j).unwrap();
    match dados::ingerir(cli, Org(org), &ing).await {
        Ok(_) => Ok(()),
        Err(dados::ErroIngest::Invalido(m)) | Err(dados::ErroIngest::Banco(m)) => Err(m),
    }
}

fn fl(slug: &str, projeto: &str, canario: Option<&str>) -> serde_json::Value {
    let mut f = serde_json::json!({"slug": slug, "nome": slug, "projeto": projeto, "agenda": "", "comando": "x", "log_glob": "/x/*.log"});
    if let Some(c) = canario {
        f["canario"] = serde_json::json!(c);
    }
    f
}

fn ex(slug: &str, chave: &str, inicio: DateTime<Utc>, dur_s: i64, status: &str, log: &str) -> serde_json::Value {
    serde_json::json!({"chave": chave, "fluxo": slug, "inicio": inicio.to_rfc3339(), "fim": (inicio + Duration::seconds(dur_s)).to_rfc3339(), "status": status,
        "codigo_saida": if status == "falha" { 1 } else { 0 }, "log_final": log, "arquivo": "/x/a.log"})
}

async fn verificar(cli: &mut tokio_postgres::Client, org: i64, agora: DateTime<Utc>) -> alertas::Resultado {
    alertas::verificar_org(cli, Org(org), agora, 90, &NotificadorLog).await.unwrap()
}

async fn incidentes_canario(cli: &tokio_postgres::Client, org: i64, fluxo: &str, estado: &str) -> i64 {
    cli.query_one("SELECT count(*) FROM incidentes WHERE org_id=$1 AND fluxo=$2 AND tipo='canario' AND estado=$3", &[&org, &fluxo, &estado]).await.unwrap().get(0)
}

async fn lido(c: &tokio_postgres::Client, o: i64) -> (Option<f64>, Option<i32>) {
    let r = c.query_one("SELECT orcamento_usd_mes::float8, orcamento_min_mes FROM fluxos WHERE org_id=$1 AND slug='f'", &[&o]).await.unwrap();
    (r.get(0), r.get(1))
}

async fn nova(url: &str) -> i64 {
    garantir_base(url).await;
    nova_org(url, &format!("a15-{}", sfx())).await
}

// ------------------------------------------------------------------ canário

#[tokio::test]
async fn ingest_valida_o_canario_tamanho_sintaxe_e_programa_grande() {
    let Some(u) = url() else { return };
    let org = nova(&u).await;
    let mut cli = direto(&u).await;
    let t = Utc::now() - Duration::hours(1);
    for (padrao, trecho) in [("(abc", "inválida"), (&"a".repeat(201), "200"), ("((a{100}){100}){100}", "grande")] {
        let r = ingerir(&mut cli, org, serde_json::json!({"fluxos": [fl("f", "p", Some(padrao))], "execucoes": [ex("f", "x", t, 5, "sucesso", "ok")]})).await;
        let m = r.expect_err(padrao);
        assert!(m.contains("canário do fluxo f") && m.contains(trecho), "{m}");
    }
    // nada do lote inválido foi gravado
    let n: i64 = cli.query_one("SELECT (SELECT count(*) FROM fluxos WHERE org_id=$1) + (SELECT count(*) FROM execucoes WHERE org_id=$1)", &[&org]).await.unwrap().get(0);
    assert_eq!(n, 0);
    ingerir(&mut cli, org, serde_json::json!({"fluxos": [fl("f", "p", Some("  enviados: [1-9]\\d*  "))], "execucoes": []})).await.unwrap();
    let c: Option<String> = cli.query_one("SELECT canario FROM fluxos WHERE org_id=$1 AND slug='f'", &[&org]).await.unwrap().get(0);
    assert_eq!(c.as_deref(), Some("enviados: [1-9]\\d*"));
    // o agente que deixa de declarar remove o canário
    ingerir(&mut cli, org, serde_json::json!({"fluxos": [fl("f", "p", None)], "execucoes": []})).await.unwrap();
    let c: Option<String> = cli.query_one("SELECT canario FROM fluxos WHERE org_id=$1 AND slug='f'", &[&org]).await.unwrap().get(0);
    assert_eq!(c, None);
}

#[tokio::test]
async fn sucesso_sem_o_padrao_abre_um_incidente_e_com_o_padrao_recupera() {
    let Some(u) = url() else { return };
    let org = nova(&u).await;
    let outra = nova(&u).await;
    let mut cli = direto(&u).await;
    let agora = Utc::now();
    ingerir(&mut cli, org, serde_json::json!({"fluxos": [fl("f", "p", Some(r"enviados: [1-9]\d*"))], "execucoes": [ex("f", "a", agora - Duration::hours(3), 60, "sucesso", "tudo certo\nenviados: 0")]})).await.unwrap();
    // mesmo slug em outra organização, sem canário: não é afetado
    ingerir(&mut cli, outra, serde_json::json!({"fluxos": [fl("f", "p", None)], "execucoes": [ex("f", "a", agora - Duration::hours(3), 60, "sucesso", "enviados: 0")]})).await.unwrap();
    let r = verificar(&mut cli, org, agora).await;
    assert_eq!((r.canarios_abertos, r.canarios_recuperados), (1, 0));
    assert_eq!(incidentes_canario(&cli, org, "f", "aberto").await, 1);
    assert_eq!(verificar(&mut cli, outra, agora).await.canarios_abertos, 0);
    assert_eq!(incidentes_canario(&cli, outra, "f", "aberto").await, 0);
    // idempotente: outra passada não duplica
    assert_eq!(verificar(&mut cli, org, agora).await.canarios_abertos, 0);
    assert_eq!(incidentes_canario(&cli, org, "f", "aberto").await, 1);
    // um segundo sucesso, também sem o padrão: continua um aberto por fluxo
    ingerir(&mut cli, org, serde_json::json!({"fluxos": [], "execucoes": [ex("f", "b", agora - Duration::hours(2), 60, "sucesso", "enviados: 0")]})).await.unwrap();
    verificar(&mut cli, org, agora).await;
    assert_eq!(incidentes_canario(&cli, org, "f", "aberto").await, 1);
    // sucesso com o padrão recupera
    ingerir(&mut cli, org, serde_json::json!({"fluxos": [], "execucoes": [ex("f", "c", agora - Duration::hours(1), 60, "sucesso", "enviados: 42")]})).await.unwrap();
    let r = verificar(&mut cli, org, agora).await;
    assert_eq!(r.canarios_recuperados, 1);
    assert_eq!((incidentes_canario(&cli, org, "f", "aberto").await, incidentes_canario(&cli, org, "f", "recuperado").await), (0, 1));
    // falha não é "sucesso sem resultado"
    ingerir(&mut cli, org, serde_json::json!({"fluxos": [], "execucoes": [ex("f", "d", agora - Duration::minutes(30), 60, "falha", "erro")]})).await.unwrap();
    verificar(&mut cli, org, agora).await;
    assert_eq!(incidentes_canario(&cli, org, "f", "aberto").await, 0);
}

#[tokio::test]
async fn fluxo_que_perde_o_canario_encerra_o_incidente() {
    let Some(u) = url() else { return };
    let org = nova(&u).await;
    let mut cli = direto(&u).await;
    let agora = Utc::now();
    ingerir(&mut cli, org, serde_json::json!({"fluxos": [fl("f", "p", Some("ok=1"))], "execucoes": [ex("f", "a", agora - Duration::hours(1), 60, "sucesso", "nada")]})).await.unwrap();
    verificar(&mut cli, org, agora).await;
    assert_eq!(incidentes_canario(&cli, org, "f", "aberto").await, 1);
    ingerir(&mut cli, org, serde_json::json!({"fluxos": [fl("f", "p", None)], "execucoes": []})).await.unwrap();
    verificar(&mut cli, org, agora).await;
    assert_eq!((incidentes_canario(&cli, org, "f", "aberto").await, incidentes_canario(&cli, org, "f", "encerrado_manual").await), (0, 1));
}

#[tokio::test]
async fn regex_catastrofica_no_banco_nao_trava_a_verificacao() {
    let Some(u) = url() else { return };
    let org = nova(&u).await;
    let mut cli = direto(&u).await;
    let agora = Utc::now();
    let log = format!("{}b", "a".repeat(60_000));
    ingerir(&mut cli, org, serde_json::json!({"fluxos": [fl("f", "p", Some("(a+)+$"))], "execucoes": [ex("f", "a", agora - Duration::hours(1), 60, "sucesso", &log)]})).await.unwrap();
    let t = std::time::Instant::now();
    let r = verificar(&mut cli, org, agora).await;
    assert!(t.elapsed() < std::time::Duration::from_secs(5), "levou {:?}", t.elapsed());
    assert_eq!(r.canarios_abertos, 1, "o log termina em b: não casa");
}

#[tokio::test]
async fn reliability_investiga_o_canario_e_a_operacao_mostra_sucesso_sem_resultado() {
    let Some(u) = url() else { return };
    let org = nova(&u).await;
    let mut cli = direto(&u).await;
    let (cookie, uid) = sessao_com_papel(&u, org, "operador").await;
    assert!(ag::definir_ligado(&cli, Org(org), "reliability", true, uid).await.unwrap());
    let agora = Utc::now();
    ingerir(&mut cli, org, serde_json::json!({"fluxos": [fl("relatorio", "proj", Some(r"enviados: [1-9]\d*"))], "execucoes": [
        ex("relatorio", "bom", agora - Duration::days(2), 120, "sucesso", "enviados: 10"),
        ex("relatorio", "ruim", agora - Duration::hours(1), 3, "sucesso", "conexao ok\nenviados: 0 token=SEGREDOSECRETO123456789"),
    ]})).await.unwrap();
    verificar(&mut cli, org, agora).await;
    let gh = Cliente::com_base("http://127.0.0.1:1");
    ag::processar_org(&cli, Org(org), &Deps { chave: None, github: &gh }, agora).await.unwrap();
    let x = ag::ultima(&cli, Org(org), "reliability").await.unwrap().expect("execução do Reliability");
    assert_eq!(x.estado, "concluida", "{:?}", x.erro);
    assert_eq!(x.passos.len(), 7);
    let tudo: String = x.passos.iter().map(|p| p.resultado.clone().unwrap_or_default()).collect::<Vec<_>>().join("\n");
    assert!(tudo.contains("não tem o resultado esperado") && tudo.contains("último sucesso com o resultado"), "{tudo}");
    assert!(!tudo.contains("SEGREDOSECRETO"), "o log não pode vazar: {tudo}");
    let a = ag::achados_abertos(&cli, Org(org), Some("reliability")).await.unwrap();
    assert!(a.iter().any(|a| a.titulo.contains("sem o resultado esperado") && a.fluxo.as_deref() == Some("relatorio")), "{:?}", a.iter().map(|a| &a.titulo).collect::<Vec<_>>());
    // Operação
    let app = app(&u);
    let r = chamar(&app, "GET", "/", None, Some(&cookie), None).await;
    assert_eq!(r.status, 200);
    assert!(r.corpo.contains("Sucesso sem resultado") && r.corpo.contains("enviados: [1-9]"), "{}", r.corpo);
    // detalhe do fluxo mostra o canário e o último sucesso sem o padrão
    let d = chamar(&app, "GET", "/fluxos/relatorio", None, Some(&cookie), None).await;
    assert!(d.corpo.contains("Canário de resultado") && d.corpo.contains("Sem o resultado") && d.corpo.contains("incidente #"), "{}", d.corpo);
}

// ------------------------------------------------------------------ orçamento

#[tokio::test]
async fn orcamento_so_operador_e_dono_edita_valida_e_audita() {
    let Some(u) = url() else { return };
    let org = nova(&u).await;
    let outra = nova(&u).await;
    let mut cli = direto(&u).await;
    ingerir(&mut cli, org, serde_json::json!({"fluxos": [fl("f", "p", None)], "execucoes": []})).await.unwrap();
    ingerir(&mut cli, outra, serde_json::json!({"fluxos": [fl("f", "p", None)], "execucoes": []})).await.unwrap();
    let app = app(&u);
    let (op, uid) = sessao_com_papel(&u, org, "operador").await;
    let (leitor, _) = sessao_com_papel(&u, org, "leitor").await;
    let form = "application/x-www-form-urlencoded";
    // leitor: 403 e nada muda
    let r = painel_post(&app, "/fluxos/f/orcamento", &leitor, Some((form, "usd=10&min=60"))).await;
    assert_eq!(r.status, 403);
    assert_eq!(lido(&cli, org).await, (None, None));
    // sem Origin/Sec-Fetch-Site (CSRF): recusado e nada muda
    let r = chamar(&app, "POST", "/fluxos/f/orcamento", None, Some(&op), Some((form, "usd=10&min=60"))).await;
    assert!(r.status == 403 || r.status == 400, "status {}", r.status);
    assert_eq!(lido(&cli, org).await, (None, None));
    // valores inválidos: 400
    for corpo in ["usd=abc&min=", "usd=-5&min=", "usd=0&min=", "usd=&min=1.5", "usd=&min=0", "usd=99999999&min=", "usd=NaN&min="] {
        let r = painel_post(&app, "/fluxos/f/orcamento", &op, Some((form, corpo))).await;
        assert_eq!(r.status, 400, "{corpo}");
    }
    assert_eq!(lido(&cli, org).await, (None, None));
    // fluxo inexistente (e fluxo de outra org não é tocado)
    assert_eq!(painel_post(&app, "/fluxos/nao-existe/orcamento", &op, Some((form, "usd=1&min=1"))).await.status, 404);
    // operador grava, com vírgula decimal
    let r = painel_post(&app, "/fluxos/f/orcamento", &op, Some((form, "usd=12%2C5&min=600"))).await;
    assert_eq!(r.status, 303, "{}", r.corpo);
    assert_eq!(lido(&cli, org).await, (Some(12.5), Some(600)));
    assert_eq!(lido(&cli, outra).await, (None, None), "outra organização intacta");
    let aud: i64 = cli.query_one("SELECT count(*) FROM auditoria WHERE org_id=$1 AND acao='orcamento' AND alvo='f' AND usuario_id=$2", &[&org, &uid]).await.unwrap().get(0);
    assert_eq!(aud, 1);
    // vazio tira o teto de cada dimensão
    painel_post(&app, "/fluxos/f/orcamento", &op, Some((form, "usd=&min=600"))).await;
    assert_eq!(lido(&cli, org).await, (None, Some(600)));
    // tela: operador vê o formulário, leitor só lê
    let d = chamar(&app, "GET", "/fluxos/f", None, Some(&op), None).await;
    assert!(d.corpo.contains("Orçamento mensal") && d.corpo.contains("Salvar orçamento"));
    let d = chamar(&app, "GET", "/fluxos/f", None, Some(&leitor), None).await;
    assert!(d.corpo.contains("Orçamento mensal") && !d.corpo.contains("Salvar orçamento"));
}

#[tokio::test]
async fn finops_avisa_a_80_por_cento_da_projecao_e_no_estouro_e_ignora_quem_nao_tem_orcamento() {
    let Some(u) = url() else { return };
    garantir_base(&u).await;
    let org = nova(&u).await;
    let sem = nova(&u).await;
    let mut cli = direto(&u).await;
    let (cookie, uid) = sessao_com_papel(&u, org, "operador").await;
    assert!(ag::definir_ligado(&cli, Org(org), "finops", true, uid).await.unwrap());
    assert!(ag::definir_ligado(&cli, Org(sem), "finops", true, uid).await.unwrap());
    // 10/12/2026 12:00 UTC: 9,375 dias de 31 -> a projeção é 3,3 vezes o gasto até agora
    let agora = Utc.with_ymd_and_hms(2026, 12, 10, 12, 0, 0).unwrap();
    let dia = Utc.with_ymd_and_hms(2026, 12, 5, 12, 0, 0).unwrap();
    let com_custo = |slug: &str, chave: &str, usd: f64, dur_s: i64| {
        let mut e = ex(slug, chave, dia, dur_s, "sucesso", "ok");
        e["custo_usd"] = serde_json::json!(usd);
        e
    };
    ingerir(&mut cli, org, serde_json::json!({"fluxos": [fl("ok", "cli-a", None), fl("aviso", "cli-a", None), fl("estouro", "cli-b", None), fl("tempo", "cli-b", None), fl("sem", "cli-b", None)], "execucoes": [
        com_custo("ok", "1", 5.0, 60), com_custo("aviso", "1", 25.0, 60), com_custo("estouro", "1", 21.0, 60), com_custo("tempo", "1", 0.0, 300), com_custo("sem", "1", 9999.0, 36000),
    ]})).await.unwrap();
    ingerir(&mut cli, sem, serde_json::json!({"fluxos": [fl("so-um", "p", None)], "execucoes": [com_custo("so-um", "1", 500.0, 60)]})).await.unwrap();
    for (slug, usd, min) in [("ok", Some(100.0), None), ("aviso", Some(100.0), None), ("estouro", Some(20.0), None), ("tempo", None, Some(10))] {
        assert!(orcamento::salvar(&cli, Org(org), slug, usd, min).await.unwrap());
    }
    let usos = orcamento::uso_do_mes(&cli, Org(org), agora).await.unwrap();
    assert_eq!(usos.len(), 4, "'sem' não tem teto e não entra");
    let n = |s: &str| usos.iter().find(|x| x.slug == s).unwrap().nivel();
    assert_eq!((n("ok"), n("aviso"), n("estouro"), n("tempo")), (Nivel::Ok, Nivel::Atencao, Nivel::Estourou, Nivel::Atencao));
    let gh = Cliente::com_base("http://127.0.0.1:1");
    ag::processar_org(&cli, Org(org), &Deps { chave: None, github: &gh }, agora).await.unwrap();
    ag::processar_org(&cli, Org(sem), &Deps { chave: None, github: &gh }, agora).await.unwrap();
    let x = ag::ultima(&cli, Org(org), "finops").await.unwrap().expect("execução");
    assert_eq!((x.estado.as_str(), x.passos.len()), ("concluida", 7), "{:?}", x.erro);
    assert!(x.passos[5].titulo.contains("orçamento"), "{}", x.passos[5].titulo);
    let a = ag::achados_abertos(&cli, Org(org), Some("finops")).await.unwrap();
    let g = |c: &str| a.iter().find(|a| a.chave == c).map(|a| a.gravidade.clone());
    assert_eq!(g("orcamento:aviso").as_deref(), Some("media"));
    assert_eq!(g("orcamento:estouro").as_deref(), Some("alta"));
    assert_eq!(g("orcamento:tempo").as_deref(), Some("media"));
    assert_eq!(g("orcamento:ok"), None, "dentro do orçamento não gera achado");
    assert_eq!(g("orcamento:sem"), None, "sem orçamento não gera achado");
    let det = a.iter().find(|a| a.chave == "orcamento:estouro").unwrap();
    assert!(det.detalhe.contains("US$ 21,00") && det.detalhe.contains("US$ 20,00"), "{}", det.detalhe);
    // a outra organização não tem orçamento: nenhum achado de orçamento, e nada do que a primeira gastou
    let b = ag::achados_abertos(&cli, Org(sem), Some("finops")).await.unwrap();
    assert!(b.iter().all(|a| !a.chave.starts_with("orcamento")), "{:?}", b.iter().map(|a| &a.chave).collect::<Vec<_>>());
    // agregação por projeto ("por cliente")
    let pp = orcamento::por_projeto(&usos);
    let a_ = pp.iter().find(|p| p.projeto == "cli-a").unwrap();
    assert_eq!((a_.fluxos, a_.orc_usd, a_.usd), (2, 200.0, 30.0));
    let b_ = pp.iter().find(|p| p.projeto == "cli-b").unwrap();
    assert_eq!((b_.fluxos, b_.orc_usd, b_.orc_min), (2, 20.0, 10.0));
    // tela do FinOps mostra o orçamento por projeto e por fluxo
    let app = app(&u);
    let r = chamar(&app, "GET", "/agentes/finops", None, Some(&cookie), None).await;
    assert_eq!(r.status, 200);
    assert!(r.corpo.contains("Orçamento do mês") && r.corpo.contains("cli-a") && r.corpo.contains("Estourou") && r.corpo.contains("orc-b"), "{}", r.corpo);
    assert!(!r.corpo.contains("so-um"), "fluxo de outra organização");
}
