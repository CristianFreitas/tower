//! Agenda cron em America/Sao_Paulo: próxima execução e atraso.

use chrono::{DateTime, Duration, Utc};
use chrono_tz::America::Sao_Paulo;
use croner::Cron;
use std::str::FromStr;

pub const TOLERANCIA_MIN: i64 = 30;

fn parse(agenda: &str) -> Option<Cron> {
    Cron::from_str(agenda.trim()).ok()
}

/// Próxima ocorrência esperada depois de `agora`.
pub fn proxima(agenda: &str, agora: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let c = parse(agenda)?;
    let r = agora.with_timezone(&Sao_Paulo);
    c.find_next_occurrence(&r, false).ok().map(|d| d.with_timezone(&Utc))
}

/// Última ocorrência esperada até `agora` (inclusive).
pub fn anterior(agenda: &str, agora: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let c = parse(agenda)?;
    let r = agora.with_timezone(&Sao_Paulo);
    c.find_previous_occurrence(&r, true).ok().map(|d| d.with_timezone(&Utc))
}

/// Atrasado: sem execução nem batimento desde a última ocorrência esperada,
/// passada a tolerância de 30 min. Fluxo criado depois da ocorrência esperada não conta como
/// atrasado (a referência é o mais recente entre atividade e criação). Pausado nunca fica
/// atrasado; agenda inválida também não.
pub fn atrasado(
    agenda: &str,
    ultima_atividade: Option<DateTime<Utc>>,
    criado_em: DateTime<Utc>,
    pausado: bool,
    agora: DateTime<Utc>,
) -> bool {
    if pausado {
        return false;
    }
    let Some(esperada) = anterior(agenda, agora) else {
        return false;
    };
    if agora < esperada + Duration::minutes(TOLERANCIA_MIN) {
        return false;
    }
    ultima_atividade.map_or(criado_em, |a| a.max(criado_em)) < esperada
}

// ---------- agenda em português ----------

/// Expande um campo cron simples (`*`, `n`, `a-b`, `a-b/n`, `*/n`, listas) em valores dentro de [min, max].
fn expandir(campo: &str, min: u32, max: u32) -> Option<Vec<u32>> {
    let mut v = Vec::new();
    for parte in campo.split(',') {
        let (base, passo) = match parte.split_once('/') {
            Some((b, p)) => (b, p.parse::<u32>().ok().filter(|p| *p > 0)?),
            None => (parte, 1),
        };
        let (a, b) = if base == "*" {
            (min, max)
        } else if let Some((a, b)) = base.split_once('-') {
            (a.parse().ok()?, b.parse().ok()?)
        } else {
            let n: u32 = base.parse().ok()?;
            (n, if parte.contains('/') { max } else { n })
        };
        if a < min || b > max || a > b {
            return None;
        }
        v.extend((a..=b).step_by(passo as usize));
    }
    v.sort_unstable();
    v.dedup();
    (!v.is_empty()).then_some(v)
}

fn hm(h: u32, m: u32) -> String {
    if m == 0 { format!("{h}h") } else { format!("{h}h{m:02}") }
}

fn juntar_e(itens: &[String]) -> String {
    match itens {
        [] => String::new(),
        [a] => a.clone(),
        [ini @ .., fim] => format!("{} e {fim}", ini.join(", ")),
    }
}

fn minusculo(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|p| p.to_lowercase().chain(c).collect()).unwrap_or_default()
}

const PLURAL: [&str; 7] = ["Domingos", "Segundas", "Terças", "Quartas", "Quintas", "Sextas", "Sábados"];
const SINGULAR: [&str; 7] = ["domingo", "segunda", "terça", "quarta", "quinta", "sexta", "sábado"];

