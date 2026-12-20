//! Negativos do tester independente da tarefa 0013 (Operations, Security, FinOps, "Rodar agora", migração 0009).
//! Testes com `#[ignore = "defeito: ..."]` provam um defeito confirmado; `#[ignore = "nota: ..."]`, comportamento discutível.
mod comum;

use chrono::{DateTime, Duration, TimeZone, Utc};
use comum::*;
use serde_json::{Value, json};
use std::time::Instant;
use tower_panel::agentes::{self as ag, Deps};
use tower_panel::dados::{self, Ingest, Org};
use tower_panel::ferramentas::github::Cliente;
use tower_panel::{Estado, router};

async fn direto(url: &str) -> tokio_postgres::Client {
    let (c, con) = tokio_postgres::connect(url, tokio_postgres::NoTls).await.expect("conexão de teste");
    tokio::spawn(con);
    c
}

fn sfx() -> String {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    format!("{}-{}-{}", std::process::id(), Utc::now().timestamp_micros(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
}

async fn nova(url: &str, agentes: &[&str]) -> (i64, i64) {
    garantir_base(url).await;
    let cli = direto(url).await;
    let org = nova_org(url, &format!("t13-{}", sfx())).await;
    let (_, uid) = sessao_com_papel(url, org, "operador").await;
    for a in agentes {
        assert!(ag::definir_ligado(&cli, Org(org), a, true, uid).await.unwrap(), "{a}");
    }
    (org, uid)
}

fn iso(d: DateTime<Utc>) -> String {
    d.to_rfc3339()
}

async fn ingerir(cli: &mut tokio_postgres::Client, org: i64, j: Value) {
    let ing: Ingest = serde_json::from_value(j).unwrap();
    if let Err(dados::ErroIngest::Invalido(m) | dados::ErroIngest::Banco(m)) = dados::ingerir(cli, Org(org), &ing).await {
        panic!("ingest: {m}");
    }
}

fn fl(slug: &str, projeto: &str, agenda: &str) -> Value {
    json!({"slug": slug, "nome": slug, "projeto": projeto, "agenda": agenda, "comando": "x", "log_glob": "/x/*.log"})
}

fn ex(slug: &str, chave: &str, inicio: DateTime<Utc>, dur_s: i64, status: &str) -> Value {
    let fim = if status == "rodando" { Value::Null } else { json!(iso(inicio + Duration::seconds(dur_s))) };
    json!({"chave": chave, "fluxo": slug, "inicio": iso(inicio), "fim": fim, "status": status, "codigo_saida": 0, "log_final": "ok", "arquivo": "/x/a.log"})
}

fn deps(gh: &Cliente) -> Deps<'_> {
    Deps { chave: None, github: gh }
}

async fn processar_em(cli: &tokio_postgres::Client, org: i64, agora: DateTime<Utc>) {
    let gh = Cliente::com_base("http://127.0.0.1:1");
    ag::processar_org(cli, Org(org), &deps(&gh), agora).await.unwrap();
}

async fn processar(cli: &tokio_postgres::Client, org: i64) {
    processar_em(cli, org, Utc::now()).await
}

async fn envelhecer(cli: &tokio_postgres::Client, org: i64) {
    cli.execute("UPDATE agente_execucoes SET iniciada_em = iniciada_em - interval '21 hours' WHERE org_id = $1", &[&org]).await.unwrap();
}

async fn abertos(cli: &tokio_postgres::Client, org: i64, agente: &str) -> Vec<ag::Achado> {
    ag::achados_abertos(cli, Org(org), Some(agente)).await.unwrap()
}

fn chaves(v: &[ag::Achado]) -> Vec<String> {
    let mut c: Vec<String> = v.iter().map(|a| a.chave.clone()).collect();
    c.sort();
    c
}

fn tudo(v: &[ag::Achado]) -> String {
    v.iter().map(|a| format!("{} | {}", a.titulo, a.detalhe)).collect::<Vec<_>>().join("\n")
}

async fn n_exec(cli: &tokio_postgres::Client, org: i64, agente: &str) -> i64 {
    cli.query_one("SELECT count(*) FROM agente_execucoes WHERE org_id = $1 AND agente = $2", &[&org, &agente]).await.unwrap().get(0)
}

/// Palavras inteiras `NaN`, `inf` ou `Infinity` (não confundir com "informa" ou "info").
fn tem_nao_numero(t: &str) -> bool {
    t.split(|c: char| !c.is_alphanumeric()).any(|w| matches!(w, "NaN" | "inf" | "Infinity"))
}

fn app(u: &str) -> axum::Router {
    router(Estado::com_github(Ok(cfg(u)), "http://127.0.0.1:1"))
}

// ------------------------------------------------------------ Security: máscara

#[test]
fn mascara_nao_deixa_ip_nem_email_inteiro_em_formas_incomuns() {
    use tower_panel::agentes::security::{mascarar_email, mascarar_ip};
    for ip in ["203.0.113.77", "::ffff:203.0.113.77", "2001:db8:85a3:8d3:1319:8a2e:370:7348", "203.0.113.77, 10.0.0.1", "desconhecido", "", "1.2.3", "a.b.c.d"] {
        let m = mascarar_ip(ip);
        assert!(!m.contains("203.0.113.77") && !m.contains("8a2e") && !m.contains("7348"), "{ip} -> {m}");
    }
    for em in ["", "@", "a@", "@x.com", "ação@x.com", "a@b@c", "sem-arroba"] {
        let _ = mascarar_email(em); // não entra em pânico
    }
    assert!(!mascarar_email("maria.silva@x.com").contains("maria.silva"));
}

#[test]
#[ignore = "defeito: IP com porta (x-real-ip \"203.0.113.77:51234\") sai inteiro na máscara, pois a regra de IPv6 entra por causa do ':'"]
fn mascara_de_ip_com_porta_nao_vaza() {
    let m = tower_panel::agentes::security::mascarar_ip("203.0.113.77:51234");
    assert!(!m.contains("203.0.113.77"), "{m}");
}

#[test]
#[ignore = "nota: local-part com 1 ou 2 caracteres aparece inteiro (a@x.com -> a***@x.com; ab@x.com -> ab***@x.com)"]
fn mascara_de_email_curto_esconde_algo() {
    let m = tower_panel::agentes::security::mascarar_email("ab@x.com");
    assert!(m.starts_with("a***") || m.starts_with("***"), "{m}");
}

// ------------------------------------------------------------ Security: dados

#[tokio::test]
#[ignore = "defeito: dois IPs do mesmo /24 viram a mesma chave login:a.b.c.xxx; o de menos falhas sobrescreve o de mais (título com a contagem menor e gravidade rebaixada de alta para media)"]
async fn ips_do_mesmo_24_nao_se_sobrescrevem() {
    let Some(u) = url() else { return };
    let (org, uid) = nova(&u, &["security"]).await;
    let cli = direto(&u).await;
    for (ip, n) in [("203.0.113.1", 12), ("203.0.113.2", 6)] {
        cli.execute("INSERT INTO login_tentativas (ip, em, usuario_id) SELECT $1, now() - make_interval(secs => g), $3 FROM generate_series(1, $2) g", &[&ip, &n, &uid]).await.unwrap();
    }
    processar(&cli, org).await;
    let a = abertos(&cli, org, "security").await;
    let l: Vec<&ag::Achado> = a.iter().filter(|x| x.chave.starts_with("login:")).collect();
    assert!(l.iter().any(|x| x.gravidade == "alta" && x.titulo.contains("12")), "{}", tudo(&a));
}

#[tokio::test]
async fn security_nao_vaza_em_tela_nome_hostil_ip_de_outra_org_nem_execucao_alheia() {
    let Some(u) = url() else { return };
    let (a, _) = nova(&u, &["security"]).await;
    let (b, _) = nova(&u, &["security"]).await;
    let cli = direto(&u).await;
    let s = sfx();
    let marca = format!("MARCA-ORG-A-{s}");
    cli.execute("INSERT INTO tokens (org_id, nome, hash, escopos, ultimo_uso) VALUES ($1, $2, $3, '{comandos}', now() - interval '99 days')", &[&a, &format!("<img src=x onerror=alert(1)>{marca}"), &format!("HASHSECRETO{s}")]).await.unwrap();
    processar(&cli, a).await;
    processar(&cli, b).await;
    let exec_a = ag::ultima(&cli, Org(a), "security").await.unwrap().unwrap().id;
    let app = app(&u);
    let (ck_a, _) = sessao_com_papel(&u, a, "operador").await;
    let (ck_b, _) = sessao_com_papel(&u, b, "operador").await;
    let p = chamar(&app, "GET", "/agentes/security", None, Some(&ck_a), None).await;
    assert!(p.corpo.contains(&marca), "A vê o próprio achado");
    assert!(!p.corpo.contains("<img src=x onerror") && !p.corpo.contains(&format!("HASHSECRETO{s}")), "nome hostil precisa sair escapado");
    // B pedindo a execução de A (IDOR) não vê nada de A, em página nem em fragmento
    for uri in [format!("/agentes/security?execucao={exec_a}"), format!("/agentes/security/fragmento?execucao={exec_a}")] {
        let r = chamar(&app, "GET", &uri, None, Some(&ck_b), None).await;
        assert!(!r.corpo.contains(&marca) && !r.corpo.contains("coletor"), "{uri} vazou da org A");
    }
    // B tenta pausar/retomar a execução de A: nada muda em A
    for acao in ["pausar", "retomar"] {
        let _ = painel_post(&app, &format!("/agentes/security/execucoes/{exec_a}/{acao}"), &ck_b, None).await;
    }
    let x = ag::ultima(&cli, Org(a), "security").await.unwrap().unwrap();
    assert_eq!(x.estado, "concluida");
    // org B nunca recebe achado com a marca de A
    assert!(!tudo(&abertos(&cli, b, "security").await).contains(&marca));
}

#[tokio::test]
async fn security_org_sem_membro_sem_token_sem_credencial_conclui_com_resumo() {
    let Some(u) = url() else { return };
    garantir_base(&u).await;
    let cli = direto(&u).await;
    let org = nova_org(&u, &format!("t13-vazia-{}", sfx())).await;
    let uid: i64 = cli.query_one("INSERT INTO usuarios (email, senha_hash) VALUES ($1, 'x') RETURNING id", &[&format!("v{}@t.local", sfx())]).await.unwrap().get(0);
    ag::definir_ligado(&cli, Org(org), "security", true, uid).await.unwrap();
    processar(&cli, org).await;
    let x = ag::ultima(&cli, Org(org), "security").await.unwrap().unwrap();
    assert_eq!((x.estado.as_str(), x.passos.len()), ("concluida", 6), "{:?}", x.erro);
    assert!(chaves(&abertos(&cli, org, "security").await).contains(&"resumo".to_string()));
}

// ------------------------------------------------------------ Rodar agora

#[tokio::test]
async fn rodar_agora_recusa_sem_login_sem_csrf_origem_cruzada_leitor_e_metodo_errado() {
    let Some(u) = url() else { return };
    let (org, _) = nova(&u, &["operations", "security", "finops"]).await;
    let cli = direto(&u).await;
    let app = app(&u);
    let (op, _) = sessao_com_papel(&u, org, "operador").await;
    let (leitor, _) = sessao_com_papel(&u, org, "leitor").await;
    let h = [("sec-fetch-site", "same-origin")];
    // sem login: nunca cria, manda para /login
    let r = chamar_h(&app, "POST", "/agentes/security/rodar", None, None, None, &h).await;
    assert_eq!((r.status, r.location.as_deref()), (303, Some("/login")));
    let r = chamar_h(&app, "POST", "/agentes/security/rodar", None, Some(&cookie_valido()), None, &h).await;
    assert_eq!(r.location.as_deref(), Some("/login"), "sessão que não existe");
    // sem Sec-Fetch-Site e sem Origin; site cruzado; Origin de outro host
    for extras in [vec![], vec![("sec-fetch-site", "cross-site")], vec![("sec-fetch-site", "same-site")], vec![("origin", "https://evil.example"), ("host", "tower.test")], vec![("origin", "null"), ("host", "tower.test")]] {
        let r = chamar_h(&app, "POST", "/agentes/security/rodar", None, Some(&op), None, &extras).await;
        assert_eq!(r.status, 403, "{extras:?}");
    }
    // leitor, GET, e bearer de ingest não servem
    assert_eq!(painel_post(&app, "/agentes/security/rodar", &leitor, None).await.status, 403);
    assert_eq!(chamar(&app, "GET", "/agentes/security/rodar", None, Some(&op), None).await.status, 405);
    let t = token_org(&u, org, &["ingest", "leitura", "comandos"]).await;
    let r = chamar_h(&app, "POST", "/agentes/security/rodar", Some(&t), None, None, &h).await;
    assert_eq!(r.location.as_deref(), Some("/login"), "token de API não dispara o painel");
    // slug inventado e agente por incidente
    for slug in ["nao-existe", "reliability", "devops", "..%2fsecurity"] {
        let r = painel_post(&app, &format!("/agentes/{slug}/rodar"), &op, None).await;
        assert!(r.status == 400 || r.status == 404, "{slug}: {}", r.status);
    }
    for a in ag::PERIODICOS {
        assert_eq!(n_exec(&cli, org, a).await, 0, "{a}: nada disso pode ter criado execução");
    }
    let n: i64 = cli.query_one("SELECT count(*) FROM auditoria WHERE org_id = $1 AND acao = 'agente_rodar_agora'", &[&org]).await.unwrap().get(0);
    assert_eq!(n, 0);
    // controle positivo: Origin igual ao Host passa
    let r = chamar_h(&app, "POST", "/agentes/security/rodar", None, Some(&op), None, &[("origin", "https://tower.test"), ("host", "tower.test")]).await;
    assert_eq!(r.status, 303);
    assert_eq!(n_exec(&cli, org, "security").await, 1);
}

#[tokio::test]
async fn rodar_agora_de_uma_org_nao_cria_nada_na_outra_e_desligado_nao_roda() {
    let Some(u) = url() else { return };
    let (a, _) = nova(&u, &["finops"]).await;
    let (b, _) = nova(&u, &[]).await;
    let cli = direto(&u).await;
    let app = app(&u);
    let (op_b, _) = sessao_com_papel(&u, b, "dono").await;
    assert_eq!(painel_post(&app, "/agentes/finops/rodar", &op_b, None).await.status, 400, "B tem o agente desligado");
    assert_eq!((n_exec(&cli, a, "finops").await, n_exec(&cli, b, "finops").await), (0, 0));
    // desligar no meio e rodar de novo
    let (op_a, uid) = sessao_com_papel(&u, a, "operador").await;
    assert_eq!(painel_post(&app, "/agentes/finops/rodar", &op_a, None).await.status, 303);
    ag::definir_ligado(&cli, Org(a), "finops", false, uid).await.unwrap();
    assert_eq!(painel_post(&app, "/agentes/finops/rodar", &op_a, None).await.status, 400);
    assert_eq!(n_exec(&cli, a, "finops").await, 1);
}

#[tokio::test]
async fn rodar_agora_em_paralelo_nao_quebra_nem_deixa_execucao_presa_e_a_auditoria_confere() {
    let Some(u) = url() else { return };
    let (org, _) = nova(&u, &["operations", "security", "finops"]).await;
    let cli = direto(&u).await;
    let app = app(&u);
    let (op, _) = sessao_com_papel(&u, org, "operador").await;
    let mut hs = Vec::new();
    for i in 0..8 {
        let (app, op) = (app.clone(), op.clone());
        let slug = ag::PERIODICOS[i % 3];
        hs.push(tokio::spawn(async move { painel_post(&app, &format!("/agentes/{slug}/rodar"), &op, None).await.status }));
    }
    let mut st = Vec::new();
    for h in hs {
        st.push(h.await.unwrap());
    }
    assert!(st.iter().all(|s| *s == 303 || *s == 400), "{st:?}");
    let presas: i64 = cli.query_one("SELECT count(*) FROM agente_execucoes WHERE org_id = $1 AND estado NOT IN ('concluida','falhou')", &[&org]).await.unwrap().get(0);
    assert_eq!(presas, 0, "execução ficou presa");
    let manuais: i64 = cli.query_one("SELECT count(*) FROM agente_execucoes WHERE org_id = $1 AND alvo_tipo = 'manual'", &[&org]).await.unwrap().get(0);
    let audit: i64 = cli.query_one("SELECT count(*) FROM auditoria WHERE org_id = $1 AND acao = 'agente_rodar_agora'", &[&org]).await.unwrap().get(0);
    assert_eq!(manuais, audit, "toda execução manual tem auditoria");
    let n303 = st.iter().filter(|s| **s == 303).count() as i64;
    assert_eq!(manuais, n303, "cada 303 é uma execução e vice-versa: {st:?}");
}

#[tokio::test]
#[ignore = "nota: Rodar agora não tem limite; 5 cliques seguidos criam 5 execuções (e 5x os passos e achados atualizados)"]
async fn rodar_agora_repetido_em_seguida_nao_cria_outra() {
    let Some(u) = url() else { return };
    let (org, _) = nova(&u, &["security"]).await;
    let cli = direto(&u).await;
    let app = app(&u);
    let (op, _) = sessao_com_papel(&u, org, "operador").await;
    for _ in 0..5 {
        painel_post(&app, "/agentes/security/rodar", &op, None).await;
    }
    assert!(n_exec(&cli, org, "security").await <= 1);
}

// ------------------------------------------------------------ execução diária concorrente, teto

#[tokio::test]
async fn duas_verificacoes_ao_mesmo_tempo_criam_uma_execucao_por_agente_com_seis_passos() {
    let Some(u) = url() else { return };
    for _ in 0..4 {
        let (org, _) = nova(&u, &["operations", "security", "finops"]).await;
        let (c1, c2, c3) = (direto(&u).await, direto(&u).await, direto(&u).await);
        let agora = Utc::now();
        let (r1, r2, r3) = tokio::join!(processar_em(&c1, org, agora), processar_em(&c2, org, agora), processar_em(&c3, org, agora));
        let _ = (r1, r2, r3);
        let cli = direto(&u).await;
        for a in ag::PERIODICOS {
            assert_eq!(n_exec(&cli, org, a).await, 1, "{a}: três verificações simultâneas");
            let x = ag::ultima(&cli, Org(org), a).await.unwrap().unwrap();
            assert_eq!((x.estado.as_str(), x.passos.len()), ("concluida", 6), "{a}: {:?}", x.erro);
            let passos: i64 = cli.query_one("SELECT count(*) FROM agente_passos WHERE execucao_id = $1", &[&x.id]).await.unwrap().get(0);
            assert_eq!(passos, 6, "{a}: passos duplicados");
            let resumos = abertos(&cli, org, a).await.iter().filter(|x| x.chave == "resumo").count();
            assert_eq!(resumos, 1);
        }
    }
}

#[tokio::test]
async fn teto_estourado_deixa_a_execucao_para_a_proxima_chamada_sem_duplicar() {
    let Some(u) = url() else { return };
    let (org, _) = nova(&u, &["reliability", "devops", "operations", "security", "finops"]).await;
    let cli = direto(&u).await;
    let gh = Cliente::com_base("http://127.0.0.1:1");
    let t0 = Instant::now();
    let passou = Instant::now().checked_sub(std::time::Duration::from_secs(30)).unwrap_or(t0);
    ag::processar_org_com_teto(&cli, Org(org), &deps(&gh), Utc::now(), std::time::Duration::from_secs(ag::TETO_S), passou).await.unwrap();
    assert!(t0.elapsed().as_secs() < 5);
    let abertas: i64 = cli.query_one("SELECT count(*) FROM agente_execucoes WHERE org_id = $1 AND estado = 'executando'", &[&org]).await.unwrap().get(0);
    assert!(abertas >= 3, "criou e deixou para depois: {abertas}");
    processar(&cli, org).await;
    for a in ag::PERIODICOS {
        assert_eq!(n_exec(&cli, org, a).await, 1, "{a}");
        assert_eq!(ag::ultima(&cli, Org(org), a).await.unwrap().unwrap().estado, "concluida", "{a}");
    }
}

async fn montar_org_grande(u: &str, n_fluxos: usize, agenda: &str, n_exec: usize) -> (i64, tokio_postgres::Client) {
    let (org, _) = nova(u, &["reliability", "devops", "operations", "security", "finops"]).await;
    let mut cli = direto(u).await;
    let t = Utc::now();
    let fluxos: Vec<Value> = (0..n_fluxos).map(|i| fl(&format!("f{i:02}"), "p", agenda)).collect();
    ingerir(&mut cli, org, json!({"fluxos": fluxos})).await;
    for lote in 0..(n_exec / 500) {
        let execs: Vec<Value> = (0..500).map(|i| {
            let n = lote * 500 + i;
            ex(&format!("f{:02}", n % n_fluxos), &format!("c{n}"), t - Duration::minutes(10 + (n as i64 * 7) % 40000), 30 + (n as i64 % 900), "sucesso")
        }).collect();
        ingerir(&mut cli, org, json!({"execucoes": execs})).await;
    }
    (org, cli)
}

#[tokio::test]
async fn organizacao_grande_conclui_em_ate_tres_chamadas_sem_duplicar_execucao_nem_passo() {
    let Some(u) = url() else { return };
    let (org, cli) = montar_org_grande(&u, 60, "* * * * *", 3000).await;
    for _ in 0..3 {
        processar(&cli, org).await;
    }
    for a in ag::PERIODICOS {
        assert_eq!(n_exec(&cli, org, a).await, 1, "{a}");
        let x = ag::ultima(&cli, Org(org), a).await.unwrap().unwrap();
        assert_eq!((x.estado.as_str(), x.passos.len()), ("concluida", 6), "{a}: {:?}", x.erro);
    }
}

#[tokio::test]
#[ignore = "defeito: 60 fluxos de todo minuto no mesmo projeto (1770 pares) levam a chamada a 20,7 s, acima do teto, e deixam Operations em executando; um achado de colisão por par de fluxos, sem limite (40 fluxos horários já passam de 200)"]
async fn organizacao_grande_cabe_no_teto_de_20_s_e_nao_explode_em_achados() {
    let Some(u) = url() else { return };
    let (org, cli) = montar_org_grande(&u, 60, "* * * * *", 3000).await;
    let ini = Instant::now();
    processar(&cli, org).await;
    let dur = ini.elapsed();
    let n = abertos(&cli, org, "operations").await.len();
    eprintln!("60 fluxos por minuto: {dur:?}, {n} achados");
    assert!(dur.as_secs() < ag::TETO_S, "passou do teto: {dur:?}");
    assert!(n < 400, "explosão de achados de colisão: {n}");
    assert_eq!(ag::ultima(&cli, Org(org), "operations").await.unwrap().unwrap().estado, "concluida");
}

// ------------------------------------------------------------ Operations

#[tokio::test]
async fn operations_aguenta_fluxo_sem_execucao_agenda_invalida_duracao_nula_e_zero() {
    let Some(u) = url() else { return };
    let (org, _) = nova(&u, &["operations"]).await;
    let mut cli = direto(&u).await;
    let t = Utc::now();
    let mut fluxos = vec![fl("sem-exec", "p", "0 9 * * *")];
    for (i, ag) in ["lixo", "* * * *", "99 99 * * *", "", "@reboot", "0 0 31 2 *", "*/0 * * * *"].iter().enumerate() {
        fluxos.push(fl(&format!("inv{i}"), "p", ag));
    }
    ingerir(&mut cli, org, json!({"fluxos": fluxos})).await;
    // duração nula: sucesso sem fim, direto no banco
    cli.execute("INSERT INTO execucoes (org_id, chave, fluxo, inicio, fim, status, codigo_saida, log_final, arquivo) SELECT $1, 'nula', 'sem-exec', $2, NULL, 'sucesso', 0, '', '' ", &[&org, &(t - Duration::hours(2))]).await.unwrap();
    // durações todas 0 s, e uma execução rodando há 5 min
    let mut zeros = vec![fl("zero", "p", "0 9 * * *")];
    zeros.truncate(1);
    ingerir(&mut cli, org, json!({"fluxos": zeros})).await;
    let mut es = Vec::new();
    for i in 0..4 {
        es.push(ex("zero", &format!("z7-{i}"), t - Duration::days(1 + i), 0, "sucesso"));
        es.push(ex("zero", &format!("z30-{i}"), t - Duration::days(12 + i), 0, "sucesso"));
    }
    es.push(ex("zero", "zr", t - Duration::minutes(5), 0, "rodando"));
    ingerir(&mut cli, org, json!({"execucoes": es})).await;
    processar(&cli, org).await;
    let x = ag::ultima(&cli, Org(org), "operations").await.unwrap().unwrap();
    assert_eq!((x.estado.as_str(), x.passos.len()), ("concluida", 6), "{:?}", x.erro);
    let a = abertos(&cli, org, "operations").await;
    let txt = tudo(&a);
    assert!(!tem_nao_numero(&txt), "{txt}");
    assert!(chaves(&a).contains(&"resumo".to_string()));

}

#[tokio::test]
#[ignore = "defeito: fluxo cujo p90 normal é 0 s (3+ execuções de 0 s) vira 'parece parado' (alta) assim que passa de 1 min rodando, pois qualquer tempo é maior que 3 x 0"]
async fn operations_p90_zero_nao_acusa_fila_parada() {
    let Some(u) = url() else { return };
    let (org, _) = nova(&u, &["operations"]).await;
    let mut cli = direto(&u).await;
    let t = Utc::now();
    ingerir(&mut cli, org, json!({"fluxos": [fl("zero", "p", "0 9 * * *")]})).await;
    let mut es = Vec::new();
    for i in 0..4 {
        es.push(ex("zero", &format!("z30-{i}"), t - Duration::days(12 + i), 0, "sucesso"));
    }
    es.push(ex("zero", "zr", t - Duration::minutes(5), 0, "rodando"));
    ingerir(&mut cli, org, json!({"execucoes": es})).await;
    processar(&cli, org).await;
    assert!(!chaves(&abertos(&cli, org, "operations").await).contains(&"fila:zero".to_string()));
}

#[tokio::test]
async fn operations_achado_de_duracao_resolve_e_reabre_sem_duplicar() {
    let Some(u) = url() else { return };
    let (org, _) = nova(&u, &["operations"]).await;
    let mut cli = direto(&u).await;
    let t = Utc::now();
    ingerir(&mut cli, org, json!({"fluxos": [fl("lento", "p", "0 9 * * *")]})).await;
    let mut es = Vec::new();
    for i in 0..4 {
        es.push(ex("lento", &format!("n{i}"), t - Duration::days(1 + i), 600, "sucesso"));
        es.push(ex("lento", &format!("v{i}"), t - Duration::days(12 + i), 100, "sucesso"));
    }
    ingerir(&mut cli, org, json!({"execucoes": es})).await;
    processar(&cli, org).await;
    assert!(chaves(&abertos(&cli, org, "operations").await).contains(&"duracao:lento".to_string()));
    // condição some: as execuções lentas saem da janela
    cli.execute("DELETE FROM execucoes WHERE org_id = $1 AND chave LIKE 'n%'", &[&org]).await.unwrap();
    envelhecer(&cli, org).await;
    processar(&cli, org).await;
    assert!(!chaves(&abertos(&cli, org, "operations").await).contains(&"duracao:lento".to_string()), "não resolveu");
    let resolvidos: i64 = cli.query_one("SELECT count(*) FROM agente_achados WHERE org_id = $1 AND chave = 'duracao:lento' AND resolvido_em IS NOT NULL", &[&org]).await.unwrap().get(0);
    assert_eq!(resolvidos, 1);
    // volta: reabre um só
    let mut es = Vec::new();
    for i in 0..4 {
        es.push(ex("lento", &format!("m{i}"), t - Duration::days(1 + i), 700, "sucesso"));
    }
    ingerir(&mut cli, org, json!({"execucoes": es})).await;
    envelhecer(&cli, org).await;
    processar(&cli, org).await;
    let n = abertos(&cli, org, "operations").await.iter().filter(|a| a.chave == "duracao:lento").count();
    assert_eq!(n, 1);
}

// ------------------------------------------------------------ FinOps

#[tokio::test]
async fn finops_datas_de_borda_sem_nan_sem_estourar_e_mes_anterior_vazio() {
    let Some(u) = url() else { return };
    // 1º de janeiro 00:00 em São Paulo = 03:00 UTC. Todas no passado em relação ao relógio real.
    let casos = [
        Utc.with_ymd_and_hms(2026, 1, 1, 3, 0, 0).unwrap(),
        Utc.with_ymd_and_hms(2026, 1, 1, 3, 0, 1).unwrap(),
        Utc.with_ymd_and_hms(2026, 1, 1, 2, 59, 59).unwrap(),
        Utc.with_ymd_and_hms(2026, 3, 1, 3, 0, 1).unwrap(),
        Utc.with_ymd_and_hms(2024, 3, 1, 3, 0, 30).unwrap(), // mês anterior bissexto
        Utc.with_ymd_and_hms(2026, 7, 31, 23, 59, 59).unwrap(),
    ];
    for agora in casos {
        let (org, _) = nova(&u, &["finops"]).await;
        let mut cli = direto(&u).await;
        ingerir(&mut cli, org, json!({"fluxos": [fl("a", "p", "0 9 * * *")]})).await;
        // execução logo depois do início do mês (conta) e outra sem duração
        let ini_mes = agora - Duration::seconds(1);
        ingerir(&mut cli, org, json!({"execucoes": [ex("a", "e1", ini_mes, 20, "sucesso"), ex("a", "e2", agora - Duration::hours(30), 0, "falha")]})).await;
        processar_em(&cli, org, agora).await;
        let x = ag::ultima(&cli, Org(org), "finops").await.unwrap().unwrap();
        assert_eq!(x.estado, "concluida", "{agora}: {:?}", x.erro);
        let txt = tudo(&abertos(&cli, org, "finops").await);
        assert!(!tem_nao_numero(&txt), "{agora}: {txt}");
    }
}

#[tokio::test]
async fn finops_projecao_no_comeco_do_mes_avisa_que_oscila() {
    let Some(u) = url() else { return };
    let (org, _) = nova(&u, &["finops"]).await;
    let mut cli = direto(&u).await;
    let agora = Utc.with_ymd_and_hms(2026, 5, 1, 4, 0, 0).unwrap(); // 01:00 do dia 1
    ingerir(&mut cli, org, json!({"fluxos": [fl("a", "p", "0 9 * * *")]})).await;
    ingerir(&mut cli, org, json!({"execucoes": [ex("a", "e1", agora - Duration::minutes(50), 600, "sucesso")]})).await;
    processar_em(&cli, org, agora).await;
    let a = abertos(&cli, org, "finops").await;
    let p = a.iter().find(|x| x.chave == "projecao").expect("projecao");
    assert!(p.detalhe.contains("Mês ainda no começo"), "{}", p.detalhe);
}

#[tokio::test]
#[ignore = "nota: mês anterior com execuções de 0 s e este mês com horas aparece como -100% (variação calculada como 0x), o contrário do que houve"]
async fn finops_comparacao_com_mes_anterior_de_zero_segundos_nao_diz_menos_cem() {
    let Some(u) = url() else { return };
    let (org, _) = nova(&u, &["finops"]).await;
    let mut cli = direto(&u).await;
    let agora = Utc.with_ymd_and_hms(2026, 5, 20, 12, 0, 0).unwrap();
    ingerir(&mut cli, org, json!({"fluxos": [fl("a", "p", "0 9 * * *")]})).await;
    ingerir(&mut cli, org, json!({"execucoes": [ex("a", "ant", Utc.with_ymd_and_hms(2026, 4, 5, 12, 0, 0).unwrap(), 0, "sucesso"), ex("a", "at", Utc.with_ymd_and_hms(2026, 5, 5, 12, 0, 0).unwrap(), 7200, "sucesso")]})).await;
    processar_em(&cli, org, agora).await;
    let a = abertos(&cli, org, "finops").await;
    assert!(!tudo(&a).contains("-100%"), "{}", tudo(&a));
}

#[tokio::test]
async fn finops_custo_enorme_no_limite_soma_sem_estourar_e_resolve_quando_some() {
    let Some(u) = url() else { return };
    let (org, _) = nova(&u, &["finops"]).await;
    let mut cli = direto(&u).await;
    let t = Utc::now();
    ingerir(&mut cli, org, json!({"fluxos": [fl("ia", "p", "0 9 * * *")]})).await;
    let mut es = Vec::new();
    for i in 0..3 {
        let mut e = ex("ia", &format!("k{i}"), t - Duration::minutes(5 + i), 10, "sucesso");
        e["custo_usd"] = json!(1_000_000.0);
        e["tokens"] = json!(1_000_000_000_000i64);
        es.push(e);
    }
    ingerir(&mut cli, org, json!({"execucoes": es})).await;
    processar(&cli, org).await;
    let x = ag::ultima(&cli, Org(org), "finops").await.unwrap().unwrap();
    assert_eq!(x.estado, "concluida", "{:?}", x.erro);
    let a = abertos(&cli, org, "finops").await;
    let c = a.iter().find(|x| x.chave == "custo_ia").expect("custo_ia");
    assert!(c.titulo.contains("3000000,00") && c.titulo.contains("3.000.000.000.000"), "{}", c.titulo);
    // o fluxo deixa de informar: o achado vira "nenhum fluxo informa", sem ficar o valor antigo
    cli.execute("UPDATE execucoes SET custo_usd = NULL, tokens = NULL WHERE org_id = $1", &[&org]).await.unwrap();
    envelhecer(&cli, org).await;
    processar(&cli, org).await;
    let a = abertos(&cli, org, "finops").await;
    assert!(!tudo(&a).contains("3000000"), "{}", tudo(&a));
}

#[tokio::test]
async fn ingest_recusa_nan_infinito_negativo_enorme_e_tokens_invalidos_sem_gravar_nada() {
    let f = |c: Option<f64>, t: Option<i64>| {
        let mut e = ex("a", "k", Utc::now() - Duration::minutes(5), 10, "sucesso");
        if let Some(c) = c { e["custo_usd"] = json!(c); }
        if let Some(t) = t { e["tokens"] = json!(t); }
        e
    };
    let agora = Utc::now();
    for (c, t) in [(Some(-0.0001), None), (Some(1_000_000.01), None), (Some(f64::MAX), None), (Some(f64::MIN), None), (None, Some(-1)), (None, Some(i64::MIN)), (None, Some(i64::MAX)), (None, Some(1_000_000_000_001))] {
        let ing: Ingest = serde_json::from_value(json!({"execucoes": [f(c, t)]})).unwrap();
        assert!(dados::validar(&ing, agora).is_err(), "{c:?} {t:?}");
    }
    // NaN e infinito não existem em JSON; mas o tipo aceita f64 vindo de outro caminho
    for c in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let mut ing: Ingest = serde_json::from_value(json!({"execucoes": [f(None, None)]})).unwrap();
        ing.execucoes[0].custo_usd = Some(c);
        assert!(dados::validar(&ing, agora).is_err(), "{c}");
    }
    for ok in [(Some(0.0), Some(0)), (Some(1_000_000.0), Some(1_000_000_000_000)), (Some(0.00001), None), (Some(-0.0), None)] {
        let ing: Ingest = serde_json::from_value(json!({"execucoes": [f(ok.0, ok.1)]})).unwrap();
        assert!(dados::validar(&ing, agora).is_ok(), "{ok:?}");
    }
    // strings e fração no JSON são recusadas na desserialização, não viram 0
    for bad in [json!({"execucoes": [{"chave":"k","fluxo":"a","inicio":"2026-01-01T00:00:00Z","status":"sucesso","custo_usd":"NaN"}]}), json!({"execucoes": [{"chave":"k","fluxo":"a","inicio":"2026-01-01T00:00:00Z","status":"sucesso","tokens":1.5}]})] {
        assert!(serde_json::from_value::<Ingest>(bad).is_err());
    }
}

