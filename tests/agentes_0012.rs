//! 0012: incidente de falha, Reliability e DevOps com dados reais, achados e teto de tempo.
mod comum;

use chrono::{DateTime, Duration, Utc};
use comum::*;
use std::sync::Mutex;
use tower_panel::agentes::{self as ag, Deps};
use tower_panel::alertas::{self, Aviso, Entrega, Evento, Futuro, Notificador};
use tower_panel::conciliacao;
use tower_panel::dados::{self, Ingest, Org};
use tower_panel::ferramentas::github::Cliente;
use tower_panel::{Estado, router};

async fn direto(url: &str) -> tokio_postgres::Client {
    let (c, con) = tokio_postgres::connect(url, tokio_postgres::NoTls).await.expect("conexão de teste");
    tokio::spawn(con);
    c
}

fn sfx() -> String {
    format!("{}{}", std::process::id(), Utc::now().timestamp_micros())
}

#[derive(Default)]
struct Conta(Mutex<Vec<String>>);

impl Notificador for Conta {
    fn notificar<'a>(&'a self, a: &'a Aviso) -> Futuro<'a> {
        Box::pin(async move {
            self.0.lock().unwrap().push(format!("{:?}:{}:{}", a.evento, a.fluxo, a.tipo));
            Entrega::Enviado
        })
    }
}

impl Conta {
    fn n(&self) -> usize {
        self.0.lock().unwrap().len()
    }
}

struct Cen {
    org: i64,
    uid: i64,
}

async fn nova(url: &str, devops: bool) -> Cen {
    garantir_base(url).await;
    let cli = direto(url).await;
    let org = nova_org(url, &format!("a12-{}", sfx())).await;
    let (_, uid) = sessao_com_papel(url, org, "operador").await;
    ag::definir_ligado(&cli, Org(org), "reliability", true, uid).await.unwrap();
    if devops {
        ag::definir_ligado(&cli, Org(org), "devops", true, uid).await.unwrap();
    }
    Cen { org, uid }
}

fn iso(d: DateTime<Utc>) -> String {
    d.to_rfc3339()
}

async fn ingerir(cli: &mut tokio_postgres::Client, org: i64, j: serde_json::Value) {
    let ing: Ingest = serde_json::from_value(j).unwrap();
    match dados::ingerir(cli, Org(org), &ing).await {
        Ok(_) => {}
        Err(dados::ErroIngest::Invalido(m)) | Err(dados::ErroIngest::Banco(m)) => panic!("ingest: {m}"),
    }
}

fn fluxo(slug: &str, projeto: &str) -> serde_json::Value {
    serde_json::json!({"slug": slug, "nome": slug, "projeto": projeto, "agenda": "0 9 * * *", "comando": "x", "log_glob": "/x/*.log"})
}

fn exec(slug: &str, chave: &str, inicio: DateTime<Utc>, status: &str, cod: i64, log: &str) -> serde_json::Value {
    serde_json::json!({"chave": chave, "fluxo": slug, "inicio": iso(inicio), "fim": iso(inicio + Duration::seconds(30)), "status": status, "codigo_saida": cod, "log_final": log, "arquivo": "/x/a.log"})
}

fn deps<'a>(gh: &'a Cliente) -> Deps<'a> {
    Deps { chave: None, github: gh }
}

async fn processar(cli: &tokio_postgres::Client, org: i64) {
    let gh = Cliente::com_base("http://127.0.0.1:1");
    ag::processar_org(cli, Org(org), &deps(&gh), Utc::now()).await.unwrap();
}

async fn incidente_falhou(cli: &tokio_postgres::Client, org: i64, fluxo: &str) -> i64 {
    cli.query_one("SELECT id FROM incidentes WHERE org_id = $1 AND fluxo = $2 AND tipo = 'falhou' ORDER BY id DESC LIMIT 1", &[&org, &fluxo]).await.unwrap().get(0)
}

