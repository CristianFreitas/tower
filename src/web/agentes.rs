//! Telas de oferta: `/agentes`, `/permissoes` e `/conectar`. Nada aqui inventa número: o que ainda não existe aparece como "Planejado".

use super::*;
use crate::agentes as ag;
use crate::cofre;

pub(super) struct Agente {
    pub slug: &'static str,
    pub nome: &'static str,
    /// "piloto", "proximo" ou "planejado".
    pub oferta: &'static str,
    pub rotulo: &'static str,
    pub resumo: &'static str,
    pub faz: &'static str,
}

pub(super) const AGENTES: &[Agente] = &[
    Agente { slug: "reliability", nome: "Reliability", oferta: "piloto", rotulo: "Piloto", resumo: "Em falha, atraso ou lote parcial: lê o erro, compara com o último sucesso, conta a recorrência e escreve fatos, hipóteses e incertezas.", faz: "Lê fluxos, execuções, incidentes, mudanças e GitHub (só leitura). Sugere; aprovar só registra." },
    Agente { slug: "devops", nome: "DevOps", oferta: "piloto", rotulo: "Piloto", resumo: "Liga cada falha ou atraso às mudanças do projeto nas 24 h antes, procura causa comum em outros fluxos e resume as mudanças do dia.", faz: "Lê mudanças (git), execuções e, com credencial liberada, deploys do GitHub (só leitura). Hipótese de baixa confiança; sugere, nunca age." },
    Agente { slug: "operations", nome: "Operations", oferta: "piloto", rotulo: "Piloto", resumo: "Uma vez por dia procura gargalos: fluxos que ficaram mais lentos (p90 de 7 dias contra os 30 anteriores), rodando além do normal, parados na fila, com agenda colidindo ou atrasando sempre.", faz: "Lê fluxos, execuções, agendas e incidentes (só leitura). Sugere; nunca roda nem pausa nada." },
    Agente { slug: "security", nome: "Security", oferta: "piloto", rotulo: "Piloto", resumo: "Uma vez por dia revisa tokens, credenciais do cofre, conexão não oficial (WhatsApp Web), logins falhos, membros parados e chamadas de ferramenta negadas.", faz: "Lê tokens, cofre, acessos e a trilha de chamadas (só leitura). Nunca mostra segredo, hash nem IP completo." },
    Agente { slug: "finops", nome: "FinOps", oferta: "piloto", rotulo: "Piloto", resumo: "Uma vez por dia mede o tempo de execução por fluxo no mês, projeta o mês, soma o custo de IA que os fluxos informam, conta o uso da própria Tower e compara com o mês anterior.", faz: "Lê execuções, custo informado e ciclos de verificação (só leitura). Custo do agente: US$ 0,00." },
];

fn selo_oferta(a: &Agente) -> Markup {
    html! { span class=(format!("selo {}", a.oferta)) { (a.rotulo) } }
}

/// Estado do agente na oferta: (classe, forma, texto) do selo e a frase do rodapé.
fn situacao(a: &Agente, r: Option<&ag::ResumoAgente>, agora: DateTime<Utc>) -> (&'static str, &'static str, String, String) {
    let ligado = a.oferta == "piloto" && r.is_some_and(|r| r.ligado);
    if !ligado {
        return if a.oferta == "piloto" { ("vazio", "velho", "Desligado".into(), "Sem execução".into()) } else { ("vazio", "velho", "Não ligado".into(), "Sem execução".into()) };
    }
    let r = r.expect("ligado");
    match r.estado.as_deref() {
        Some("executando") => ("aguardando", "aguardando", "Executando".into(), format!("Passo {} de {}", r.passo_atual, r.passos_total)),
        Some("pausada") => ("pausado", "pausado", "Pausada".into(), format!("Passo {} de {}", r.passo_atual, r.passos_total)),
        Some("falhou") => ("falha", "falha", "Falhou".into(), format!("Parou no passo {} de {}", r.passo_atual, r.passos_total)),
        Some(_) => ("sucesso", "sucesso", "Ocioso".into(), format!("Última execução {}", r.terminada_em.map(|d| tempo::relativo(d, agora)).unwrap_or_else(|| "-".into()))),
        None => ("sucesso", "sucesso", "Ocioso".into(), "Nenhuma execução ainda".into()),
    }
}

/// Quando o agente entra: ele é movido por incidente, não por horário.
fn proxima(a: &Agente) -> &'static str {
    match a.slug {
        "reliability" => "quando um incidente abrir",
        "devops" => "quando um incidente abrir, e o resumo do dia",
        _ => "uma vez por dia, na verificação (ou em Rodar agora)",
    }
}

