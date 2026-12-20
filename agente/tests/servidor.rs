use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

#[derive(Debug, Clone)]
struct Req {
    metodo: String,
    caminho: String,
    auth: Option<String>,
    corpo: String,
}

struct Falso {
    porta: u16,
    reqs: Arc<Mutex<Vec<Req>>>,
}

fn subir(estado_json: String) -> Falso {
    subir_com(estado_json, Arc::new(AtomicBool::new(false)))
}

/// `falha_confirmar` ligado: as confirmações de comando respondem 500.
fn subir_com(estado_json: String, falha_confirmar: Arc<AtomicBool>) -> Falso {
    let srv = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let porta = srv.server_addr().to_ip().unwrap().port();
    let reqs = Arc::new(Mutex::new(Vec::new()));
    let r2 = reqs.clone();
    thread::spawn(move || {
        for mut rq in srv.incoming_requests() {
            let mut corpo = String::new();
            rq.as_reader().read_to_string(&mut corpo).unwrap();
            let auth = rq
                .headers()
                .iter()
                .find(|h| h.field.equiv("Authorization"))
                .map(|h| h.value.to_string());
            let caminho = rq.url().to_string();
            r2.lock().unwrap().push(Req { metodo: rq.method().to_string(), caminho: caminho.clone(), auth, corpo });
            let resp = if caminho == "/api/agente/estado" {
                estado_json.clone()
            } else {
                r#"{"fluxos":0,"execucoes":0,"batimentos":0,"id":1}"#.to_string()
            };
            if caminho.contains("/confirmar") && falha_confirmar.load(Ordering::SeqCst) {
                let _ = rq.respond(tiny_http::Response::from_string("{}").with_status_code(500));
                continue;
            }
            let _ = rq.respond(tiny_http::Response::from_string(resp).with_header(
                "Content-Type: application/json".parse::<tiny_http::Header>().unwrap(),
            ));
        }
    });
    Falso { porta, reqs }
}

