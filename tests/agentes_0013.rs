//! 0013: Operations, Security e FinOps com dados montados: cada regra gera o achado certo (e só ele), resolve quando a condição some,
//! roda uma vez por dia, "Rodar agora" é auditado, Security não vaza segredo e uma organização não vê a outra.
mod comum;

use chrono::{DateTime, Duration, Utc};
use comum::*;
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

/// Organização nova com os agentes dados ligados; devolve (org, usuário operador).
async fn nova(url: &str, agentes: &[&str]) -> (i64, i64) {
    garantir_base(url).await;
    let cli = direto(url).await;
    let org = nova_org(url, &format!("a13-{}", sfx())).await;
    let (_, uid) = sessao_com_papel(url, org, "operador").await;
    for a in agentes {
        assert!(ag::definir_ligado(&cli, Org(org), a, true, uid).await.unwrap(), "{a}");
    }
    (org, uid)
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

fn fl(slug: &str, projeto: &str, agenda: &str) -> serde_json::Value {
    serde_json::json!({"slug": slug, "nome": slug, "projeto": projeto, "agenda": agenda, "comando": "x", "log_glob": "/x/*.log"})
}

/// Execução com duração em segundos; `fim` nulo quando `rodando`.
fn ex(slug: &str, chave: &str, inicio: DateTime<Utc>, dur_s: i64, status: &str) -> serde_json::Value {
    let fim = if status == "rodando" { serde_json::Value::Null } else { serde_json::json!(iso(inicio + Duration::seconds(dur_s))) };
    serde_json::json!({"chave": chave, "fluxo": slug, "inicio": iso(inicio), "fim": fim, "status": status, "codigo_saida": if status == "falha" { 1 } else { 0 }, "log_final": "ok", "arquivo": "/x/a.log"})
}

fn deps<'a>(gh: &'a Cliente) -> Deps<'a> {
    Deps { chave: None, github: gh }
}

async fn processar(cli: &tokio_postgres::Client, org: i64) {
    let gh = Cliente::com_base("http://127.0.0.1:1");
    ag::processar_org(cli, Org(org), &deps(&gh), Utc::now()).await.unwrap();
}

/// Faz a última execução do agente parecer de 21 h atrás: a próxima chamada cria outra.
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

fn achado<'a>(v: &'a [ag::Achado], chave: &str) -> &'a ag::Achado {
    v.iter().find(|a| a.chave == chave).unwrap_or_else(|| panic!("sem achado {chave}: {:?}", chaves(v)))
}

async fn contar_exec(cli: &tokio_postgres::Client, org: i64, agente: &str) -> i64 {
    cli.query_one("SELECT count(*) FROM agente_execucoes WHERE org_id = $1 AND agente = $2", &[&org, &agente]).await.unwrap().get(0)
}

// ---------------------------------------------------------------- Operations