#[tokio::test]
#[ignore = "defeito: o agente local só filtra custo < 0 e não finito; TOWER_CUSTO_USD=2000000 vai no lote e o servidor recusa o lote inteiro (400), então as outras execuções do lote também não entram, a cada sincronização"]
async fn lote_com_custo_acima_do_teto_nao_derruba_as_outras_execucoes() {
    let Some(u) = url() else { return };
    let (org, _) = nova(&u, &[]).await;
    let mut cli = direto(&u).await;
    let t = Utc::now();
    let mut ruim = ex("a", "ruim", t - Duration::minutes(5), 10, "sucesso");
    ruim["custo_usd"] = json!(2_000_000.0);
    let ing: Ingest = serde_json::from_value(json!({"fluxos": [fl("a", "p", "0 9 * * *")], "execucoes": [ex("a", "boa", t - Duration::minutes(9), 10, "sucesso"), ruim]})).unwrap();
    let _ = dados::ingerir(&mut cli, Org(org), &ing).await;
    let n: i64 = cli.query_one("SELECT count(*) FROM execucoes WHERE org_id = $1 AND chave = 'boa'", &[&org]).await.unwrap().get(0);
    assert_eq!(n, 1);
}

// ------------------------------------------------------------ campo entre camadas (agente -> ingest HTTP -> banco -> tela)