fn dir(nome: &str) -> PathBuf {
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(nome);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn escrever_cfg(d: &Path, porta: u16, marca: &Path) -> PathBuf {
    let fix = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let toml = format!(
        r#"url = "http://127.0.0.1:{porta}/"
token = "segredo"
[[fluxo]]
slug = "diario"
nome = "Diario"
descricao = "Faz o diario do dia."
canario = "  enviados: [1-9]  "
projeto = "p"
agenda = "0 9 * * *"
comando = "touch {marca}"
log_glob = "{fix}/*-diario.log"
tipo = "marcadores"
[[fluxo]]
slug = "outro"
nome = "Outro"
projeto = "p"
agenda = "0 9 * * *"
comando = "touch {marca}.outro"
log_glob = "{fix}/nada-*.log"
tipo = "batimento"
"#,
        marca = marca.display(),
        fix = fix.display()
    );
    let p = d.join("agent.toml");
    std::fs::write(&p, toml).unwrap();
    p
}

fn bin(args: &[&str], cfg: &Path, estado: &Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_tower-agent"))
        .arg("--config")
        .arg(cfg)
        .arg("--estado")
        .arg(estado)
        .args(args)
        .output()
        .unwrap()
}

fn esperar(p: &Path) -> bool {
    for _ in 0..50 {
        if p.exists() {
            return true;
        }
        thread::sleep(std::time::Duration::from_millis(100));
    }
    false
}

#[test]
fn sincroniza_envia_bearer_executa_e_confirma() {
    let d = dir("srv1");
    let marca = d.join("rodou");
    let f = subir(r#"{"pausados":[],"comandos":[{"id":12,"fluxo":"diario","acao":"rodar_agora","criado_em":"x"}]}"#.into());
    let cfg = escrever_cfg(&d, f.porta, &marca);
    let estado = d.join("enviados.json");
    let o = bin(&["sincronizar"], &cfg, &estado);
    assert_eq!(o.status.code(), Some(0), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(esperar(&marca), "comando não executou");

    let rs = f.reqs.lock().unwrap().clone();
    let ing = rs.iter().find(|r| r.caminho == "/api/ingest").unwrap();
    assert_eq!(ing.metodo, "POST");
    assert_eq!(ing.auth.as_deref(), Some("Bearer segredo"));
    let j: serde_json::Value = serde_json::from_str(&ing.corpo).unwrap();
    assert_eq!(j["fluxos"].as_array().unwrap().len(), 2);
    assert_eq!(j["fluxos"][0]["descricao"], "Faz o diario do dia.");
    assert!(j["fluxos"][1].get("descricao").is_none(), "sem descricao no toml, nao envia o campo");
    assert_eq!(j["fluxos"][0]["canario"], "enviados: [1-9]", "canario vai sem espacos nas pontas");
    assert!(j["fluxos"][1].get("canario").is_none(), "sem canario no toml, nao envia o campo");
    assert!(j["execucoes"].as_array().unwrap().len() >= 4);
    let conf = rs.iter().find(|r| r.caminho == "/api/agente/comandos/12/confirmar").unwrap();
    assert_eq!(conf.auth.as_deref(), Some("Bearer segredo"));
    let c: serde_json::Value = serde_json::from_str(&conf.corpo).unwrap();
    assert_eq!(c["ok"], true);
    assert!(c["detalhe"].as_str().unwrap().starts_with("pid "));
}

#[test]
fn estado_nao_reenvia_o_que_nao_mudou() {
    let d = dir("srv2");
    let f = subir(r#"{"pausados":[],"comandos":[]}"#.into());
    let cfg = escrever_cfg(&d, f.porta, &d.join("m"));
    let estado = d.join("enviados.json");
    assert_eq!(bin(&["sincronizar"], &cfg, &estado).status.code(), Some(0));
    assert_eq!(bin(&["sincronizar"], &cfg, &estado).status.code(), Some(0));
    let rs = f.reqs.lock().unwrap().clone();
    let todos: Vec<_> = rs.iter().filter(|r| r.caminho == "/api/ingest").collect();
    let mud = |r: &Req| serde_json::from_str::<serde_json::Value>(&r.corpo).unwrap()["mudancas"].as_array().map_or(0, |a| a.len());
    // commits vão em POST próprio (fluxos vazios) e só uma vez: o 2º sincronizar não os reenvia
    let (so_mud, ings): (Vec<_>, Vec<_>) = todos.into_iter().partition(|r| mud(r) > 0);
    assert!(so_mud.len() <= 1, "mudancas reenviadas");
    assert_eq!(ings.len(), 2);
    let n = |r: &Req| serde_json::from_str::<serde_json::Value>(&r.corpo).unwrap()["execucoes"].as_array().unwrap().len();
    assert!(n(ings[0]) >= 4);
    assert_eq!(n(ings[1]), 0);
}

#[test]
fn pausado_nao_executa_e_confirma_falso() {
    let d = dir("srv3");
    let marca = d.join("rodou");
    let f = subir(r#"{"pausados":["diario"],"comandos":[{"id":7,"fluxo":"diario","acao":"rodar_agora","criado_em":"x"}]}"#.into());
    let cfg = escrever_cfg(&d, f.porta, &marca);
    let o = bin(&["sincronizar"], &cfg, &d.join("e.json"));
    assert_eq!(o.status.code(), Some(0));
    thread::sleep(std::time::Duration::from_millis(500));
    assert!(!marca.exists());
    let rs = f.reqs.lock().unwrap().clone();
    let conf = rs.iter().find(|r| r.caminho == "/api/agente/comandos/7/confirmar").unwrap();
    let c: serde_json::Value = serde_json::from_str(&conf.corpo).unwrap();
    assert_eq!(c["ok"], false);
    assert_eq!(c["detalhe"], "pausado");
}

#[test]
fn pode_rodar_3_pausado_0_livre_e_0_com_servidor_fora() {
    let d = dir("srv4");
    let f = subir(r#"{"pausados":["diario"],"comandos":[]}"#.into());
    let cfg = escrever_cfg(&d, f.porta, &d.join("m"));
    let e = d.join("e.json");
    assert_eq!(bin(&["pode-rodar", "diario"], &cfg, &e).status.code(), Some(3));
    assert_eq!(bin(&["pode-rodar", "outro"], &cfg, &e).status.code(), Some(0));
    // servidor fora do ar: porta livre
    let livre = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let cfg2 = escrever_cfg(&d, livre, &d.join("m"));
    assert_eq!(bin(&["pode-rodar", "diario"], &cfg2, &e).status.code(), Some(0));
    // config inexistente também libera
    let o = Command::new(env!("CARGO_BIN_EXE_tower-agent")).args(["--config", "/nao/existe", "pode-rodar", "x"]).output().unwrap();
    assert_eq!(o.status.code(), Some(0));
}

#[test]
fn sincronizar_com_servidor_fora_sai_1_sem_gravar_estado() {
    let d = dir("srv5");
    let livre = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let cfg = escrever_cfg(&d, livre, &d.join("m"));
    let e = d.join("e.json");
    assert_eq!(bin(&["sincronizar"], &cfg, &e).status.code(), Some(1));
    assert!(!e.exists());
}

#[test]
fn verificar_nao_usa_rede() {
    let d = dir("srv6");
    let livre = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let cfg = escrever_cfg(&d, livre, &d.join("m"));
    let o = bin(&["verificar"], &cfg, &d.join("e.json"));
    assert_eq!(o.status.code(), Some(0));
    let j: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert!(j["execucoes"].is_array());
}

#[test]
fn confirmacao_que_falha_nao_repete_o_comando() {
    let d = dir("srv7");
    let marca = d.join("rodou");
    let falha = Arc::new(AtomicBool::new(true));
    let f = subir_com(
        r#"{"pausados":[],"comandos":[{"id":31,"fluxo":"diario","acao":"rodar_agora","criado_em":"x","expira_em":"y"}]}"#.into(),
        falha.clone(),
    );
    let cfg = escrever_cfg(&d, f.porta, &marca);
    let estado = d.join("enviados.json");
    // Ciclo 1: executa, a confirmação cai (500) e o sincronizar sai com erro.
    assert_eq!(bin(&["sincronizar"], &cfg, &estado).status.code(), Some(1));
    assert!(esperar(&marca), "o primeiro ciclo deveria executar");
    let disparados = std::fs::read_to_string(d.join("comandos-disparados.json")).expect("arquivo de disparados");
    assert_eq!(serde_json::from_str::<Vec<i64>>(&disparados).unwrap(), vec![31]);
    // Ciclo 2: o servidor ainda entrega o comando; o agente só reconfirma, sem executar de novo.
    std::fs::remove_file(&marca).unwrap();
    falha.store(false, Ordering::SeqCst);
    assert_eq!(bin(&["sincronizar"], &cfg, &estado).status.code(), Some(0));
    thread::sleep(std::time::Duration::from_millis(600));
    assert!(!marca.exists(), "o comando foi executado duas vezes");
    let rs = f.reqs.lock().unwrap().clone();
    let confs: Vec<_> = rs.iter().filter(|r| r.caminho == "/api/agente/comandos/31/confirmar").collect();
    assert_eq!(confs.len(), 2);
    let ultima: serde_json::Value = serde_json::from_str(&confs[1].corpo).unwrap();
    assert_eq!(ultima["ok"], true);
}

#[test]
fn url_http_fora_do_localhost_e_recusada_sem_abrir_conexao() {
    let d = dir("srv8");
    let f = subir(r#"{"pausados":[],"comandos":[]}"#.into());
    let cfg = escrever_cfg(&d, f.porta, &d.join("m"));
    let txt = std::fs::read_to_string(&cfg).unwrap().replace(&format!("http://127.0.0.1:{}/", f.porta), "http://tower.exemplo.com/");
    std::fs::write(&cfg, txt).unwrap();
    let o = bin(&["sincronizar"], &cfg, &d.join("e.json"));
    assert_eq!(o.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&o.stderr).contains("http recusada"), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(f.reqs.lock().unwrap().is_empty());
    assert!(!d.join("e.json").exists());
}

#[test]
fn segredos_do_log_nao_saem_na_carga() {
    let d = dir("srv9");
    let logs = d.join("logs");
    std::fs::create_dir_all(&logs).unwrap();
    std::fs::write(
        logs.join("2026-11-30-0900-diario.log"),
        "== 2026-11-30T09:00:05-03:00 diario conta=/x\ncurl -H 'Authorization: Bearer abc123SEGREDO' password=hunter2\nAWS_KEY=AKIAABCDEFGHIJKLMNOP\n== EXIT=0 2026-11-30T09:04:15-03:00\n",
    )
    .unwrap();
    let f = subir(r#"{"pausados":[],"comandos":[]}"#.into());
    let cfg = d.join("agent.toml");
    std::fs::write(
        &cfg,
        format!(
            "url = \"http://127.0.0.1:{}/\"\ntoken = \"segredo\"\n[[fluxo]]\nslug = \"diario\"\nnome = \"D\"\nprojeto = \"p\"\nagenda = \"0 9 * * *\"\ncomando = \"true\"\nlog_glob = \"{}/*-diario.log\"\ntipo = \"marcadores\"\n",
            f.porta,
            logs.display()
        ),
    )
    .unwrap();
    assert_eq!(bin(&["sincronizar"], &cfg, &d.join("e.json")).status.code(), Some(0));
    let rs = f.reqs.lock().unwrap().clone();
    let ing = rs.iter().find(|r| r.caminho == "/api/ingest").unwrap();
    for segredo in ["abc123SEGREDO", "hunter2", "AKIAABCDEFGHIJKLMNOP"] {
        assert!(!ing.corpo.contains(segredo), "vazou {segredo}");
    }
    assert!(ing.corpo.contains("[REDIGIDO]"));
    assert!(ing.corpo.contains("EXIT=0"));
}