/// Frase dos dias da semana; `None` = campo não reconhecido. Vazia = todo dia.
fn dias_semana(campo: &str) -> Option<String> {
    if campo == "*" {
        return Some(String::new());
    }
    let mut v = expandir(campo, 0, 7)?;
    for d in v.iter_mut() {
        *d %= 7;
    }
    v.sort_unstable();
    v.dedup();
    Some(match v.as_slice() {
        [1, 2, 3, 4, 5] => "Dias úteis".into(),
        [0, 6] => "Fins de semana".into(),
        [d] => PLURAL[*d as usize].into(),
        [a, .., b] if v.len() > 2 && v.windows(2).all(|w| w[1] == w[0] + 1) => {
            format!("De {} a {}", SINGULAR[*a as usize], SINGULAR[*b as usize])
        }
        _ => {
            let nomes: Vec<String> = v.iter().map(|d| minusculo(PLURAL[*d as usize])).collect();
            let mut f = juntar_e(&nomes);
            f.replace_range(0..f.chars().next().map_or(0, char::len_utf8), &f.chars().next().unwrap().to_uppercase().to_string());
            f
        }
    })
}

/// Traduz o cron para português nos padrões usados; o que não reconhece volta como veio.
pub fn descrever(agenda: &str) -> String {
    traduzir(agenda.trim()).unwrap_or_else(|| agenda.trim().to_string())
}

fn traduzir(a: &str) -> Option<String> {
    let c: Vec<&str> = a.split_whitespace().collect();
    let [min, hora, dom, mes, dow] = c[..] else { return None };
    if dom != "*" || mes != "*" {
        return None;
    }
    let dia = dias_semana(dow)?;
    let todo_dia = dia.is_empty();
    // Complemento para frases que não começam pelo dia ("..., dias úteis").
    let sufixo = if todo_dia { String::new() } else { format!(", {}", minusculo(&dia)) };

    // Minutos em passo: "A cada n min".
    if let Some(n) = min.strip_prefix("*/") {
        if hora != "*" {
            return None;
        }
        let n: u32 = n.parse().ok().filter(|n| (1..60).contains(n))?;
        return Some(format!("A cada {n} min{sufixo}"));
    }
    if min == "*" {
        return (hora == "*").then(|| format!("A cada minuto{sufixo}"));
    }
    let m = expandir(min, 0, 59).filter(|v| v.len() == 1)?[0];
    let horas = expandir(hora, 0, 23)?;
    let inicio = *horas.first()?;
    let fim = *horas.last()?;
    let passo = if horas.len() > 1 { horas[1] - horas[0] } else { 1 };
    let pa = horas.windows(2).all(|w| w[1] - w[0] == passo);
    if hora == "*" {
        let base = if m == 0 { "A cada hora".to_string() } else { format!("A cada hora, no minuto {m}") };
        return Some(format!("{base}{sufixo}"));
    }
    if hora.contains('/') || (hora.contains('-') && !hora.contains(',')) {
        if !pa {
            return None;
        }
        let ritmo = if passo == 1 { "A cada hora".to_string() } else { format!("De {passo} em {passo} h") };
        let faixa = if hora.starts_with("*/") { String::new() } else { format!(", das {} às {}", hm(inicio, m), hm(fim, m)) };
        let extra = if m != 0 && hora.starts_with("*/") { format!(", no minuto {m}") } else { String::new() };
        return Some(format!("{ritmo}{faixa}{extra}{sufixo}"));
    }
    // Horários fixos.
    let tempos: Vec<String> = horas.iter().map(|h| hm(*h, m)).collect();
    if tempos.len() == 1 {
        return Some(format!("{} às {}", if todo_dia { "Todo dia" } else { &dia }, tempos[0]));
    }
    let lista = if tempos.len() >= 4 && pa {
        format!("{}, {}, ... {}", tempos[0], tempos[1], tempos[tempos.len() - 1])
    } else {
        juntar_e(&tempos)
    };
    Some(if todo_dia { lista } else { format!("{dia}: {lista}") })
}

#[cfg(test)]
mod testes {
    use super::*;
    use chrono::TimeZone;

