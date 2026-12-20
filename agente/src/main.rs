use chrono::Local;
use std::path::PathBuf;
use tower_agent::{config, lotes, parse, sync};

fn uso() -> ! {
    eprintln!("uso: tower-agent [--config ARQ] [--estado ARQ] sincronizar | pode-rodar <slug> | verificar |\n       lote --fluxo X --lote L [--janela MIN] < ids.txt | confirmar --fluxo X --lote L < ids.txt");
    std::process::exit(2)
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut cfg_path = config::config_padrao();
    let mut estado_path = config::estado_padrao();
    let mut resto = Vec::new();
    while !args.is_empty() {
        let a = args.remove(0);
        match a.as_str() {
            "--config" if !args.is_empty() => cfg_path = PathBuf::from(args.remove(0)),
            "--estado" if !args.is_empty() => estado_path = PathBuf::from(args.remove(0)),
            _ => resto.push(a),
        }
    }
    let Some(cmd) = resto.first().cloned() else { uso() };
    let cfg = config::carregar(&cfg_path);

    let code = match cmd.as_str() {
        "pode-rodar" => {
            let Some(slug) = resto.get(1) else { uso() };
            // falha aberta: config ilegível não barra a rotina
            match cfg {
                Ok(c) => sync::pode_rodar(&c, slug),
                Err(_) => 0,
            }
        }
        "lote" | "confirmar" => {
            let modo = if cmd == "lote" { lotes::Modo::Lote } else { lotes::Modo::Confirmar };
            let resultado = lotes::ler_opcoes(modo, &resto[1..]).and_then(|o| {
                let c = cfg.map_err(|e| e.to_string())?;
                let ids = lotes::ler_ids(std::io::stdin().lock())?;
                lotes::enviar(&c, modo, &o, &ids)
            });
            match resultado {
                Ok(msg) => {
                    println!("{msg}");
                    0
                }
                Err(e) => {
                    eprintln!("{e}");
                    1
                }
            }
        }
        "verificar" => match cfg {
            Ok(c) => {
                let v = parse::varrer(&c, Local::now().fixed_offset());
                println!("{}", serde_json::to_string_pretty(&sync::carga(&c, &v)).unwrap());
                eprintln!("contagem por status: {:?}; batimentos: {}", parse::contagem(&v), v.batimentos.len());
                0
            }
            Err(e) => {
                eprintln!("{e}");
                1
            }
        },
        "sincronizar" => match cfg {
            Ok(c) => match sync::travar(&estado_path) {
                Ok(Some(_trava)) => match sync::sincronizar(&c, &estado_path) {
                    Ok(msg) => {
                        println!("{msg}");
                        0
                    }
                    Err(e) => {
                        eprintln!("{e}");
                        1
                    }
                },
                Ok(None) => {
                    eprintln!("outro sincronizar em curso");
                    0
                }
                Err(e) => {
                    eprintln!("{e}");
                    1
                }
            },
            Err(e) => {
                eprintln!("{e}");
                1
            }
        },
        _ => uso(),
    };
    std::process::exit(code);
}
