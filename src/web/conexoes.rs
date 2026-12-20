//! Telas do cofre: `/conexoes` (lista), assistente do GitHub em 3 passos e trilha de chamadas de cada credencial.
//! O segredo entra por formulário, é cifrado na hora e nunca mais aparece (só os 4 últimos caracteres).

use super::*;
use crate::cofre;
use crate::ferramentas::github::{self as gh, Uso};

fn cofre_desligado() -> Response {
    pagina_erro(StatusCode::SERVICE_UNAVAILABLE, "O cofre está desligado: defina TOWER_CHAVE_COFRE (32 bytes em base64) no servidor.")
}

fn rotulo_tipo(t: &str) -> &'static str {
    match t {
        "github" => "GitHub",
        "http" => "HTTP",
        "postgres" => "Postgres",
        "whatsapp_web" => "WhatsApp Web",
        _ => "Outro",
    }
}

fn selo_tipo(t: &str) -> Markup {
    html! {
        (rotulo_tipo(t))
        @if t == "whatsapp_web" { " " span class="pilula p-pendente" { "Conexão não oficial" } }
    }
}

fn aviso_cofre(ligado: bool) -> Markup {
    html! {
        @if !ligado {
            p class="aviso" role="status" { "Cofre desligado: o servidor não tem TOWER_CHAVE_COFRE. Nenhum segredo é salvo nem usado até a chave existir." }
        }
    }
}

/// Estado da credencial por texto, forma e cor; "aguardando" e "dado velho" quando falta ou passou do esperado.
pub(super) fn selo_cred(l: &cofre::Linha, agora: DateTime<Utc>) -> Markup {
    let est = l.estado(agora);
    let (classe, forma) = match est.as_str() {
        "revogada" => ("pausado", "pausado"),
        "vencida" => ("atrasado", "atrasado"),
        "falhando" => ("falha", "falha"),
        "ok" => ("sucesso", "sucesso"),
        _ => ("parcial", "parcial"),
    };
    html! {
        span class="selos" {
            (selo_estado(classe, forma, &est))
            @if l.ativa(agora) {
                @match l.ultimo_uso {
                    None => { (selo_estado("aguardando", "aguardando", "Aguardando primeiro uso")) }
                    Some(u) if (agora - u).num_days() >= 7 => { (selo_estado("velho", "velho", &format!("Dado velho: sem uso há {} d", (agora - u).num_days()))) }
                    _ => {}
                }
            }
        }
    }
}

pub(super) async fn lista(State(st): S, p: Painel) -> Response {
    exigir!(p, Papel::Operador);
    let cli = cli!(st);
    let linhas = tenta!(cofre::listar(&cli, p.org()).await);
    let agora = st.agora();
    let dono = p.info.papel == Papel::Dono;
    let corpo = html! {
        div class="cab-op" {
            div {
                p class="migalha" { (p.info.org_nome) " · " (plural(linhas.len(), "conexão", "conexões")) @if p.info.demo { span class="fic" { "Cenário simulado" } } }
                h1 { "Conexões" }
                p { "Credenciais que a Tower guarda cifradas e usa em nome dos agentes. O segredo nunca é mostrado depois de salvo." }
            }
            @if dono && st.chave_cofre().is_some() { a class="botao sinal" href="/conexoes/nova/github" { "Nova conexão GitHub" } }
        }
        (aviso_cofre(st.chave_cofre().is_some()))
        @if linhas.is_empty() {
            div class="painel vazio-estado" {
                b { "Nenhuma conexão ainda" }
                p { "Quando um agente precisar de uma credencial, ela entra aqui cifrada, com o que ele pode fazer e a trilha de cada uso." }
                @if dono && st.chave_cofre().is_some() { a class="botao sinal" href="/conexoes/nova/github" { "Criar a primeira conexão" } }
            }
        } @else {
        div class="painel tab" {
            table class="tabela" {
                thead { tr { th { "Nome" } th { "Tipo" } th { "Escopos" } th { "Agentes" } th { "Último uso" } th { "Chamadas 24 h" } th { "Estado" } th { "" } } }
                tbody {
                    @for l in &linhas {
                        tr {
                            td data-r="Nome" { a href=(format!("/conexoes/{}", l.id)) { (l.nome) } " " span class="mudo" { "(termina em " (l.final4) ")" } }
                            td data-r="Tipo" { (selo_tipo(&l.tipo)) }
                            td data-r="Escopos" { (l.escopos.join(", ")) }
                            td data-r="Agentes" { (l.agentes.join(", ")) }
                            td data-r="Último uso" { (quando_opt(l.ultimo_uso, agora)) }
                            td data-r="Chamadas 24 h" class="num" { (l.chamadas_24h) }
                            td data-r="Estado" { (selo_cred(l, agora)) }
                            td data-r="" {
                                @if dono && l.ativa(agora) && st.chave_cofre().is_some() {
                                    form method="post" action=(format!("/conexoes/{}/girar", l.id)) {
                                        label class="so-leitor" for=(format!("g{}", l.id)) { "Novo segredo" }
                                        input type="password" id=(format!("g{}", l.id)) name="segredo" autocomplete="off" required placeholder="novo segredo";
                                        button type="submit" { "Girar" }
                                    }
                                }
                                @if dono && l.revogado_em.is_none() {
                                    form method="post" action=(format!("/conexoes/{}/revogar", l.id)) { button type="submit" { "Revogar" } }
                                }
                            }
                        }
                    }
                }
            }
        }
        }
    };
    sem_cache(pagina(Some(&p), "Conexões", "/conexoes", corpo).into_response())
}

