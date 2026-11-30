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
}