#[tokio::test]
async fn custo_e_tokens_do_formato_do_agente_chegam_pela_api_ate_a_tela_do_finops() {
    let Some(u) = url() else { return };
    let (org, _) = nova(&u, &["finops"]).await;
    let cli = direto(&u).await;
    let tok = token_org(&u, org, &["ingest"]).await;
    let app = app(&u);
    let t = Utc::now();
    // exatamente o JSON que `Execucao` do agente serializa (campos com skip_serializing_if)
    let corpo = json!({"fluxos": [fl("ia-fluxo", "p", "0 9 * * *")], "execucoes": [{
        "chave": "x1", "fluxo": "ia-fluxo", "inicio": iso(t - Duration::minutes(20)), "fim": iso(t - Duration::minutes(10)),
        "status": "sucesso", "codigo_saida": 0, "log_final": "ok", "arquivo": "/x/a.log", "custo_usd": 1.5, "tokens": 1234 }]});
    let r = chamar(&app, "POST", "/api/ingest", Some(&tok), None, Some(("application/json", &corpo.to_string()))).await;
    assert_eq!(r.status, 200, "{}", r.corpo);
    let r = cli.query_one("SELECT custo_usd::float8, tokens FROM execucoes WHERE org_id = $1 AND chave = 'x1'", &[&org]).await.unwrap();
    assert_eq!((r.get::<_, Option<f64>>(0), r.get::<_, Option<i64>>(1)), (Some(1.5), Some(1234)), "morreu entre ingest e banco");
    processar(&cli, org).await;
    let (ck, _) = sessao_com_papel(&u, org, "leitor").await;
    let p = chamar(&app, "GET", "/agentes/finops", None, Some(&ck), None).await;
    assert!(p.corpo.contains("US$ 1,50") && p.corpo.contains("1.234"), "custo e tokens não chegaram à tela");
    // sem o campo, a tela diz que ninguém informa (a prova não passa sem a mudança)
    let (org2, _) = nova(&u, &["finops"]).await;
    let tok2 = token_org(&u, org2, &["ingest"]).await;
    let mut sem = corpo.clone();
    sem["execucoes"][0].as_object_mut().unwrap().remove("custo_usd");
    sem["execucoes"][0].as_object_mut().unwrap().remove("tokens");
    chamar(&app, "POST", "/api/ingest", Some(&tok2), None, Some(("application/json", &sem.to_string()))).await;
    processar(&cli, org2).await;
    let a = abertos(&cli, org2, "finops").await;
    assert!(a.iter().any(|x| x.chave == "custo_ia" && x.titulo.contains("nenhum fluxo informa")));
}

