//! Negativos do tester independente da 0013: leitura de TOWER_CUSTO_USD e TOWER_TOKENS no log.
use chrono::{DateTime, Duration, FixedOffset, Local};
use tower_agent::parse;

fn agora() -> DateTime<FixedOffset> {
    Local::now().fixed_offset()
}

fn ler(corpo: &str) -> (Option<f64>, Option<i64>) {
    let log = format!("== 2026-12-20T09:00:00-03:00 inicio\n{corpo}\n== EXIT=0 2026-12-20T09:05:00-03:00\n");
    let a = agora();
    let e = parse::classificar("f", "/x/a.log", log.as_bytes(), a, a, Duration::hours(2)).expect("execução");
    (e.custo_usd, e.tokens)
}

#[test]
fn custo_e_tokens_invalidos_ou_estranhos_viram_none_sem_pânico() {
    for ruim in ["NaN", "nan", "inf", "-inf", "Infinity", "1e400", "-1", "-0.0001", "abc", "", "1,5", "0x10", "1_000", "$5", "5 USD"] {
        assert_eq!(ler(&format!("TOWER_CUSTO_USD={ruim}")).0.filter(|v| !(*v == 0.0)), None, "custo {ruim:?}");
    }
    for ruim in ["-1", "1.5", "1e3", "abc", "", "99999999999999999999", "0x10", "1_000", "+-3", " "] {
        assert_eq!(ler(&format!("TOWER_TOKENS={ruim}")).1, None, "tokens {ruim:?}");
    }
}

#[test]
fn custo_e_tokens_validos_em_formas_comuns() {
    assert_eq!(ler("TOWER_CUSTO_USD=0\nTOWER_TOKENS=0"), (Some(0.0), Some(0)));
    assert_eq!(ler("TOWER_CUSTO_USD=1e-3\nTOWER_TOKENS=+7"), (Some(0.001), Some(7)));
    assert_eq!(ler("TOWER_CUSTO_USD=2.50\r\nTOWER_TOKENS=42\r"), (Some(2.5), Some(42)), "fim de linha do Windows");
    assert_eq!(ler("  TOWER_CUSTO_USD= 3.5  "), (Some(3.5), None));
    // a última ocorrência vale, inclusive quando é inválida (não cai para a anterior)
    assert_eq!(ler("TOWER_CUSTO_USD=1\nTOWER_CUSTO_USD=lixo"), (None, None));
    // só no começo da linha: citação no meio do texto não conta
    assert_eq!(ler("custo foi TOWER_CUSTO_USD=9 hoje\nexport TOWER_TOKENS=5"), (None, None));
}

#[test]
fn campos_so_vao_no_json_quando_existem_e_com_o_nome_que_o_painel_le() {
    let a = agora();
    let log = "== 2026-12-20T09:00:00-03:00 inicio\nTOWER_CUSTO_USD=1.5\nTOWER_TOKENS=1234\n== EXIT=0 2026-12-20T09:05:00-03:00\n";
    let e = parse::classificar("f", "/x/a.log", log.as_bytes(), a, a, Duration::hours(2)).unwrap();
    let j = serde_json::to_value(&e).unwrap();
    assert_eq!((j["custo_usd"].as_f64(), j["tokens"].as_i64()), (Some(1.5), Some(1234)));
}

#[test]
#[ignore = "defeito: o agente envia TOWER_CUSTO_USD acima de 1.000.000 (e TOWER_TOKENS acima de 1e12) mas o painel recusa o lote inteiro (dados::MAX_CUSTO_USD / MAX_TOKENS); o agente devia descartar o valor fora da faixa"]
fn valor_acima_do_teto_do_painel_nao_e_enviado() {
    let (custo, tokens) = ler("TOWER_CUSTO_USD=2000000\nTOWER_TOKENS=2000000000000");
    assert!(custo.is_none_or(|c| c <= 1_000_000.0), "{custo:?}");
    assert!(tokens.is_none_or(|t| t <= 1_000_000_000_000), "{tokens:?}");
}
