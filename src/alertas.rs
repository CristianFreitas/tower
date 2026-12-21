//! Verificação agendada: abre e recupera incidentes de fluxo atrasado (mesma regra de `agenda.rs`),
//! concilia lotes (`conciliacao.rs`), avisa por e-mail, expira comandos vencidos e aplica a retenção.

use crate::{
    agenda, conciliacao,
    dados::{self, Org},
};
use chrono::{DateTime, Utc};
use std::{future::Future, pin::Pin};
use tokio_postgres::Client;

/// Transição de um incidente que merece e-mail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Evento {
    Aberto,
    Recuperado,
}

/// O que o notificador recebe: só fluxo, lote, contagens e link. Nunca ID, hash ou log.
#[derive(Clone, Debug)]
pub struct Aviso {
    pub org_id: i64,
    pub incidente_id: i64,
    pub evento: Evento,
    pub fluxo: String,
    pub lote: Option<String>,
    pub tipo: String,
    pub esperado: i32,
    pub confirmado: i32,
    pub link: String,
    /// Destino da organização (`organizacoes.alerta_email`); `None` usa o padrão do ambiente.
    pub para: Option<String>,
}

/// Resultado de uma tentativa de aviso. `Falhou` não marca o incidente como notificado (tenta de novo depois).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entrega {
    Enviado,
    /// Sem provedor ou sem destino: ficou só no log do servidor.
    Registrado,
    Falhou(String),
}

pub type Futuro<'a> = Pin<Box<dyn Future<Output = Entrega> + Send + 'a>>;

/// Canal de aviso (e-mail via Resend, ou só log).
pub trait Notificador: Send + Sync {
    fn notificar<'a>(&'a self, aviso: &'a Aviso) -> Futuro<'a>;
}

/// Registra no log do servidor.
pub struct NotificadorLog;

impl Notificador for NotificadorLog {
    fn notificar<'a>(&'a self, a: &'a Aviso) -> Futuro<'a> {
        Box::pin(async move {
            eprintln!("incidente {:?}: id={} fluxo={} lote={:?} tipo={} org={}", a.evento, a.incidente_id, a.fluxo, a.lote, a.tipo, a.org_id);
            Entrega::Registrado
        })
    }
}

/// Assunto e texto do e-mail, sem dado sensível: fluxo, lote, esperado, confirmado e link.
pub fn montar_email(a: &Aviso) -> (String, String) {
    let alvo = match &a.lote {
        Some(l) => format!("{} / lote {}", a.fluxo, l),
        None => a.fluxo.clone(),
    };
    let (assunto, situacao) = match (a.evento, a.tipo.as_str()) {
        (Evento::Aberto, "atrasado") => (format!("Tower: {alvo} atrasado"), "A automação passou do horário esperado sem rodar.".to_string()),
        (Evento::Recuperado, "atrasado") => (format!("Tower: {alvo} voltou a rodar"), "A automação voltou a rodar.".to_string()),
        (Evento::Aberto, "falhou") => (format!("Tower: {alvo} falhou"), "A última execução da automação terminou com falha.".to_string()),
        (Evento::Recuperado, "falhou") => (format!("Tower: {alvo} voltou a funcionar"), "A execução seguinte terminou com sucesso.".to_string()),
        (Evento::Aberto, "canario") => (format!("Tower: {alvo} terminou sem o resultado esperado"), "A execução terminou com sucesso, mas o log final não tem o resultado que o fluxo declarou (canário).".to_string()),
        (Evento::Recuperado, "canario") => (format!("Tower: {alvo} voltou a mostrar o resultado"), "Uma execução com sucesso voltou a ter o resultado esperado no log.".to_string()),
        (Evento::Aberto, _) => (
            format!("Tower: {} de {} sem confirmação em {alvo}", a.esperado - a.confirmado, a.esperado),
            format!("A janela venceu com {} de {} confirmados.", a.confirmado, a.esperado),
        ),
        (Evento::Recuperado, _) => (format!("Tower: {alvo} recuperado"), format!("Todos os {} itens foram confirmados.", a.esperado)),
    };
    let mut t = format!("{situacao}\n\nFluxo: {}\n", a.fluxo);
    if let Some(l) = &a.lote {
        t.push_str(&format!("Lote: {l}\nEsperado: {}\nConfirmado: {}\n", a.esperado, a.confirmado));
    }
    t.push_str(&format!("Detalhes: {}\n", a.link));
    (assunto, t)
}

/// E-mail pela API HTTP do Resend (`ureq`, timeout de 5 s). Falha de envio vira `Entrega::Falhou`, nunca erro da rota.
pub struct NotificadorResend {
    chave: String,
    de: String,
    para_padrao: Option<String>,
    endpoint: String,
}

