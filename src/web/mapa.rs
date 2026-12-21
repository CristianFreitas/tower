//! Mapa de dependências (`/mapa`): fluxos por projeto e as "estações compartilhadas" que o texto do comando cita
//! (diretório do projeto, scripts em comum, locks `flock`, hosts de URL). Extração por regras sobre o texto; nada é executado.
//! Duas ou mais falhas de fluxos na mesma estação em 24 h = "causa comum provável".

use super::*;
use std::collections::BTreeMap;

const CSS_MAPA: &str = ".mp-rolagem{overflow-x:auto;border:2px solid var(--ink);background:var(--bg);margin-bottom:20px}\
.mp-rolagem svg{display:block;min-width:820px;width:100%;height:auto}\
.mp-rolagem text{fill:var(--ink);font-family:inherit}\
.mp-rolagem .mudo{fill:var(--ink2)}\
.mp-rolagem a:focus-visible rect{outline:3px solid var(--info)}\
.mp-causa{border:2px solid var(--bad);border-left-width:8px;background:var(--bg);padding:14px 18px;margin-bottom:20px;display:grid;gap:6px}\
.mp-causa b{color:var(--bad)}";

/// Recurso compartilhável citado no comando.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Estacao {
    /// `dir`, `script`, `lock` ou `host`.
    pub tipo: &'static str,
    pub nome: String,
}

impl Estacao {
    pub fn chave(&self) -> String {
        format!("{}:{}", self.tipo, self.nome)
    }
    pub fn rotulo_tipo(&self) -> &'static str {
        match self.tipo {
            "dir" => "Diretório",
            "script" => "Script",
            "lock" => "Lock",
            _ => "Host",
        }
    }
}

const EXT_SCRIPT: &[&str] = &["sh", "js", "mjs", "cjs", "py", "ts", "rb", "pl", "php"];

fn e_atribuicao(w: &str) -> bool {
    w.split_once('=').is_some_and(|(k, _)| !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && !k.starts_with(|c: char| c.is_ascii_digit()))
}

/// Raiz do projeto de um caminho: `/home/<usuario>/<pasta>` quando está em /home; senão a própria pasta (ou a pasta do arquivo).
fn raiz(caminho: &str, arquivo: bool) -> String {
    let segs: Vec<&str> = caminho.split('/').filter(|s| !s.is_empty()).collect();
    if segs.first() == Some(&"home") && segs.len() >= 3 {
        return format!("/{}", segs[..3].join("/"));
    }
    let n = if arquivo { segs.len().saturating_sub(1) } else { segs.len() };
    format!("/{}", segs[..n].join("/"))
}

fn juntar(cwd: Option<&str>, rel: &str) -> String {
    let rel = rel.strip_prefix("./").unwrap_or(rel);
    match cwd {
        Some(c) => format!("{}/{rel}", c.trim_end_matches('/')),
        None => rel.to_string(),
    }
}

fn limpa(w: &str) -> &str {
    w.trim_matches(|c| matches!(c, '"' | '\'' | '`' | '(' | ')' | '{' | '}' | ','))
}