#[tokio::test]
async fn operations_cada_regra_gera_o_achado_certo_e_resolve_quando_some() {
    let Some(u) = url() else { return };
    let (org, _) = nova(&u, &["operations"]).await;
    let mut cli = direto(&u).await;
    let t = Utc::now();
    let mut execs = Vec::new();
    // lento: p90 de 7 dias = 10 min contra 2 min nos 30 anteriores
    for i in 0..4 {
        execs.push(ex("lento", &format!("l7-{i}"), t - Duration::days(1 + i), 600, "sucesso"));
        execs.push(ex("lento", &format!("l30-{i}"), t - Duration::days(12 + i), 120, "sucesso"));
    }
    // estável: 3 min nas duas janelas. pouco: só 2 execuções recentes (amostra insuficiente).
    for i in 0..4 {
        execs.push(ex("estavel", &format!("e7-{i}"), t - Duration::days(1 + i), 180, "sucesso"));
        execs.push(ex("estavel", &format!("e30-{i}"), t - Duration::days(12 + i), 170, "sucesso"));
    }
    for i in 0..2 {
        execs.push(ex("pouco", &format!("p7-{i}"), t - Duration::days(1 + i), 900, "sucesso"));
        execs.push(ex("pouco", &format!("p30-{i}"), t - Duration::days(12 + i), 60, "sucesso"));
    }
    // rodando além do normal (4 min, normal 2 min) e parado (40 min, normal 2 min)
    for f in ["alem", "parado"] {
        for i in 0..4 {
            execs.push(ex(f, &format!("{f}-b{i}"), t - Duration::days(12 + i), 120, "sucesso"));
        }
    }
    execs.push(ex("alem", "alem-agora", t - Duration::minutes(4), 0, "rodando"));
    execs.push(ex("parado", "parado-agora", t - Duration::minutes(40), 0, "rodando"));
    // duração que invade o próximo disparo: 25 min num fluxo de 10 em 10 min
    for i in 0..4 {
        execs.push(ex("invade", &format!("i-{i}"), t - Duration::days(1 + i), 1500, "sucesso"));
    }
    ingerir(&mut cli, org, serde_json::json!({
        "fluxos": [fl("lento", "p-lento", "0 9 * * *"), fl("estavel", "p-est", "0 9 * * *"), fl("pouco", "p-pouco", "0 9 * * *"), fl("alem", "p-alem", "0 9 * * *"),
                   fl("parado", "p-par", "0 9 * * *"), fl("invade", "p-inv", "*/10 * * * *"),
                   fl("col-a", "pc", "0 9 * * *"), fl("col-b", "pc", "*/15 * * * *"), fl("col-c", "pc", "7 * * * *"), fl("solo", "ps", "*/15 * * * *"),
                   fl("recorrente", "p-rec", "0 9 * * *"), fl("unico", "p-uni", "0 9 * * *")],
        "execucoes": execs
    })).await;
    // atrasos: recorrente tem 2 em 7 dias (um recuperado, um aberto); único tem 1; antigo tem 2 mas fora da janela
    cli.batch_execute(&format!(
        "INSERT INTO incidentes (org_id, fluxo, tipo, estado, aberto_em, recuperado_em) VALUES
           ({org}, 'recorrente', 'atrasado', 'recuperado', now() - interval '3 days', now() - interval '3 days' + interval '1 hour'),
           ({org}, 'recorrente', 'atrasado', 'aberto', now() - interval '1 hour', NULL),
           ({org}, 'unico', 'atrasado', 'aberto', now() - interval '1 hour', NULL),
           ({org}, 'pouco', 'atrasado', 'recuperado', now() - interval '9 days', now() - interval '9 days' + interval '1 hour'),
           ({org}, 'pouco', 'atrasado', 'recuperado', now() - interval '10 days', now() - interval '10 days' + interval '1 hour')"
    ))
    .await
    .unwrap();
    processar(&cli, org).await;
    let x = ag::ultima(&cli, Org(org), "operations").await.unwrap().expect("execução");
    assert_eq!(x.estado, "concluida", "{:?}", x.erro);
    assert_eq!(x.passos.len(), 6);
    assert!(x.passos.iter().all(|p| p.estado == "ok" && p.ferramenta.as_deref().is_some_and(|f| f.starts_with("tower.") || f.starts_with("analise."))));
    assert_eq!((x.custo_usd, x.tokens), (0.0, 0));
    let a = abertos(&cli, org, "operations").await;
    assert_eq!(
        chaves(&a),
        vec!["alem:alem", "atrasos:recorrente", "colisao:col-a:col-b", "duracao:lento", "fila:parado", "invade:invade", "resumo"],
        "{}",
        tudo(&a)
    );
    assert_eq!(achado(&a, "duracao:lento").gravidade, "alta", "5x mais lento");
    assert!(achado(&a, "duracao:lento").detalhe.contains("p90"));
    assert_eq!(achado(&a, "fila:parado").gravidade, "alta");
    assert_eq!(achado(&a, "alem:alem").gravidade, "baixa");
    assert_eq!(achado(&a, "colisao:col-a:col-b").gravidade, "media");
    assert!(achado(&a, "atrasos:recorrente").titulo.contains("2 vezes"));
    // resolve sozinho: o parado terminou, o incidente de atraso foi apagado, o fluxo lento voltou ao normal
    cli.batch_execute(&format!(
        "UPDATE execucoes SET status = 'sucesso', fim = inicio + interval '3 minutes' WHERE org_id = {org} AND status = 'rodando';
         DELETE FROM incidentes WHERE org_id = {org} AND fluxo = 'recorrente';
         DELETE FROM execucoes WHERE org_id = {org} AND fluxo = 'lento' AND chave LIKE 'l7-%';
         UPDATE fluxos SET pausado = true WHERE org_id = {org} AND slug = 'col-b'"
    ))
    .await
    .unwrap();
    processar(&cli, org).await;
    assert_eq!(contar_exec(&cli, org, "operations").await, 1, "ainda não passou 20 h");
    envelhecer(&cli, org).await;
    processar(&cli, org).await;
    assert_eq!(contar_exec(&cli, org, "operations").await, 2);
    let a = abertos(&cli, org, "operations").await;
    assert_eq!(chaves(&a), vec!["invade:invade", "resumo"], "{}", tudo(&a));
    let resolvidos: i64 = cli.query_one("SELECT count(*) FROM agente_achados WHERE org_id = $1 AND agente = 'operations' AND resolvido_em IS NOT NULL", &[&org]).await.unwrap().get(0);
    assert_eq!(resolvidos, 5);
}

