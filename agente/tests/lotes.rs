use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;

type Reqs = Arc<Mutex<Vec<(String, Option<String>, String)>>>;

fn subir(status: u16, resposta: &'static str) -> (u16, Reqs) {
    let srv = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let porta = srv.server_addr().to_ip().unwrap().port();
    let reqs: Reqs = Arc::default();
    let r2 = reqs.clone();
    thread::spawn(move || {
        for mut rq in srv.incoming_requests() {
            let mut corpo = String::new();
            rq.as_reader().read_to_string(&mut corpo).unwrap();
            let auth = rq.headers().iter().find(|h| h.field.equiv("Authorization")).map(|h| h.value.to_string());
            r2.lock().unwrap().push((rq.url().to_string(), auth, corpo));
            let _ = rq.respond(
                tiny_http::Response::from_string(resposta)
                    .with_status_code(status)
                    .with_header("Content-Type: application/json".parse::<tiny_http::Header>().unwrap()),
            );
        }
    });
    (porta, reqs)
}

fn rodar(porta: u16, args: &[&str], entrada: &str) -> (bool, String, String) {
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("lotes-{porta}"));
    std::fs::create_dir_all(&d).unwrap();
    let cfg = d.join("agent.toml");
    std::fs::write(&cfg, format!("url = \"http://127.0.0.1:{porta}\"\ntoken = \"segredo\"\n")).unwrap();
    let mut f = Command::new(env!("CARGO_BIN_EXE_tower-agent"))
        .arg("--config")
        .arg(&cfg)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = f.stdin.take().unwrap();
    let e = entrada.to_string();
    let t = thread::spawn(move || {
        let _ = stdin.write_all(e.as_bytes());
    });
    let o = f.wait_with_output().unwrap();
    t.join().unwrap();
    (o.status.success(), String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned())
}

#[test]
fn lote_envia_so_hash_em_blocos_de_5000() {
    let (porta, reqs) = subir(200, r#"{"esperado":12000,"novos":5000}"#);
    let ids: String = (0..12000).map(|i| format!("PED-{i}\n")).collect();
    let (ok, out, err) = rodar(porta, &["lote", "--fluxo", "pedidos", "--lote", "L100", "--janela", "7"], &ids);
    assert!(ok, "{err}");
    assert!(out.contains("12000 IDs enviados"), "{out}");
    let r = reqs.lock().unwrap();
    assert_eq!(r.len(), 3, "12000 IDs = 5000 + 5000 + 2000");
    for (url, auth, corpo) in r.iter() {
        assert_eq!(url, "/api/lotes");
        assert_eq!(auth.as_deref(), Some("Bearer segredo"));
        assert!(!corpo.contains("PED-"), "o ID cru não pode sair da máquina");
        let j: serde_json::Value = serde_json::from_str(corpo).unwrap();
        assert_eq!((j["fluxo"].as_str(), j["lote"].as_str(), j["janela_min"].as_u64()), (Some("pedidos"), Some("L100"), Some(7)));
        assert!(j["ids_hash"].as_array().unwrap().len() <= 5000);
    }
    // O primeiro hash é o sha256 de "pedidos:PED-0".
    let j: serde_json::Value = serde_json::from_str(&r[0].2).unwrap();
    assert_eq!(j["ids_hash"][0].as_str().unwrap().len(), 64);
}

#[test]
fn confirmar_usa_a_rota_de_confirmacoes_e_nao_manda_janela() {
    let (porta, reqs) = subir(200, r#"{"confirmados":2,"ja_confirmados":0,"ignorados":1,"esperado":3,"confirmado_total":2}"#);
    let (ok, out, err) = rodar(porta, &["confirmar", "--fluxo", "pedidos", "--lote", "L100"], "a\nb\n\nc\n");
    assert!(ok, "{err}");
    assert!(out.contains("1 fora do lote"), "{out}");
    let r = reqs.lock().unwrap();
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].0, "/api/confirmacoes");
    assert!(!r[0].2.contains("janela_min"));
}

#[test]
fn erros_do_painel_e_de_uso_saem_com_codigo_1() {
    let (porta, _) = subir(400, r#"{"erro":"ids_hash vazio"}"#);
    let (ok, _, err) = rodar(porta, &["lote", "--fluxo", "x", "--lote", "L"], "a\n");
    assert!(!ok && err.contains("400") && err.contains("ids_hash vazio"), "{err}");
    let (ok, _, err) = rodar(porta, &["lote", "--fluxo", "x"], "a\n");
    assert!(!ok && err.contains("--lote"), "{err}");
    let (ok, _, err) = rodar(porta, &["confirmar", "--fluxo", "x", "--lote", "L"], "\n\n");
    assert!(!ok && err.contains("nenhum ID"), "{err}");
}
