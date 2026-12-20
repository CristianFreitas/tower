#![allow(dead_code)]
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, Response, header},
};
use tower::ServiceExt;
use tower_panel::{Estado, auth, config::Config, db::Db, router};

pub const TOKEN: &str = "token-de-teste";
pub const SENHA: &str = "senha-de-teste";
pub const SEGREDO: &str = "segredo-de-teste";
pub const CRON: &str = "cron-de-teste";
pub const ADMIN: &str = "admin@teste.local";

pub fn cfg(db: &str) -> Config {
    Config {
        senha: SENHA.into(),
        admin_email: ADMIN.into(),
        segredo: SEGREDO.into(),
        token: TOKEN.into(),
        database_url: db.into(),
        cron_secret: Some(CRON.into()),
        retencao_dias: 90,
        chave_cofre: None,
        cookie_secure: true,
    }
}

pub fn app(db: &str) -> Router {
    garantir_base_sync(db);
    router(Estado::novo(Ok(cfg(db))))
}

/// Prepara o banco compartilhado dos testes (migração, administrador e token do agente) sem depender de ser a primeira partida:
/// outros testes criam usuários e tokens antes, e o bootstrap só age em banco vazio.
pub async fn garantir_base(url: &str) {
    let cli = Db::new(url).client().await.expect("banco de teste");
    let org: i64 = cli.query_one("SELECT id FROM organizacoes WHERE slug='axapps'", &[]).await.unwrap().get(0);
    if cli.query_opt("SELECT 1 FROM usuarios WHERE email=$1", &[&ADMIN]).await.unwrap().is_none() {
        let hash = auth::hash_senha(SENHA);
        cli.execute("INSERT INTO usuarios (email, senha_hash) VALUES ($1, $2) ON CONFLICT DO NOTHING", &[&ADMIN, &hash]).await.unwrap();
    }
    cli.execute(
        "INSERT INTO membros (org_id, usuario_id, papel) SELECT $1, id, 'dono' FROM usuarios WHERE email=$2 ON CONFLICT DO NOTHING",
        &[&org, &ADMIN],
    )
    .await
    .unwrap();
    let escopos: Vec<String> = ["ingest", "leitura", "comandos"].iter().map(|x| x.to_string()).collect();
    cli.execute(
        "INSERT INTO tokens (org_id, nome, hash, escopos) VALUES ($1, 'teste', $2, $3) ON CONFLICT (hash) DO NOTHING",
        &[&org, &auth::hash_token(TOKEN), &escopos],
    )
    .await
    .unwrap();
}

fn garantir_base_sync(url: &str) {
    use std::sync::{Mutex, OnceLock};
    static FEITOS: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
    if url.contains("127.0.0.1:1/") {
        return;
    }
    let mut feitos = FEITOS.get_or_init(Default::default).lock().unwrap();
    if feitos.iter().any(|u| u == url) {
        return;
    }
    let u = url.to_string();
    std::thread::spawn(move || tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(garantir_base(&u)))
        .join()
        .expect("preparar banco de teste");
    feitos.push(url.to_string());
}