// ---------------------------------------------------------------- Security

#[tokio::test]
async fn security_regras_sem_vazar_segredo_hash_nem_ip_e_a_org_b_nao_ve() {
    let Some(u) = url() else { return };
    let (org, uid) = nova(&u, &["security"]).await;
    let (b, ub) = nova(&u, &["security"]).await;
    let cli = direto(&u).await;
    let s = sfx();
    let hash_velho = format!("HASH-SECRETO-VELHO-{s}");
    let hash_cmd = format!("HASH-SECRETO-CMD-{s}");
    let id = |r: tokio_postgres::Row| -> i64 { r.get(0) };
    let t_velho = id(cli.query_one("INSERT INTO tokens (org_id, nome, hash, escopos, ultimo_uso) VALUES ($1, 'coletor-velho', $2, '{ingest}', now() - interval '45 days') RETURNING id", &[&org, &hash_velho]).await.unwrap());
    let t_cmd = id(cli.query_one("INSERT INTO tokens (org_id, nome, hash, escopos, criado_em, expira_em) VALUES ($1, 'painel-cmd', $2, '{comandos}', now() - interval '40 days', now() + interval '100 days') RETURNING id", &[&org, &hash_cmd]).await.unwrap());
    let t_ok = id(cli.query_one("INSERT INTO tokens (org_id, nome, hash, escopos, ultimo_uso, expira_em) VALUES ($1, 'em-dia', $2, '{ingest}', now() - interval '1 day', now() + interval '90 days') RETURNING id", &[&org, &format!("HASH-OK-{s}")]).await.unwrap());
    cli.execute("INSERT INTO tokens (org_id, nome, hash, escopos, ultimo_uso, revogado_em) VALUES ($1, 'revogado', $2, '{comandos}', now() - interval '90 days', now())", &[&org, &format!("HASH-REV-{s}")]).await.unwrap();
    let cred = |nome: &'static str, tipo: &'static str, agentes: Vec<String>, exp: &'static str, erro: Option<&'static str>| {
        let cli = &cli;
        let q = format!(
            "INSERT INTO credenciais (org_id, nome, tipo, escopos, agentes, segredo, nonce, final4, expira_em, ultimo_erro, ultimo_erro_em)
             VALUES ($1, $2, $3, '{{leitura}}', $4, 'SEGREDO-CIFRADO-{s}'::bytea, '\\x00', 'ab12', {exp}, $5, CASE WHEN $5::text IS NULL THEN NULL ELSE now() END) RETURNING id"
        );
        async move { id(cli.query_one(&q, &[&org, &nome, &tipo, &agentes, &erro]).await.unwrap()) }
    };
    let c_vence = cred("vence-logo", "http", vec!["reliability".into()], "now() + interval '5 days'", None).await;
    let c_falha = cred("falhando", "github", vec!["reliability".into()], "NULL", Some("HTTP 401 segredo-xyz-9999")).await;
    let c_muitos = cred("compartilhada", "http", vec!["reliability".into(), "devops".into(), "finops".into()], "NULL", None).await;
    let c_ok = cred("tranquila", "http", vec!["reliability".into()], "now() + interval '200 days'", None).await;
    let c_wa = cred("whatsapp-loja", "whatsapp_web", vec!["reliability".into()], "NULL", None).await;
    // acessos: 7 falhas de um IP em 1 h (conta), 3 de outro (não conta), 8 de um IP há 30 h (fora da janela), e membro parado
    let falhas = |ip: &'static str, n: i32, horas: i32, usuario: i64| {
        let cli = &cli;
        async move {
            cli.execute("INSERT INTO login_tentativas (ip, em, usuario_id) SELECT $1, now() - make_interval(hours => $3) - make_interval(secs => g), $4 FROM generate_series(1, $2) g", &[&ip, &n, &horas, &usuario]).await.unwrap();
        }
    };
    falhas("203.0.113.77", 7, 1, uid).await;
    falhas("198.51.100.9", 3, 1, uid).await;
    falhas("192.0.2.5", 8, 30, uid).await;
    falhas("198.18.5.1", 8, 1, ub).await; // IP que atacou a org B
    let parado_email = format!("fulano.parado-{s}@exemplo.com");
    let parado: i64 = id(cli.query_one("INSERT INTO usuarios (email, senha_hash, ultimo_login) VALUES ($1, 'x', now() - interval '70 days') RETURNING id", &[&parado_email]).await.unwrap());
    cli.execute("INSERT INTO membros (org_id, usuario_id, papel) VALUES ($1, $2, 'leitor')", &[&org, &parado]).await.unwrap();
    // a org A tem 1 dono; a B tem 2 (não gera o achado)
    sessao_com_papel(&u, org, "dono").await;
    sessao_com_papel(&u, b, "dono").await;
    sessao_com_papel(&u, b, "dono").await;
    // chamadas negadas: 3 de reliability em 1 h, 2 há 30 h, 1 que deu certo
    cli.batch_execute(&format!(
        "INSERT INTO chamadas_ferramenta (org_id, agente, ferramenta, ok, em) VALUES
           ({org}, 'reliability', 'github.listar_deploys', false, now() - interval '1 hour'), ({org}, 'reliability', 'github.listar_deploys', false, now() - interval '2 hours'),
           ({org}, 'reliability', 'github.comparar', false, now() - interval '3 hours'), ({org}, 'reliability', 'github.listar_deploys', true, now() - interval '1 hour'),
           ({org}, 'devops', 'github.comparar', false, now() - interval '30 hours'), ({org}, 'devops', 'github.comparar', false, now() - interval '31 hours'),
           ({b}, 'devops', 'ferramenta-da-org-b', false, now() - interval '1 hour')"
    ))
    .await
    .unwrap();
    processar(&cli, org).await;
    processar(&cli, b).await;
    let x = ag::ultima(&cli, Org(org), "security").await.unwrap().expect("execução");
    assert_eq!(x.estado, "concluida", "{:?}", x.erro);
    assert_eq!(x.passos.len(), 6);
    let a = abertos(&cli, org, "security").await;
    let mut esperado = vec![
        format!("token:{t_velho}"), format!("token:{t_cmd}"), format!("cred:{c_vence}"), format!("cred:{c_falha}"), format!("cred:{c_muitos}"),
        format!("nao_oficial:{c_wa}"), "login:203.0.113.xxx".into(), "um_dono".into(), format!("inativo:{parado}"), "negadas:reliability".into(), "resumo".into(),
    ];
    esperado.sort();
    assert_eq!(chaves(&a), esperado, "{}", tudo(&a));
    for ausente in [format!("token:{t_ok}"), format!("cred:{c_ok}")] {
        assert!(!a.iter().any(|x| x.chave == ausente));
    }
    assert_eq!(achado(&a, &format!("token:{t_cmd}")).gravidade, "media", "comandos sem uso");
    assert_eq!(achado(&a, &format!("token:{t_velho}")).gravidade, "baixa");
    assert!(achado(&a, &format!("token:{t_velho}")).titulo.contains("sem uso há 45 dias"));
    assert!(achado(&a, &format!("cred:{c_vence}")).titulo.contains("vence em"));
    assert!(achado(&a, &format!("cred:{c_muitos}")).titulo.contains("liberada a 3 agentes"));
    assert!(achado(&a, &format!("nao_oficial:{c_wa}")).detalhe.contains("não é uma API oficial") && achado(&a, &format!("nao_oficial:{c_wa}")).gravidade == "media");
    assert!(achado(&a, "login:203.0.113.xxx").titulo.starts_with("7 logins falhos"));
    assert!(achado(&a, "negadas:reliability").titulo.starts_with("reliability: 3 chamadas"));
    // nada de segredo, hash, IP completo, e-mail inteiro nem dado da outra organização
    let texto = tudo(&a);
    let pagina = {
        let app = router(Estado::com_github(Ok(cfg(&u)), "http://127.0.0.1:1"));
        let (ck, _) = sessao_com_papel(&u, org, "operador").await;
        let p = chamar(&app, "GET", "/agentes/security", None, Some(&ck), None).await;
        assert_eq!(p.status, 200);
        p.corpo
    };
    for proibido in [&hash_velho, &hash_cmd, "SEGREDO-CIFRADO", "segredo-xyz-9999", "203.0.113.77", "198.51.100.9", "192.0.2.5", &parado_email, "198.18.5", "ferramenta-da-org-b"] {
        assert!(!texto.contains(proibido) && !pagina.contains(proibido), "vazou {proibido}");
    }
    assert!(pagina.contains("203.0.113.xxx") && pagina.contains("fu***@exemplo.com"));
    // org B: só o que é dela
    let ab = abertos(&cli, b, "security").await;
    assert_eq!(chaves(&ab), vec!["login:198.18.5.xxx", "negadas:devops", "resumo"], "{}", tudo(&ab));
    assert!(!tudo(&ab).contains("coletor-velho"));
    // resolve sozinho: o token foi revogado, a credencial girada
    cli.batch_execute(&format!("UPDATE tokens SET revogado_em = now() WHERE id = {t_velho}; UPDATE credenciais SET ultimo_erro = NULL, ultimo_erro_em = NULL WHERE id = {c_falha}")).await.unwrap();
    envelhecer(&cli, org).await;
    processar(&cli, org).await;
    let a = abertos(&cli, org, "security").await;
    assert!(!a.iter().any(|x| x.chave == format!("token:{t_velho}") || x.chave == format!("cred:{c_falha}")), "{:?}", chaves(&a));
    assert!(a.iter().any(|x| x.chave == format!("token:{t_cmd}")));
}