#[tokio::test]
async fn falha_abre_incidente_e_sucesso_seguinte_recupera_com_um_email_cada() {
    let Some(u) = url() else { return };
    let c = nova(&u, false).await;
    let mut cli = direto(&u).await;
    let n = Conta::default();
    let t = Utc::now();
    ingerir(&mut cli, c.org, serde_json::json!({"fluxos": [fluxo("job-a", "pa")], "execucoes": [exec("job-a", "k1", t - Duration::minutes(30), "falha", 1, "ok\nERRO: x")]})).await;
    let (ab, rec) = alertas::avaliar_falhas(&mut cli, Org(c.org), Utc::now()).await.unwrap();
    assert_eq!((ab, rec), (1, 0));
    // idempotente: não abre outro incidente aberto para o mesmo fluxo
    assert_eq!(alertas::avaliar_falhas(&mut cli, Org(c.org), Utc::now()).await.unwrap(), (0, 0));
    conciliacao::notificar_pendentes(&cli, Org(c.org), &n, Utc::now()).await.unwrap();
    conciliacao::notificar_pendentes(&cli, Org(c.org), &n, Utc::now()).await.unwrap();
    assert_eq!(n.n(), 1, "{:?}", n.0.lock().unwrap());
    let id = incidente_falhou(&cli, c.org, "job-a").await;
    let estado: String = cli.query_one("SELECT estado FROM incidentes WHERE id = $1", &[&id]).await.unwrap().get(0);
    assert_eq!(estado, "aberto");

    ingerir(&mut cli, c.org, serde_json::json!({"execucoes": [exec("job-a", "k2", t - Duration::minutes(5), "sucesso", 0, "ok")]})).await;
    assert_eq!(alertas::avaliar_falhas(&mut cli, Org(c.org), Utc::now()).await.unwrap(), (0, 1));
    conciliacao::notificar_pendentes(&cli, Org(c.org), &n, Utc::now()).await.unwrap();
    conciliacao::notificar_pendentes(&cli, Org(c.org), &n, Utc::now()).await.unwrap();
    assert_eq!(n.n(), 2, "{:?}", n.0.lock().unwrap());
    assert!(n.0.lock().unwrap()[1].starts_with(&format!("{:?}", Evento::Recuperado)));
    let estado: String = cli.query_one("SELECT estado FROM incidentes WHERE id = $1", &[&id]).await.unwrap().get(0);
    assert_eq!(estado, "recuperado");
}

#[tokio::test]
async fn reliability_extrai_a_primeira_linha_de_erro_sem_segredo_e_conta_a_recorrencia() {
    let Some(u) = url() else { return };
    let c = nova(&u, false).await;
    let mut cli = direto(&u).await;
    let t = Utc::now();
    let log = "inicio\nconectando\nError: conexão recusada token=ghp_abcdefghijklmnopqrstuvwxyz0123456789 Bearer abc.def.ghi\nTraceback (most recent call last):\nfim";
    ingerir(&mut cli, c.org, serde_json::json!({"fluxos": [fluxo("job-b", "pb")], "execucoes": [
        exec("job-b", "k0", t - Duration::days(10), "sucesso", 0, "ok"),
        exec("job-b", "k1", t - Duration::days(2), "falha", 1, "Error: antiga"),
        exec("job-b", "k2", t - Duration::days(1), "falha", 1, "Error: antiga"),
        exec("job-b", "k3", t - Duration::minutes(20), "falha", 2, log)]})).await;
    alertas::avaliar_falhas(&mut cli, Org(c.org), Utc::now()).await.unwrap();
    processar(&cli, c.org).await;
    let inc = incidente_falhou(&cli, c.org, "job-b").await;
    let x = ag::do_incidente(&cli, Org(c.org), inc).await.unwrap().expect("execução do Reliability");
    assert_eq!(x.estado, "concluida", "{:?}", x.erro);
    assert!(x.passos.len() >= 7 && x.passos.iter().all(|p| p.estado == "ok"));
    let p2 = x.passos[1].resultado.clone().unwrap();
    assert!(p2.contains("código de saída 2") && p2.contains("conexão recusada"), "{p2}");
    let tudo = format!("{} {:?} {:?}", p2, x.passos.iter().map(|p| &p.resultado).collect::<Vec<_>>(), x.evidencias.iter().map(|e| &e.descricao).collect::<Vec<_>>());
    assert!(!tudo.contains("ghp_abcdefgh") && !tudo.contains("abc.def.ghi"), "{tudo}");
    assert_eq!(x.passos[3].resultado.as_deref(), Some("3 falhas em 7 dias e 3 em 30 dias"));
    let achados = ag::achados_do_incidente(&cli, Org(c.org), inc).await.unwrap();
    assert_eq!(achados.len(), 1);
    assert_eq!(achados[0].gravidade, "alta", "recorrente (3 em 7 dias)");
    assert!(!achados[0].titulo.contains("ghp_") && !achados[0].detalhe.contains("ghp_"));
}

