//! Canário de resultado: o fluxo declara um padrão (regex) que o log final de uma execução de sucesso precisa mostrar.
//! Sucesso sem o padrão abre um incidente `canario` (um aberto por fluxo); um sucesso com o padrão o recupera.
//! A regex vem do agente local e é validada no ingest: até 200 caracteres e compilação com limite de tamanho.
//! O motor `regex` não faz retrocesso (tempo linear no log), então um padrão "catastrófico" não trava a verificação.

use crate::dados::{Org, Res};
use chrono::{DateTime, Duration, Utc};
use regex::{Regex, RegexBuilder};
use tokio_postgres::Client;

/// Tamanho máximo do padrão, em caracteres. Teto compartilhado com o CONTRATO.md.
pub const MAX_PADRAO: usize = 200;
/// Limite do programa compilado (bytes): barra repetições aninhadas que explodem, como `(a{1000}){1000}`.
const LIMITE_COMPILADO: usize = 256 * 1024;
/// Só o sucesso mais recente, e só de até 7 dias, abre incidente (a mesma janela das falhas).
pub const JANELA_DIAS: i64 = 7;

fn e<E: std::error::Error>(err: E) -> String {
    crate::db::cadeia(&err)
}

/// Compila o padrão com os limites da Tower. O erro diz o motivo em português simples.
pub fn compilar(padrao: &str) -> Result<Regex, String> {
    if padrao.chars().count() > MAX_PADRAO {
        return Err(format!("passa de {MAX_PADRAO} caracteres"));
    }
    RegexBuilder::new(padrao).size_limit(LIMITE_COMPILADO).dfa_size_limit(LIMITE_COMPILADO).nest_limit(40).build().map_err(|err| match err {
        regex::Error::CompiledTooBig(_) => "padrão grande demais depois de compilado".to_string(),
        regex::Error::Syntax(m) => format!("regex inválida: {}", m.lines().last().unwrap_or("sintaxe").trim()),
        _ => "regex inválida".to_string(),
    })
}

/// Valida o canário de um fluxo. Vazio é "sem canário" e vale.
pub fn validar(padrao: &str) -> Result<(), String> {
    let p = padrao.trim();
    if p.is_empty() {
        return Ok(());
    }
    compilar(p).map(|_| ())
}

/// Texto do padrão pronto para gravar: sem espaços nas pontas; `None` quando vazio.
pub fn normalizar(padrao: Option<&str>) -> Option<String> {
    padrao.map(|p| p.replace('\0', "").trim().to_string()).filter(|p| !p.is_empty())
}

/// O log final tem o padrão. Padrão inválido (não deveria estar no banco) nunca casa.
pub fn casa(padrao: &str, log: &str) -> bool {
    compilar(padrao.trim()).is_ok_and(|r| r.is_match(log))
}

/// Idempotente. Para cada fluxo com canário: o sucesso mais recente decide. Sem o padrão (e dentro da janela, ainda sem
/// incidente daquela execução) abre; com o padrão recupera o aberto. Fluxo que perdeu o canário tem o incidente encerrado.
/// Devolve (abertos, recuperados).
pub async fn avaliar(cli: &Client, org: Org, agora: DateTime<Utc>) -> Res<(usize, usize)> {
    let mut abertos = 0;
    let mut recuperados = 0;
    let fluxos = cli.query("SELECT slug, canario FROM fluxos WHERE org_id = $1 AND canario IS NOT NULL AND canario <> ''", &[&org.0]).await.map_err(e)?;
    for f in &fluxos {
        let (slug, padrao): (String, String) = (f.get(0), f.get(1));
        let Some(x) = cli
            .query_opt(
                "SELECT id, inicio, log_final FROM execucoes WHERE org_id = $1 AND fluxo = $2 AND status = 'sucesso' ORDER BY inicio DESC, id DESC LIMIT 1",
                &[&org.0, &slug],
            )
            .await
            .map_err(e)?
        else {
            continue;
        };
        let (id, inicio, log): (i64, DateTime<Utc>, String) = (x.get(0), x.get(1), x.get(2));
        if compilar(padrao.trim()).is_err() {
            continue;
        }
        if casa(&padrao, &log) {
            recuperados += cli
                .execute(
                    "UPDATE incidentes SET estado = 'recuperado', recuperado_em = $3 WHERE org_id = $1 AND fluxo = $2 AND tipo = 'canario' AND estado = 'aberto'",
                    &[&org.0, &slug, &agora],
                )
                .await
                .map_err(e)? as usize;
        } else if inicio >= agora - Duration::days(JANELA_DIAS) {
            abertos += cli
                .execute(
                    "INSERT INTO incidentes (org_id, fluxo, tipo, aberto_em, execucao_id)
                     SELECT $1, $2, 'canario', $3, $4
                     WHERE NOT EXISTS (SELECT 1 FROM incidentes i WHERE i.org_id = $1 AND i.tipo = 'canario' AND i.execucao_id = $4)
                     ON CONFLICT DO NOTHING",
                    &[&org.0, &slug, &agora, &id],
                )
                .await
                .map_err(e)? as usize;
        }
    }
    // O fluxo deixou de declarar o canário: o incidente aberto não tem mais o que cobrar.
    cli.execute(
        "UPDATE incidentes i SET estado = 'encerrado_manual', encerrado_em = $2, nota = 'O canário foi removido da definição do fluxo.'
         WHERE i.org_id = $1 AND i.tipo = 'canario' AND i.estado = 'aberto'
           AND NOT EXISTS (SELECT 1 FROM fluxos f WHERE f.org_id = i.org_id AND f.slug = i.fluxo AND f.canario IS NOT NULL AND f.canario <> '')",
        &[&org.0, &agora],
    )
    .await
    .map_err(e)?;
    Ok((abertos, recuperados))
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn valida_tamanho_e_sintaxe() {
        assert!(validar("").is_ok());
        assert!(validar("   ").is_ok());
        assert!(validar(r"enviados: [1-9]\d*").is_ok());
        assert!(validar("(abc").unwrap_err().contains("inválida"));
        assert!(validar(&"a".repeat(MAX_PADRAO + 1)).unwrap_err().contains("200"));
        assert!(validar(&"a".repeat(MAX_PADRAO)).is_ok());
        assert!(validar(r"((a{100}){100}){100}").unwrap_err().contains("grande"));
    }

    #[test]
    fn casa_so_com_o_padrao_e_nao_trava_em_regex_catastrofica() {
        assert!(casa(r"ok=\d+", "linha\nok=12\n"));
        assert!(!casa(r"ok=\d+", "linha\nok=\n"));
        assert!(!casa("(abc", "abc"));
        let log = format!("{}b", "a".repeat(60_000));
        let t = std::time::Instant::now();
        assert!(!casa("(a+)+$", &log));
        assert!(t.elapsed() < std::time::Duration::from_secs(2), "regex catastrófica levou {:?}", t.elapsed());
    }

    #[test]
    fn normaliza_vazio_para_none() {
        assert_eq!(normalizar(Some("  x  ")).as_deref(), Some("x"));
        assert_eq!(normalizar(Some("  ")), None);
        assert_eq!(normalizar(None), None);
    }
}
