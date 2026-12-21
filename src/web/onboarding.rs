//! `/conectar`: onboarding em quatro passos (token, forma de envio, o que é sucesso, evento de teste). O estado de cada passo vem dos dados.

use super::*;

fn host(h: &HeaderMap) -> String {
    h.get(header::HOST).and_then(|v| v.to_str().ok()).filter(|v| !v.is_empty() && v.len() < 200 && v.bytes().all(|b| b.is_ascii_alphanumeric() || b"-.:".contains(&b))).unwrap_or("<seu-painel>").to_string()
}

/// Situação dos quatro passos, lida do banco.
struct Passos {
    tokens_ingest: usize,
    fluxos: usize,
    com_contrato: bool,
    /// Último sinal recebido de qualquer fluxo da organização (inclusive o de teste): (slug, quando).
    ultimo_evento: Option<(String, DateTime<Utc>)>,
}

async fn ler_passos(cli: &tokio_postgres::Client, p: &Painel, agora: DateTime<Utc>) -> Result<Passos, String> {
    let org = p.org();
    let tokens_ingest = dados::tokens(cli, org)
        .await?
        .iter()
        .filter(|t| t.revogado_em.is_none() && t.expira_em.is_none_or(|e| e > agora) && t.escopos.iter().any(|e| e == "ingest"))
        .count();
    let resumos = dados::resumos(cli, org).await?;
    let lotes: i64 = cli.query_one("SELECT count(*) FROM lotes WHERE org_id = $1 AND fluxo <> $2", &[&org.0, &dados::FLUXO_TESTE]).await.map_err(|e| crate::db::cadeia(&e))?.get(0);
    let com_contrato = lotes > 0 || resumos.iter().any(|r| !r.fluxo.agenda.trim().is_empty());
    let ultimo_evento = cli
        .query_opt(
            "SELECT f.slug, GREATEST(f.ultimo_batimento, (SELECT max(x.inicio) FROM execucoes x WHERE x.org_id = f.org_id AND x.fluxo = f.slug)) AS ult
             FROM fluxos f WHERE f.org_id = $1
             ORDER BY ult DESC NULLS LAST LIMIT 1",
            &[&org.0],
        )
        .await
        .map_err(|e| crate::db::cadeia(&e))?
        .and_then(|r| r.get::<_, Option<DateTime<Utc>>>(1).map(|d| (r.get::<_, String>(0), d)));
    Ok(Passos { tokens_ingest, fluxos: resumos.len(), com_contrato, ultimo_evento })
}

fn situacao(feito: bool) -> Markup {
    if feito { selo_estado("sucesso", "sucesso", "Feito") } else { selo_estado("aguardando", "aguardando", "Falta") }
}

const SCRIPT_COPIAR: &str = "document.querySelectorAll('[data-copiar]').forEach(function(b){b.hidden=false;b.addEventListener('click',function(){var t=document.getElementById(b.getAttribute('data-copiar'));if(!t)return;var x=t.innerText;var ok=function(){b.textContent='Copiado'};if(navigator.clipboard&&navigator.clipboard.writeText){navigator.clipboard.writeText(x).then(ok,function(){})}else{var r=document.createRange();r.selectNodeContents(t);var s=window.getSelection();s.removeAllRanges();s.addRange(r);try{document.execCommand('copy');ok()}catch(e){}}})});";

/// Botão "Copiar" que só aparece com JavaScript; sem ele o texto continua selecionável na tela.
pub(super) fn botao_copiar(alvo: &str) -> Markup {
    html! { button type="button" class="pq" data-copiar=(alvo) hidden { "Copiar" } }
}

pub(super) fn script_copiar(nonce: &str) -> Markup {
    html! { script nonce=(nonce) { (PreEscaped(SCRIPT_COPIAR)) } }
}

#[derive(Deserialize)]
pub(super) struct ConsultaConectar {
    teste: Option<String>,
}

