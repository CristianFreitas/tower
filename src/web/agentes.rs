//! Telas de oferta: `/agentes`, `/permissoes` e `/conectar`. Nada aqui inventa número: o que ainda não existe aparece como "Planejado".

use super::*;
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
    Agente { slug: "reliability", nome: "Reliability", oferta: "piloto", rotulo: "Piloto", resumo: "Confere lotes e execuções contra o esperado, cruza com deploys e sugere o que olhar primeiro.", faz: "Lê fluxos, execuções, incidentes e GitHub (só leitura). Sugere; aprovar só registra." },
    Agente { slug: "devops", nome: "DevOps", oferta: "proximo", rotulo: "Próximo", resumo: "Quando ligar: investiga deploys e pipelines a partir dos incidentes do Reliability.", faz: "Ainda não está ligado." },
    Agente { slug: "operations", nome: "Operations", oferta: "planejado", rotulo: "Planejado", resumo: "Quando ligar: aponta gargalos na fila e chamadas dos outros fluxos que vencem sempre no mesmo horário.", faz: "Proposta, sem código." },
    Agente { slug: "security", nome: "Security", oferta: "planejado", rotulo: "Planejado", resumo: "Quando ligar: revisa permissões e chamadas dos agentes. Hoje as regras de acesso são fixas.", faz: "Proposta, sem código." },
    Agente { slug: "finops", nome: "FinOps", oferta: "planejado", rotulo: "Planejado", resumo: "Quando ligar: mede o custo de infraestrutura e de IA, inclusive dos agentes. Hoje só o total do mês.", faz: "Proposta, sem código." },
];

fn selo_oferta(a: &Agente) -> Markup {
    html! { span class=(format!("selo {}", a.oferta)) { (a.rotulo) } }
}

pub(super) fn cartao_agente(a: &Agente) -> Markup {
    let ligado = a.oferta == "piloto";
    html! {
        article class=(format!("ag-c {}", a.oferta)) {
            header { h3 { (a.nome) } (selo_oferta(a)) }
            (if ligado { selo_estado("pausado", "velho", "Sem execução registrada") } else { selo_estado("vazio", "velho", "Não ligado") })
            p { (a.resumo) }
            div class="rodape" { span { "Sem execução" } span { "Custo: sem medição" } }
        }
    }
}

pub(super) async fn agentes_pagina(State(_st): S, p: Painel) -> Response {
    let corpo = html! {
        div class="cab" {
            span class="migalha" { "Oferta de agentes" }
            h1 { "Agentes" }
            p { "Cinco agentes, cada um com um estado de oferta honesto. Hoje só o Reliability existe como piloto; todos só leem e sugerem." }
        }
        div class="lista-ag" {
            @for a in AGENTES {
                article class=(format!("ag-linha {}", a.oferta)) {
                    div { h2 { (a.nome) } (selo_oferta(a)) }
                    div {
                        p { (a.resumo) }
                        p class="mudo" { (a.faz) }
                    }
                    dl {
                        div { dt { "Preenchimento" }
                            dd { div class="preench" role="img" aria-label=(if a.oferta == "piloto" { "Preenchimento resumido: primeiro corte" } else { "Preenchimento resumido: nada preenchido" }) {
                                @for i in 0..7 { i class=(if a.oferta == "piloto" && i < 2 { "" } else { "o" }) {} }
                            } (if a.oferta == "piloto" { "Primeiro corte; painel detalhado a caminho" } else { "Nada preenchido" }) }
                        }
                        div { dt { "Execuções" } dd { "Sem execução registrada" } }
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
    let agente = format!("# ~/.config/tower/agent.toml\nurl = \"{base}\"\ntoken = \"<SEU_TOKEN_DE_INGESTAO>\"\n\n# crontab: sincroniza a cada minuto\n* * * * * $HOME/.cargo/bin/tower-agent sincronizar");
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