async fn atraso(org: i64, cli: &tokio_postgres::Client, com_batimento_de_outro: bool) -> i64 {
    let cli_i = &cli;
    cli_i.execute("INSERT INTO fluxos (org_id, slug, nome, agenda, projeto) VALUES ($1, 'job-c', 'job-c', '*/10 * * * *', 'pc')", &[&org]).await.unwrap();
    if com_batimento_de_outro {
        cli_i.execute("INSERT INTO fluxos (org_id, slug, nome, agenda, projeto, ultimo_batimento) VALUES ($1, 'outro', 'outro', '*/10 * * * *', 'pc', now())", &[&org]).await.unwrap();
    }
    cli_i
        .query_one("INSERT INTO incidentes (org_id, fluxo, tipo, aberto_em) VALUES ($1, 'job-c', 'atrasado', now() - interval '20 minutes') RETURNING id", &[&org])
        .await
        .unwrap()
        .get(0)
}

#[tokio::test]
async fn atrasado_distingue_job_que_nao_rodou_de_maquina_parada() {
    let Some(u) = url() else { return };
    let cli = direto(&u).await;
    let a = nova(&u, false).await;
    let ia = atraso(a.org, &cli, true).await;
    let b = nova(&u, false).await;
    let ib = atraso(b.org, &cli, false).await;
    processar(&cli, a.org).await;
    processar(&cli, b.org).await;
    let xa = ag::do_incidente(&cli, Org(a.org), ia).await.unwrap().unwrap();
    let xb = ag::do_incidente(&cli, Org(b.org), ib).await.unwrap().unwrap();
    assert_eq!(xa.estado, "concluida", "{:?}", xa.erro);
    assert_eq!(xb.estado, "concluida", "{:?}", xb.erro);
    assert!(xa.passos[2].resultado.as_deref().unwrap().contains("agente local vivo"), "{:?}", xa.passos[2].resultado);
    assert!(xb.passos[2].resultado.as_deref().unwrap().contains("nenhum outro fluxo mandou batimento"), "{:?}", xb.passos[2].resultado);
    let aa = ag::achados_do_incidente(&cli, Org(a.org), ia).await.unwrap();
    let ab = ag::achados_do_incidente(&cli, Org(b.org), ib).await.unwrap();
    assert!(aa[0].titulo.contains("o job não rodou") && aa[0].gravidade == "media", "{:?}", aa[0].titulo);
    assert!(ab[0].titulo.contains("máquina ou agente parado") && ab[0].gravidade == "alta", "{:?}", ab[0].titulo);
}

