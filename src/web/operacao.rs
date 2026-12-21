//! Tela inicial "Operação": título pelo que precisa de gente, contadores, faixa "Agentes agora" e fila por estado.

use super::*;
use super::agentes::{AGENTES, cartao_agente};

/// Uma linha da fila, já classificada.
struct Linha<'a> {
    r: &'a dados::ResumoFluxo,
    grupo: u8,
    peso: u8,
    chave: &'static str,
    classe: &'static str,
    forma: &'static str,
    rotulo: String,
    desde: Option<DateTime<Utc>>,
    inc: Option<&'a conciliacao::IncidenteLinha>,
}

fn classificar<'a>(r: &'a dados::ResumoFluxo, incs: &'a [conciliacao::IncidenteLinha], agora: DateTime<Utc>) -> Linha<'a> {
    let inc = incs.iter().find(|i| i.fluxo == r.fluxo.slug);
    let mut l = Linha { r, grupo: 2, peso: 0, chave: "ok", classe: "sucesso", forma: "sucesso", rotulo: "OK".into(), desde: None, inc };
    let falhou = r.ultimo_status.as_deref() == Some("falha");
    let parcial = inc.filter(|i| i.lote.is_some());
    let canario = incs.iter().find(|i| i.fluxo == r.fluxo.slug && i.tipo == "canario");
    if r.fluxo.pausado {
        (l.chave, l.classe, l.forma, l.rotulo) = ("pausado", "pausado", "pausado", "Pausado".into());
    } else if let Some(i) = parcial.filter(|_| !falhou) {
        (l.grupo, l.peso, l.chave, l.classe, l.forma, l.rotulo) = (0, 1, "parcial", "parcial", "parcial", "Resultado parcial".into());
        l.desde = Some(i.aberto_em);
    } else if falhou {
        (l.grupo, l.peso, l.chave, l.classe, l.forma, l.rotulo) = (0, 0, "falhou", "falha", "falha", "Falhou".into());
        l.desde = r.ultimo_inicio;
    } else if let Some(i) = canario {
        // Sucesso sem o resultado que o canário declara: logo depois de "Falhou".
        (l.grupo, l.peso, l.chave, l.classe, l.forma, l.rotulo) = (0, 1, "canario", "parcial", "parcial", "Sucesso sem resultado".into());
        l.desde = Some(i.aberto_em);
        l.inc = Some(i);
    } else if atrasado(r, agora) {
        (l.grupo, l.peso, l.chave, l.classe, l.forma, l.rotulo) = (0, 2, "vencido", "atrasado", "atrasado", "Vencido".into());
        l.desde = agenda::anterior(&r.fluxo.agenda, agora);
    } else if r.rodando_alem_do_normal(agora) {
        let min = r.ultimo_inicio.map(|d| (agora - d).num_minutes()).unwrap_or(0);
        (l.grupo, l.peso, l.chave, l.classe, l.forma, l.rotulo) = (1, 0, "velho", "velho", "velho", format!("Dado velho há {min} min"));
        l.desde = r.ultimo_inicio;
    } else if r.ultimo_status.as_deref() == Some("rodando") {
        (l.grupo, l.peso, l.chave, l.classe, l.forma, l.rotulo) = (1, 1, "aguardando", "aguardando", "aguardando", "Aguardando".into());
        l.desde = r.ultimo_inicio;
    } else if r.ultimo_status.is_none() && r.fluxo.ultimo_batimento.is_none() {
        // Fluxo de batimento só avisa que rodou: com batimento em dia, está OK.
        (l.grupo, l.peso, l.chave, l.classe, l.forma, l.rotulo) = (1, 2, "aguardando", "aguardando", "aguardando", "Aguardando primeiro evento".into());
    }
    l
}