    // 09:00 em São Paulo (UTC-3) = 12:00 UTC.
    fn utc(d: u32, h: u32, m: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 11, d, h, m, 0).unwrap()
    }

    #[test]
    fn proxima_usa_fuso_de_sao_paulo() {
        assert_eq!(proxima("0 9 * * *", utc(30, 11, 0)), Some(utc(30, 12, 0)));
        assert_eq!(proxima("0 9 * * *", utc(30, 13, 0)), Some(Utc.with_ymd_and_hms(2026, 12, 1, 12, 0, 0).unwrap()));
    }

    #[test]
    fn dentro_da_tolerancia_nao_atrasa() {
        assert!(!atrasado("0 9 * * *", None, utc(1, 0, 0), false, utc(30, 12, 29)));
    }

    #[test]
    fn sem_atividade_apos_tolerancia_atrasa() {
        assert!(atrasado("0 9 * * *", None, utc(1, 0, 0), false, utc(30, 12, 31)));
        assert!(atrasado("0 9 * * *", Some(utc(29, 12, 0)), utc(1, 0, 0), false, utc(30, 12, 31)));
    }

    #[test]
    fn execucao_ou_batimento_desde_a_ocorrencia_evita_atraso() {
        assert!(!atrasado("0 9 * * *", Some(utc(30, 12, 5)), utc(1, 0, 0), false, utc(30, 14, 0)));
    }

    #[test]
    fn criado_depois_da_ocorrencia_nao_atrasa() {
        // Criado às 09:10 (12:10 UTC), depois da ocorrência das 09:00; agora 10:00 sem atividade.
        assert!(!atrasado("0 9 * * *", None, utc(30, 12, 10), false, utc(30, 13, 0)));
        // Mas na ocorrência seguinte (dia 1) passa a atrasar.
        assert!(atrasado("0 9 * * *", None, utc(30, 12, 10), false, Utc.with_ymd_and_hms(2026, 12, 1, 12, 31, 0).unwrap()));
    }

    #[test]
    fn pausado_nunca_atrasa() {
        assert!(!atrasado("0 9 * * *", None, utc(1, 0, 0), true, utc(30, 20, 0)));
    }

    #[test]
    fn agenda_invalida_nao_atrasa() {
        assert!(!atrasado("lixo", None, utc(1, 0, 0), false, utc(30, 20, 0)));
        assert_eq!(proxima("lixo", utc(30, 20, 0)), None);
    }
    #[test]
    fn descreve_os_padroes_usados() {
        assert_eq!(descrever("0 9 * * *"), "Todo dia às 9h");
        assert_eq!(descrever("30 10 * * 1-5"), "Dias úteis às 10h30");
        assert_eq!(descrever("0 14 * * 1-5"), "Dias úteis às 14h");
        assert_eq!(descrever("0 8 * * 1"), "Segundas às 8h");
        assert_eq!(descrever("0 9 * * 0"), "Domingos às 9h");
        assert_eq!(descrever("0 9 * * 7"), "Domingos às 9h");
        assert_eq!(descrever("*/5 * * * *"), "A cada 5 min");
        assert_eq!(descrever("0 8-20/2 * * *"), "De 2 em 2 h, das 8h às 20h");
        assert_eq!(descrever("0 */3 * * *"), "De 3 em 3 h");
        assert_eq!(descrever("0 9,11,13,15,17,19,21 * * *"), "9h, 11h, ... 21h");
        assert_eq!(descrever("5 12 * * *"), "Todo dia às 12h05");
        assert_eq!(descrever("0 8,20 * * *"), "8h e 20h");
        assert_eq!(descrever("0 * * * *"), "A cada hora");
        assert_eq!(descrever("0 9 * * 1,3,5"), "Segundas, quartas e sextas às 9h");
        assert_eq!(descrever("0 9 * * 0,6"), "Fins de semana às 9h");
        assert_eq!(descrever("  10 8 * * 1-5 "), "Dias úteis às 8h10");
    }

    #[test]
    fn descrever_cai_no_cron_cru_quando_nao_reconhece() {
        for cru in ["lixo", "0 9 1 * *", "0 9 * 6 *", "0 9 * * MON", "*/0 * * * *", "0 25 * * *", "0 9 * *", "", "*/5 9 * * *"] {
            assert_eq!(descrever(cru), cru.trim(), "{cru}");
        }
    }
}
