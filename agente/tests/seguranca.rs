use tower_agent::redigir::redigir;
use tower_agent::sync::validar_url;

#[test]
fn url_https_e_localhost_passam() {
    for u in [
        "https://tower.exemplo.com",
        "HTTPS://tower.exemplo.com/",
        "http://localhost:8787",
        "http://localhost",
        "http://127.0.0.1:8787/",
        "http://[::1]:8787/x",
        "HTTP://LOCALHOST:1",
    ] {
        assert!(validar_url(u).is_ok(), "{u}");
    }
}

#[test]
fn url_http_fora_do_localhost_e_recusada() {
    for u in [
        "http://tower.exemplo.com",
        "http://10.0.0.5:8787",
        "http://localhost.exemplo.com",
        "http://127.0.0.1.exemplo.com/",
        "http://localhost@exemplo.com/",
        "http://exemplo.com/?x=localhost",
        "http://[::2]/",
        "ftp://localhost/",
        "localhost:8787",
        "http://",
        "",
    ] {
        assert!(validar_url(u).is_err(), "{u}");
    }
}

#[test]
fn redige_segredos_obvios() {
    let casos = [
        ("Authorization: Bearer abc.DEF-123_xyz", "abc.DEF-123_xyz"),
        ("curl -H \"authorization: Basic dXNlcjpwYXNz\" x", "dXNlcjpwYXNz"),
        ("login password=hunter2 ok", "hunter2"),
        ("PASSWORD: \"s3nh4 forte\"", "s3nh4"),
        ("senha=abc123&x=1", "abc123"),
        ("export GITHUB_TOKEN=ghp_abcdefghijklmnop1234", "ghp_abcdefghijklmnop1234"),
        ("{\"api_key\": \"k-12345\", \"a\": 1}", "k-12345"),
        ("AWS_SECRET_ACCESS_KEY=wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY", "wJalrXUtnFEMI"),
        ("chave AKIAIOSFODNN7EXAMPLE usada", "AKIAIOSFODNN7EXAMPLE"),
        ("usando sk-ant-api03-abcdefghijklmnopqrstu", "sk-ant-api03"),
        ("client_secret=zzz999", "zzz999"),
    ];
    for (entrada, segredo) in casos {
        let r = redigir(entrada);
        assert!(!r.contains(segredo), "{entrada} -> {r}");
        assert!(r.contains("[REDIGIDO]"), "{entrada} -> {r}");
    }
}

#[test]
fn nao_mexe_em_texto_comum_e_e_idempotente() {
    for t in [
        "== 2026-11-30T09:00:05-03:00 diario conta=/x",
        "tokens usados: 5 de 10",
        "password_file=/etc/x e token_count=3",
        "== EXIT=1 2026-11-30T09:01:00-03:00",
        "erro: não foi possível conectar ao banco áéí",
        "ask-me e task-force e sk-curto",
        "",
    ] {
        assert_eq!(redigir(t), t, "{t}");
    }
    let uma = redigir("password=hunter2 Bearer abcdef AKIAIOSFODNN7EXAMPLE");
    assert_eq!(redigir(&uma), uma);
    // Multibyte colado nas chaves não derruba o redator.
    let r = redigir("ção token=ééé senha: ñ AKIA€€€€€€€€€€€€€€€€€€€€");
    assert!(r.contains("ção"));
}