pub(super) async fn detalhe(State(st): S, p: Painel, Path(id): Path<i64>) -> Response {
    exigir!(p, Papel::Operador);
    let cli = cli!(st);
    let Some(c) = tenta!(cofre::obter(&cli, p.org(), id).await) else { return nao_encontrado().await };
    let trilha = tenta!(cofre::trilha(&cli, p.org(), id).await);
    let agora = st.agora();
    let corpo = html! {
        div class="cab" { h1 { (c.nome) } p { (selo_tipo(&c.tipo)) " · termina em " (c.final4) " · " (selo_cred(&c, agora)) } }
        div class="painel" {
            h2 { "Acesso" }
            p { "Escopos: " (c.escopos.join(", ")) }
            p { "Agentes que podem usar: " @if c.agentes.is_empty() { "nenhum" } @else { (c.agentes.join(", ")) } }
            @if let Some(m) = &c.ultimo_erro { p class="aviso" { "Último erro: " (m) @if let Some(t) = c.ultimo_erro_em { " (" (tempo::curto(t)) ")" } } }
        }
        div class="painel tab" {
            h2 { "Últimas " (trilha.len()) " chamadas" }
            table class="tabela" {
                thead { tr { th { "Quando" } th { "Agente" } th { "Ferramenta" } th { "Parâmetros" } th { "Resultado" } th { "Ok" } th { "ms" } } }
                tbody {
                    @for t in &trilha {
                        tr {
                            td data-r="Quando" { (quando(t.em, agora)) }
                            td data-r="Agente" { (t.agente) }
                            td data-r="Ferramenta" { (t.ferramenta) }
                            td data-r="Parâmetros" { code { (t.parametros.to_string()) } }
                            td data-r="Resultado" { (t.resultado) }
                            td data-r="Ok" { @if t.ok { "sim" } @else { "não" } }
                            td data-r="ms" class="num" { (t.ms) }
                        }
                    }
                    @if trilha.is_empty() { tr { td colspan="7" data-r="" class="mudo" { "Nenhuma chamada ainda." } } }
                }
            }
        }
        p { a class="botao" href="/conexoes" { "Voltar às conexões" } }
    };
    sem_cache(pagina(Some(&p), "Conexão", "/conexoes", corpo).into_response())
}

// ---------- assistente GitHub ----------

fn passos(atual: u8) -> Markup {
    html! {
        ol class="passos" {
            @for (n, t) in [(1u8, "Colar o token"), (2, "Escolher repositórios"), (3, "Testar a conexão")] {
                li aria-current=[(n == atual).then_some("step")] { (n) ". " (t) }
            }
        }
    }
}

pub(super) async fn nova_form(State(st): S, p: Painel) -> Response {
    exigir!(p, Papel::Dono);
    let ligado = st.chave_cofre().is_some();
    let corpo = html! {
        div class="cab" { h1 { "Nova conexão GitHub" } (passos(1)) }
        (aviso_cofre(ligado))
        @if ligado {
            div class="painel" {
                p { "Crie no GitHub um token fine-grained só com permissão de leitura (Contents, Actions, Deployments, Metadata) nos repositórios que o agente pode ver." }
                form method="post" action="/conexoes/nova/github" autocomplete="off" {
                    p { label for="nome" { "Nome da conexão" } }
                    p { input type="text" id="nome" name="nome" maxlength="80" required; }
                    p { label for="segredo" { "Token" } }
                    p { input type="password" id="segredo" name="segredo" maxlength="400" required autocomplete="off"; }
                    p { label for="dias" { "Validade em dias (vazio: não vence)" } }
                    p { input type="number" id="dias" name="dias" min="1" max="3650"; }
                    button class="primario" type="submit" { "Guardar e continuar" }
                }
            }
        }
    };
    sem_cache(pagina(Some(&p), "Nova conexão GitHub", "/conexoes", corpo).into_response())
}

