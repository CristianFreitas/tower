use chrono::{DateTime, Duration, FixedOffset, Local};
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use tower_agent::config::{Config, Fluxo, Tipo};
use tower_agent::parse::{self, Execucao};

fn agora() -> DateTime<FixedOffset> {
    Local::now().fixed_offset()
}

/// Copia as fixtures para um diretório próprio e ajusta mtimes (horas atrás).
fn montar(nome: &str, mtimes: &[(&str, u64)]) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(nome);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let fix = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    for e in std::fs::read_dir(fix).unwrap() {
        let e = e.unwrap();
        let dest = dir.join(e.file_name());
        std::fs::copy(e.path(), &dest).unwrap();
        let horas = mtimes
            .iter()
            .find(|(n, _)| e.file_name().to_string_lossy().contains(n))
            .map(|(_, h)| *h)
            .unwrap_or(1);
        let f = std::fs::File::options().write(true).open(&dest).unwrap();
        f.set_modified(SystemTime::now() - std::time::Duration::from_secs(horas * 3600)).unwrap();
    }
    dir
}

pub fn cfg_para(dir: &Path, slug: &str, glob: &str, tipo: Tipo) -> Config {
    Config {
        url: "http://x".into(),
        token: "t".into(),
        fluxos: vec![Fluxo {
            slug: slug.into(),
            nome: slug.into(),
            projeto: "p".into(),
            agenda: "* * * * *".into(),
            comando: "true".into(),
            log_glob: format!("{}/{glob}", dir.display()),
            tipo,
            limite_horas: None,
            descricao: None,
            canario: None,
        }],
    }
}

fn por_arquivo<'a>(v: &'a [Execucao], parte: &str) -> &'a Execucao {
    v.iter().find(|e| e.arquivo.contains(parte)).unwrap_or_else(|| panic!("sem {parte}"))
}

#[test]
fn classifica_cada_caso() {
    let dir = montar("parse1", &[("26-0900", 5), ("11-30-0900", 1), ("11-25-0900", 1)]);
    let cfg = cfg_para(&dir, "diario", "*-diario.log", Tipo::Marcadores);
    let v = parse::varrer(&cfg, agora()).execucoes;

    let s = por_arquivo(&v, "11-27-0900");
    assert_eq!((s.status.as_str(), s.codigo_saida), ("sucesso", Some(0)));
    assert_eq!(s.inicio, "2026-11-27T09:00:05-03:00");
    assert_eq!(s.fim.as_deref(), Some("2026-11-27T09:04:15-03:00"));
    assert!(s.log_final.contains("linha de trabalho"));
    assert_eq!(s.chave, parse::chave(&s.arquivo, &s.inicio));
    assert_eq!(s.chave.len(), 64);

    let f = por_arquivo(&v, "11-28-0900");
    assert_eq!((f.status.as_str(), f.codigo_saida), ("falha", Some(1)));

    let p = por_arquivo(&v, "11-29-0900");
    assert_eq!((p.status.as_str(), p.codigo_saida), ("pulada", None));

    let r = por_arquivo(&v, "11-30-0900");
    assert_eq!((r.status.as_str(), r.fim.clone()), ("rodando", None));

    let e = por_arquivo(&v, "11-26-0900");
    assert_eq!((e.status.as_str(), e.codigo_saida), ("falha", None));

    // sem marcador é ignorado
    assert!(v.iter().all(|x| !x.arquivo.contains("11-25-0900")));
    assert_eq!(v.len(), 5);
}

#[test]
fn estourado_respeita_limite_do_fluxo() {
    let dir = montar("parse2", &[("26-0900", 5)]);
    let mut cfg = cfg_para(&dir, "diario", "*-diario.log", Tipo::Marcadores);
    cfg.fluxos[0].limite_horas = Some(6);
    let v = parse::varrer(&cfg, agora()).execucoes;
    assert_eq!(por_arquivo(&v, "11-26-0900").status, "rodando");
}

