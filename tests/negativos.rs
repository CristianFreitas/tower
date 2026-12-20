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

// O token agora é conferido no banco (hash em `tokens`), então estes casos usam o banco de teste.
#[tokio::test]
async fn ingest_token_errado_401() {
    let Some(u) = url() else { return };
    let r = chamar(&app(&u), "POST", "/api/ingest", Some("errado"), None, Some((JSON, "{}"))).await;
    assert_eq!(r.status, 401);
    let r = chamar(&app(&u), "GET", "/api/agente/estado", Some("errado"), None, None).await;
    assert_eq!(r.status, 401);
}

#[tokio::test]
async fn cookie_nao_vale_na_api() {
    let r = chamar(&app(DB_FALSO), "GET", "/api/agente/estado", None, Some(&cookie_valido()), None).await;
    assert_eq!(r.status, 401);
}

#[tokio::test]
async fn ingest_json_invalido_400() {
    let Some(u) = url() else { return };
    let r = chamar(&app(&u), "POST", "/api/ingest", Some(TOKEN), None, Some((JSON, "{nao e json"))).await;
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
    let Some(u) = url() else { return };
    let grande = "x".repeat(5 * 1024 * 1024);
    let r = chamar(&app(&u), "POST", "/api/ingest", Some(TOKEN), None, Some((JSON, &grande))).await;
    assert_eq!(r.status, 413);
    assert!(r.corpo.contains("4 MB"), "{}", r.corpo);
}

#[tokio::test]
async fn corpo_de_3mb_passa_do_limite() {
    // JSON inválido (400) prova que o corpo de 3 MB foi lido e não barrado por tamanho.
    let Some(u) = url() else { return };
    let medio = "x".repeat(3 * 1024 * 1024);
    let r = chamar(&app(&u), "POST", "/api/ingest", Some(TOKEN), None, Some((JSON, &medio))).await;
    assert_eq!(r.status, 400);
}

#[tokio::test]
async fn sair_so_aceita_post_do_proprio_painel() {
    let r = chamar(&app(DB_FALSO), "GET", "/sair", None, None, None).await;
    assert_eq!(r.status, 405);
    // Sem Origin nem Sec-Fetch-Site: recusado (CSRF).
    let r = chamar(&app(DB_FALSO), "POST", "/sair", None, None, None).await;
    assert_eq!(r.status, 403);
    // Sem cookie não há sessão a revogar: só apaga o cookie (não toca no banco).
    let r = painel_post(&app(DB_FALSO), "/sair", "", None).await;
    assert_eq!(r.status, 303);
    assert!(r.set_cookie.unwrap().contains("Max-Age=0"));
}

#[tokio::test]
async fn login_com_corpo_acima_de_4kb_413() {
    let grande = format!("senha={}", "x".repeat(5 * 1024));
    let r = chamar(&app(DB_FALSO), "POST", "/login", None, None, Some(("application/x-www-form-urlencoded", &grande))).await;
    assert_eq!(r.status, 413);
}

#[tokio::test]
async fn rota_do_cron_so_aceita_o_cron_secret() {
    for (bearer, esperado) in [(None, 401), (Some("errado"), 401), (Some(TOKEN), 401)] {
        let r = chamar(&app(DB_FALSO), "POST", "/api/tarefas/verificar", bearer, None, None).await;
        assert_eq!(r.status, esperado, "{bearer:?}");
    }
    // O CRON_SECRET não abre as rotas do agente.
    if let Some(u) = url() {
        assert_eq!(chamar(&app(&u), "GET", "/api/agente/estado", Some(CRON), None, None).await.status, 401);
    }
    // Sem CRON_SECRET configurado a rota fica desligada.
    let mut c = cfg(DB_FALSO);
    c.cron_secret = None;
    let r = chamar(&router(Estado::novo(Ok(c))), "POST", "/api/tarefas/verificar", Some(CRON), None, None).await;
    assert_eq!(r.status, 503);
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
        assert_eq!(h[header::CONTENT_SECURITY_POLICY], "default-src 'self'; style-src 'unsafe-inline'; font-src 'self'; img-src 'self' data:; form-action 'self'");
        assert!(h.contains_key("referrer-policy"));
    }
}

#[tokio::test]
async fn erro_de_banco_mostra_so_id_de_correlacao() {
    // Cookie com assinatura boa obriga a consultar a sessão no banco, que está fora do ar.
    let r = chamar(&app(DB_FALSO), "GET", "/", None, Some(&cookie_valido()), None).await;
    assert_eq!(r.status, 500);
    assert!(r.corpo.contains("código"), "{}", r.corpo);
    for vazamento in ["127.0.0.1", "postgres", "refused", "conex"] {
        assert!(!r.corpo.contains(vazamento), "vazou {vazamento}: {}", r.corpo);
    }
    let r = chamar(&app(DB_FALSO), "POST", "/api/ingest", Some(TOKEN), None, Some((JSON, "{}"))).await;
    assert_eq!(r.status, 500);
    let v: serde_json::Value = serde_json::from_str(&r.corpo).unwrap();
    assert_eq!(v["erro"], "erro interno");
    assert!(v["id"].as_str().is_some_and(|i| i.len() == 8));
    assert!(!r.corpo.contains("127.0.0.1"));
}
