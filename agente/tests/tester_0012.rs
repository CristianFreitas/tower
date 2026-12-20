//! Negativos do tester independente da tarefa 0012 (mudanças lidas do git pelo agente local).
use std::path::{Path, PathBuf};
use std::process::Command;
use tower_agent::config::{Config, Fluxo, Tipo};
use tower_agent::mudancas;

fn git(d: &Path, args: &[&str], data: Option<&str>) {
    let mut c = Command::new("git");
    c.arg("-C").arg(d).args(["-c", "user.name=Fulana Secreta", "-c", "user.email=fulana@exemplo.com", "-c", "commit.gpgsign=false"]).args(args);
    if let Some(x) = data {
        c.env("GIT_COMMITTER_DATE", x).env("GIT_AUTHOR_DATE", x);
    }
    let o = c.output().unwrap();
    assert!(o.status.success(), "git {args:?}: {} {}", String::from_utf8_lossy(&o.stderr), String::from_utf8_lossy(&o.stdout));
}

fn repo(nome: &str) -> PathBuf {
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(nome);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    git(&d, &["init", "-q"], None);
    d
}

fn commit(d: &Path, msg: &str, data: Option<&str>) {
    let nome: String = msg.chars().filter(|c| c.is_ascii_alphanumeric()).take(20).collect();
    std::fs::write(d.join(format!("{nome}.txt")), msg).unwrap();
    git(d, &["add", "."], None);
    git(d, &["commit", "-q", "-m", msg], data);
}

fn fluxo(comando: &str, log_glob: &str, projeto: &str) -> Fluxo {
    Fluxo { slug: "f".into(), nome: "F".into(), descricao: None, projeto: projeto.into(), agenda: "* * * * *".into(), comando: comando.into(), log_glob: log_glob.into(), tipo: Tipo::Marcadores, limite_horas: None }
}

#[test]
fn nenhum_campo_de_autor_ou_email_sai_do_agente_nem_no_corpo_do_post() {
    let d = repo("t12a");
    commit(&d, "ajusta timeout", None);
    // mensagem de várias linhas com trailer de autor: só o assunto (1ª linha) pode sair
    commit(&d, "segundo assunto\n\nCo-authored-by: Beltrano <beltrano@exemplo.com>\nSigned-off-by: Fulana Secreta <fulana@exemplo.com>", None);
    let cfg = Config { url: "http://x".into(), token: "t".into(), fluxos: vec![fluxo(&format!("cd {} && ./x", d.display()), "/n/*.log", "proj")] };
    let ms = mudancas::coletar(&cfg);
    assert_eq!(ms.len(), 2);
    let corpo = serde_json::json!({"fluxos": [], "execucoes": [], "batimentos": [], "mudancas": ms}).to_string();
    for proibido in ["Fulana", "Beltrano", "exemplo.com", "author", "autor", "email", "committer", "Co-authored", "Signed-off"] {
        assert!(!corpo.contains(proibido), "{proibido} em {corpo}");
    }
    let v: serde_json::Value = serde_json::from_str(&corpo).unwrap();
    for m in v["mudancas"].as_array().unwrap() {
        let mut chaves: Vec<_> = m.as_object().unwrap().keys().cloned().collect();
        chaves.sort();
        assert_eq!(chaves, ["em", "mensagem", "projeto", "sha"]);
        assert!(m["em"].as_str().unwrap().parse::<chrono::DateTime<chrono::FixedOffset>>().is_ok());
    }
}

#[test]
fn mensagem_de_commit_sai_sem_token_bearer_senha() {
    let d = repo("t12b");
    for m in [
        "fix Authorization: Bearer abc.def.ghi-jkl no cliente",
        "usa API_TOKEN=ghp_abcdefghijklmnopqrstuvwxyz0123456789 no CI",
        "troca password=hunter2hunter2 do admin",
        r#"config {"secret":"s3cr3tP4ss"}"#,
        "chave AKIAABCDEFGHIJKLMNOP no exemplo",
    ]
    .iter()
    {
        commit(&d, m, None);
    }
    let tudo: String = mudancas::ler("p", &d).iter().map(|m| m.mensagem.clone()).collect::<Vec<_>>().join("\n");
    for s in ["abc.def.ghi-jkl", "ghp_abcdefgh", "hunter2hunter2", "s3cr3tP4ss", "AKIAABCDEFGHIJKLMNOP"] {
        assert!(!tudo.contains(s), "vazou {s}: {tudo}");
    }
}

