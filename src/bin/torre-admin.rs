//! Administração por linha de comando: `cargo run --bin torre-admin -- criar-org <slug> <nome> <email-dono>`.
//! Lê `DATABASE_URL`. Não há cadastro público: organização nova nasce aqui.

use tower_panel::{auth, dados, db::Db};

fn uso() -> ! {
    eprintln!("uso: torre-admin criar-org <slug> <nome> <email-dono>");
    std::process::exit(2);
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [cmd, slug, nome, email] = args.as_slice() else { uso() };
    if cmd != "criar-org" {
        uso();
    }
    let Ok(url) = std::env::var("DATABASE_URL") else {
        eprintln!("variável de ambiente DATABASE_URL ausente");
        std::process::exit(1);
    };
    let db = Db::new(&url);
    let mut cli = match db.client().await {
        Ok(c) => c,
        Err(m) => {
            eprintln!("erro: {m}");
            std::process::exit(1);
        }
    };
    match dados::criar_org(&mut cli, slug, nome, email, auth::hash_senha).await {
        Ok(r) => {
            println!("organização {slug} criada (id {})", r.org.0);
            match r.senha_inicial {
                Some(s) => println!("dono: {}\nsenha inicial (mostrada só agora): {s}", dados::normalizar_email(email)),
                None => println!("dono: {} (usuário já existia; a senha dele não mudou)", dados::normalizar_email(email)),
            }
        }
        Err(m) => {
            eprintln!("erro: {m}");
            std::process::exit(1);
        }
    }
}
