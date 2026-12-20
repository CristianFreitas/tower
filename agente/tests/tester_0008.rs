//! Tester 0008: o hash do agente bate com `printf '%s' 'fluxo:id' | sha256sum` e o ID cru nunca sai.
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;

fn sha256sum(s: &str) -> String {
    let mut f = Command::new("sha256sum").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    f.stdin.take().unwrap().write_all(s.as_bytes()).unwrap();
    let o = f.wait_with_output().unwrap();
    String::from_utf8(o.stdout).unwrap().split_whitespace().next().unwrap().to_string()
}

#[test]
fn hash_do_agente_bate_com_sha256sum_e_id_cru_nao_sai() {
    let srv = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let porta = srv.server_addr().to_ip().unwrap().port();
    let corpos: Arc<Mutex<Vec<String>>> = Arc::default();
    let c2 = corpos.clone();
    thread::spawn(move || {
        for mut rq in srv.incoming_requests() {
            let mut b = String::new();
            rq.as_reader().read_to_string(&mut b).unwrap();
            c2.lock().unwrap().push(b);
            let _ = rq.respond(tiny_http::Response::from_string(r#"{"esperado":4,"novos":4}"#).with_header("Content-Type: application/json".parse::<tiny_http::Header>().unwrap()));
        }
    });
    let d = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("t8-{porta}"));
    std::fs::create_dir_all(&d).unwrap();
    let cfg = d.join("agent.toml");
    std::fs::write(&cfg, format!("url = \"http://127.0.0.1:{porta}\"\ntoken = \"s\"\n")).unwrap();
    let ids = ["PED-001", "ção ünï 9", "000123", "a:b:c"];
    let mut f = Command::new(env!("CARGO_BIN_EXE_tower-agent"))
        .arg("--config").arg(&cfg).args(["lote", "--fluxo", "pedidos-erp", "--lote", "L1"])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    f.stdin.take().unwrap().write_all((ids.join("\n") + "\n").as_bytes()).unwrap();
    let o = f.wait_with_output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let todos = corpos.lock().unwrap().join("");
    let j: serde_json::Value = serde_json::from_str(&corpos.lock().unwrap()[0]).unwrap();
    let enviados: Vec<String> = j["ids_hash"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
    let esperados: Vec<String> = ids.iter().map(|i| sha256sum(&format!("pedidos-erp:{i}"))).collect();
    assert_eq!(enviados, esperados);
    for i in ids {
        assert!(!todos.contains(i), "ID cru {i} saiu no corpo");
    }
    let saida = String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr);
    for i in ids {
        assert!(!saida.contains(i), "ID cru {i} na saída do agente");
    }
}