pub(super) async fn conectar_pagina(State(st): S, p: Painel, h: HeaderMap, Query(q): Query<ConsultaConectar>) -> Response {
    let cli = cli!(st);
    let agora = st.agora();
    let passos = tenta!(ler_passos(&cli, &p, agora).await);
    let dom = host(&h);
    let esquema = if dom.starts_with("localhost") || dom.starts_with("127.") { "http" } else { "https" };
    let base = format!("{esquema}://{dom}");
    let curl = format!("curl -X POST {base}/api/ingest \\\n  -H 'Authorization: Bearer <SEU_TOKEN_DE_INGESTAO>' \\\n  -H 'Content-Type: application/json' \\\n  -d '{{\"fluxos\":[{{\"slug\":\"meu-fluxo\",\"nome\":\"Meu fluxo\",\"agenda\":\"0 9 * * *\"}}],\"execucoes\":[{{\"chave\":\"2026-01-01T09:00\",\"fluxo\":\"meu-fluxo\",\"inicio\":\"2026-01-01T09:00:00Z\",\"fim\":\"2026-01-01T09:02:10Z\",\"status\":\"sucesso\",\"codigo_saida\":0}}]}}'");
    let batimento = format!("# no fim do job do cron: avisa que ele ainda está vivo\n0 9 * * * /caminho/do/job.sh && curl -fsS -X POST {base}/api/ingest \\\n  -H 'Authorization: Bearer <SEU_TOKEN_DE_INGESTAO>' \\\n  -H 'Content-Type: application/json' \\\n  -d \"{{\\\"batimentos\\\":[{{\\\"fluxo\\\":\\\"meu-fluxo\\\",\\\"visto_em\\\":\\\"$(date -u +%FT%TZ)\\\"}}]}}\"");
    let agente = format!("# ~/.config/tower/agent.toml\nurl = \"{base}\"\ntoken = \"<SEU_TOKEN_DE_INGESTAO>\"\n\n# crontab: sincroniza a cada 15 minutos (deixa o banco hibernar entre ciclos)\n*/15 * * * * $HOME/.cargo/bin/tower-agent sincronizar");
    let dono = p.info.papel == Papel::Dono;
    let pode_testar = p.info.papel >= Papel::Operador && !p.info.demo;
    let nonce = super::agentes::novo_nonce();
    let corpo = html! {
        div class="cab" {
            span class="migalha" { "Quatro passos para o primeiro evento" }
            h1 { "Conectar" }
            p { "Crie o token, escolha como enviar, diga o que é sucesso e confirme com um evento de teste. Cada passo mostra o que a Tower já viu de verdade." }
        }
        @if q.teste.as_deref() == Some("ok") {
            div class="aviso" role="status" { b { "Evento de teste enviado." } " Ele aparece abaixo, no passo 4. O fluxo " code { (dados::FLUXO_TESTE) } " não entra na Operação nem nos agentes." }
        }
        div class="painel" {
            div class="passo" id="passo-1" { span class="n" { "1" } h3 { "Criar o token de ingestão " (situacao(passos.tokens_ingest > 0)) }
                p class="sub" {
                    @if passos.tokens_ingest > 0 { (plural(passos.tokens_ingest, "token de ingestão ativo", "tokens de ingestão ativos")) " nesta organização. " }
                    @else { "Esta organização ainda não tem token de ingestão ativo. " }
                    @if dono { "Crie ou gire em " a href="/config/tokens" { "Tokens" } "." } @else { "Quem é dono da organização cria o token em Tokens." }
                    " O valor aparece uma única vez, na criação."
                } }
            div class="passo" id="passo-2" { span class="n" { "2" } h3 { "Escolher a forma de envio " (situacao(passos.fluxos > 0)) }
                p class="sub" {
                    @if passos.fluxos == 0 { "Nenhum fluxo recebido ainda. " } @else { (plural(passos.fluxos, "fluxo recebido", "fluxos recebidos")) ". " }
                    "Três formas existem hoje; todas usam o token do passo 1."
                }
                div class="copiar" { span class="rotulo" { "Agente local" } pre id="c-agente" { (agente) } (botao_copiar("c-agente")) }
                div class="copiar" { span class="rotulo" { "Chamada direta à API (um POST por execução)" } pre id="c-curl" { (curl) } (botao_copiar("c-curl")) }
                div class="copiar" { span class="rotulo" { "Batimento de cron (se não vier no horário, o fluxo vira Vencido)" } pre id="c-bat" { (batimento) } (botao_copiar("c-bat")) }
            }
            div class="passo" id="passo-3" { span class="n" { "3" } h3 { "Definir o que é sucesso " (situacao(passos.com_contrato)) }
                p class="sub" { "Hoje a Tower só sabe se o job terminou. O que conta como sucesso vem do que você manda:" }
                ul class="regras-demo" {
                    li { b { "Agenda: " } "informe a agenda (cron) do fluxo. Sem sinal no horário, ele vira Vencido." }
                    li { b { "Batimento: " } "para um job que já existe, o curl no fim dele diz que rodou; com batimento em dia o fluxo está OK." }
                    li { b { "Lote: " } "mande a lista de IDs esperados e depois as confirmações. Se faltar algum dentro da janela, o fluxo vira Resultado parcial, com esperado e observado." }
                }
                p class="sub" style="margin-top:10px" { "Não há formulário aqui: o contrato é o que o seu envio declara. " @if passos.com_contrato { "Já existe fluxo com agenda ou lote nesta organização." } @else { "Ainda não há fluxo com agenda ou lote." } }
            }
            div class="passo" id="passo-4" { span class="n" { "4" } h3 { "Evento de teste " (situacao(passos.ultimo_evento.is_some())) }
                @if let Some((slug, d)) = &passos.ultimo_evento {
                    p class="sub" { b { "Primeiro evento recebido " (tempo::relativo(*d, agora)) "." } " Fluxo " code { (slug) } ". A conexão funciona." }
                } @else {
                    p class="sub" { b { "Aguardando o primeiro evento." } " Nada chegou ainda. Confira a URL e o token e " a href="/conectar#passo-4" { "atualize" } "." }
                }
                @if pode_testar {
                    form method="post" action="/conectar/teste" { button type="submit" class="sinal" { "Enviar evento de teste" } }
                    p class="discreto" { "Grava um batimento no fluxo " code { (dados::FLUXO_TESTE) } " desta organização. Fica na auditoria e fora da Operação." }
                } @else if p.info.demo {
                    p class="discreto" { "Na demonstração o botão fica desligado: nada é gravado." }
                } @else {
                    p class="discreto" { "Só operador ou dono envia o evento de teste." }
                }
            }
        }
        h2 { "E depois do primeiro evento?" }
        ul class="regras-demo" {
            li { "Você vê o fluxo na fila da Operação, com o estado técnico." }
            li { "Sem contrato de sucesso (passo 3), a Tower não afirma que os dados chegaram: mostra só o que mediu." }
            li { "Agentes só entram quando você ligar. Nenhum executa ação real." }
        }
        p class="discreto" { span class="selo planejado" { "Planejado" } " Webhook do GitHub Actions, conector de banco e fila: ainda não existem." }
        (super::onboarding::script_copiar(&nonce))
    };
    super::agentes::com_csp(pagina(Some(&p), "Conectar", "/conectar", corpo).into_response(), &nonce)
}

