//! Formatação de datas para a tela: tempo relativo ("há 3 h", "em 40 min") e data exata (fuso de São Paulo).

use chrono::{DateTime, Utc};
use chrono_tz::America::Sao_Paulo;

/// Tempo relativo a `agora`. Passado longe (7 dias ou mais) vira data curta.
pub fn relativo(d: DateTime<Utc>, agora: DateTime<Utc>) -> String {
    let diff = (d - agora).num_seconds();
    let s = diff.abs();
    let (min, h, dias) = (s / 60, s / 3600, s / 86400);
    if diff <= 0 {
        match s {
            0..=44 => "agora".into(),
            45..=3599 => format!("há {} min", min.max(1)),
            3600..=86399 => format!("há {h} h"),
            _ if dias < 7 => format!("há {dias} d"),
            _ => d.with_timezone(&Sao_Paulo).format("%d/%m").to_string(),
        }
    } else {
        match s {
            0..=44 => "em instantes".into(),
            45..=3599 => format!("em {} min", min.max(1)),
            3600..=86399 => format!("em {h} h"),
            _ => format!("em {dias} d"),
        }
    }
}

/// Data exata com segundos, para o `title`.
pub fn exato(d: DateTime<Utc>) -> String {
    d.with_timezone(&Sao_Paulo).format("%d/%m/%Y %H:%M:%S").to_string()
}

/// Data curta para tabelas.
pub fn curto(d: DateTime<Utc>) -> String {
    d.with_timezone(&Sao_Paulo).format("%d/%m %H:%M").to_string()
}

/// Duração humana e curta: "45s", "16min", "2h05".
pub fn duracao_curta(seg: f64) -> String {
    let t = seg.round().max(0.0) as i64;
    if t >= 3600 {
        let m = (t % 3600 + 30) / 60;
        let (h, m) = if m == 60 { (t / 3600 + 1, 0) } else { (t / 3600, m) };
        format!("{h}h{m:02}")
    } else if t >= 60 {
        format!("{}min", (t + 30) / 60)
    } else {
        format!("{t}s")
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use chrono::{Duration, TimeZone};

    fn agora() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 11, 30, 15, 0, 0).unwrap()
    }

    #[test]
    fn passado() {
        let a = agora();
        assert_eq!(relativo(a - Duration::seconds(10), a), "agora");
        assert_eq!(relativo(a - Duration::minutes(5), a), "há 5 min");
        assert_eq!(relativo(a - Duration::hours(3) - Duration::minutes(20), a), "há 3 h");
        assert_eq!(relativo(a - Duration::days(2), a), "há 2 d");
        assert_eq!(relativo(a - Duration::days(10), a), "20/11");
    }

    #[test]
    fn futuro() {
        let a = agora();
        assert_eq!(relativo(a + Duration::minutes(40), a), "em 40 min");
        assert_eq!(relativo(a + Duration::hours(5), a), "em 5 h");
        assert_eq!(relativo(a + Duration::days(2), a), "em 2 d");
        assert_eq!(relativo(a + Duration::seconds(5), a), "em instantes");
    }

    #[test]
    fn exato_usa_sao_paulo() {
        assert_eq!(exato(agora()), "30/11/2026 12:00:00");
        assert_eq!(curto(agora()), "30/11 12:00");
    }

    #[test]
    fn duracao_curta_formata() {
        assert_eq!(super::duracao_curta(40.0), "40s");
        assert_eq!(super::duracao_curta(959.8), "16min");
        assert_eq!(super::duracao_curta(7500.0), "2h05");
        assert_eq!(super::duracao_curta(7199.0), "2h00");
    }
}
