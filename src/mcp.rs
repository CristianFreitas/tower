//! Servidor MCP da Tower: JSON-RPC 2.0 sobre HTTP (transporte Streamable HTTP sem estado, resposta JSON, sem SSE).
//! Implementação própria e pequena. Ferramentas só de leitura, sempre escopadas pela organização do token.

use crate::cofre::{self, Chamada};
use crate::dados::{self, Org, Res};
use crate::conciliacao;
use serde_json::{Value, json};
use std::time::Instant;
use tokio_postgres::Client;

pub const AGENTE: &str = "mcp-externo";
pub const LIMITE_POR_MINUTO: i32 = 60;
pub const VERSAO_MAIS_NOVA: &str = "2025-06-18";
const VERSOES: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

fn e<E: std::error::Error>(err: E) -> String {
    crate::db::cadeia(&err)
}

/// Conta mais uma chamada do token na janela (minuto) e devolve quantas já houve nela, esta inclusa.
pub async fn contar_chamada(cli: &Client, token_id: i64, janela: i64) -> Res<i32> {
    cli.execute("DELETE FROM mcp_limite WHERE token_id=$1 AND janela < $2", &[&token_id, &(janela - 5)]).await.map_err(e)?;
    Ok(cli
        .query_one(
            "INSERT INTO mcp_limite (token_id, janela, n) VALUES ($1, $2, 1) ON CONFLICT (token_id, janela) DO UPDATE SET n = mcp_limite.n + 1 RETURNING n",
            &[&token_id, &janela],
        )
        .await
        .map_err(e)?
        .get(0))
}

pub enum Saida {
    /// 202 sem corpo (notificação).
    Aceito,
    Json(Value),
}

