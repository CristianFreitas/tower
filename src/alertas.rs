//! Verificação agendada: abre e resolve alertas de fluxo atrasado (mesma regra de `agenda.rs`),
//! expira comandos vencidos e aplica a retenção.

use crate::{agenda, dados};
use chrono::{DateTime, Utc};
use tokio_postgres::Client;

/// Alerta recém-aberto, entregue ao notificador depois do commit.
pub struct AlertaNovo {
    pub fluxo: String,
    pub tipo: String,
}

/// Canal de aviso. O provedor de e-mail entra depois; por ora só há o de log.
pub trait Notificador: Send + Sync {
    fn notificar(&self, alerta: &AlertaNovo);
}

/// Registra no log do servidor.
pub struct NotificadorLog;

impl Notificador for NotificadorLog {
    fn notificar(&self, a: &AlertaNovo) {
        eprintln!("alerta aberto: fluxo={} tipo={}", a.fluxo, a.tipo);
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Resultado {
    pub atrasados: usize,
    pub abertos: usize,
    pub resolvidos: u64,
    pub comandos_expirados: u64,
    pub execucoes_apagadas: u64,
}

pub const TIPO_ATRASADO: &str = "atrasado";

/// Idempotente: o índice único de alerta aberto (fluxo, tipo) impede duplicar mesmo com duas
/// verificações simultâneas, e só o que de fato abriu é notificado.
pub async fn verificar(cli: &mut Client, agora: DateTime<Utc>, retencao_dias: i64, notif: &dyn Notificador) -> dados::Res<Resultado> {
    let e = |err: tokio_postgres::Error| crate::db::cadeia(&err);
    let tx = cli.transaction().await.map_err(e)?;
    let rs = tx
        .query(
            "SELECT f.slug, f.agenda, f.pausado, f.criado_em, f.ultimo_batimento,
                    (SELECT max(x.inicio) FROM execucoes x WHERE x.fluxo = f.slug)
             FROM fluxos f",
            &[],
        )
        .await
        .map_err(e)?;
    let mut atrasados: Vec<String> = Vec::new();
    for r in &rs {
        let (agenda_cron, pausado, criado): (String, bool, DateTime<Utc>) = (r.get(1), r.get(2), r.get(3));
        let (batimento, ultima): (Option<DateTime<Utc>>, Option<DateTime<Utc>>) = (r.get(4), r.get(5));
        if agenda::atrasado(&agenda_cron, ultima.max(batimento), criado, pausado, agora) {
            atrasados.push(r.get(0));
        }
    }
    let mut novos = Vec::new();
    for slug in &atrasados {
        let n = tx
            .query_opt(
                "INSERT INTO alertas (fluxo, tipo, aberto_em) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING RETURNING id",
                &[slug, &TIPO_ATRASADO, &agora],
            )
            .await
            .map_err(e)?;
        if n.is_some() {
            novos.push(AlertaNovo { fluxo: slug.clone(), tipo: TIPO_ATRASADO.to_string() });
        }
    }
    let resolvidos = tx
        .execute(
            "UPDATE alertas SET resolvido_em = $3 WHERE resolvido_em IS NULL AND tipo = $2 AND NOT (fluxo = ANY($1))",
            &[&atrasados, &TIPO_ATRASADO, &agora],
        )
        .await
        .map_err(e)?;
    tx.commit().await.map_err(e)?;
    for a in &novos {
        notif.notificar(a);
    }
    let comandos_expirados = dados::expirar_comandos(cli, None).await?;
    let execucoes_apagadas = dados::apagar_execucoes_antigas(cli, retencao_dias).await?;
    Ok(Resultado { atrasados: atrasados.len(), abertos: novos.len(), resolvidos, comandos_expirados, execucoes_apagadas })
}