// ------------------------------------------------------------ ciclos

#[tokio::test]
async fn ciclos_de_verificacao_sao_podados_em_8_dias_e_a_rota_sem_segredo_nao_grava() {
    let Some(u) = url() else { return };
    garantir_base(&u).await;
    let cli = direto(&u).await;
    let agora = Utc::now();
    cli.execute("INSERT INTO ciclos_verificacao (em) VALUES ($1), ($2), ($3) ON CONFLICT DO NOTHING", &[&(agora - Duration::days(9)), &(agora - Duration::days(8) - Duration::seconds(5)), &(agora - Duration::days(7))]).await.unwrap();
    ag::registrar_ciclo(&cli, agora).await.unwrap();
    ag::registrar_ciclo(&cli, agora).await.expect("mesmo instante duas vezes não é erro");
    let velhos: i64 = cli.query_one("SELECT count(*) FROM ciclos_verificacao WHERE em < $1", &[&(agora - Duration::days(8))]).await.unwrap().get(0);
    assert_eq!(velhos, 0, "cresce sem limite");
    let sete: i64 = cli.query_one("SELECT count(*) FROM ciclos_verificacao WHERE em = $1", &[&(agora - Duration::days(7))]).await.unwrap().get(0);
    assert_eq!(sete, 1);
    let antes: i64 = cli.query_one("SELECT count(*) FROM ciclos_verificacao", &[]).await.unwrap().get(0);
    let app = app(&u);
    for (bearer, metodo) in [(None, "GET"), (Some("errado"), "GET"), (Some(TOKEN), "GET"), (None, "POST")] {
        let r = chamar_h(&app, metodo, "/api/tarefas/verificar", bearer, None, None, &[]).await;
        assert!(r.status == 401 || r.status == 403, "{bearer:?}: {}", r.status);
    }
    let depois: i64 = cli.query_one("SELECT count(*) FROM ciclos_verificacao", &[]).await.unwrap().get(0);
    assert_eq!(antes, depois, "rota recusada não registra ciclo");
}