/// Estações citadas num comando, na ordem em que aparecem e sem repetir. Só lê o texto.
pub fn estacoes(comando: &str) -> Vec<Estacao> {
    let mut out: Vec<Estacao> = Vec::new();
    let mut add = |tipo: &'static str, nome: String| {
        let e = Estacao { tipo, nome };
        if !e.nome.is_empty() && !out.contains(&e) && out.len() < 16 {
            out.push(e);
        }
    };
    let mut cwd: Option<String> = None;
    let sep = comando.replace("&&", "\n").replace("||", "\n").replace([';', '|', '\r'], "\n");
    for seg in sep.lines() {
        let ws: Vec<&str> = seg.split_whitespace().map(limpa).filter(|w| !w.is_empty()).collect();
        let mut i = 0;
        // atribuições de ambiente no começo (PATH=..., VAR=...) não são recurso
        while i < ws.len() && e_atribuicao(ws[i]) {
            i += 1;
        }
        let mut primeira = true;
        while i < ws.len() {
            let w = ws[i];
            i += 1;
            if w.starts_with('>') || w.starts_with("2>") || w.starts_with('<') || w.starts_with("&>") {
                if w.chars().all(|c| matches!(c, '>' | '<' | '&' | '2' | '1')) {
                    i += 1; // o destino do redirecionamento
                }
                continue;
            }
            if w == "cd" && i < ws.len() {
                let d = ws[i];
                i += 1;
                let d = if d.starts_with('/') || d.starts_with('~') { d.to_string() } else { juntar(cwd.as_deref(), d) };
                add("dir", raiz(&d, false));
                cwd = Some(d);
                continue;
            }
            if w == "flock" {
                while i < ws.len() && ws[i].starts_with('-') {
                    let flag = ws[i];
                    i += 1;
                    if matches!(flag, "-w" | "-E" | "-c" | "--timeout" | "--wait") && i < ws.len() {
                        i += 1;
                    }
                }
                if i < ws.len() {
                    add("lock", ws[i].to_string());
                    i += 1;
                }
                continue;
            }
            if let Some(resto) = w.strip_prefix("https://").or_else(|| w.strip_prefix("http://")) {
                let host = resto.split(['/', '?', '#']).next().unwrap_or("");
                let host = host.rsplit('@').next().unwrap_or(host).split(':').next().unwrap_or("");
                if !host.is_empty() {
                    add("host", host.to_lowercase());
                }
                continue;
            }
            let ext = w.rsplit_once('.').map(|(_, e)| e.to_lowercase());
            let e_script = w.contains('/') && ext.as_deref().is_some_and(|e| EXT_SCRIPT.contains(&e)) || (!w.starts_with('-') && !w.contains('=') && ext.as_deref().is_some_and(|e| EXT_SCRIPT.contains(&e)) && w.len() > 3 && !w.contains(':'));
            let e_bin_abs = primeira && w.starts_with('/') && !["/usr/", "/bin/", "/sbin/", "/opt/", "/etc/"].iter().any(|p| w.starts_with(p));
            if e_script || e_bin_abs {
                let completo = if w.starts_with('/') || w.starts_with('~') { w.to_string() } else { juntar(cwd.as_deref(), w) };
                if completo.starts_with('/') {
                    add("dir", raiz(&completo, true));
                }
                add("script", completo);
            }
            primeira = false;
        }
    }
    out
}

struct Linha {
    slug: String,
    nome: String,
    projeto: String,
    status: Option<String>,
    pausado: bool,
    falhas_24h: i64,
    est: Vec<Estacao>,
}

struct Grupo {
    est: Estacao,
    fluxos: Vec<usize>,
}

impl Grupo {
    fn falharam<'a>(&self, l: &'a [Linha]) -> Vec<&'a Linha> {
        self.fluxos.iter().map(|&i| &l[i]).filter(|f| f.falhas_24h > 0).collect()
    }
    fn causa_comum(&self, l: &[Linha]) -> bool {
        self.fluxos.len() >= 2 && self.falharam(l).len() >= 2
    }
}

#[derive(Deserialize)]
pub struct Param {
    estacao: Option<String>,
}

fn corta(s: &str, n: usize) -> String {
    if s.chars().count() <= n { s.to_string() } else { format!("{}…", s.chars().take(n - 1).collect::<String>()) }
}