/// "2 alta · 0 média · 1 baixa · 0 info", sempre com texto (nunca só cor).
fn texto_achados(c: &[i64; 4]) -> String {
    format!("{} alta · {} média · {} baixa · {} info", c[0], c[1], c[2], c[3])
}

pub(super) fn cartao_agente(a: &Agente, r: Option<&ag::ResumoAgente>, agora: DateTime<Utc>) -> Markup {
    let (classe, forma, texto, rodape) = situacao(a, r, agora);
    let ligado = a.oferta == "piloto" && r.is_some_and(|r| r.ligado);
    html! {
        article class=(format!("ag-c {}", a.oferta)) {
            header { h3 { a href=(format!("/agentes/{}", a.slug)) { (a.nome) } } (selo_oferta(a)) }
            (selo_estado(classe, forma, &texto))
            p { (a.resumo) }
            @if a.oferta == "piloto" {
                dl class="ag-kv" {
                    div { dt { "Última" } dd { (rodape.trim_start_matches("Última execução ")) } }
                    div { dt { "Próxima" } dd { @if ligado { (proxima(a)) } @else { "desligado" } } }
                    div { dt { "Achados abertos" } dd { (texto_achados(&r.map(|r| r.achados).unwrap_or([0; 4]))) } }
                }
            }
            div class="rodape" { @if a.oferta != "piloto" { span { (rodape) } } span { @if a.oferta == "piloto" { "Sem IA: US$ 0,00" } @else { "Custo: sem medição" } } }
        }
    }
}

fn gravidade_rotulo(g: &str) -> &'static str {
    match g {
        "alta" => "Alta",
        "media" => "Média",
        "baixa" => "Baixa",
        _ => "Info",
    }
}

/// Lista de achados abertos (ou do incidente), com a gravidade em texto.
pub(super) fn lista_achados(v: &[ag::Achado], agora: DateTime<Utc>, titulo: &str) -> Markup {
    html! {
        section class="painel achados" aria-label=(titulo) {
            h2 { (titulo) }
            @if v.is_empty() { p class="mudo" { "Nenhum achado." } }
            ul class="lista-ach" {
                @for a in v {
                    li class=(format!("g-{}", a.gravidade)) {
                        span class="g" { (gravidade_rotulo(&a.gravidade)) }
                        div { b { (a.titulo) }
                            @for l in a.detalhe.lines() { p { (l) } }
                            small { (a.agente) @if let Some(f) = &a.fluxo { " · fluxo " (f) } " · " (tempo::relativo(a.criado_em, agora)) @if a.resolvido_em.is_some() { " · resolvido" } }
                        }
                    }
                }
            }
        }
    }
}

pub(super) async fn agentes_pagina(State(st): S, p: Painel) -> Response {
    let cli = cli!(st);
    let resumos = tenta!(ag::resumos(&cli, p.org()).await);
    let agora = st.agora();
    let corpo = html! {
        div class="cab" {
            span class="migalha" { "Oferta de agentes" }
            h1 { "Agentes" }
            p { "Cinco agentes, cada um com um estado de oferta honesto. Os cinco existem como piloto e trabalham com o que a Tower já recebe: Reliability e DevOps entram por incidente; Operations, Security e FinOps rodam uma vez por dia. Todos só leem e sugerem." }
        }
        div class="lista-ag" {
            @for a in AGENTES {
                article class=(format!("ag-linha {}", a.oferta)) {
                    div { h2 { (a.nome) } (selo_oferta(a)) }
                    div {
                        p { (a.resumo) }
                        p class="mudo" { (a.faz) }
                    }
                    @let r = resumos.iter().find(|r| r.slug == a.slug);
                    @let (_, _, estado, rodape) = situacao(a, r, agora);
                    dl {
                        div { dt { "Preenchimento" }
                            dd { div class="preench" role="img" aria-label=(if a.oferta == "piloto" { "Preenchimento resumido: ao vivo" } else { "Preenchimento resumido: nada preenchido" }) {
                                @for i in 0..7 { i class=(if a.oferta == "piloto" && i < 7 { "" } else { "o" }) {} }
                            } (if a.oferta == "piloto" { "Painel ao vivo, com dados reais" } else { "Nada preenchido" }) }
                        }
                        div { dt { "Execuções" } dd { (estado) " · " (rodape) " · " a href=(format!("/agentes/{}", a.slug)) { "Abrir painel" } } }
                        @if a.oferta == "piloto" { div { dt { "Achados abertos" } dd { (texto_achados(&r.map(|r| r.achados).unwrap_or([0; 4]))) } } }
                        div { dt { "Permissões" } dd { a href="/permissoes" { "Ver o que pode e o que não pode" } } }
                    }
                }
            }
        }
    };
    pagina(Some(&p), "Agentes", "/agentes", corpo).into_response()
}

