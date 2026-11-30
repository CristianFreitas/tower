mod comum;
use comum::*;
use tower_panel::{Estado, router};

// Banco inalcançável de propósito: os negativos precisam falhar antes de tocar nele.
const DB_FALSO: &str = "postgres://x:y@127.0.0.1:1/z?sslmode=disable";
const JSON: &str = "application/json";

#[tokio::test]
async fn ingest_sem_token_401() {
    let r = chamar(&app(DB_FALSO), "POST", "/api/ingest", None, None, Some((JSON, "{}"))).await;
    assert_eq!(r.status, 401);
}

#[tokio::test]
async fn ingest_token_errado_401() {
    let r = chamar(&app(DB_FALSO), "POST", "/api/ingest", Some("errado"), None, Some((JSON, "{}"))).await;
    assert_eq!(r.status, 401);
    let r = chamar(&app(DB_FALSO), "GET", "/api/agente/estado", Some("errado"), None, None).await;
    assert_eq!(r.status, 401);
}

#[tokio::test]
async fn cookie_nao_vale_na_api() {
    let r = chamar(&app(DB_FALSO), "GET", "/api/agente/estado", None, Some(&cookie_valido()), None).await;
    assert_eq!(r.status, 401);
}

#[tokio::test]
async fn ingest_json_invalido_400() {
    let r = chamar(&app(DB_FALSO), "POST", "/api/ingest", Some(TOKEN), None, Some((JSON, "{nao e json"))).await;
    assert_eq!(r.status, 400);
    assert!(r.corpo.contains("erro"));
}

#[tokio::test]
async fn paginas_sem_cookie_redirecionam_para_login() {
    for uri in ["/", "/fluxos/x", "/execucoes/1", "/analises", "/comandos"] {
        let r = chamar(&app(DB_FALSO), "GET", uri, None, None, None).await;
        assert_eq!(r.status, 303, "{uri}");
        assert_eq!(r.location.as_deref(), Some("/login"));
    }
    let r = chamar(&app(DB_FALSO), "POST", "/fluxos/x/rodar", None, None, None).await;
    assert_eq!(r.status, 303);
}

#[tokio::test]
async fn cookie_adulterado_redireciona() {
    let r = chamar(&app(DB_FALSO), "GET", "/", None, Some("tower_sessao=9999999999.00ff"), None).await;
    assert_eq!(r.status, 303);
}

#[tokio::test]
async fn senha_errada_nao_cria_cookie() {
    let r = chamar(&app(DB_FALSO), "POST", "/login", None, None, Some(("application/x-www-form-urlencoded", "senha=errada"))).await;
    assert_eq!(r.status, 401);
    assert!(r.set_cookie.is_none());
}

#[tokio::test]
async fn senha_certa_cria_cookie_seguro() {
    let r = chamar(&app(DB_FALSO), "POST", "/login", None, None, Some(("application/x-www-form-urlencoded", &format!("senha={SENHA}")))).await;
    assert_eq!(r.status, 303);
    let c = r.set_cookie.expect("cookie");
    assert!(c.starts_with("tower_sessao="));
    for atributo in ["HttpOnly", "Secure", "SameSite=Lax", "Max-Age=2592000"] {
        assert!(c.contains(atributo), "falta {atributo}");
    }
}

#[tokio::test]
async fn sem_envs_responde_500_e_nunca_abre() {
    let app = router(Estado::novo(Err("variável de ambiente TOWER_SENHA ausente".into())));
    for uri in ["/", "/login", "/api/agente/estado"] {
        let r = chamar(&app, "GET", uri, None, None, None).await;
        assert_eq!(r.status, 500, "{uri}");
        assert!(r.corpo.contains("TOWER_SENHA"));
    }
}

#[tokio::test]
async fn login_abre_sem_cookie() {
    let r = chamar(&app(DB_FALSO), "GET", "/login", None, None, None).await;
    assert_eq!(r.status, 200);
    assert!(r.corpo.contains("Tower"));
}

#[tokio::test]
async fn corpo_acima_de_4mb_413() {
    let grande = "x".repeat(5 * 1024 * 1024);
    let r = chamar(&app(DB_FALSO), "POST", "/api/ingest", Some(TOKEN), None, Some((JSON, &grande))).await;
    assert_eq!(r.status, 413);
    assert!(r.corpo.contains("4 MB"), "{}", r.corpo);
}

#[tokio::test]
async fn corpo_de_3mb_passa_do_limite() {
    // JSON inválido (400) prova que o corpo de 3 MB foi lido e não barrado por tamanho.
    let medio = "x".repeat(3 * 1024 * 1024);
    let r = chamar(&app(DB_FALSO), "POST", "/api/ingest", Some(TOKEN), None, Some((JSON, &medio))).await;
    assert_eq!(r.status, 400);
}

#[tokio::test]
async fn sair_so_aceita_post() {
    let ck = cookie_valido();
    let r = chamar(&app(DB_FALSO), "GET", "/sair", None, Some(&ck), None).await;
    assert_eq!(r.status, 405);
    let r = chamar(&app(DB_FALSO), "POST", "/sair", None, Some(&ck), None).await;
    assert_eq!(r.status, 303);
    assert!(r.set_cookie.unwrap().contains("Max-Age=0"));
}

#[tokio::test]
async fn cabecalhos_de_seguranca_em_todas_as_respostas() {
    use axum::http::{Request, header};
    use tower::ServiceExt;
    for (uri, esperado) in [("/login", 200), ("/", 303), ("/api/agente/estado", 401), ("/nada", 303)] {
        let r = app(DB_FALSO).oneshot(Request::builder().uri(uri).body(axum::body::Body::empty()).unwrap()).await.unwrap();
        assert_eq!(r.status().as_u16(), esperado, "{uri}");
        let h = r.headers();
        assert_eq!(h["x-frame-options"], "DENY", "{uri}");
        assert_eq!(h[header::CONTENT_SECURITY_POLICY], "default-src 'self'; style-src 'unsafe-inline'; img-src 'self' data:");
        assert!(h.contains_key("referrer-policy"));
    }
}

#[tokio::test]
async fn senha_errada_demora_ao_menos_1s() {
    let t = std::time::Instant::now();
    chamar(&app(DB_FALSO), "POST", "/login", None, None, Some(("application/x-www-form-urlencoded", "senha=errada"))).await;
    assert!(t.elapsed() >= std::time::Duration::from_millis(990));
}