#[tokio::test]
async fn finops_aviso_de_ciclos_resolve_quando_o_padrao_volta_ao_normal() {
    let Some(u) = url() else { return };
    let (org, _) = nova(&u, &["finops"]).await;
    let cli = direto(&u).await;
    let agora = Utc::now();
    cli.execute("DELETE FROM ciclos_verificacao", &[]).await.unwrap();
    cli.execute("INSERT INTO ciclos_verificacao (em) SELECT $1::timestamptz - make_interval(secs => g * 10) FROM generate_series(1, 400) g", &[&agora]).await.unwrap();
    processar_em(&cli, org, agora).await;
    assert!(chaves(&abertos(&cli, org, "finops").await).contains(&"tower_ciclos".to_string()));
    cli.execute("DELETE FROM ciclos_verificacao", &[]).await.unwrap();
    cli.execute("INSERT INTO ciclos_verificacao (em) SELECT $1::timestamptz - make_interval(mins => g * 15) FROM generate_series(1, 90) g", &[&agora]).await.unwrap();
    envelhecer(&cli, org).await;
    processar_em(&cli, org, agora + Duration::hours(21)).await;
    assert!(!chaves(&abertos(&cli, org, "finops").await).contains(&"tower_ciclos".to_string()), "aviso não resolveu");
}