impl NotificadorResend {
    pub fn novo(chave: &str, de: &str, para_padrao: Option<String>, endpoint: &str) -> Self {
        NotificadorResend { chave: chave.into(), de: de.into(), para_padrao, endpoint: endpoint.into() }
    }
}

impl Notificador for NotificadorResend {
    fn notificar<'a>(&'a self, a: &'a Aviso) -> Futuro<'a> {
        Box::pin(async move {
            let Some(para) = a.para.clone().or_else(|| self.para_padrao.clone()) else {
                eprintln!("incidente {:?} id={}: sem destino de alerta; só log", a.evento, a.incidente_id);
                return Entrega::Registrado;
            };
            let (assunto, texto) = montar_email(a);
            let corpo = serde_json::json!({ "from": self.de, "to": [para], "subject": assunto, "text": texto });
            let (chave, url) = (self.chave.clone(), self.endpoint.clone());
            let r = tokio::task::spawn_blocking(move || {
                ureq::AgentBuilder::new()
                    .timeout(std::time::Duration::from_secs(5))
                    .build()
                    .post(&url)
                    .set("Authorization", &format!("Bearer {chave}"))
                    .send_json(corpo)
                    .map(|_| ())
                    .map_err(|e| match e {
                        ureq::Error::Status(c, _) => format!("resend respondeu {c}"),
                        ureq::Error::Transport(t) => format!("resend inacessível: {}", t.kind()),
                    })
            })
            .await;
            match r {
                Ok(Ok(())) => Entrega::Enviado,
                Ok(Err(m)) => Entrega::Falhou(m),
                Err(e) => Entrega::Falhou(e.to_string()),
            }
        })
    }
}