const PODE_LER: &[(&str, &str)] = &[
    ("Fluxos e execuções", "status, duração e código de saída; nunca o log completo"),
    ("Incidentes", "esperado, confirmado e linha do tempo"),
    ("Confiabilidade", "sucesso em 7 e 30 dias e tempo até recuperar"),
    ("GitHub dos repositórios liberados", "deploys, execuções de CI e comparação de commits, só leitura"),
    ("Tokens, cofre e acessos (Security)", "nome, escopo, validade e uso; nunca o segredo, o hash nem o IP completo"),
    ("Custo informado e uso da Tower (FinOps)", "tempo de execução, custo e tokens que o fluxo informa, ciclos de verificação"),
];

const BLOQUEADO: &[(&str, &str)] = &[
    ("Rodar ou pausar fluxos", "comando só por pessoa com papel operador ou dono"),
    ("Escrever em repositório", "não existe ferramenta de escrita; o cliente só faz GET"),
    ("Ler o segredo de uma credencial", "o segredo é cifrado e só a Tower o usa"),
    ("Usar credencial não liberada", "vale só a lista de agentes de cada conexão"),
    ("Executar ação real", "aprovar só registra a decisão"),
];

pub(super) async fn permissoes_pagina(State(st): S, p: Painel) -> Response {
    let cli = cli!(st);
    let agora = st.agora();
    let creds = if p.info.papel >= Papel::Operador { Some(tenta!(cofre::listar(&cli, p.org()).await)) } else { None };
    let papeis: [(&str, &[(&str, bool)]); 3] = [
        ("Leitor", &[("Ver operação, fluxos, execuções e incidentes", true), ("Rodar, pausar ou anotar fluxos", false), ("Ver conexões", false), ("Gerir tokens e membros", false)]),
        ("Operador", &[("Ver operação, fluxos, execuções e incidentes", true), ("Rodar, pausar ou anotar fluxos e encerrar incidentes", true), ("Ver conexões e a trilha de chamadas", true), ("Gerir tokens e membros", false)]),
        ("Dono", &[("Tudo o que o operador faz", true), ("Criar, girar e revogar conexões", true), ("Gerir tokens, membros e papéis", true), ("Ver a auditoria", true)]),
    ];
    let corpo = html! {
        div class="cab" {
            span class="migalha" { "Quem pode o quê" }
            h1 { "Permissões" }
            p { "Por agente e por papel: o que está liberado e o que está bloqueado. A regra é a mesma no painel e na API." }
        }
        h2 style="margin-top:0" { "Por agente" }
        div class="perm-grade" {
            @for a in AGENTES {
                @let minhas: Vec<&cofre::Linha> = creds.iter().flatten().filter(|c| c.revogado_em.is_none() && c.agentes.iter().any(|x| x.eq_ignore_ascii_case(a.slug))).collect();
                section class="painel" {
                    h2 { (a.nome) " " (selo_oferta(a)) }
                    @if a.oferta == "piloto" {
                        @let internas = ag::ferramentas_internas(a.slug);
                        p class="mudo" { "Ferramentas internas que usa (tudo só leitura): " @for (i, t) in internas.iter().enumerate() { @if i > 0 { ", " } code { (t) } } "." }
                        ul class="perm" {
                            @for (t, d) in PODE_LER { li class="sim" { span { "Pode ler" } div { (t) small { (d) } } } }
                            @for (t, d) in BLOQUEADO { li class="nao" { span { "Bloqueado" } div { (t) small { (d) } } } }
                        }
                        h3 { "Credenciais liberadas" }
                        @if creds.is_none() { p class="mudo" { "Visível para operador e dono." } }
                        @else if minhas.is_empty() { div class="vazio-estado" { (selo_estado("aguardando", "aguardando", "Aguardando liberação")) p { "Nenhuma conexão liberada para este agente: ele só lê o que o painel já mostra. " a href="/conexoes" { "Abrir conexões" } } } }
                        @else {
                            ul class="perm" { @for c in &minhas { li class=(if c.ativa(agora) { "sim" } else { "nao" }) { span { (if c.ativa(agora) { "Liberada" } else { "Bloqueada" }) } div { a href=(format!("/conexoes/{}", c.id)) { (c.nome) } small { (c.escopos.join(", ")) } (super::conexoes::selo_cred(c, agora)) } } } }
                        }
                    } @else {
                        ul class="perm" {
                            li class="nao" { span { "Bloqueado" } div { "Tudo" small { "Este agente não está ligado: não tem token, credencial nem ferramenta." } } }
                        }
                    }
                }
            }
        }
        h2 { "Por papel" }
        div class="perm-grade" {
            @for (nome, itens) in papeis {
                section class="painel" {
                    h2 { (nome) @if nome.to_lowercase() == p.info.papel.texto() { " " span class="fic" { "seu papel" } } }
                    ul class="perm" { @for (t, v) in itens.iter() { li class=(if *v { "sim" } else { "nao" }) { span { (if *v { "Pode" } else { "Bloqueado" }) } div { (t) } } } }
                }
            }
        }
    };
    pagina(Some(&p), "Permissões", "/permissoes", corpo).into_response()
}