fn esperado_observado(l: &Linha, agora: DateTime<Utc>) -> Markup {
    let r = l.r;
    let sched = if r.fluxo.agenda.trim().is_empty() {
        "sem agenda".to_string()
    } else {
        let d = agenda::descrever(&r.fluxo.agenda);
        let mut c = d.chars();
        c.next().map(|x| x.to_lowercase().collect::<String>() + c.as_str()).unwrap_or(d)
    };
    let ult = r.ultima_atividade().map(|d| tempo::relativo(d, agora));
    html! {
        div class="eo" {
            @match (l.chave, l.inc) {
                ("parcial", Some(i)) => {
                    span { "Esperado " b { (i.esperado) } " itens" }
                    span { "Observado " b { (i.confirmado) } ", faltam " (faltando_n(i)) }
                }
                ("falhou", _) => {
                    span { "Esperado " b { "execução com sucesso" } }
                    span { "Observado " b { "falhou" } @if let Some(d) = r.ultima_duracao { ", em " (svg::formatar_dur(d)) } }
                }
                ("canario", _) => {
                    span { "Esperado " b { "log com " code { (r.fluxo.canario.as_deref().unwrap_or("o resultado do canário").chars().take(60).collect::<String>()) } } }
                    span { "Observado " b { "sucesso sem o resultado" } @if let Some(d) = r.ultima_duracao { ", em " (svg::formatar_dur(d)) } }
                }
                ("vencido", _) => {
                    span { "Esperado " b { (sched) } }
                    span { "Observado " b { @if let Some(u) = &ult { "nada desde " (u) } @else { "nada recebido" } } }
                }
                ("velho", _) | ("aguardando", _) => {
                    span { "Esperado " b { @if let Some(p) = r.p90 { "terminar em até " (svg::formatar_dur(p)) } @else { "terminar a execução" } } }
                    span { "Observado " b { @if r.ultimo_status.is_some() { "rodando desde " (quando_opt(r.ultimo_inicio, agora)) } @else { "nenhum evento ainda" } } }
                }
                ("pausado", _) => { span { "Pausado" } span { "Última atividade " (ult.unwrap_or_else(|| "-".into())) } }
                _ => {
                    span { "Esperado " b { (sched) } }
                    span { @if r.ultimo_status.is_none() { "Último sinal " } @else { "Última execução " } b { (ult.unwrap_or_else(|| "-".into())) } @if let Some(d) = r.ultima_duracao { ", " (svg::formatar_dur(d)) } }
                }
            }
        }
    }
}

fn faltando_n(i: &conciliacao::IncidenteLinha) -> i32 {
    (i.esperado - i.confirmado).max(0)
}

fn linha_orfa(i: &conciliacao::IncidenteLinha, agora: DateTime<Utc>) -> Markup {
    html! {
        div class="fila-lin" {
            div class="est" { (selo_estado("parcial", "parcial", "Resultado parcial")) }
            div class="nm" { b { a href=(format!("/incidentes/{}", i.id)) { (i.fluxo) } } span { "fluxo ainda não cadastrado · incidente #" (i.id) } }
            div class="eo" {
                span { "Esperado " b { (i.esperado) } " itens" }
                span { "Observado " b { (i.confirmado) } ", faltam " (faltando_n(i)) }
            }
            div class="pd" { b { (tempo::relativo(i.aberto_em, agora)) } small { "desde " (tempo::curto(i.aberto_em)) } }
            div class="ac" { a class="botao pq" href=(format!("/incidentes/{}", i.id)) { "Abrir" } }
        }
    }
}

fn linha_html(l: &Linha, agora: DateTime<Utc>, alvo: bool) -> Markup {
    let f = &l.r.fluxo;
    let href = match l.inc {
        Some(i) if l.chave == "parcial" => format!("/incidentes/{}", i.id),
        _ => format!("/fluxos/{}", url_seg(&f.slug)),
    };
    html! {
        div class=(if alvo { "fila-lin alvo" } else { "fila-lin" }) {
            div class="est" { (selo_estado(l.classe, l.forma, &l.rotulo)) }
            div class="nm" {
                b { a href=(format!("/fluxos/{}", url_seg(&f.slug))) { (f.nome) } }
                span { (if f.projeto.is_empty() { "sem projeto" } else { f.projeto.as_str() }) @if let Some(i) = l.inc { " · incidente #" (i.id) } }
            }
            (esperado_observado(l, agora))
            div class="pd" {
                @if let Some(d) = l.desde { b { (tempo::relativo(d, agora)) } small { "desde " (tempo::curto(d)) } }
                @else { b { "-" } small { @if let Some(u) = l.r.ultima_atividade() { "último ciclo " (tempo::curto(u)) } @else { "sem pendência" } } }
            }
            div class="ac" {
                @if alvo { a class="botao sinal pq" href=(href) { "Revisar" } }
                @else if l.chave == "aguardando" { span class="mudo" { "Sem ação" } }
                @else if l.chave == "ok" { a class="botao pq" href=(href) { "Abrir" } }
                @else { a class="botao pq" href=(href) { "Abrir" } }
            }
        }
    }
}