#[test]
fn mascara_ip_e_email() {
    use tower_panel::agentes::security::{mascarar_email, mascarar_ip};
    assert_eq!(mascarar_ip("203.0.113.77"), "203.0.113.xxx");
    assert_eq!(mascarar_ip("2001:db8:85a3:8d3:1319:8a2e:370:7348"), "2001:db8:85a3:…");
    assert_eq!(mascarar_ip("lixo"), "ip oculto");
    assert_eq!(mascarar_email("maria@x.com"), "ma***@x.com");
}

// ---------------------------------------------------------------- FinOps

/// Início do mês corrente em São Paulo e do anterior.
async fn meses(cli: &tokio_postgres::Client) -> (DateTime<Utc>, DateTime<Utc>) {
    let r = cli
        .query_one(
            "SELECT date_trunc('month', now() AT TIME ZONE 'America/Sao_Paulo') AT TIME ZONE 'America/Sao_Paulo',
                    (date_trunc('month', now() AT TIME ZONE 'America/Sao_Paulo') - interval '1 month') AT TIME ZONE 'America/Sao_Paulo'",
            &[],
        )
        .await
        .unwrap();
    (r.get(0), r.get(1))
}

#[tokio::test]
async fn finops_soma_projeta_le_custo_de_ia_e_compara_com_o_mes_anterior() {
    let Some(u) = url() else { return };
    let (org, _) = nova(&u, &["finops"]).await;
    let (sem, _) = nova(&u, &["finops"]).await;
    let mut cli = direto(&u).await;
    let (mes, ant) = meses(&cli).await;
    let mut execs = Vec::new();
    for i in 0..3 {
        let mut e = ex("f-a", &format!("a{i}"), mes + Duration::seconds(10 + i), 3600, "sucesso");
        e["custo_usd"] = serde_json::json!(if i == 0 { 0.5 } else { 1.25 });
        e["tokens"] = serde_json::json!(if i == 0 { 1000 } else { 2000 });
        execs.push(e);
    }
    execs.push(ex("f-b", "b0", mes + Duration::seconds(20), 1800, "sucesso"));
    // base do mês anterior: 10 execuções (mínimo para comparar) somando os mesmos 20 min
    for i in 0..10 {
        execs.push(ex("f-a", &format!("ant{i}"), ant + Duration::seconds(10 + i), 120, "sucesso"));
    }
    ingerir(&mut cli, org, serde_json::json!({"fluxos": [fl("f-a", "pa", "0 9 * * *"), fl("f-b", "pb", "0 9 * * *")], "execucoes": execs})).await;
    // a outra org tem tempo no mês, mas nenhum custo informado e nenhum mês anterior
    ingerir(&mut cli, sem, serde_json::json!({"fluxos": [fl("so-um", "ps", "0 9 * * *")], "execucoes": [ex("so-um", "s0", mes + Duration::seconds(10), 600, "sucesso")]})).await;
    processar(&cli, org).await;
    processar(&cli, sem).await;
    let x = ag::ultima(&cli, Org(org), "finops").await.unwrap().expect("execução");
    assert_eq!(x.estado, "concluida", "{:?}", x.erro);
    assert_eq!((x.custo_usd, x.tokens), (0.0, 0));
    let a = abertos(&cli, org, "finops").await;
    assert_eq!(chaves(&a), vec!["comparacao", "custo_ia", "projecao", "resumo", "top5", "tower"], "{}", tudo(&a));
    let top = achado(&a, "top5");
    assert!(top.detalhe.starts_with("1. f-a: 3h00 em 3 execuções (86% do total)") && top.detalhe.contains("2. f-b: 30min em 1 execução "), "{}", top.detalhe);
    assert!(achado(&a, "projecao").titulo.starts_with("Projeção do mês: "));
    let ia = achado(&a, "custo_ia");
    assert!(ia.titulo.contains("US$ 3,00") && ia.titulo.contains("5.000 tokens"), "{}", ia.titulo);
    assert!(ia.detalhe.contains("Informado por 3 execuções") && ia.detalhe.contains("f-a"));
    let cmp = achado(&a, "comparacao");
    assert_eq!(cmp.gravidade, "media", "3h30 contra 20 min do mês anterior: {}", cmp.detalhe);
    // sem dado de IA e sem mês anterior: o agente diz isso em vez de inventar
    let a = abertos(&cli, sem, "finops").await;
    assert!(achado(&a, "custo_ia").titulo.contains("nenhum fluxo informa") && achado(&a, "custo_ia").detalhe.contains("TOWER_CUSTO_USD"));
    assert!(achado(&a, "comparacao").titulo.contains("sem base de comparação"));
    assert!(!tudo(&a).contains("f-a"));
}