fn host(h: &HeaderMap) -> String {
    h.get(header::HOST).and_then(|v| v.to_str().ok()).filter(|v| !v.is_empty() && v.len() < 200 && v.bytes().all(|b| b.is_ascii_alphanumeric() || b"-.:".contains(&b))).unwrap_or("<seu-painel>").to_string()
}

pub(super) async fn conectar_pagina(State(st): S, p: Painel, h: HeaderMap) -> Response {
    let cli = cli!(st);
    let fluxos = tenta!(dados::resumos(&cli, p.org()).await).len();
    let dom = host(&h);
    let esquema = if dom.starts_with("localhost") || dom.starts_with("127.") { "http" } else { "https" };
    let base = format!("{esquema}://{dom}");
    let curl = format!("curl -X POST {base}/api/ingest \\\n  -H 'Authorization: Bearer <SEU_TOKEN_DE_INGESTAO>' \\\n  -H 'Content-Type: application/json' \\\n  -d '{{\"fluxos\":[{{\"slug\":\"meu-fluxo\",\"nome\":\"Meu fluxo\",\"agenda\":\"0 9 * * *\"}}],\"execucoes\":[{{\"chave\":\"2026-01-01T09:00\",\"fluxo\":\"meu-fluxo\",\"inicio\":\"2026-01-01T09:00:00Z\",\"fim\":\"2026-01-01T09:02:10Z\",\"status\":\"sucesso\",\"codigo_saida\":0}}]}}'");
    let batimento = format!("# no fim do job do cron: avisa que ele ainda está vivo\n0 9 * * * /caminho/do/job.sh && curl -fsS -X POST {base}/api/ingest \\\n  -H 'Authorization: Bearer <SEU_TOKEN_DE_INGESTAO>' \\\n  -H 'Content-Type: application/json' \\\n  -d \"{{\\\"batimentos\\\":[{{\\\"fluxo\\\":\\\"meu-fluxo\\\",\\\"visto_em\\\":\\\"$(date -u +%FT%TZ)\\\"}}]}}\"");
    let agente = format!("# ~/.config/tower/agent.toml\nurl = \"{base}\"\ntoken = \"<SEU_TOKEN_DE_INGESTAO>\"\n\n# crontab: sincroniza a cada 15 minutos (deixa o banco hibernar entre ciclos)\n*/15 * * * * $HOME/.cargo/bin/tower-agent sincronizar");
    let dono = p.info.papel == Papel::Dono;
    let corpo = html! {
        div class="cab" {
            span class="migalha" { "Três formas reais de ligar um fluxo" }
            h1 { "Conectar" }
            p { "Escolha a forma que combina com o seu job. Todas usam um token de ingestão da sua organização."
                @if dono { " Crie o token em " a href="/config/tokens" { "Tokens" } "." } @else { " Quem é dono da organização cria o token em Tokens." } }
        }
        @if fluxos == 0 {
            div class="aviso" role="status" { b { "Aguardando o primeiro evento." } " Esta organização ainda não recebeu nenhum fluxo. Assim que o primeiro chegar, ele aparece na " a href="/" { "Operação" } "." }
        } @else {
            p class="mudo" style="margin-bottom:16px" { (plural(fluxos, "fluxo recebido", "fluxos recebidos")) ". Você pode ligar outros pelas formas abaixo." }
        }
        div class="painel" {
            div class="passo" { span class="n" { "1" } h3 { "Agente local" } p class="sub" { "Roda no servidor dos jobs, descobre os fluxos e manda execuções e logs sozinho." }
                div class="copiar" { span class="rotulo" { "Configuração" } pre { (agente) } } }
            div class="passo" { span class="n" { "2" } h3 { "Chamada direta à API" } p class="sub" { "Qualquer script manda um evento com curl. Um POST por execução." }
                div class="copiar" { span class="rotulo" { "Terminal" } pre { (curl) } } }
            div class="passo" { span class="n" { "3" } h3 { "Batimento de cron" } p class="sub" { "Para um job que já existe: no fim dele, um curl diz que rodou. Se o batimento não vier no horário, o fluxo vira Vencido." }
                div class="copiar" { span class="rotulo" { "Crontab" } pre { (batimento) } } }
        }
        p class="discreto" { span class="selo planejado" { "Planejado" } " Webhook do GitHub Actions, conector de banco e fila: ainda não existem." }
    };
    pagina(Some(&p), "Conectar", "/conectar", corpo).into_response()
}