pub async fn mapa_pagina(State(st): S, p: Painel, Query(q): Query<Param>) -> Response {
    let cli = cli!(st);
    let org = p.org();
    let agora = st.agora();
    let resumos = tenta!(dados::resumos(&cli, org).await);
    let falhas: BTreeMap<String, i64> = tenta!(
        cli.query("SELECT fluxo, count(*) FROM execucoes WHERE org_id=$1 AND status='falha' AND inicio >= $2 GROUP BY fluxo", &[&org.0, &(agora - chrono::Duration::hours(24))])
            .await
            .map_err(|e| e.to_string())
    )
    .iter()
    .map(|r| (r.get::<_, String>(0), r.get::<_, i64>(1)))
    .collect();
    let mut linhas: Vec<Linha> = resumos
        .iter()
        .map(|r| Linha {
            slug: r.fluxo.slug.clone(),
            nome: r.fluxo.nome.clone(),
            projeto: r.fluxo.projeto.clone(),
            status: r.ultimo_status.clone(),
            pausado: r.fluxo.pausado,
            falhas_24h: falhas.get(&r.fluxo.slug).copied().unwrap_or(0),
            est: estacoes(&r.fluxo.comando),
        })
        .collect();
    linhas.sort_by(|a, b| (a.projeto.is_empty(), &a.projeto, &a.nome).cmp(&(b.projeto.is_empty(), &b.projeto, &b.nome)));
    let mut mapa: BTreeMap<String, Grupo> = BTreeMap::new();
    for (i, l) in linhas.iter().enumerate() {
        for e in &l.est {
            mapa.entry(e.chave()).or_insert_with(|| Grupo { est: e.clone(), fluxos: vec![] }).fluxos.push(i);
        }
    }
    let mut compartilhadas: Vec<&Grupo> = mapa.values().filter(|g| g.fluxos.len() >= 2).collect();
    compartilhadas.sort_by(|a, b| (b.causa_comum(&linhas), b.fluxos.len(), &a.est).cmp(&(a.causa_comum(&linhas), a.fluxos.len(), &b.est)));
    let causas: Vec<&Grupo> = compartilhadas.iter().copied().filter(|g| g.causa_comum(&linhas)).collect();
    let selecionada = q.estacao.as_deref().filter(|s| !s.is_empty());
    let sel_grupo = selecionada.and_then(|k| mapa.get(k));

    let corpo = html! {
        style { (PreEscaped(CSS_MAPA)) }
        div class="cab-op" {
            div {
                p class="migalha" { a href="/" { "Operação" } " · Mapa" @if p.info.demo { span class="fic" { "Cenário simulado" } } }
                h1 { "Mapa de dependências" }
                p { "Quais fluxos usam o mesmo diretório, script, lock ou host. Se um deles quebra, os outros da mesma estação são os primeiros suspeitos. Lido do texto do comando; nada é executado." }
            }
        }
        @if linhas.is_empty() {
            div class="painel vazio-estado" { b { "Nenhum fluxo ainda" } "Quando o agente local enviar os fluxos, o mapa aparece aqui." }
        } @else {
            @for g in &causas {
                @let quem = g.falharam(&linhas);
                div class="mp-causa" role="alert" {
                    b { "Causa comum provável" }
                    span { (plural(quem.len(), "fluxo falhou", "fluxos falharam")) " nas últimas 24 h na estação " b { (g.est.rotulo_tipo()) " " code { (g.est.nome) } } ": " (quem.iter().map(|f| f.nome.as_str()).collect::<Vec<_>>().join(", ")) "." }
                    a href=(format!("/mapa?estacao={}#afetados", url_seg(&g.est.chave()))) { "ver os fluxos afetados" }
                }
            }
            (grafo(&linhas, &compartilhadas, selecionada))
            div class="painel" {
                h2 { "Estações compartilhadas" }
                @if compartilhadas.is_empty() {
                    p class="mudo" { "Nenhum recurso aparece no comando de dois ou mais fluxos. Cada fluxo usa o que é só dele." }
                } @else {
                    table class="tabela" {
                        thead { tr { th { "Estação" } th { "Tipo" } th class="num" { "Fluxos" } th class="num" { "Com falha em 24 h" } th { "Sinal" } } }
                        tbody {
                            @for g in &compartilhadas {
                                tr {
                                    td data-r="Estação" { a href=(format!("/mapa?estacao={}#afetados", url_seg(&g.est.chave()))) { code { (g.est.nome) } } }
                                    td data-r="Tipo" { (g.est.rotulo_tipo()) }
                                    td data-r="Fluxos" class="num" { (g.fluxos.len()) }
                                    td data-r="Com falha em 24 h" class="num" { (g.falharam(&linhas).len()) }
                                    td data-r="Sinal" { @if g.causa_comum(&linhas) { b { "Causa comum provável" } } @else { span class="mudo" { "-" } } }
                                }
                            }
                        }
                    }
                }
            }
            @if let Some(chave) = selecionada {
                div class="painel" id="afetados" {
                    @if let Some(g) = sel_grupo {
                        h2 { "Fluxos afetados por " (g.est.rotulo_tipo()) " " code { (g.est.nome) } }
                        table class="tabela" {
                            thead { tr { th { "Fluxo" } th { "Projeto" } th { "Estado atual" } th class="num" { "Falhas em 24 h" } } }
                            tbody {
                                @for &i in &g.fluxos {
                                    @let f = &linhas[i];
                                    tr {
                                        td data-r="Fluxo" { a href=(format!("/fluxos/{}", url_seg(&f.slug))) { (f.nome) } }
                                        td data-r="Projeto" { (if f.projeto.is_empty() { "-" } else { f.projeto.as_str() }) }
                                        td data-r="Estado atual" { (pilula_status(f.status.as_deref())) @if f.pausado { " " span class="mudo" { "pausado" } } }
                                        td data-r="Falhas em 24 h" class="num" { (f.falhas_24h) }
                                    }
                                }
                            }
                        }
                    } @else {
                        h2 { "Estação não encontrada" }
                        p class="mudo" { "Nenhum fluxo cita " code { (corta(chave, 80)) } ". Volte ao mapa e escolha uma estação da lista." }
                    }
                }
            }
        }
    };
    pagina(Some(&p), "Mapa", "/mapa", corpo).into_response()
}