#[tokio::test]
async fn finops_avisa_quando_a_verificacao_volta_a_rodar_a_cada_minuto() {
    let Some(u) = url() else { return };
    let (org, _) = nova(&u, &["finops"]).await;
    let cli = direto(&u).await;
    cli.batch_execute("DELETE FROM ciclos_verificacao; INSERT INTO ciclos_verificacao (em) SELECT now() - make_interval(secs => g * 60) FROM generate_series(1, 400) g").await.unwrap();
    processar(&cli, org).await;
    let a = abertos(&cli, org, "finops").await;
    let aviso = achado(&a, "tower_ciclos");
    assert_eq!(aviso.gravidade, "media");
    assert!(aviso.titulo.contains("400 ciclos") && aviso.detalhe.contains("Neon"), "{}", aviso.detalhe);
    // volta a cada 15 minutos: o aviso se resolve
    cli.batch_execute("DELETE FROM ciclos_verificacao; INSERT INTO ciclos_verificacao (em) SELECT now() - make_interval(mins => g * 15) FROM generate_series(1, 90) g").await.unwrap();
    envelhecer(&cli, org).await;
    processar(&cli, org).await;
    let a = abertos(&cli, org, "finops").await;
    assert!(!a.iter().any(|x| x.chave == "tower_ciclos"), "{:?}", chaves(&a));
    assert!(achado(&a, "tower").titulo.contains("90 ciclos"));
    // cada ciclo registrado conta (a rota de verificação chama isto; a prova pela rota está em agentes_0013_rota.rs)
    let antes: i64 = cli.query_one("SELECT count(*) FROM ciclos_verificacao", &[]).await.unwrap().get(0);
    ag::registrar_ciclo(&cli, Utc::now()).await.unwrap();
    let depois: i64 = cli.query_one("SELECT count(*) FROM ciclos_verificacao", &[]).await.unwrap().get(0);
    assert_eq!(depois, antes + 1);
}