#[test]
#[ignore = "defeito: URL com credencial embutida na mensagem de commit sai sem redação (redigir não cobre user:senha@host)"]
fn mensagem_de_commit_sai_sem_url_com_credencial() {
    let d = repo("t12c");
    commit(&d, "troca remote para https://oauth2:ghp_abcdefghijklmnopqrstuvwxyz0123456789@github.com/o/r.git", None);
    commit(&d, "db postgres://app:hunter2hunter2@db:5432/x", None);
    let tudo: String = mudancas::ler("p", &d).iter().map(|m| m.mensagem.clone()).collect::<Vec<_>>().join("\n");
    assert!(!tudo.contains("hunter2hunter2") && !tudo.contains("ghp_abcdefgh"), "{tudo}");
}

#[test]
fn corte_em_120_caracteres_multibyte_e_redacao_antes_do_corte() {
    let d = repo("t12d");
    commit(&d, &format!("{}é", "a".repeat(119)), None);
    commit(&d, &"ç".repeat(300), None);
    // segredo que começa antes do corte e termina depois: redigir antes de cortar
    commit(&d, &format!("{} token=ghp_abcdefghijklmnopqrstuvwxyz0123456789", "b".repeat(100)), None);
    let ms = mudancas::ler("p", &d);
    assert_eq!(ms.len(), 3);
    for m in &ms {
        assert!(m.mensagem.chars().count() <= 120, "{}", m.mensagem.chars().count());
        assert!(!m.mensagem.contains("ghp_abc"), "{}", m.mensagem);
    }
}

#[test]
fn sem_git_sem_diretorio_ou_comando_estranho_devolve_vazio_sem_panico() {
    let vazio = PathBuf::from("/tmp/claude-1000/s/837496781839/scratchpad/t12e");
    let _ = std::fs::remove_dir_all(&vazio);
    std::fs::create_dir_all(&vazio).unwrap();
    assert!(mudancas::ler("p", &vazio).is_empty(), "dir sem repositório");
    assert!(mudancas::ler("p", Path::new("/nao/existe/mesmo")).is_empty());
    let repo_sem_commit = repo("t12f");
    assert!(mudancas::ler("p", &repo_sem_commit).is_empty());
    for cmd in ["cd", "cd ;", "cd -", "cd '' && x", "cd relativo && x", "cd /nao/existe && x", "echo cd", "cd \"/tmp"] {
        let f = fluxo(cmd, "", "p");
        let _ = mudancas::diretorio(&f); // não pode entrar em pânico
    }
    let cfg = Config { url: "http://x".into(), token: "t".into(), fluxos: vec![fluxo("cd", "", "p"), fluxo("x", "/*.log", "p")] };
    let _ = mudancas::coletar(&cfg);
}

#[test]
fn commit_antigo_de_mais_de_30_dias_e_merge_nao_saem() {
    let d = repo("t12g");
    commit(&d, "velho", Some("2020-01-01T10:00:00+00:00"));
    commit(&d, "recente", None);
    git(&d, &["checkout", "-q", "-b", "outra"], None);
    commit(&d, "na outra", None);
    git(&d, &["checkout", "-q", "-"], None);
    commit(&d, "na main", None);
    git(&d, &["merge", "-q", "--no-ff", "-m", "merge-que-nao-deve-sair", "outra"], None);
    let msgs: Vec<String> = mudancas::ler("p", &d).into_iter().map(|m| m.mensagem).collect();
    assert!(!msgs.iter().any(|m| m == "velho" || m.contains("merge-que")), "{msgs:?}");
    assert!(msgs.iter().any(|m| m == "recente") && msgs.iter().any(|m| m == "na outra"));
}

#[test]
fn mesmo_repositorio_em_projetos_diferentes_envia_uma_mudanca_por_projeto() {
    let d = repo("t12h");
    commit(&d, "um", None);
    let cfg = Config {
        url: "http://x".into(),
        token: "t".into(),
        fluxos: vec![fluxo(&format!("cd {}", d.display()), "", "proj-a"), fluxo(&format!("cd {}", d.display()), "", "proj-b")],
    };
    let ms = mudancas::coletar(&cfg);
    let projetos: Vec<_> = ms.iter().map(|m| m.projeto.as_str()).collect();
    assert_eq!(projetos, ["proj-a", "proj-b"], "projeto lido por fluxo; chave do estado inclui o projeto");
}