fn erro(id: Value, codigo: i32, msg: &str) -> Saida {
    Saida::Json(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": codigo, "message": msg } }))
}

fn ok(id: Value, r: Value) -> Saida {
    Saida::Json(json!({ "jsonrpc": "2.0", "id": id, "result": r }))
}

pub fn ferramentas() -> Value {
    let fluxo = json!({ "type": "string", "description": "slug do fluxo" });
    json!([
        { "name": "listar_automacoes", "description": "Lista as automações da organização: slug, nome, estado (ativo ou pausado) e a última execução.",
          "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false } },
        { "name": "incidentes", "description": "Incidentes abertos e os recuperados ou encerrados recentemente, com o esperado e o confirmado de cada lote.",
          "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false } },
        { "name": "status_execucao", "description": "Estado de uma execução, por id ou por fluxo e chave.",
          "inputSchema": { "type": "object", "properties": { "id": { "type": "integer" }, "fluxo": fluxo, "chave": { "type": "string" } }, "additionalProperties": false } },
        { "name": "confiabilidade", "description": "Por fluxo, nos últimos 7 e 30 dias: execuções, sucesso em %, incidentes e tempo médio até a recuperação.",
          "inputSchema": { "type": "object", "properties": { "fluxo": fluxo }, "additionalProperties": false } },
    ])
}

/// Trata um corpo JSON-RPC. Nunca devolve erro HTTP: erro de protocolo vira objeto `error` do JSON-RPC.
pub async fn tratar(cli: &Client, org: Org, corpo: &[u8]) -> Saida {
    let v: Value = match serde_json::from_slice(corpo) {
        Ok(v) => v,
        Err(_) => return erro(Value::Null, -32700, "JSON inválido"),
    };
    let Some(o) = v.as_object() else {
        return erro(Value::Null, -32600, "requisição inválida (lotes não são suportados)");
    };
    let id = o.get("id").cloned();
    let id_ok = id.as_ref().is_none_or(|i| i.is_string() || i.is_number());
    let metodo = o.get("method").and_then(Value::as_str);
    if o.get("jsonrpc").and_then(Value::as_str) != Some("2.0") || metodo.is_none() || !id_ok {
        return erro(if id_ok { id.unwrap_or(Value::Null) } else { Value::Null }, -32600, "requisição inválida");
    }
    let metodo = metodo.unwrap_or_default();
    let params = o.get("params").cloned().unwrap_or(Value::Null);
    let Some(id) = id else {
        // Notificação: sem resposta (202), conhecida ou não.
        return Saida::Aceito;
    };
    match metodo {
        "initialize" => {
            let pedida = params.get("protocolVersion").and_then(Value::as_str).unwrap_or("");
            let versao = VERSOES.iter().find(|x| **x == pedida).copied().unwrap_or(VERSAO_MAIS_NOVA);
            ok(
                id,
                json!({ "protocolVersion": versao, "capabilities": { "tools": { "listChanged": false } },
                        "serverInfo": { "name": "tower", "version": env!("CARGO_PKG_VERSION") },
                        "instructions": "Tower: leitura do estado das automações, incidentes e confiabilidade da sua organização." }),
            )
        }
        "ping" => ok(id, json!({})),
        "tools/list" => ok(id, json!({ "tools": ferramentas() })),
        "tools/call" => {
            let Some(nome) = params.get("name").and_then(Value::as_str) else {
                return erro(id, -32602, "falta o nome da ferramenta");
            };
            if !ferramentas().as_array().is_some_and(|a| a.iter().any(|f| f["name"] == nome)) {
                return erro(id, -32602, "ferramenta desconhecida");
            }
            let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            if !args.is_object() {
                return erro(id, -32602, "arguments deve ser um objeto");
            }
            let t0 = Instant::now();
            let r = executar(cli, org, nome, &args).await;
            let ms = t0.elapsed().as_millis().min(i32::MAX as u128) as i32;
            let (erro_ferramenta, texto) = match &r {
                Ok(v) => (false, v.to_string()),
                Err(m) => (true, m.clone()),
            };
            let params_resumo = json!({ "arguments": resumir_args(&args) });
            if let Err(m) = cofre::registrar_chamada(cli, org, &Chamada { agente: AGENTE, ferramenta: nome, credencial_id: None, parametros: params_resumo, resultado: &texto, ok: !erro_ferramenta, ms }).await {
                eprintln!("mcp: falha ao gravar chamada: {m}");
                return erro(id, -32603, "erro interno");
            }
            ok(id, json!({ "content": [{ "type": "text", "text": texto }], "isError": erro_ferramenta }))
        }
        _ => erro(id, -32601, "método não encontrado"),
    }
}

/// Só valores simples e curtos vão para a trilha.
fn resumir_args(a: &Value) -> Value {
    let mut m = serde_json::Map::new();
    if let Some(o) = a.as_object() {
        for (k, v) in o.iter().take(10) {
            let v = match v {
                Value::String(s) => Value::String(s.chars().take(120).collect()),
                Value::Number(_) | Value::Bool(_) | Value::Null => v.clone(),
                _ => Value::String("(estrutura omitida)".into()),
            };
            m.insert(k.chars().take(40).collect(), v);
        }
    }
    Value::Object(m)
}

fn arg_texto<'a>(a: &'a Value, k: &str) -> Result<Option<&'a str>, String> {
    match a.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s.chars().count() <= 200 => Ok(Some(s.as_str())),
        _ => Err(format!("argumento {k} inválido")),
    }
}