#[tokio::test]
async fn ingest_guarda_custo_e_tokens_e_recusa_valor_invalido() {
    let Some(u) = url() else { return };
    let (org, _) = nova(&u, &[]).await;
    let mut cli = direto(&u).await;
    let t = Utc::now();
    let mut e1 = ex("ia", "k1", t - Duration::minutes(10), 60, "sucesso");
    e1["custo_usd"] = serde_json::json!(0.4321);
    e1["tokens"] = serde_json::json!(9876);
    ingerir(&mut cli, org, serde_json::json!({"fluxos": [fl("ia", "p", "0 9 * * *")], "execucoes": [e1]})).await;
    // reenviar sem os campos não apaga o que já foi gravado
    ingerir(&mut cli, org, serde_json::json!({"execucoes": [ex("ia", "k1", t - Duration::minutes(10), 60, "sucesso")]})).await;
    let r = cli.query_one("SELECT custo_usd::float8, tokens FROM execucoes WHERE org_id = $1 AND chave = 'k1'", &[&org]).await.unwrap();
    assert_eq!((r.get::<_, Option<f64>>(0), r.get::<_, Option<i64>>(1)), (Some(0.4321), Some(9876)));
    for (campo, valor) in [("custo_usd", serde_json::json!(-1.0)), ("custo_usd", serde_json::json!(2_000_000.0)), ("tokens", serde_json::json!(-5))] {
        let mut e = ex("ia", "k2", t - Duration::minutes(5), 60, "sucesso");
        e[campo] = valor;
        let ing: Ingest = serde_json::from_value(serde_json::json!({"execucoes": [e]})).unwrap();
        // fora da faixa: a execução entra e o campo fica NULL (o lote não é recusado)
        assert!(dados::ingerir(&mut cli, Org(org), &ing).await.is_ok(), "{campo}");
        let r = cli.query_one("SELECT custo_usd::float8, tokens FROM execucoes WHERE org_id = $1 AND chave = 'k2'", &[&org]).await.unwrap();
        assert_eq!((r.get::<_, Option<f64>>(0), r.get::<_, Option<i64>>(1)), (None, None), "{campo}");
        cli.execute("DELETE FROM execucoes WHERE org_id = $1 AND chave = 'k2'", &[&org]).await.unwrap();
    }
}