// ------------------------------------------------------------ migração 0009 e login

fn sql_migracao(arq: &str) -> String {
    std::fs::read_to_string(format!("{}/migrations/{arq}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

#[tokio::test]
async fn migracao_0009_sobre_banco_com_dados_antigos_preserva_login_e_rate_limit() {
    let Some(u) = url() else { return };
    let nova_url = banco_novo(&u).await;
    let cli = direto(&nova_url).await;
    let antigas = [("0001", "0001.sql"), ("0002_seguro", "0002_seguro.sql"), ("0003_multiempresa", "0003_multiempresa.sql"), ("0004_conciliacao", "0004_conciliacao.sql"),
        ("0005_cofre", "0005_cofre.sql"), ("0006_demo", "0006_demo.sql"), ("0007_agentes", "0007_agentes.sql"), ("0008_achados", "0008_achados.sql")];
    cli.batch_execute("CREATE TABLE schema_migrations (versao text PRIMARY KEY, aplicada_em timestamptz NOT NULL DEFAULT now())").await.unwrap();
    for (v, arq) in antigas {
        cli.batch_execute(&sql_migracao(arq)).await.unwrap_or_else(|e| panic!("{arq}: {e}"));
        cli.execute("INSERT INTO schema_migrations (versao) VALUES ($1)", &[&v]).await.unwrap();
    }
    // dados antigos: usuário com sessão, usuário sem sessão, org com agentes semeados, 10 falhas de um IP
    let hash = tower_panel::auth::hash_senha("senha-antiga");
    let org: i64 = cli.query_one("INSERT INTO organizacoes (slug, nome) VALUES ('antiga','antiga') RETURNING id", &[]).await.unwrap().get(0);
    let u1: i64 = cli.query_one("INSERT INTO usuarios (email, senha_hash) VALUES ('velho@t.local', $1) RETURNING id", &[&hash]).await.unwrap().get(0);
    let u2: i64 = cli.query_one("INSERT INTO usuarios (email, senha_hash) VALUES ('nunca@t.local', $1) RETURNING id", &[&hash]).await.unwrap().get(0);
    cli.execute("INSERT INTO membros (org_id, usuario_id, papel) VALUES ($1,$2,'dono'), ($1,$3,'leitor')", &[&org, &u1, &u2]).await.unwrap();
    cli.execute("INSERT INTO sessoes (id, criada_em, expira_em, usuario_id, org_id) VALUES ('sess-antiga', now() - interval '3 days', now() - interval '2 days', $1, $2)", &[&u1, &org]).await.unwrap();
    cli.execute("INSERT INTO login_tentativas (ip) SELECT '198.51.100.7' FROM generate_series(1, 10)", &[]).await.unwrap();
    let _ = u2;
    // migra
    let mut c2 = direto(&nova_url).await;
    tower_panel::db::migrar(&mut c2).await.expect("0009 sobre dados antigos");
    let ult: Option<DateTime<Utc>> = cli.query_one("SELECT ultimo_login FROM usuarios WHERE id = $1", &[&u2]).await.unwrap().get(0);
    assert!(ult.is_none(), "quem nunca logou fica sem ultimo_login");
    let ult1: Option<DateTime<Utc>> = cli.query_one("SELECT ultimo_login FROM usuarios WHERE id = $1", &[&u1]).await.unwrap().get(0);
    assert!(ult1.is_some_and(|d| d < Utc::now() - Duration::days(1)), "backfill pela sessão antiga");
    let nulos: i64 = cli.query_one("SELECT count(*) FROM login_tentativas WHERE usuario_id IS NULL AND ip = '198.51.100.7'", &[]).await.unwrap().get(0);
    assert_eq!(nulos, 10, "falhas antigas preservadas");
    assert!(dados::login_bloqueado(&cli, "198.51.100.7").await.unwrap(), "rate limit da 0005 continua valendo para linhas antigas");
    assert!(!dados::login_bloqueado(&cli, "198.51.100.8").await.unwrap());
    dados::registrar_falha_login(&cli, "198.51.100.8", None).await.unwrap();
    dados::registrar_falha_login(&cli, "198.51.100.8", Some(u1)).await.unwrap();
    let agentes: i64 = cli.query_one("SELECT count(*) FROM agentes WHERE org_id = $1", &[&org]).await.unwrap().get(0);
    assert_eq!(agentes, 5, "org antiga ganha os cinco agentes");
    // login HTTP do usuário antigo funciona e grava ultimo_login
    let app = router(Estado::novo(Ok(cfg(&nova_url))));
    let corpo = "email=velho%40t.local&senha=senha-antiga";
    let r = chamar_h(&app, "POST", "/login", None, None, Some(("application/x-www-form-urlencoded", corpo)), &[("sec-fetch-site", "same-origin"), ("x-real-ip", "198.51.100.50")]).await;
    assert_eq!(r.status, 303, "{}", r.corpo);
    let ult: Option<DateTime<Utc>> = cli.query_one("SELECT ultimo_login FROM usuarios WHERE id = $1", &[&u1]).await.unwrap().get(0);
    assert!(ult.is_some());
    // senha errada: usuario_id preenchido para quem existe, nulo para quem não existe; 11ª tentativa bloqueia mesmo com senha certa
    for i in 0..10 {
        let email = if i % 2 == 0 { "velho%40t.local" } else { "ninguem%40t.local" };
        let r = chamar_h(&app, "POST", "/login", None, None, Some(("application/x-www-form-urlencoded", &format!("email={email}&senha=errada"))), &[("sec-fetch-site", "same-origin"), ("x-real-ip", "198.51.100.60")]).await;
        assert_ne!(r.status, 303, "senha errada não loga");
    }
    let (com, sem): (i64, i64) = {
        let r = cli.query_one("SELECT count(*) FILTER (WHERE usuario_id IS NOT NULL), count(*) FILTER (WHERE usuario_id IS NULL) FROM login_tentativas WHERE ip = '198.51.100.60'", &[]).await.unwrap();
        (r.get(0), r.get(1))
    };
    assert_eq!((com, sem), (5, 5));
    let r = chamar_h(&app, "POST", "/login", None, None, Some(("application/x-www-form-urlencoded", corpo)), &[("sec-fetch-site", "same-origin"), ("x-real-ip", "198.51.100.60")]).await;
    assert_eq!(r.status, 429, "bloqueado por IP mesmo com a senha certa");
    // a 0009 não religa nada fora da axapps (a org antiga continua com tudo desligado) e a constraint aceita os cinco
    let ligados: i64 = cli.query_one("SELECT count(*) FROM agentes WHERE org_id = $1 AND ligado", &[&org]).await.unwrap().get(0);
    assert_eq!(ligados, 0);
    assert!(cli.execute("UPDATE agentes SET ligado = true WHERE org_id = $1 AND slug IN ('operations','security','finops')", &[&org]).await.is_ok());
}

#[tokio::test]
async fn migracao_0009_e_idempotente_e_a_constraint_recusa_agente_desconhecido() {
    let Some(u) = url() else { return };
    garantir_base(&u).await;
    let cli = direto(&u).await;
    let (org, _) = nova(&u, &[]).await;
    let sql = sql_migracao("0009_especialistas.sql");
    cli.batch_execute(&sql).await.expect("2ª execução");
    cli.batch_execute(&sql).await.expect("3ª execução");
    for a in ["operations", "security", "finops", "reliability", "devops"] {
        assert!(cli.execute("UPDATE agentes SET ligado = true WHERE org_id = $1 AND slug = $2", &[&org, &a]).await.is_ok(), "{a}");
    }
    assert!(cli.execute("INSERT INTO agentes (org_id, slug, ligado, oferta) VALUES ($1, 'inventado', true, 'piloto')", &[&org]).await.is_err());
    let n: i64 = cli.query_one("SELECT count(*) FROM agentes WHERE org_id = $1", &[&org]).await.unwrap().get(0);
    assert_eq!(n, 5);
}

#[tokio::test]
async fn login_com_ultimo_login_atualiza_e_sessao_de_usuario_removido_nao_quebra_security() {
    let Some(u) = url() else { return };
    let (org, uid) = nova(&u, &["security"]).await;
    let cli = direto(&u).await;
    cli.execute("INSERT INTO login_tentativas (ip, usuario_id) SELECT '203.0.113.9', $1 FROM generate_series(1, 8)", &[&uid]).await.unwrap();
    processar(&cli, org).await;
    assert!(chaves(&abertos(&cli, org, "security").await).contains(&"login:203.0.113.xxx".to_string()));
    // remover o usuário apaga as falhas (cascata) e o achado resolve; nada trava
    cli.execute("DELETE FROM membros WHERE usuario_id = $1", &[&uid]).await.unwrap();
    cli.execute("DELETE FROM usuarios WHERE id = $1", &[&uid]).await.unwrap();
    envelhecer(&cli, org).await;
    processar(&cli, org).await;
    assert!(!chaves(&abertos(&cli, org, "security").await).contains(&"login:203.0.113.xxx".to_string()));
}