#[derive(Deserialize)]
pub(super) struct NovaForm {
    nome: String,
    segredo: String,
    #[serde(default)]
    dias: String,
}

pub(super) async fn nova_criar(State(st): S, p: Painel, Form(f): Form<NovaForm>) -> Response {
    exigir!(p, Papel::Dono);
    let Some(chave) = st.chave_cofre() else { return cofre_desligado() };
    let nome = f.nome.trim().to_string();
    let segredo = f.segredo.trim().to_string();
    if nome.is_empty() || nome.chars().count() > 80 || segredo.is_empty() || segredo.chars().count() > 400 || segredo.chars().any(char::is_whitespace) {
        return pagina_erro(StatusCode::BAD_REQUEST, "Informe um nome (até 80 caracteres) e o token (sem espaços, até 400 caracteres).");
    }
    let expira = match f.dias.trim() {
        "" => None,
        d => match d.parse::<i64>() {
            Ok(n) if (1..=3650).contains(&n) => Some(st.agora() + chrono::Duration::days(n)),
            _ => return pagina_erro(StatusCode::BAD_REQUEST, "Validade inválida (1 a 3650 dias)."),
        },
    };
    let cli = cli!(st);
    let escopos = vec!["leitura".to_string()];
    let id = tenta!(
        cofre::criar(&cli, chave, p.org(), Some(p.usuario()), &cofre::NovaCredencial { nome: &nome, tipo: "github", escopos: &escopos, agentes: &[], segredo: &segredo, expira_em: expira }).await
    );
    tenta!(dados::auditar(&cli, p.org(), Some(p.usuario()), None, "conexao_criar", &format!("#{id} {nome}"), json!({ "tipo": "github", "expira_em": expira.map(|e| e.to_rfc3339()) })).await);
    Redirect::to(&format!("/conexoes/nova/github/{id}/repos")).into_response()
}

pub(super) async fn repos_form(State(st): S, p: Painel, Path(id): Path<i64>) -> Response {
    exigir!(p, Papel::Dono);
    let cli = cli!(st);
    let Some(c) = tenta!(cofre::obter(&cli, p.org(), id).await) else { return nao_encontrado().await };
    let corpo = html! {
        div class="cab" { h1 { "Repositórios permitidos" } (passos(2)) }
        div class="painel" {
            p { "Só estes repositórios podem ser consultados com a conexão " b { (c.nome) } ". Um por linha, no formato dono/nome." }
            form method="post" action=(format!("/conexoes/nova/github/{id}/repos")) {
                p { label for="repos" { "Repositórios" } }
                p { textarea id="repos" name="repos" rows="5" cols="40" required { (c.repositorios().join("\n")) } }
                p { label for="agentes" { "Agentes que podem usar (separados por vírgula)" } }
                p { input type="text" id="agentes" name="agentes" maxlength="200" value=(c.agentes.join(", ")); }
                button class="primario" type="submit" { "Continuar" }
            }
        }
    };
    sem_cache(pagina(Some(&p), "Repositórios", "/conexoes", corpo).into_response())
}

#[derive(Deserialize)]
pub(super) struct ReposForm {
    repos: String,
    #[serde(default)]
    agentes: String,
}

pub(super) async fn repos_salvar(State(st): S, p: Painel, Path(id): Path<i64>, Form(f): Form<ReposForm>) -> Response {
    exigir!(p, Papel::Dono);
    let mut repos: Vec<String> = Vec::new();
    for l in f.repos.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if !gh::repo_valido(l) {
            return pagina_erro(StatusCode::BAD_REQUEST, "Repositório inválido: use o formato dono/nome, um por linha.");
        }
        if !repos.iter().any(|r| r == l) {
            repos.push(l.to_string());
        }
    }
    let agentes: Vec<String> = f.agentes.split([',', ' ', '\n']).map(str::trim).filter(|a| !a.is_empty()).map(str::to_string).collect();
    let nome_ok = |a: &String| a.len() <= 40 && a.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
    if repos.is_empty() || repos.len() > 20 || agentes.len() > 10 || !agentes.iter().all(nome_ok) {
        return pagina_erro(StatusCode::BAD_REQUEST, "Informe de 1 a 20 repositórios e até 10 agentes (letras, números, - _ .).");
    }
    let cli = cli!(st);
    if !tenta!(cofre::definir_acesso(&cli, p.org(), id, &repos, &agentes).await) {
        return nao_encontrado().await;
    }
    tenta!(dados::auditar(&cli, p.org(), Some(p.usuario()), None, "conexao_acesso", &format!("#{id}"), json!({ "repos": repos, "agentes": agentes })).await);
    Redirect::to(&format!("/conexoes/nova/github/{id}/testar")).into_response()
}