// ---------- painel do agente (sempre visível) ----------

const SCRIPT_VIVO: &str = "(function(){document.querySelectorAll('.ag-vivo').forEach(function(b){if(!b.querySelector('[data-vivo]'))return;\
var u=b.getAttribute('data-url'),t=setInterval(function(){fetch(u,{credentials:'same-origin'}).then(function(r){if(!r.ok)throw 0;return r.text()})\
.then(function(h){b.innerHTML=h;if(!b.querySelector('[data-vivo]'))clearInterval(t)}).catch(function(){clearInterval(t)})},2000)})})();";

pub(super) fn novo_nonce() -> String {
    use rand_core::{OsRng, RngCore};
    let mut b = [0u8; 16];
    OsRng.fill_bytes(&mut b);
    hex::encode(b)
}

pub(super) fn com_csp(mut r: Response, nonce: &str) -> Response {
    let csp = format!("default-src 'self'; style-src 'unsafe-inline'; script-src 'nonce-{nonce}'; font-src 'self'; img-src 'self' data:; form-action 'self'; connect-src 'self'");
    if let Ok(v) = HeaderValue::from_str(&csp) {
        r.headers_mut().insert(header::CONTENT_SECURITY_POLICY, v);
    }
    r
}

pub(super) fn script_vivo(nonce: &str) -> Markup {
    html! { script nonce=(nonce) { (PreEscaped(SCRIPT_VIVO)) } }
}

fn estado_exec(x: &str) -> (&'static str, &'static str, &'static str) {
    match x {
        "executando" => ("aguardando", "aguardando", "Executando"),
        "concluida" => ("sucesso", "sucesso", "Concluída"),
        "falhou" => ("falha", "falha", "Falhou"),
        _ => ("pausado", "pausado", "Pausada"),
    }
}

fn dur_s(ms: Option<i32>) -> String {
    match ms {
        Some(m) => format!("{:.1} s", m as f64 / 1000.0).replace('.', ","),
        None => "-".into(),
    }
}