pub(super) async fn evento_teste(State(st): S, p: Painel) -> Response {
    exigir!(p, Papel::Operador);
    let mut cli = cli!(st);
    let agora = st.agora();
    let ing = dados::Ingest {
        fluxos: vec![dados::FluxoIn {
            slug: dados::FLUXO_TESTE.into(),
            nome: "Evento de teste da Tower".into(),
            descricao: Some("Criado pelo botão Enviar evento de teste. Não aparece na Operação nem nos agentes.".into()),
            projeto: String::new(),
            agenda: String::new(),
            comando: String::new(),
            log_glob: String::new(),
            canario: None,
        }],
        execucoes: vec![],
        batimentos: vec![dados::BatimentoIn { fluxo: dados::FLUXO_TESTE.into(), visto_em: agora }],
        mudancas: vec![],
    };
    match dados::ingerir(&mut cli, p.org(), &ing).await {
        Ok(_) => {}
        Err(ErroIngest::Invalido(m)) | Err(ErroIngest::Banco(m)) => return erro_banco(m),
    }
    tenta!(dados::auditar(&cli, p.org(), Some(p.usuario()), None, "evento_teste", dados::FLUXO_TESTE, json!({})).await);
    Redirect::to("/conectar?teste=ok#passo-4").into_response()
}