fn tela_teste(p: &Painel, id: i64, nome: &str, resultado: Option<Result<serde_json::Value, String>>) -> Response {
    let corpo = html! {
        div class="cab" { h1 { "Testar a conexão" } (passos(3)) }
        div class="painel" {
            p { "A Tower chama " code { "/user" } " e um dos repositórios liberados de " b { (nome) } ". Só leitura." }
            @match &resultado {
                None => {}
                Some(Ok(v)) => { p class="aviso" role="status" { "Conexão ok. Login: " (v["login"].as_str().unwrap_or("?")) ". Repositórios vistos: " (v["repositorios"].as_array().map_or(0, Vec::len)) "." } }
                Some(Err(m)) => { p class="aviso" role="alert" { "A conexão falhou: " (m) } }
            }
            form method="post" action=(format!("/conexoes/nova/github/{id}/testar")) { button class="primario" type="submit" { "Testar conexão" } }
            p { a class="botao" href=(format!("/conexoes/{id}")) { "Ver a conexão" } }
        }
    };
    sem_cache(pagina(Some(p), "Testar conexão", "/conexoes", corpo).into_response())
}

pub(super) async fn testar_form(State(st): S, p: Painel, Path(id): Path<i64>) -> Response {
    exigir!(p, Papel::Dono);
    let cli = cli!(st);
    let Some(c) = tenta!(cofre::obter(&cli, p.org(), id).await) else { return nao_encontrado().await };
    tela_teste(&p, id, &c.nome, None)
}

pub(super) async fn testar(State(st): S, p: Painel, Path(id): Path<i64>) -> Response {
    exigir!(p, Papel::Dono);
    if st.chave_cofre().is_none() {
        return cofre_desligado();
    }
    let cli = cli!(st);
    let Some(c) = tenta!(cofre::obter(&cli, p.org(), id).await) else { return nao_encontrado().await };
    let uso = Uso { cli: &cli, chave: st.chave_cofre(), github: &st.github, org: p.org(), agente: gh::AGENTE_PAINEL, credencial: id };
    let r = gh::testar_conexao(&uso).await;
    tenta!(dados::auditar(&cli, p.org(), Some(p.usuario()), None, "conexao_testar", &format!("#{id}"), json!({ "ok": r.is_ok() })).await);
    tela_teste(&p, id, &c.nome, Some(r))
}

// ---------- girar e revogar ----------

#[derive(Deserialize)]
pub(super) struct GirarForm {
    segredo: String,
}

pub(super) async fn girar(State(st): S, p: Painel, Path(id): Path<i64>, Form(f): Form<GirarForm>) -> Response {
    exigir!(p, Papel::Dono);
    let Some(chave) = st.chave_cofre() else { return cofre_desligado() };
    let segredo = f.segredo.trim();
    if segredo.is_empty() || segredo.chars().count() > 400 || segredo.chars().any(char::is_whitespace) {
        return pagina_erro(StatusCode::BAD_REQUEST, "Informe o novo token (sem espaços, até 400 caracteres).");
    }
    let cli = cli!(st);
    if tenta!(cofre::girar(&cli, chave, p.org(), id, segredo).await) {
        tenta!(dados::auditar(&cli, p.org(), Some(p.usuario()), None, "conexao_girar", &format!("#{id}"), json!({})).await);
    }
    Redirect::to("/conexoes").into_response()
}

pub(super) async fn revogar(State(st): S, p: Painel, Path(id): Path<i64>) -> Response {
    exigir!(p, Papel::Dono);
    let cli = cli!(st);
    if tenta!(cofre::revogar(&cli, p.org(), id).await) {
        tenta!(dados::auditar(&cli, p.org(), Some(p.usuario()), None, "conexao_revogar", &format!("#{id}"), json!({})).await);
    }
    Redirect::to("/conexoes").into_response()
}