/// Conteúdo que se atualiza sozinho: o painel inteiro da execução.
pub(super) fn painel_exec(x: &ag::Execucao, agora: DateTime<Utc>, pode: bool, dono: bool, slug: &str) -> Markup {
    let (classe, forma, rotulo) = estado_exec(&x.estado);
    let fim = x.terminada_em.unwrap_or(agora);
    let secs = (fim - x.iniciada_em).num_milliseconds().max(0) as f64 / 1000.0;
    let ver = |p: &ag::Passo| p.estado != "pendente";
    let analise = x.passos.iter().find(|p| p.ferramenta.as_deref() == Some("analise.local") && p.estado == "ok").and_then(|p| p.resultado.clone());
    let nome_ag = AGENTES.iter().find(|a| a.slug == x.agente).map_or(x.agente.as_str(), |a| a.nome);
    let falho = x.passos.iter().find(|p| p.estado == "falhou");
    let base = format!("/agentes/{slug}/execucoes/{}", x.id);
    html! {
        @if x.estado == "executando" { span hidden data-vivo="1" {} }
        section class=(if x.estado == "falhou" { "ag-pa ruim" } else { "ag-pa" }) aria-label="Painel do agente" {
            header class="ag-ph" {
                b { "Agente " (nome_ag) } span class="selo piloto" { "Piloto" } (selo_estado(classe, forma, rotulo))
                span class="ao-vivo" { @if x.estado == "executando" { "Atualiza a cada 2 s · " } a href=(format!("/agentes/{slug}?execucao={}", x.id)) { "Atualizar" } }
            }
            div class="ag-pb" {
                div class="ag-col" {
                    span class="rot" { "Objetivo desta execução" }
                    p class="obj" { (x.objetivo) }
                    div class="kv4" {
                        div { b { "Passo " (x.passo_atual) " de " (x.passos_total) } small { "passo atual" } }
                        div { b { (tempo::duracao_curta(secs)) } small { "tempo de execução" } }
                        div { b { "US$ " (format!("{:.2}", x.custo_usd).replace('.', ",")) } small { "sem IA nesta execução" } }
                        div { b { (x.tokens) } small { "tokens: sem IA, nenhum modelo chamado" } }
                    }
                    div class="prog" role="img" aria-label=(format!("Passo {} de {}", x.passo_atual, x.passos_total)) {
                        @for p in &x.passos { i class=(match p.estado.as_str() { "ok" => "d", "executando" => "c", "falhou" => "x", "pulado" => "s", _ => "" }) {} }
                    }
                    @if let Some(f) = falho {
                        div class="razao" { b { "Onde parou. " } "Passo " (f.ordem) " de " (x.passos_total) ": " (f.titulo.to_lowercase()) ". " b { "Por quê. " } (com_ponto(f.resultado.as_deref().unwrap_or_default())) " Nada foi alterado." }
                    }
                    @if let Some(n) = &x.proxima_acao { div class="prox" { b { "Próxima ação" } (n) } }
                    div class="btns" {
                        @if pode && x.estado == "executando" { form method="post" action=(format!("{base}/pausar")) { button type="submit" { "Pausar agente" } } }
                        @if pode && x.estado == "pausada" { form method="post" action=(format!("{base}/retomar")) { button type="submit" { "Retomar" } } }
                        @if pode && x.estado == "falhou" { form method="post" action=(format!("{base}/retomar")) { button type="submit" { "Tentar de novo" } } }
                        @if let Some(c) = falho.and_then(|f| f.credencial_id) { @if pode { a class="botao pq" href=(format!("/conexoes/{c}")) { "Girar credencial" } } }
                        @if dono { a href="/auditoria" { "Ver trilha de auditoria" } }
                        @if x.alvo_tipo == "incidente" { a href=(format!("/incidentes/{}", x.alvo_id)) { "Abrir incidente #" (x.alvo_id) } }
                    }
                }
                div class="ag-col" {
                    span class="rot" { "Passo a passo" }
                    ol class="passos-l" {
                        @for p in &x.passos {
                            li class=(match p.estado.as_str() { "ok" => "d", "executando" => "c", "falhou" => "x", "pulado" => "s", _ => "f" }) {
                                span class="n" { (p.ordem) }
                                div { b { (p.titulo) }
                                    span class="s" { (p.ferramenta.clone().unwrap_or_default())
                                        @if let Some(n) = &p.credencial_nome { " · credencial " (n) }
                                        @match p.estado.as_str() { "executando" => { " · em andamento" } "pendente" => {} _ => { @if let Some(r) = &p.resultado { " · " (r.lines().next().unwrap_or("")) } } } } }
                            }
                        }
                    }
                }
            }
            div class="ag-pb ag-baixo" {
                div class="ag-col" {
                    span class="rot" { "Ferramentas chamadas" }
                    div class="rolagem" tabindex="0" role="group" aria-label="Ferramentas chamadas (role para ver tudo)" {
                        table class="tabela tc" {
                            thead { tr { th { "#" } th { "Ferramenta" } th { "Credencial usada" } th { "Escopo" } th { "Resultado" } th class="num" { "Tempo" } } }
                            tbody {
                                @for p in x.passos.iter().filter(|p| ver(p) && p.ferramenta.is_some()) {
                                    tr {
                                        td data-r="#" { (p.ordem) }
                                        td data-r="Ferramenta" { code { (p.ferramenta.clone().unwrap_or_default()) } }
                                        td data-r="Credencial" { @if let Some(n) = &p.credencial_nome { b { (n) } " · ····" (p.credencial_final4.clone().unwrap_or_default()) } @else { "interna, sem credencial externa" } }
                                        td data-r="Escopo" { (p.escopo.clone().unwrap_or_default()) }
                                        td data-r="Resultado" { (match p.estado.as_str() { "executando" => "em andamento".to_string(), _ => p.resultado.clone().unwrap_or_default().lines().next().unwrap_or("").to_string() }) }
                                        td class="num" data-r="Tempo" { (dur_s(p.ms)) }
                                    }
                                }
                            }
                        }
                    }
                }
                div class="ag-col" {
                    span class="rot" { "Evidências coletadas" }
                    @if x.evidencias.is_empty() { p class="mudo" { "Nenhuma ainda." } }
                    div class="chips" { @for ev in &x.evidencias { span class="chip-id" { b { (ev.codigo) } span { (ev.descricao) } } } }
                }
            }
            @if let Some(a) = analise {
                div class="ag-pb" { div class="ag-col analise" { span class="rot" { "Análise (fatos, hipóteses e incertezas)" } @for l in a.lines() { p { (l) } } } }
            }
        }
    }
}

/// Envolve o painel no bloco que o script troca a cada 2 s.
pub(super) fn bloco_vivo(x: &ag::Execucao, agora: DateTime<Utc>, pode: bool, dono: bool, slug: &str) -> Markup {
    html! { div class="ag-vivo" data-url=(format!("/agentes/{slug}/fragmento?execucao={}", x.id)) { (painel_exec(x, agora, pode, dono, slug)) } }
}

#[derive(Deserialize)]
pub(super) struct ExecQ {
    execucao: Option<i64>,
    aviso: Option<String>,
}