/// SVG no servidor: fluxos por projeto à esquerda, estações compartilhadas à direita, uma linha por uso.
fn grafo(linhas: &[Linha], estacoes: &[&Grupo], sel: Option<&str>) -> Markup {
    const W: f64 = 980.0;
    const LX: f64 = 8.0;
    const LW: f64 = 330.0;
    const RX: f64 = 642.0;
    const RW: f64 = 330.0;
    const LINHA: f64 = 40.0;
    const CAB: f64 = 26.0;
    // posição vertical (centro) de cada fluxo, com um cabeçalho por projeto
    let mut y = 8.0;
    let mut pos: Vec<f64> = Vec::new();
    let mut cabecalhos: Vec<(f64, String)> = Vec::new();
    let mut atual: Option<&str> = None;
    for l in linhas {
        if atual != Some(l.projeto.as_str()) {
            cabecalhos.push((y + 16.0, if l.projeto.is_empty() { "sem projeto".into() } else { l.projeto.clone() }));
            y += CAB;
            atual = Some(&l.projeto);
        }
        pos.push(y + LINHA / 2.0 - 3.0);
        y += LINHA;
    }
    let alt_esq = y + 8.0;
    let alt_dir = 8.0 + estacoes.len() as f64 * 48.0 + 8.0;
    let altura = alt_esq.max(alt_dir).max(80.0);
    html! {
        div class="mp-rolagem" {
            svg viewBox=(format!("0 0 {W} {altura}")) role="img" aria-label=(format!("Grafo: {} fluxos e {} estações compartilhadas. A lista abaixo tem os mesmos dados em texto.", linhas.len(), estacoes.len())) {
                @for (cy, nome) in &cabecalhos {
                    text x=(LX + 2.0) y=(cy) font-size="12" font-weight="800" letter-spacing="1" class="mudo" { (nome.to_uppercase()) }
                }
                // linhas primeiro, para os nós ficarem por cima
                @for (k, g) in estacoes.iter().enumerate() {
                    @let ys = 8.0 + k as f64 * 48.0 + 20.0;
                    @let destaque = sel == Some(g.est.chave().as_str());
                    @for &fi in &g.fluxos {
                        @let f = &linhas[fi];
                        @let yf = pos[fi];
                        @let falha = f.falhas_24h > 0;
                        path d=(format!("M{} {yf} C{} {yf} {} {ys} {RX} {ys}", LX + LW, LX + LW + 150.0, RX - 150.0))
                            fill="none"
                            stroke=(if falha { "var(--bad)" } else if destaque { "var(--ink)" } else { "var(--ink3)" })
                            stroke-width=(if destaque || falha { "2.5" } else { "1.2" })
                            stroke-dasharray=(if falha { "7 4" } else { "none" })
                            opacity=(if sel.is_some() && !destaque { "0.35" } else { "1" }) {}
                    }
                }
                @for (i, l) in linhas.iter().enumerate() {
                    @let falha = l.falhas_24h > 0 || l.status.as_deref() == Some("falha");
                    a href=(format!("/fluxos/{}", url_seg(&l.slug))) {
                        title { (l.nome) ": " (l.status.as_deref().unwrap_or("sem execução")) ", " (l.falhas_24h) " falhas em 24 h" }
                        rect x=(LX) y=(pos[i] - 16.0) width=(LW) height="32" fill="var(--bg)" stroke=(if falha { "var(--bad)" } else { "var(--ink)" }) stroke-width=(if falha { "3" } else { "1.5" }) stroke-dasharray=(if l.pausado { "4 3" } else { "none" }) {}
                        text x=(LX + 10.0) y=(pos[i] + 5.0) font-size="14" font-weight="700" { (corta(&l.nome, 30)) }
                        text x=(LX + LW - 8.0) y=(pos[i] + 5.0) font-size="12" font-weight="800" text-anchor="end" fill=(if falha { "var(--bad)" } else { "var(--ink2)" }) { (if l.pausado { "PAUSADO" } else if falha { "FALHA" } else if l.status.as_deref() == Some("sucesso") { "OK" } else { "-" }) }
                    }
                }
                @for (k, g) in estacoes.iter().enumerate() {
                    @let ys = 8.0 + k as f64 * 48.0 + 20.0;
                    @let causa = g.causa_comum(linhas);
                    @let destaque = sel == Some(g.est.chave().as_str());
                    a href=(format!("/mapa?estacao={}#afetados", url_seg(&g.est.chave()))) {
                        title { (g.est.rotulo_tipo()) " " (g.est.nome) ": " (g.fluxos.len()) " fluxos" }
                        rect x=(RX) y=(ys - 20.0) width=(RW) height="40" fill=(if destaque { "var(--plano)" } else { "var(--bg)" }) stroke=(if causa { "var(--bad)" } else { "var(--ink)" }) stroke-width=(if causa || destaque { "3" } else { "1.5" }) {}
                        text x=(RX + 10.0) y=(ys - 3.0) font-size="11" font-weight="800" letter-spacing="1" class="mudo" { (g.est.rotulo_tipo().to_uppercase()) " · " (g.fluxos.len()) " FLUXOS" @if causa { " · CAUSA COMUM PROVÁVEL" } }
                        text x=(RX + 10.0) y=(ys + 13.0) font-size="13" font-weight="700" { (corta(&g.est.nome, 42)) }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    fn nomes(c: &str) -> Vec<String> {
        estacoes(c).iter().map(|e| e.chave()).collect()
    }

    #[test]
    fn script_absoluto_vira_script_e_diretorio() {
        assert_eq!(nomes("/home/usuario/axapps/ops/cron/rodar.sh diario"), ["dir:/home/usuario/axapps", "script:/home/usuario/axapps/ops/cron/rodar.sh"]);
    }

    #[test]
    fn cd_node_e_redirecionamento() {
        let n = nomes("cd /home/usuario/axapps && PATH=/home/usuario/.local/bin:/usr/bin node scripts/atendente/motor.js >> ops/cron/logs/atendente-cron.log 2>&1");
        assert_eq!(n, ["dir:/home/usuario/axapps", "script:/home/usuario/axapps/scripts/atendente/motor.js"]);
    }

    #[test]
    fn flock_lock_e_comando_interno() {
        let n = nomes("cd /home/usuario/axapps && flock -n /tmp/axapps-video-fila.lock sh -c 'node scripts/atendente/interessados.js >/dev/null && node scripts/video-lead/fila.js' >> ops/cron/logs/$(date +%F)-video.log 2>&1");
        assert!(n.contains(&"lock:/tmp/axapps-video-fila.lock".to_string()), "{n:?}");
        assert!(n.contains(&"script:/home/usuario/axapps/scripts/atendente/interessados.js".to_string()), "{n:?}");
        assert!(n.contains(&"script:/home/usuario/axapps/scripts/video-lead/fila.js".to_string()), "{n:?}");
        assert!(!n.iter().any(|x| x.contains("dev/null") || x.contains(".log")), "{n:?}");
    }

    #[test]
    fn host_de_url_sem_credencial() {
        assert_eq!(nomes("curl -fsS https://user:pw@Api.Exemplo.com:8443/v1/x?y=1 -o /tmp/x"), ["host:api.exemplo.com"]);
    }

    #[test]
    fn comando_sem_recurso() {
        assert!(nomes("echo oi").is_empty());
        assert!(nomes("").is_empty());
    }
}