// ---------------------------------------------------------------- comuns aos três

#[tokio::test]
async fn os_tres_rodam_uma_vez_por_dia_e_rodar_agora_e_auditado_e_negado_ao_leitor() {
    let Some(u) = url() else { return };
    let (org, uid) = nova(&u, &["operations", "security", "finops"]).await;
    let (desligada, _) = nova(&u, &[]).await;
    let cli = direto(&u).await;
    processar(&cli, org).await;
    for a in ag::PERIODICOS {
        assert_eq!(contar_exec(&cli, org, a).await, 1, "{a}");
        assert_eq!(ag::ultima(&cli, Org(org), a).await.unwrap().unwrap().estado, "concluida", "{a}");
    }
    processar(&cli, org).await;
    for a in ag::PERIODICOS {
        assert_eq!(contar_exec(&cli, org, a).await, 1, "{a}: segunda chamada no mesmo dia não cria execução");
    }
    // desligado: nenhuma execução
    processar(&cli, desligada).await;
    assert_eq!(contar_exec(&cli, desligada, "security").await, 0);
    envelhecer(&cli, org).await;
    processar(&cli, org).await;
    for a in ag::PERIODICOS {
        assert_eq!(contar_exec(&cli, org, a).await, 2, "{a}: passou de 20 h");
    }
    // Rodar agora pelo painel (as execuções acima são de agora: envelhece para passar dos 5 min)
    envelhecer(&cli, org).await;
    let app = router(Estado::com_github(Ok(cfg(&u)), "http://127.0.0.1:1"));
    let (op, _) = sessao_com_papel(&u, org, "operador").await;
    let (leitor, _) = sessao_com_papel(&u, org, "leitor").await;
    let (op_off, _) = sessao_com_papel(&u, desligada, "operador").await;
    let p = painel_post(&app, "/agentes/security/rodar", &op, None).await;
    assert_eq!(p.status, 303, "{}", p.corpo);
    assert_eq!(contar_exec(&cli, org, "security").await, 3);
    let x = ag::ultima(&cli, Org(org), "security").await.unwrap().unwrap();
    assert_eq!((x.alvo_tipo.as_str(), x.estado.as_str()), ("manual", "concluida"));
    assert!(p.location.unwrap().contains(&format!("execucao={}", x.id)));
    let n: i64 = cli.query_one("SELECT count(*) FROM auditoria WHERE org_id = $1 AND acao = 'agente_rodar_agora' AND alvo = 'security'", &[&org]).await.unwrap().get(0);
    assert_eq!(n, 1);
    // leitor: 403 e nada novo; agente desligado ou sem execução sob demanda: 400
    assert_eq!(painel_post(&app, "/agentes/security/rodar", &leitor, None).await.status, 403);
    assert_eq!(contar_exec(&cli, org, "security").await, 3);
    assert_eq!(painel_post(&app, "/agentes/security/rodar", &op_off, None).await.status, 400);
    assert_eq!(painel_post(&app, "/agentes/reliability/rodar", &op, None).await.status, 400);
    assert_eq!(contar_exec(&cli, desligada, "security").await, 0);
    let _ = uid;
}