/// Resend quando `RESEND_API_KEY` e `TOWER_ALERTA_DE` existem; senão só log.
/// `TOWER_ALERTA_PARA` é o destino padrão das organizações sem `alerta_email`.
pub fn notificador_do_env() -> std::sync::Arc<dyn Notificador> {
    let var = |n: &str| std::env::var(n).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    match (var("RESEND_API_KEY"), var("TOWER_ALERTA_DE")) {
        (Some(chave), Some(de)) => std::sync::Arc::new(NotificadorResend::novo(&chave, &de, var("TOWER_ALERTA_PARA"), "https://api.resend.com/emails")),
        _ => std::sync::Arc::new(NotificadorLog),
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Resultado {
    pub atrasados: usize,
    pub abertos: usize,
    pub resolvidos: u64,
    pub comandos_expirados: u64,
    pub execucoes_apagadas: u64,
    /// Incidentes de lote abertos / recuperados nesta passada.
    pub lotes_abertos: usize,
    pub lotes_recuperados: usize,
    /// Incidentes de falha abertos / recuperados nesta passada.
    pub falhas_abertas: usize,
    pub falhas_recuperadas: usize,
    /// Incidentes de canário (sucesso sem o resultado esperado) abertos / recuperados nesta passada.
    pub canarios_abertos: usize,
    pub canarios_recuperados: usize,
}

pub const TIPO_ATRASADO: &str = "atrasado";

/// Percorre todas as organizações (cada uma com as suas consultas por `org_id`).
pub async fn verificar(cli: &mut Client, agora: DateTime<Utc>, retencao_dias: i64, notif: &dyn Notificador) -> dados::Res<Resultado> {
    let mut total = Resultado::default();
    for org in dados::todas_orgs(cli).await? {
        // Uma organização com erro não impede a verificação das outras.
        let r = match verificar_org(cli, org, agora, retencao_dias, notif).await {
            Ok(r) => r,
            Err(err) => {
                eprintln!("verificar org {}: {err}", org.0);
                continue;
            }
        };
        total.atrasados += r.atrasados;
        total.abertos += r.abertos;
        total.resolvidos += r.resolvidos;
        total.comandos_expirados += r.comandos_expirados;
        total.execucoes_apagadas += r.execucoes_apagadas;
        total.lotes_abertos += r.lotes_abertos;
        total.lotes_recuperados += r.lotes_recuperados;
        total.falhas_abertas += r.falhas_abertas;
        total.falhas_recuperadas += r.falhas_recuperadas;
        total.canarios_abertos += r.canarios_abertos;
        total.canarios_recuperados += r.canarios_recuperados;
    }
    Ok(total)
}

/// Idempotente: o índice único de incidente de atraso aberto (org, fluxo) impede duplicar mesmo com duas
/// verificações simultâneas. Depois concilia os lotes e avisa só o que ainda não foi avisado.
pub async fn verificar_org(cli: &mut Client, org: Org, agora: DateTime<Utc>, retencao_dias: i64, notif: &dyn Notificador) -> dados::Res<Resultado> {
    let e = |err: tokio_postgres::Error| crate::db::cadeia(&err);
    let tx = cli.transaction().await.map_err(e)?;
    let rs = tx
        .query(
            "SELECT f.slug, f.agenda, f.pausado, f.criado_em, f.ultimo_batimento,
                    (SELECT max(x.inicio) FROM execucoes x WHERE x.org_id = f.org_id AND x.fluxo = f.slug)
             FROM fluxos f WHERE f.org_id = $1 AND f.slug <> 'tower-teste'",
            &[&org.0],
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
    let mut abertos = 0;
    for slug in &atrasados {
        let n = tx
            .query_opt(
                "INSERT INTO incidentes (org_id, fluxo, tipo, aberto_em) VALUES ($1, $2, 'atrasado', $3) ON CONFLICT DO NOTHING RETURNING id",
                &[&org.0, slug, &agora],
            )
            .await
            .map_err(e)?;
        if n.is_some() {
            abertos += 1;
        }
    }
    let resolvidos = tx
        .execute(
            "UPDATE incidentes SET estado = 'recuperado', recuperado_em = $2
             WHERE org_id = $3 AND estado = 'aberto' AND tipo = 'atrasado' AND NOT (fluxo = ANY($1))",
            &[&atrasados, &agora, &org.0],
        )
        .await
        .map_err(e)?;
    tx.commit().await.map_err(e)?;
    let (falhas_abertas, falhas_recuperadas) = avaliar_falhas(cli, org, agora).await?;
    let (canarios_abertos, canarios_recuperados) = crate::canario::avaliar(cli, org, agora).await?;
    let lotes = conciliacao::avaliar(cli, org, None, agora).await?;
    conciliacao::notificar_pendentes(cli, org, notif, agora).await?;
    let comandos_expirados = dados::expirar_comandos(cli, org, None).await?;
    let execucoes_apagadas = dados::apagar_execucoes_antigas(cli, org, retencao_dias).await?;
    Ok(Resultado {
        atrasados: atrasados.len(),
        abertos,
        resolvidos,
        comandos_expirados,
        execucoes_apagadas,
        lotes_abertos: lotes.abertos,
        lotes_recuperados: lotes.recuperados,
        falhas_abertas,
        falhas_recuperadas,
        canarios_abertos,
        canarios_recuperados,
    })
}

/// Só execuções recentes abrem incidente de falha: não inunda a tela com falhas antigas de um fluxo parado.
pub const FALHA_JANELA_DIAS: i64 = 7;

/// Incidente `falhou`: a execução mais recente com status `falha` (até 7 dias) sem sucesso depois dela abre um (um aberto por
/// fluxo); a próxima execução `sucesso` do fluxo o recupera (recuperação comprovada). Idempotente. Devolve (abertos, recuperados).
pub async fn avaliar_falhas(cli: &mut Client, org: Org, agora: DateTime<Utc>) -> dados::Res<(usize, usize)> {
    let e = |err: tokio_postgres::Error| crate::db::cadeia(&err);
    let tx = cli.transaction().await.map_err(e)?;
    let recuperados = tx
        .execute(
            "UPDATE incidentes i SET estado = 'recuperado', recuperado_em = $2
             WHERE i.org_id = $1 AND i.tipo = 'falhou' AND i.estado = 'aberto'
               AND EXISTS (SELECT 1 FROM execucoes s WHERE s.org_id = i.org_id AND s.fluxo = i.fluxo AND s.status = 'sucesso'
                           AND s.inicio > COALESCE((SELECT f.inicio FROM execucoes f WHERE f.org_id = i.org_id AND f.id = i.execucao_id), i.aberto_em))",
            &[&org.0, &agora],
        )
        .await
        .map_err(e)? as usize;
    let abertos = tx
        .execute(
            "INSERT INTO incidentes (org_id, fluxo, tipo, aberto_em, execucao_id)
             SELECT $1, u.fluxo, 'falhou', $2, u.id FROM (
               SELECT DISTINCT ON (x.fluxo) x.fluxo, x.id FROM execucoes x
               WHERE x.org_id = $1 AND x.status = 'falha' AND x.inicio >= $3 AND x.fluxo <> 'tower-teste'
                 AND NOT EXISTS (SELECT 1 FROM execucoes s WHERE s.org_id = x.org_id AND s.fluxo = x.fluxo AND s.status = 'sucesso' AND s.inicio > x.inicio)
                 AND NOT EXISTS (SELECT 1 FROM incidentes i WHERE i.org_id = x.org_id AND i.tipo = 'falhou' AND i.execucao_id = x.id)
               ORDER BY x.fluxo, x.inicio DESC) u
             ON CONFLICT DO NOTHING",
            &[&org.0, &agora, &(agora - chrono::Duration::days(FALHA_JANELA_DIAS))],
        )
        .await
        .map_err(e)? as usize;
    tx.commit().await.map_err(e)?;
    Ok((abertos, recuperados))
}