/// Banco novo e vazio (para testar migração e bootstrap). Devolve a URL dele.
pub async fn banco_novo(url: &str) -> String {
    let (c, con) = tokio_postgres::connect(url, tokio_postgres::NoTls).await.expect("conexão de teste");
    tokio::spawn(con);
    // Contador: dois testes no mesmo microssegundo não podem criar o mesmo nome.
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nome = format!("t_{}_{}_{}", std::process::id(), chrono::Utc::now().timestamp_micros(), SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    c.batch_execute(&format!("CREATE DATABASE {nome}")).await.expect("criar banco");
    let (base, resto) = url.rsplit_once('/').expect("url com banco");
    let params = resto.split_once('?').map(|(_, q)| format!("?{q}")).unwrap_or_default();
    format!("{base}/{nome}{params}")
}

/// Organização nova com slug único; devolve o id.
pub async fn nova_org(url: &str, slug: &str) -> i64 {
    let cli = Db::new(url).client().await.expect("banco de teste");
    cli.query_one("INSERT INTO organizacoes (slug, nome) VALUES ($1, $1) RETURNING id", &[&slug]).await.unwrap().get(0)
}

/// Token novo da organização com os escopos dados; devolve o valor em claro.
pub async fn token_org(url: &str, org: i64, escopos: &[&str]) -> String {
    let cli = Db::new(url).client().await.expect("banco de teste");
    let valor = format!("tw_teste_{org}_{}", chrono::Utc::now().timestamp_micros());
    let esc: Vec<String> = escopos.iter().map(|x| x.to_string()).collect();
    cli.execute("INSERT INTO tokens (org_id, nome, hash, escopos) VALUES ($1, 'teste', $2, $3)", &[&org, &auth::hash_token(&valor), &esc])
        .await
        .unwrap();
    valor
}

/// Usuário novo com o papel dado na organização, já com sessão ativa nela; devolve (cookie, usuario_id).
pub async fn sessao_com_papel(url: &str, org: i64, papel: &str) -> (String, i64) {
    let cli = Db::new(url).client().await.expect("banco de teste");
    let email = format!("{papel}-{org}-{}@teste.local", chrono::Utc::now().timestamp_micros());
    let uid: i64 =
        cli.query_one("INSERT INTO usuarios (email, senha_hash) VALUES ($1, 'sem-senha') RETURNING id", &[&email]).await.unwrap().get(0);
    cli.execute("INSERT INTO membros (org_id, usuario_id, papel) VALUES ($1, $2, $3)", &[&org, &uid, &papel]).await.unwrap();
    let id = tower_panel::dados::criar_sessao(&cli, uid, tower_panel::dados::Org(org), auth::VALIDADE_S).await.expect("sessão");
    (format!("{}={}", auth::COOKIE, auth::assinar(SEGREDO, &id)), uid)
}

/// Cookie de uma sessão que nunca existiu no banco (assinatura certa, id desconhecido).
pub fn cookie_valido() -> String {
    format!("{}={}", auth::COOKIE, auth::assinar(SEGREDO, "sessao-que-nao-existe"))
}

/// Cria uma sessão de verdade no banco e devolve o cookie (já aplica as migrações se faltarem).
pub async fn cookie_sessao(url: &str) -> String {
    garantir_base(url).await;
    let cli = Db::new(url).client().await.expect("banco de teste");
    let r = cli
        .query_one("SELECT u.id, m.org_id FROM usuarios u JOIN membros m ON m.usuario_id=u.id WHERE u.email=$1 AND m.org_id=(SELECT id FROM organizacoes WHERE slug='axapps')", &[&ADMIN])
        .await
        .unwrap();
    let id = tower_panel::dados::criar_sessao(&cli, r.get(0), tower_panel::dados::Org(r.get(1)), auth::VALIDADE_S).await.expect("sessão");
    format!("{}={}", auth::COOKIE, auth::assinar(SEGREDO, &id))
}

/// Falha (não pula) quando `CI` está definido e falta `DATABASE_URL_TEST`.
pub fn url() -> Option<String> {
    let u = std::env::var("DATABASE_URL_TEST").ok().filter(|v| !v.is_empty());
    if u.is_none() {
        assert!(std::env::var("CI").is_err(), "CI definido e DATABASE_URL_TEST ausente: os testes de integração não podem ser pulados");
        eprintln!("DATABASE_URL_TEST ausente: teste pulado");
    }
    u
}

pub struct Resp {
    pub status: u16,
    pub corpo: String,
    pub set_cookie: Option<String>,
    pub location: Option<String>,
}

pub async fn chamar(app: &Router, metodo: &str, uri: &str, bearer: Option<&str>, cookie: Option<&str>, corpo: Option<(&str, &str)>) -> Resp {
    chamar_h(app, metodo, uri, bearer, cookie, corpo, &[]).await
}

/// POST do painel como o navegador faz: `Sec-Fetch-Site: same-origin`.
pub async fn painel_post(app: &Router, uri: &str, cookie: &str, corpo: Option<(&str, &str)>) -> Resp {
    chamar_h(app, "POST", uri, None, Some(cookie), corpo, &[("sec-fetch-site", "same-origin")]).await
}

pub async fn chamar_h(
    app: &Router,
    metodo: &str,
    uri: &str,
    bearer: Option<&str>,
    cookie: Option<&str>,
    corpo: Option<(&str, &str)>,
    extras: &[(&str, &str)],
) -> Resp {
    let mut b = Request::builder().method(metodo).uri(uri);
    for (k, v) in extras {
        b = b.header(*k, *v);
    }
    if let Some(t) = bearer {
        b = b.header(header::AUTHORIZATION, format!("Bearer {t}"));
    }
    if let Some(c) = cookie {
        b = b.header(header::COOKIE, c);
    }
    let body = match corpo {
        Some((tipo, txt)) => {
            b = b.header(header::CONTENT_TYPE, tipo);
            Body::from(txt.to_string())
        }
        None => Body::empty(),
    };
    let r: Response<Body> = app.clone().oneshot(b.body(body).unwrap()).await.unwrap();
    let h = r.headers().clone();
    let status = r.status().as_u16();
    let bytes = to_bytes(r.into_body(), 10 << 20).await.unwrap();
    Resp {
        status,
        corpo: String::from_utf8_lossy(&bytes).into_owned(),
        set_cookie: h.get(header::SET_COOKIE).and_then(|v| v.to_str().ok()).map(String::from),
        location: h.get(header::LOCATION).and_then(|v| v.to_str().ok()).map(String::from),
    }
}