pub(super) async fn inicio(State(st): S, p: Painel) -> Response {
    let cli = cli!(st);
    let resumos = tenta!(dados::resumos(&cli, p.org()).await);
    let incs = tenta!(conciliacao::abertos(&cli, p.org()).await);
    let agora = st.agora();
    let ag_res = tenta!(crate::agentes::resumos(&cli, p.org()).await);
    let mut linhas: Vec<Linha> = resumos.iter().map(|r| classificar(r, &incs, agora)).collect();
    linhas.sort_by_key(|l| (l.grupo, l.peso, l.desde.unwrap_or(agora)));
    // Incidente aberto cujo fluxo ainda não existe no catálogo (lote enviado antes do fluxo): continua pedindo ação.
    let orfaos: Vec<&conciliacao::IncidenteLinha> = incs.iter().filter(|i| i.lote.is_some() && !resumos.iter().any(|r| r.fluxo.slug == i.fluxo)).collect();
    let precisa = linhas.iter().filter(|l| l.grupo == 0).count() + orfaos.len();
    let hora = agora.with_timezone(&Sao_Paulo).format("%H:%M");
    let titulo = if resumos.is_empty() && orfaos.is_empty() {
        "Aguardando o primeiro evento".to_string()
    } else if precisa == 0 {
        "Tudo em dia".to_string()
    } else if precisa == 1 {
        "1 fluxo precisa de você".to_string()
    } else {
        format!("{precisa} fluxos precisam de você")
    };
    let alvo = linhas.iter().find(|l| l.grupo == 0).map(|l| l.r.fluxo.slug.clone());
    let contar = |c: &str| linhas.iter().filter(|l| l.chave == c).count();
    let contadores = [
        ("parcial", "parcial", "parcial", "Resultado parcial"),
        ("falhou", "falha", "falha", "Falhou"),
        ("canario", "parcial", "parcial", "Sucesso sem resultado"),
        ("vencido", "atrasado", "atrasado", "Vencido"),
        ("velho", "velho", "velho", "Dado velho"),
        ("aguardando", "aguardando", "aguardando", "Aguardando"),
        ("pausado", "pausado", "pausado", "Pausado"),
        ("ok", "sucesso", "sucesso", "OK"),
    ];
    let grupos = [(0u8, "Precisa de você", "ordenado por impacto e tempo"), (1, "Em andamento", ""), (2, "Em dia", "")];
    let corpo = html! {
        div class="cab-op" {
            div {
                p class="migalha" {
                    (p.info.org_nome) " · " (plural(resumos.len(), "fluxo", "fluxos")) " · agora são " (hora) " · "
                    a href="/" { "Atualizar" }
                    @if p.info.demo { span class="fic" { "Cenário simulado" } }
                }
                h1 { (titulo) "." }
                p { "Fila por impacto e tempo. Primeiro o que está errado, depois o que ainda espera, por último o que está em dia." }
            }
        }
        @if !resumos.is_empty() {
            div class="contadores" role="list" aria-label="Fluxos por estado" {
                @for (chave, classe, forma, nome) in contadores {
                    @let n = contar(chave);
                    @if n > 0 || chave == "ok" {
                        div role="listitem" { b { (n) } (selo_estado(classe, forma, nome)) }
                    }
                }
            }
        }
        section class="faixa-ag" aria-labelledby="h-ag" {
            header {
                h2 id="h-ag" { "Agentes agora" }
                p { (AGENTES.iter().filter(|a| a.oferta == "piloto").count()) " de " (AGENTES.len()) " oferecidos hoje (piloto). Todos só leem e sugerem: nenhuma ação real é executada." }
                a href="/agentes" { "Abrir agentes" }
            }
            div class="ag-grid" { @for a in AGENTES { (cartao_agente(a, ag_res.iter().find(|r| r.slug == a.slug), agora)) } }
        }
        h2 { "Fila de fluxos" }
        div class="fila" {
            div class="fila-cab" { span { "Estado" } span { "Fluxo · projeto" } span { "Esperado e observado" } span { "Pendente há" } span { "Ação" } }
            @if resumos.is_empty() && orfaos.is_empty() {
                div class="vazio-estado" {
                    b { "Nenhum fluxo recebido ainda" }
                    p { "Assim que o primeiro evento chegar, o fluxo aparece aqui. Escolha uma das formas de conectar." }
                    a class="botao sinal" href="/conectar" { "Conectar o primeiro fluxo" }
                }
            }
            @for (g, nome, nota) in grupos {
                @let doc: Vec<&Linha> = linhas.iter().filter(|l| l.grupo == g).collect();
                @if !doc.is_empty() {
                    div class="grupo-fila" { span { (nome) " · " (doc.len() + if g == 0 { orfaos.len() } else { 0 }) } span { (nota) } }
                    @if g == 0 { @for i in &orfaos { (linha_orfa(i, agora)) } }
                    @for l in doc {
                        (linha_html(l, agora, alvo.as_deref() == Some(l.r.fluxo.slug.as_str())))
                    }
                }
                @else if g == 0 && !orfaos.is_empty() {
                    div class="grupo-fila" { span { (nome) " · " (orfaos.len()) } span { (nota) } }
                    @for i in &orfaos { (linha_orfa(i, agora)) }
                }
            }
        }
    };
    let corpo = html! { (corpo) @if p.info.demo { (crate::demo::regras()) } };
    pagina(Some(&p), "Operação", "/", corpo).into_response()
}