fn nao_ligado(a: &Agente) -> Markup {
    html! {
        section class="ag-nl" {
            h2 { (a.nome) " " (selo_oferta(a)) }
            (selo_estado("vazio", "velho", "Não ligado"))
            p { "Ainda não existe. Quando existir, o painel terá estes mesmos campos: objetivo, passo, ferramentas com credencial e escopo, evidências, custo e próxima ação." }
            p { (a.resumo) }
            p class="mudo" { "Sem execução. US$ 0,00." }
        }
    }
}

pub(super) async fn agente_pagina(State(st): S, p: Painel, Path(slug): Path<String>, Query(q): Query<ExecQ>) -> Response {
    let Some(a) = AGENTES.iter().find(|a| a.slug == slug) else { return pagina_erro(StatusCode::NOT_FOUND, "Agente não encontrado.") };
    let agora = st.agora();
    let pode = p.info.papel >= Papel::Operador;
    let dono = p.info.papel == Papel::Dono;
    let cab = |sub: &str| html! {
        div class="cab" {
            span class="migalha" { a href="/agentes" { "Agentes" } " · " (a.nome) @if p.info.demo { " " span class="fic" { "Cenário simulado" } } }
            h1 { "O que o agente está fazendo agora" }
            p { (sub) }
        }
    };
    if a.oferta != "piloto" {
        let corpo = html! { (cab("Objetivo, passo, ferramentas com a credencial usada, evidências, custo e próxima ação. Sempre à vista, nunca uma caixa preta.")) (nao_ligado(a)) };
        return pagina(Some(&p), a.nome, "/agentes", corpo).into_response();
    }
    let cli = cli!(st);
    let ligado = tenta!(ag::ligado(&cli, p.org(), a.slug).await);
    let exec = match q.execucao {
        Some(id) => tenta!(ag::detalhe(&cli, p.org(), id).await),
        None => tenta!(ag::ultima(&cli, p.org(), a.slug).await),
    };
    let sub = "Objetivo, passo, ferramentas com a credencial usada, evidências, custo e próxima ação. Sempre à vista, nunca uma caixa preta.";
    let periodico = ag::PERIODICOS.contains(&a.slug);
    let controle = html! {
        @if pode && periodico && ligado {
            form class="painel" method="post" action=(format!("/agentes/{slug}/rodar")) {
                h2 { "Rodar agora" }
                p class="mudo" { "A verificação diária já roda sozinha (se a última execução tem mais de 20 h). Aqui você pede uma execução imediata; fica na auditoria." }
                button type="submit" { "Rodar agora" }
            }
        }
        @if pode {
            form class="painel" method="post" action=(format!("/agentes/{slug}/ligar")) {
                h2 { (a.nome) (if ligado { " ligado nesta organização" } else { " desligado nesta organização" }) }
                @if periodico { p class="mudo" { "Uma vez por dia o agente lê o que a Tower já recebe e escreve os achados. Só lê e sugere; sem IA, custo zero." } }
                @else { p class="mudo" { "Ao abrir um incidente (falha, atraso ou lote parcial), o agente investiga com o que a Tower já recebe e escreve a análise. Só lê e sugere; sem IA, custo zero." } }
                input type="hidden" name="ligado" value=(if ligado { "0" } else { "1" });
                button type="submit" { (if ligado { "Desligar o agente" } else { "Ligar o agente" }) }
            }
        }
    };
    let escolhida = exec.as_ref().filter(|_| ligado || q.execucao.is_some());
    let completo = escolhida.filter(|x| q.execucao.is_some() || x.estado != "concluida");
    let ocioso = ligado && completo.is_none();
    let vivo = completo.is_some_and(|x| x.estado == "executando");
    let achados = tenta!(ag::achados_abertos(&cli, p.org(), Some(a.slug)).await);
    let usos_orc = if a.slug == "finops" { tenta!(crate::orcamento::uso_do_mes(&cli, p.org(), agora).await) } else { Vec::new() };
    let nonce = novo_nonce();
    let corpo = html! {
        (cab(sub))
        @if q.aviso.as_deref() == Some("recente") {
            div class="aviso" role="status" { b { "Já existe uma execução recente." } " Este agente já rodou há menos de 5 minutos (ou ainda está executando), então nenhuma outra foi criada. Veja o resultado abaixo." }
        }
        @if !ligado && completo.is_none() {
            div class="ag-nl" { (selo_estado("vazio", "velho", "Desligado")) p { "O " (a.nome) " está desligado nesta organização: nenhuma execução nova é criada." } p class="mudo" { "Sem execução em andamento. Custo: US$ 0,00." } }
        } @else if ocioso {
            div class="ag-ocioso" {
                (selo_estado("sucesso", "sucesso", "Ocioso"))
                @if let Some(x) = escolhida {
                    p { b { "Última execução" } br; (quando(x.terminada_em.unwrap_or(x.iniciada_em), agora)) " · " (x.objetivo) " · " (ag::plural(x.evidencias.len(), "evidência", "evidências")) " · US$ 0,00 (sem IA)" }
                    p { a href=(format!("/agentes/{slug}?execucao={}", x.id)) { "Ver última execução" } }
                } @else if periodico { p { "Nenhuma execução ainda. O agente roda na próxima verificação, ou agora em Rodar agora." } }
                @else { p { "Nenhuma execução ainda. O agente roda quando um incidente abre." } }
                p { b { "Próxima." } @if periodico { " Entra " (proxima(a)) ". " } @else { " Sem horário fixo: entra " (proxima(a)) ". " } b { "Nada em andamento." } " Nenhuma ferramenta sendo chamada." }
            }
        }
        @if let Some(x) = completo { (bloco_vivo(x, agora, pode, dono, &slug)) }
        @if a.slug == "finops" { (super::fluxo_painel::secao_finops(&usos_orc)) }
        (lista_achados(&achados, agora, "Achados abertos"))
        (controle)
        @if vivo { (script_vivo(&nonce)) }
    };
    let r = pagina(Some(&p), a.nome, "/agentes", corpo).into_response();
    if vivo { com_csp(r, &nonce) } else { r }
}