#[tokio::test]
async fn devops_liga_a_mudanca_da_janela_como_hipotese_e_acha_causa_comum() {
    let Some(u) = url() else { return };
    let c = nova(&u, true).await;
    let mut cli = direto(&u).await;
    let t = Utc::now();
    ingerir(&mut cli, c.org, serde_json::json!({
        "fluxos": [fluxo("job-d", "pd"), fluxo("job-e", "pd"), fluxo("job-z", "outro")],
        "execucoes": [exec("job-d", "d1", t - Duration::minutes(20), "falha", 1, "Error: boom"), exec("job-e", "e1", t - Duration::minutes(18), "falha", 1, "Error: boom"),
                      exec("job-z", "z1", t - Duration::minutes(19), "falha", 1, "Error: boom")],
        "mudancas": [{"projeto": "pd", "sha": "abc1234", "em": iso(t - Duration::hours(3)), "mensagem": "troca o cliente http"},
                     {"projeto": "pd", "sha": "0ddba11", "em": iso(t - Duration::hours(40)), "mensagem": "fora da janela"}]
    })).await;
    alertas::avaliar_falhas(&mut cli, Org(c.org), Utc::now()).await.unwrap();
    processar(&cli, c.org).await;
    let inc = incidente_falhou(&cli, c.org, "job-d").await;
    let x = ag::do_incidente_de(&cli, Org(c.org), "devops", inc).await.unwrap().expect("execução do DevOps");
    assert_eq!(x.estado, "concluida", "{:?}", x.erro);
    assert!(x.passos[1].resultado.as_deref().unwrap().starts_with("1 mudanças no projeto pd"), "{:?}", x.passos[1].resultado);
    assert!(x.evidencias.iter().any(|e| e.descricao.contains("abc1234") && e.descricao.contains("troca o cliente http")));
    assert!(!x.evidencias.iter().any(|e| e.descricao.contains("0ddba11")));
    assert_eq!(x.passos[2].estado, "pulado");
    assert!(x.passos[2].resultado.as_deref().unwrap().contains("sem credencial"));
    let p4 = x.passos[3].resultado.clone().unwrap();
    assert!(p4.contains("job-e") && !p4.contains("job-z"), "{p4}");
    let analise = x.passos.iter().find(|p| p.ferramenta.as_deref() == Some("analise.local")).and_then(|p| p.resultado.clone()).unwrap();
    assert!(analise.contains("Hipóteses (baixa confiança)") && analise.contains("não está comprovada") && analise.contains("causa comum"), "{analise}");
    assert_eq!((x.custo_usd, x.tokens), (0.0, 0));
    // diário: resumo por projeto vira achado info
    let info: i64 = cli.query_one("SELECT count(*) FROM agente_achados WHERE org_id = $1 AND agente = 'devops' AND gravidade = 'info' AND resolvido_em IS NULL", &[&c.org]).await.unwrap().get(0);
    assert_eq!(info, 1);
}