fn data(d: chrono::DateTime<chrono::Utc>) -> String {
    d.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

async fn executar(cli: &Client, org: Org, nome: &str, a: &Value) -> Result<Value, String> {
    match nome {
        "listar_automacoes" => {
            let rs = dados::resumos(cli, org).await?;
            let itens: Vec<Value> = rs
                .iter()
                .map(|r| {
                    json!({ "slug": r.fluxo.slug, "nome": r.fluxo.nome, "estado": if r.fluxo.pausado { "pausado" } else { "ativo" },
                            "ultima_execucao": r.ultimo_id.map(|id| json!({ "id": id, "status": r.ultimo_status, "inicio": r.ultimo_inicio.map(data), "duracao_s": r.ultima_duracao })) })
                })
                .collect();
            Ok(json!({ "automacoes": itens }))
        }
        "incidentes" => {
            let (abertos, recentes) = conciliacao::listar(cli, org).await?;
            let f = |i: &conciliacao::IncidenteLinha| {
                json!({ "id": i.id, "fluxo": i.fluxo, "lote": i.lote, "tipo": i.tipo, "estado": i.estado, "esperado": i.esperado, "confirmado": i.confirmado,
                        "aberto_em": data(i.aberto_em), "recuperado_em": i.recuperado_em.map(data) })
            };
            Ok(json!({ "abertos": abertos.iter().map(f).collect::<Vec<_>>(), "recentes": recentes.iter().map(f).collect::<Vec<_>>() }))
        }
        "status_execucao" => {
            let id = match (a.get("id"), arg_texto(a, "fluxo")?, arg_texto(a, "chave")?) {
                (Some(i), _, _) if i.is_i64() => i.as_i64().unwrap_or_default(),
                (None | Some(Value::Null), Some(fluxo), Some(chave)) => {
                    match cli.query_opt("SELECT id FROM execucoes WHERE org_id=$1 AND fluxo=$2 AND chave=$3", &[&org.0, &fluxo, &chave]).await.map_err(e)? {
                        Some(r) => r.get(0),
                        None => return Err("execução não encontrada".into()),
                    }
                }
                _ => return Err("informe id, ou fluxo e chave".into()),
            };
            let x = dados::execucao(cli, org, id).await?.ok_or("execução não encontrada")?;
            Ok(json!({ "id": x.id, "fluxo": x.fluxo, "chave": x.chave, "status": x.status, "inicio": data(x.inicio), "fim": x.fim.map(data),
                       "duracao_s": x.duracao, "codigo_saida": x.codigo_saida }))
        }
        "confiabilidade" => {
            let fluxo = arg_texto(a, "fluxo")?;
            let mut saida: std::collections::BTreeMap<String, serde_json::Map<String, Value>> = Default::default();
            for dias in [7i32, 30] {
                let exec = cli
                    .query(
                        "SELECT f.slug, count(x.id)::int8,
                                count(x.id) FILTER (WHERE x.status = 'sucesso')::int8,
                                count(x.id) FILTER (WHERE x.status IN ('sucesso','falha'))::int8
                         FROM fluxos f LEFT JOIN execucoes x ON x.org_id = f.org_id AND x.fluxo = f.slug AND x.inicio > now() - make_interval(days => $2)
                         WHERE f.org_id = $1 AND f.slug <> 'tower-teste' AND ($3::text IS NULL OR f.slug = $3) GROUP BY f.slug",
                        &[&org.0, &dias, &fluxo],
                    )
                    .await
                    .map_err(e)?;
                let inc = cli
                    .query(
                        "SELECT fluxo, count(*)::int8, (avg(EXTRACT(EPOCH FROM (recuperado_em - aberto_em))) FILTER (WHERE recuperado_em IS NOT NULL))::float8
                         FROM incidentes WHERE org_id = $1 AND aberto_em > now() - make_interval(days => $2) AND ($3::text IS NULL OR fluxo = $3) GROUP BY fluxo",
                        &[&org.0, &dias, &fluxo],
                    )
                    .await
                    .map_err(e)?;
                for r in &exec {
                    let (slug, n, bons, fechadas): (String, i64, i64, i64) = (r.get(0), r.get(1), r.get(2), r.get(3));
                    let (mut incidentes, mut recup) = (0i64, None::<f64>);
                    if let Some(i) = inc.iter().find(|i| i.get::<_, String>(0) == slug) {
                        incidentes = i.get(1);
                        recup = i.get(2);
                    }
                    let pct = (fechadas > 0).then(|| (bons as f64 * 1000.0 / fechadas as f64).round() / 10.0);
                    saida.entry(slug).or_default().insert(
                        format!("ultimos_{dias}_dias"),
                        json!({ "execucoes": n, "sucesso_pct": pct, "incidentes": incidentes, "tempo_medio_recuperacao_s": recup.map(|s| s.round()) }),
                    );
                }
            }
            if fluxo.is_some() && saida.is_empty() {
                return Err("fluxo não encontrado".into());
            }
            Ok(json!({ "fluxos": saida.into_iter().map(|(k, mut v)| { v.insert("fluxo".into(), Value::String(k)); Value::Object(v) }).collect::<Vec<_>>() }))
        }
        _ => Err("ferramenta desconhecida".into()),
    }
}