pub(super) async fn agente_fragmento(State(st): S, p: Painel, Path(slug): Path<String>, Query(q): Query<ExecQ>) -> Response {
    let cli = cli!(st);
    let Some(id) = q.execucao else { return StatusCode::NOT_FOUND.into_response() };
    let Some(x) = tenta!(ag::detalhe(&cli, p.org(), id).await) else { return StatusCode::NOT_FOUND.into_response() };
    let m = painel_exec(&x, st.agora(), p.info.papel >= Papel::Operador, p.info.papel == Papel::Dono, &slug);
    (StatusCode::OK, [(header::CONTENT_TYPE, "text/html; charset=utf-8")], m.into_string()).into_response()
}

#[derive(Deserialize)]
pub(super) struct LigarForm {
    #[serde(default)]
    ligado: String,
}

pub(super) async fn agente_ligar(State(st): S, p: Painel, Path(slug): Path<String>, Form(f): Form<LigarForm>) -> Response {
    exigir!(p, Papel::Operador);
    let cli = cli!(st);
    if !tenta!(ag::definir_ligado(&cli, p.org(), &slug, f.ligado == "1", p.usuario()).await) {
        return pagina_erro(StatusCode::BAD_REQUEST, "Este agente não pode ser ligado hoje.");
    }
    Redirect::to(&format!("/agentes/{slug}")).into_response()
}

pub(super) async fn agente_rodar(State(st): S, p: Painel, Path(slug): Path<String>) -> Response {
    exigir!(p, Papel::Operador);
    let cli = cli!(st);
    let agora = st.agora();
    match tenta!(ag::rodar_agora(&cli, p.org(), &slug, p.usuario(), agora).await) {
        ag::Rodar::Criada(id) => {
            let d = ag::Deps { chave: st.chave_cofre(), github: &st.github };
            tenta!(ag::processar_org(&cli, p.org(), &d, agora).await);
            Redirect::to(&format!("/agentes/{slug}?execucao={id}")).into_response()
        }
        ag::Rodar::Recente(id) => Redirect::to(&format!("/agentes/{slug}?execucao={id}&aviso=recente")).into_response(),
        ag::Rodar::Nao => pagina_erro(StatusCode::BAD_REQUEST, "Este agente não roda sob demanda ou está desligado."),
    }
}

pub(super) async fn agente_pausar(State(st): S, p: Painel, Path((slug, id)): Path<(String, i64)>) -> Response {
    exigir!(p, Papel::Operador);
    let cli = cli!(st);
    tenta!(ag::pausar(&cli, p.org(), id, p.usuario()).await);
    Redirect::to(&format!("/agentes/{slug}?execucao={id}")).into_response()
}

pub(super) async fn agente_retomar(State(st): S, p: Painel, Path((slug, id)): Path<(String, i64)>) -> Response {
    exigir!(p, Papel::Operador);
    let cli = cli!(st);
    if tenta!(ag::retomar(&cli, p.org(), id, p.usuario()).await) {
        let d = ag::Deps { chave: st.chave_cofre(), github: &st.github };
        tenta!(ag::processar_org(&cli, p.org(), &d, st.agora()).await);
    }
    Redirect::to(&format!("/agentes/{slug}?execucao={id}")).into_response()
}

/// Termina a frase com ponto quando ela ainda não tem pontuação final.
fn com_ponto(t: &str) -> String {
    let t = t.trim_end();
    if t.is_empty() || t.ends_with(['.', '!', '?']) { t.to_string() } else { format!("{t}.") }
}