#[tokio::test]
async fn achado_nao_duplica_se_resolve_e_a_org_b_nao_ve() {
    let Some(u) = url() else { return };
    let c = nova(&u, false).await;
    let b = nova(&u, false).await;
    let mut cli = direto(&u).await;
    let t = Utc::now();
    ingerir(&mut cli, c.org, serde_json::json!({"fluxos": [fluxo("job-f", "pf")], "execucoes": [exec("job-f", "f1", t - Duration::minutes(10), "falha", 1, "Error: segredo-do-a-xyz")]})).await;
    alertas::avaliar_falhas(&mut cli, Org(c.org), Utc::now()).await.unwrap();
    processar(&cli, c.org).await;
    processar(&cli, c.org).await;
    let ab = ag::achados_abertos(&cli, Org(c.org), Some("reliability")).await.unwrap();
    assert_eq!(ab.len(), 1, "não duplica");
    let inc = incidente_falhou(&cli, c.org, "job-f").await;
    // registrar o mesmo achado de novo não cria outro
    let novo = ag::NovoAchado { gravidade: "alta", titulo: "x".into(), detalhe: "y".into(), fluxo: None, chave: ab[0].chave.clone() };
    assert!(!ag::registrar_achado(&cli, Org(c.org), "reliability", None, &novo, Utc::now()).await.unwrap());
    assert_eq!(ag::achados_abertos(&cli, Org(c.org), None).await.unwrap().len(), 1);
    // outra organização não vê
    assert!(ag::achados_abertos(&cli, Org(b.org), None).await.unwrap().is_empty());
    assert!(ag::achados_do_incidente(&cli, Org(b.org), inc).await.unwrap().is_empty());
    assert_eq!(ag::contagem_achados(&cli, Org(b.org)).await.unwrap().len(), 0);
    let app = router(Estado::com_github(Ok(cfg(&u)), "http://127.0.0.1:1"));
    let (cb, _) = sessao_com_papel(&u, b.org, "operador").await;
    let pb = comum::chamar(&app, "GET", "/agentes/reliability", None, Some(&cb), None).await;
    assert_eq!(pb.status, 200);
    assert!(!pb.corpo.contains("job-f") && !pb.corpo.contains("segredo-do-a-xyz"));
    let (ca, _) = sessao_com_papel(&u, c.org, "operador").await;
    let pa = comum::chamar(&app, "GET", "/agentes/reliability", None, Some(&ca), None).await;
    assert!(pa.corpo.contains("Achados abertos") && pa.corpo.contains("job-f falhou"), "{}", pa.corpo.len());
    let ia = comum::chamar(&app, "GET", &format!("/incidentes/{inc}"), None, Some(&ca), None).await;
    assert!(ia.corpo.contains("Achados dos agentes neste incidente"));
    let da = comum::chamar(&app, "GET", "/agentes/devops", None, Some(&ca), None).await;
    assert_eq!(da.status, 200);
    // recupera: o achado se resolve sozinho
    ingerir(&mut cli, c.org, serde_json::json!({"execucoes": [exec("job-f", "f2", t - Duration::minutes(1), "sucesso", 0, "ok")]})).await;
    alertas::avaliar_falhas(&mut cli, Org(c.org), Utc::now()).await.unwrap();
    processar(&cli, c.org).await;
    assert!(ag::achados_abertos(&cli, Org(c.org), None).await.unwrap().is_empty());
    let r: Option<DateTime<Utc>> = cli.query_one("SELECT resolvido_em FROM agente_achados WHERE org_id = $1", &[&c.org]).await.unwrap().get(0);
    assert!(r.is_some());
}

#[tokio::test]
async fn teto_de_tempo_deixa_o_resto_para_o_proximo_ciclo() {
    let Some(u) = url() else { return };
    let c = nova(&u, false).await;
    let mut cli = direto(&u).await;
    ingerir(&mut cli, c.org, serde_json::json!({"fluxos": [fluxo("job-g", "pg")], "execucoes": [exec("job-g", "g1", Utc::now() - Duration::minutes(10), "falha", 1, "Error: x")]})).await;
    alertas::avaliar_falhas(&mut cli, Org(c.org), Utc::now()).await.unwrap();
    let gh = Cliente::com_base("http://127.0.0.1:1");
    let n = ag::processar_org_com_teto(&cli, Org(c.org), &deps(&gh), Utc::now(), std::time::Duration::ZERO, std::time::Instant::now()).await.unwrap();
    assert_eq!(n, 0);
    let inc = incidente_falhou(&cli, c.org, "job-g").await;
    let x = ag::do_incidente(&cli, Org(c.org), inc).await.unwrap().expect("execução criada");
    assert_eq!(x.estado, "executando");
    assert!(x.passos.iter().all(|p| p.estado == "pendente" || p.estado == "executando"), "nada avançou");
    processar(&cli, c.org).await;
    let x = ag::do_incidente(&cli, Org(c.org), inc).await.unwrap().unwrap();
    assert_eq!(x.estado, "concluida");
    let _ = c.uid;
}
