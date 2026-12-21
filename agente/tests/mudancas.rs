use std::path::{Path, PathBuf};
use std::process::Command;
use tower_agent::config::{Config, Fluxo, Tipo};
use tower_agent::mudancas;

fn git(d: &Path, args: &[&str]) {
    let o = Command::new("git")
        .arg("-C")
        .arg(d)
        .args(["-c", "user.name=Fulana Secreta", "-c", "user.email=fulana@exemplo.com", "-c", "commit.gpgsign=false"])
        .args(args)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
}

fn repo(nome: &str) -> PathBuf {
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(nome);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("ops/logs")).unwrap();
    git(&d, &["init", "-q"]);
    std::fs::write(d.join("a.txt"), "a").unwrap();
    git(&d, &["add", "."]);
    let longa = "x".repeat(200);
    git(&d, &["commit", "-q", "-m", &format!("primeiro token=ghp_abcdefghijklmnopqrstuvwxyz0123 {longa}")]);
    std::fs::write(d.join("b.txt"), "b").unwrap();
    git(&d, &["add", "."]);
    git(&d, &["commit", "-q", "-m", "segundo"]);
    d
}

fn fluxo(comando: String, log_glob: String) -> Fluxo {
    Fluxo { slug: "f".into(), nome: "F".into(), descricao: None, projeto: "proj".into(), agenda: "* * * * *".into(), comando, log_glob, tipo: Tipo::Marcadores, limite_horas: None, canario: None }
}

#[test]
fn le_commits_sem_autor_nem_email_com_corte_e_redacao() {
    let d = repo("mud1");
    let ms = mudancas::ler("proj", &d);
    assert_eq!(ms.len(), 2);
    assert!(ms.iter().all(|m| m.sha.len() == 7));
    let json = serde_json::to_string(&ms).unwrap();
    assert!(!json.contains("Fulana") && !json.contains("exemplo.com") && !json.contains("author"), "{json}");
    let primeiro = ms.iter().find(|m| m.mensagem.starts_with("primeiro")).unwrap();
    assert!(primeiro.mensagem.chars().count() <= 120);
    assert!(!primeiro.mensagem.contains("ghp_abcdefgh"), "{}", primeiro.mensagem);
    assert_eq!(ms.iter().find(|m| m.mensagem == "segundo").unwrap().chave(), format!("mudanca:proj:{}", ms[0].sha));
}

#[test]
fn diretorio_vem_do_cd_do_comando_ou_sobe_do_log_glob() {
    let d = repo("mud2");
    let por_cd = fluxo(format!("cd {} && ./rodar.sh", d.display()), "/nada/*.log".into());
    assert_eq!(mudancas::diretorio(&por_cd), Some(d.clone()));
    let por_log = fluxo("./rodar.sh".into(), format!("{}/ops/logs/*-x.log", d.display()));
    assert_eq!(mudancas::diretorio(&por_log), Some(d.clone()));
    let cfg = Config { url: "http://127.0.0.1/".into(), token: "t".into(), fluxos: vec![por_cd, por_log] };
    assert_eq!(mudancas::coletar(&cfg).len(), 2, "mesmo repositório e projeto não duplica");
}