#[cfg(test)]
mod testes {
    use super::*;
    use chrono::{Duration, TimeZone};

    fn agora() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 20, 12, 0, 0).unwrap()
    }

    fn resumo(agenda: &str, status: Option<&str>, inicio_h: i64, pausado: bool) -> dados::ResumoFluxo {
        let a = agora();
        dados::ResumoFluxo {
            fluxo: dados::Fluxo {
                slug: "f".into(),
                nome: "F".into(),
                descricao: String::new(),
                projeto: String::new(),
                agenda: agenda.into(),
                comando: String::new(),
                log_glob: String::new(),
                pausado,
                notas: String::new(),
                ultimo_batimento: None,
                criado_em: a - Duration::days(10),
                canario: None,
                orcamento_usd_mes: None,
                orcamento_min_mes: None,
            },
            ultimo_status: status.map(str::to_string),
            ultimo_inicio: status.map(|_| a - Duration::hours(inicio_h)),
            ultima_duracao: None,
            ultimo_id: None,
            faixa: vec![],
            p90: None,
        }
    }

    fn inc(lote: bool) -> conciliacao::IncidenteLinha {
        conciliacao::IncidenteLinha {
            id: 7,
            fluxo: "f".into(),
            lote: lote.then(|| "L1".into()),
            tipo: "resultado_parcial".into(),
            estado: "aberto".into(),
            esperado: 120,
            confirmado: 113,
            aberto_em: agora(),
            recuperado_em: None,
        }
    }

    fn c(r: &dados::ResumoFluxo, incs: &[conciliacao::IncidenteLinha]) -> (u8, u8, &'static str) {
        let l = classificar(r, incs, agora());
        (l.grupo, l.peso, l.chave)
    }

    #[test]
    fn classifica_cada_estado_da_fila() {
        assert_eq!(c(&resumo("", Some("sucesso"), 1, false), &[]), (2, 0, "ok"));
        assert_eq!(c(&resumo("", Some("falha"), 1, false), &[]), (0, 0, "falhou"));
        assert_eq!(c(&resumo("0 6 * * *", Some("sucesso"), 20, false), &[]), (0, 2, "vencido"));
        assert_eq!(c(&resumo("", Some("rodando"), 5, false), &[]), (1, 0, "velho"));
        assert_eq!(c(&resumo("", Some("rodando"), 0, false), &[]), (1, 1, "aguardando"));
        assert_eq!(c(&resumo("", None, 0, false), &[]), (1, 2, "aguardando"));
        assert_eq!(c(&resumo("0 * * * *", Some("falha"), 5, true), &[]), (2, 0, "pausado"));
    }

    #[test]
    fn incidente_de_lote_vira_parcial_e_so_ele() {
        let r = resumo("", Some("sucesso"), 1, false);
        assert_eq!(c(&r, &[inc(true)]), (0, 1, "parcial"));
        // incidente sem lote (atrasado) não muda a classificação por execução
        assert_eq!(c(&r, &[inc(false)]), (2, 0, "ok"));
        // falha vence o parcial: o agente precisa ver o erro primeiro
        assert_eq!(c(&resumo("", Some("falha"), 1, false), &[inc(true)]), (0, 0, "falhou"));
    }

    #[test]
    fn canario_aberto_vira_sucesso_sem_resultado_depois_de_falhou() {
        let mut ic = inc(false);
        ic.tipo = "canario".into();
        let ok = resumo("", Some("sucesso"), 1, false);
        assert_eq!(c(&ok, &[ic.clone()]), (0, 1, "canario"));
        // falha vence: o erro aparece primeiro
        assert_eq!(c(&resumo("", Some("falha"), 1, false), &[ic.clone()]), (0, 0, "falhou"));
        // pausado fica pausado; outro fluxo não é afetado
        assert_eq!(c(&resumo("", Some("sucesso"), 1, true), &[ic.clone()]), (2, 0, "pausado"));
        ic.fluxo = "outro".into();
        assert_eq!(c(&ok, &[ic]), (2, 0, "ok"));
    }

    #[test]
    fn batimento_em_dia_e_ok_e_atrasado_vence() {
        let mut r = resumo("0 6 * * *", None, 0, false);
        r.fluxo.ultimo_batimento = Some(agora() - Duration::minutes(5));
        assert_eq!(c(&r, &[]), (2, 0, "ok"));
        r.fluxo.ultimo_batimento = Some(agora() - Duration::hours(7));
        assert_eq!(c(&r, &[]), (0, 2, "vencido"));
    }
}