#[tokio::test]
async fn paineis_agentes_e_permissoes_mostram_os_cinco_como_piloto() {
    let Some(u) = url() else { return };
    let (org, _) = nova(&u, &["operations", "security", "finops"]).await;
    let cli = direto(&u).await;
    processar(&cli, org).await;
    let app = router(Estado::com_github(Ok(cfg(&u)), "http://127.0.0.1:1"));
    let (ck, _) = sessao_com_papel(&u, org, "dono").await;
    let lista = chamar(&app, "GET", "/agentes", None, Some(&ck), None).await;
    assert_eq!(lista.status, 200);
    assert!(!lista.corpo.contains("Planejado") && !lista.corpo.contains("Não ligado"), "os cinco são piloto");
    for a in ["operations", "security", "finops"] {
        let p = chamar(&app, "GET", &format!("/agentes/{a}"), None, Some(&ck), None).await;
        assert_eq!(p.status, 200, "{a}");
        assert!(p.corpo.contains("Achados abertos") && p.corpo.contains("Rodar agora") && p.corpo.contains("Última execução"), "{a}");
    }
    let x = ag::ultima(&cli, Org(org), "finops").await.unwrap().unwrap();
    let det = chamar(&app, "GET", &format!("/agentes/finops?execucao={}", x.id), None, Some(&ck), None).await;
    assert!(det.corpo.contains("Somar o tempo de execução por fluxo no mês") && det.corpo.contains("tower.ler_execucoes"));
    let perm = chamar(&app, "GET", "/permissoes", None, Some(&ck), None).await;
    assert!(perm.corpo.contains("tower.ler_tokens") && perm.corpo.contains("tower.ler_custos") && perm.corpo.contains("tower.ler_incidentes") && perm.corpo.contains("tudo só leitura"));
    let op = chamar(&app, "GET", "/", None, Some(&ck), None).await;
    assert!(op.corpo.contains("5 de 5 oferecidos hoje"), "faixa Agentes agora");
    // outra organização não vê nada
    let b = nova_org(&u, &format!("b13-{}", sfx())).await;
    let (cb, _) = sessao_com_papel(&u, b, "operador").await;
    let pb = chamar(&app, "GET", "/agentes/finops", None, Some(&cb), None).await;
    assert!(!pb.corpo.contains(&format!("execucao={}", x.id)) && pb.corpo.contains("Desligado"));
}