#[test]
fn glob_nao_mistura_jobs() {
    let dir = montar("parse3", &[]);
    let cfg = cfg_para(&dir, "semanal", "*-semanal.log", Tipo::Marcadores);
    let v = parse::varrer(&cfg, agora()).execucoes;
    assert_eq!(v.len(), 1);
    assert!(v[0].arquivo.ends_with("-semanal.log"));
    assert_eq!(v[0].fluxo, "semanal");
}

#[test]
fn ignora_logs_com_mais_de_30_dias() {
    let dir = montar("parse4", &[("11-27-0900", 24 * 31)]);
    let cfg = cfg_para(&dir, "diario", "*-diario.log", Tipo::Marcadores);
    let v = parse::varrer(&cfg, agora()).execucoes;
    assert!(v.iter().all(|x| !x.arquivo.contains("11-27-0900")));
}

#[test]
fn batimento_usa_mtime_mais_recente() {
    let dir = montar("parse5", &[("11-30-0900", 2)]);
    let cfg = cfg_para(&dir, "atendente", "*-diario.log", Tipo::Batimento);
    let v = parse::varrer(&cfg, agora());
    assert!(v.execucoes.is_empty());
    assert_eq!(v.batimentos.len(), 1);
    let visto = DateTime::parse_from_rfc3339(&v.batimentos[0].visto_em).unwrap();
    // mais recente = 1 h atrás (os demais)
    assert!(agora() - visto < Duration::minutes(61));
}

#[test]
fn log_final_limita_linhas_e_bytes() {
    let muitas: String = (0..500).map(|i| format!("l{i}\n")).collect();
    let r = parse::log_final(muitas.as_bytes());
    assert_eq!(r.lines().count(), 200);
    assert!(r.starts_with("l300\n"));
    let grande = "é".repeat(100_000);
    let r = parse::log_final(grande.as_bytes());
    assert!(r.len() <= 64 * 1024);
    assert!(!r.contains('\u{FFFD}'));
    assert!(parse::log_final(&[0xff, b'a']).contains('a'));
}

#[test]
fn pausado_no_tower_vira_pulada() {
    let txt = b"== 2026-11-30T08:33:47-03:00 ig_lista pausado no Tower, nao rodou\n";
    let a = agora();
    let e = parse::classificar("canal-ig-lista", "/x/rotina-2026-11-30-0833-ig_lista.log", txt, a, a, Duration::hours(3))
        .expect("deve classificar");
    assert_eq!((e.status.as_str(), e.codigo_saida), ("pulada", None));
}

#[test]
fn le_custo_e_tokens_do_log_pela_ultima_ocorrencia() {
    let agora = agora();
    let log = "== 2026-12-20T09:00:00-03:00 inicio\nTOWER_CUSTO_USD=0.50\nTOWER_TOKENS=1000\nmeio\nTOWER_CUSTO_USD=1.25\n  TOWER_TOKENS=2500  \n== EXIT=0 2026-12-20T09:05:00-03:00\n";
    let e = parse::classificar("f", "/x/a.log", log.as_bytes(), agora, agora, Duration::hours(2)).expect("execução");
    assert_eq!((e.custo_usd, e.tokens), (Some(1.25), Some(2500)));
    // o JSON só leva os campos quando existem
    assert!(serde_json::to_string(&e).unwrap().contains("\"custo_usd\":1.25"));
    let sem = "== 2026-12-20T09:00:00-03:00 inicio\nTOWER_CUSTO_USD=abc\nTOWER_TOKENS=-3\n== EXIT=0 2026-12-20T09:05:00-03:00\n";
    let e = parse::classificar("f", "/x/b.log", sem.as_bytes(), agora, agora, Duration::hours(2)).expect("execução");
    assert_eq!((e.custo_usd, e.tokens), (None, None));
    assert!(!serde_json::to_string(&e).unwrap().contains("custo_usd"));
}
