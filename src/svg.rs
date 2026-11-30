//! Gráficos em SVG inline, funções puras (sem I/O). Cores vêm de classes do CSS.
//! Largura fixa de 640 unidades; no celular o bloco rola por dentro (o texto continua legível).

use std::fmt::Write;

pub struct DiaStatus {
    pub dia: String,
    pub sucesso: i64,
    pub falha: i64,
    pub rodando: i64,
    pub pulada: i64,
}

/// Uma barra do gráfico de duração.
pub struct Barra {
    pub valor: f64,
    pub status: String,
    pub rotulo: String,
}

const W: f64 = 640.0;
const ESQ: f64 = 54.0;
const DIR: f64 = 632.0;
const TOPO: f64 = 12.0;

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn classe(status: &str) -> &'static str {
    match status {
        "sucesso" => "s-sucesso",
        "falha" => "s-falha",
        "rodando" => "s-rodando",
        _ => "s-pulada",
    }
}

fn abrir(w: f64, h: f64, rotulo: &str) -> String {
    format!(
        "<svg class=\"grafico\" viewBox=\"0 0 {w} {h}\" role=\"img\" aria-label=\"{}\" preserveAspectRatio=\"xMidYMid meet\">",
        esc(rotulo)
    )
}

fn vazio(rotulo: &str) -> String {
    format!(
        "{}<text x=\"320\" y=\"60\" text-anchor=\"middle\" class=\"txt\">Sem dados no período</text></svg>",
        abrir(W, 120.0, rotulo)
    )
}

/// Menor "número redondo" (1, 2, 5 x 10^k) que comporta `max`.
pub fn teto(max: f64) -> f64 {
    if max <= 0.0 {
        return 1.0;
    }
    let p = 10f64.powf(max.log10().floor());
    [1.0, 2.0, 5.0, 10.0].iter().map(|m| m * p).find(|t| *t >= max - 1e-9).unwrap_or(10.0 * p)
}

/// Teto em segundos para durações: usa degraus que fazem sentido em tempo (1, 2, 5, 10, 30 s/min/h...).
fn teto_tempo(max: f64) -> f64 {
    const DEGRAUS: [f64; 17] =
        [5.0, 10.0, 30.0, 60.0, 120.0, 300.0, 600.0, 1200.0, 1800.0, 3600.0, 7200.0, 10800.0, 21600.0, 43200.0, 86400.0, 172800.0, 345600.0];
    DEGRAUS.iter().copied().find(|d| *d >= max).unwrap_or_else(|| teto(max))
}

/// Eixo Y: 4 divisões, linha de grade e rótulo à esquerda.
fn eixo_y(s: &mut String, base: f64, teto: f64, fmt: impl Fn(f64) -> String) {
    for i in 0..=4 {
        let v = teto * i as f64 / 4.0;
        let y = base - (base - TOPO) * i as f64 / 4.0;
        let _ = write!(
            s,
            "<line x1=\"{ESQ}\" y1=\"{y:.1}\" x2=\"{DIR}\" y2=\"{y:.1}\" class=\"{}\"/><text x=\"{:.0}\" y=\"{:.1}\" text-anchor=\"end\" class=\"txt\">{}</text>",
            if i == 0 { "eixo" } else { "grade" },
            ESQ - 6.0,
            y + 4.0,
            esc(&fmt(v))
        );
    }
}

/// Rótulos do eixo X: no máximo ~7, sempre incluindo o primeiro e o último.
fn eixo_x(s: &mut String, base: f64, rotulos: &[String], largura: f64) {
    let n = rotulos.len();
    let passo = n.div_ceil(7).max(1);
    for (i, r) in rotulos.iter().enumerate() {
        if i % passo == 0 || (i == n - 1 && (n - 1) % passo > passo / 2) {
            let x = ESQ + largura * (i as f64 + 0.5);
            let cls = if (i / passo) % 2 == 1 || i == n - 1 { "txt so-largo" } else { "txt" };
            let _ = write!(s, "<text x=\"{x:.1}\" y=\"{:.0}\" text-anchor=\"middle\" class=\"{cls}\">{}</text>", base + 16.0, esc(r));
        }
    }
}

/// Barras da duração por execução (mais antiga à esquerda), coloridas por status.
pub fn barras_duracao(itens: &[Barra]) -> String {
    if itens.is_empty() {
        return vazio("Duração das execuções");
    }
    let (h, base) = (220.0, 190.0);
    let max = itens.iter().map(|i| i.valor).fold(1.0_f64, f64::max);
    let t = teto_tempo(max);
    let largura = (DIR - ESQ) / itens.len() as f64;
    let mut s = abrir(W, h, "Duração das últimas execuções");
    eixo_y(&mut s, base, t, dur_eixo);
    for (i, b) in itens.iter().enumerate() {
        let alt = (b.valor / t * (base - TOPO)).max(1.5);
        let _ = write!(
            s,
            "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{alt:.1}\" rx=\"1.5\" class=\"{}\"><title>{} - {} ({})</title></rect>",
            ESQ + i as f64 * largura + largura * 0.12,
            base - alt,
            (largura * 0.76).max(1.0),
            classe(&b.status),
            esc(&b.rotulo),
            formatar_dur(b.valor),
            esc(&b.status)
        );
    }
    let rot: Vec<String> = itens.iter().map(|b| b.rotulo.clone()).collect();
    eixo_x(&mut s, base, &rot, largura);
    s.push_str("</svg>");
    s
}

/// Duração enxuta para o eixo: 30s, 2min, 1min30, 1h, 1h30.
fn dur_eixo(seg: f64) -> String {
    let t = seg.round() as i64;
    match t {
        0 => "0".into(),
        1..=59 => format!("{t}s"),
        60..=3599 if t % 60 == 0 => format!("{}min", t / 60),
        60..=3599 => format!("{}min{:02}", t / 60, t % 60),
        _ if t % 3600 == 0 => format!("{}h", t / 3600),
        _ => format!("{}h{:02}", t / 3600, (t % 3600) / 60),
    }
}

pub fn formatar_dur(seg: f64) -> String {
    let t = seg.round() as i64;
    if t >= 3600 {
        format!("{}h{:02}min", t / 3600, (t % 3600) / 60)
    } else if t >= 60 {
        format!("{}min{:02}s", t / 60, t % 60)
    } else {
        format!("{t}s")
    }
}

/// Barras verticais de percentual (0 a 100) por dia; `None` = sem execuções.
pub fn barras_percentual(dias: &[(String, Option<f64>)]) -> String {
    if dias.is_empty() {
        return vazio("Taxa de sucesso por dia");
    }
    let (h, base) = (200.0, 170.0);
    let largura = (DIR - ESQ) / dias.len() as f64;
    let mut s = abrir(W, h, "Taxa de sucesso por dia");
    eixo_y(&mut s, base, 100.0, |v| format!("{v:.0}%"));
    for (i, (dia, pct)) in dias.iter().enumerate() {
        let x = ESQ + i as f64 * largura + largura * 0.12;
        match pct {
            Some(p) => {
                let alt = (p / 100.0 * (base - TOPO)).max(1.5);
                let _ = write!(
                    s,
                    "<rect x=\"{x:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{alt:.1}\" rx=\"1.5\" class=\"{}\"><title>{} - {:.0}% de sucesso</title></rect>",
                    base - alt,
                    (largura * 0.76).max(1.0),
                    if *p >= 90.0 { "s-sucesso" } else if *p >= 60.0 { "s-rodando" } else { "s-falha" },
                    esc(dia),
                    p
                );
            }
            None => {
                let _ = write!(
                    s,
                    "<rect x=\"{x:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"2\" class=\"s-pulada\"><title>{} - sem execuções</title></rect>",
                    base - 2.0,
                    (largura * 0.76).max(1.0),
                    esc(dia)
                );
            }
        }
    }
    let rot: Vec<String> = dias.iter().map(|d| d.0.clone()).collect();
    eixo_x(&mut s, base, &rot, largura);
    s.push_str("</svg>");
    s
}

/// Execuções por dia, empilhadas por status.
pub fn barras_empilhadas(dias: &[DiaStatus]) -> String {
    if dias.is_empty() {
        return vazio("Execuções por dia");
    }
    let (h, base) = (220.0, 190.0);
    let max = dias.iter().map(|d| d.sucesso + d.falha + d.rodando + d.pulada).max().unwrap_or(1).max(1) as f64;
    let t = teto(max).max(4.0);
    let largura = (DIR - ESQ) / dias.len() as f64;
    let mut s = abrir(W, h, "Execuções por dia por status");
    eixo_y(&mut s, base, t, |v| format!("{v:.0}"));
    for (i, d) in dias.iter().enumerate() {
        let mut y = base;
        for (n, st) in [(d.sucesso, "sucesso"), (d.falha, "falha"), (d.rodando, "rodando"), (d.pulada, "pulada")] {
            if n == 0 {
                continue;
            }
            let alt = n as f64 / t * (base - TOPO);
            y -= alt;
            let _ = write!(
                s,
                "<rect x=\"{:.1}\" y=\"{y:.1}\" width=\"{:.1}\" height=\"{alt:.1}\" class=\"{}\"><title>{} - {n} {st}</title></rect>",
                ESQ + i as f64 * largura + largura * 0.12,
                (largura * 0.76).max(1.0),
                classe(st),
                esc(&d.dia)
            );
        }
    }
    let rot: Vec<String> = dias.iter().map(|d| d.dia.clone()).collect();
    eixo_x(&mut s, base, &rot, largura);
    s.push_str("</svg>");
    s
}

fn curto(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(n - 1).collect::<String>())
    }
}

/// Barras horizontais com rótulo e valor; `max` = fundo de escala (se 0, usa o maior valor).
pub fn barras_horizontais(itens: &[(String, f64)], sufixo: &str, max: f64, rotulo: &str) -> String {
    if itens.is_empty() {
        return vazio(rotulo);
    }
    let max = if max > 0.0 { max } else { itens.iter().map(|i| i.1).fold(1.0_f64, f64::max) };
    let (linha, x0, comp) = (28.0, 190.0, 360.0);
    let h = itens.len() as f64 * linha + 8.0;
    let mut s = abrir(W, h, rotulo);
    let _ = write!(s, "<line x1=\"{x0}\" y1=\"0\" x2=\"{x0}\" y2=\"{h}\" class=\"eixo\"/>");
    for (i, (nome, v)) in itens.iter().enumerate() {
        let y = i as f64 * linha + 4.0;
        let larg = (v / max * comp).clamp(1.5, comp);
        let _ = write!(
            s,
            "<text x=\"{:.0}\" y=\"{:.1}\" text-anchor=\"end\" class=\"txt\">{}<title>{}</title></text><rect x=\"{x0}\" y=\"{y:.1}\" width=\"{larg:.1}\" height=\"18\" rx=\"2\" class=\"s-barra\"/><text x=\"{:.1}\" y=\"{:.1}\" class=\"txt val\">{}{}</text>",
            x0 - 8.0,
            y + 13.0,
            esc(&curto(nome, 28)),
            esc(nome),
            x0 + larg + 6.0,
            y + 13.0,
            if (v - v.round()).abs() < 0.05 { format!("{v:.0}") } else { format!("{v:.1}") },
            esc(sufixo)
        );
    }
    s.push_str("</svg>");
    s
}

/// Mapa de calor: 7 dias da semana (0 = domingo) x 24 horas.
pub fn mapa_calor(m: &[[i64; 24]; 7]) -> String {
    let max = m.iter().flatten().copied().max().unwrap_or(0);
    let dias = ["dom", "seg", "ter", "qua", "qui", "sex", "sáb"];
    let (cw, ch, x0) = (23.0, 22.0, 44.0);
    let mut s = abrir(W, 7.0 * ch + 26.0, "Falhas por hora do dia e dia da semana");
    for (d, linha) in m.iter().enumerate() {
        let y = d as f64 * ch;
        let _ = write!(s, "<text x=\"{:.0}\" y=\"{:.1}\" text-anchor=\"end\" class=\"txt\">{}</text>", x0 - 8.0, y + 15.0, dias[d]);
        for (h, &n) in linha.iter().enumerate() {
            let op = if max == 0 || n == 0 { 0.0 } else { 0.25 + 0.75 * n as f64 / max as f64 };
            let x = x0 + h as f64 * cw;
            let _ = write!(
                s,
                "<rect x=\"{x}\" y=\"{y}\" width=\"{:.0}\" height=\"{:.0}\" rx=\"3\" class=\"calor-base\"/><rect x=\"{x}\" y=\"{y}\" width=\"{:.0}\" height=\"{:.0}\" rx=\"3\" class=\"s-falha\" fill-opacity=\"{op:.2}\"><title>{} {h}h - {n} falha(s)</title></rect>",
                cw - 2.0,
                ch - 2.0,
                cw - 2.0,
                ch - 2.0,
                dias[d]
            );
            if n > 0 {
                let _ = write!(s, "<text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"middle\" class=\"txt num\">{n}</text>", x + (cw - 2.0) / 2.0, y + 14.5);
            }
        }
    }
    for h in (0..24).step_by(3) {
        let _ = write!(s, "<text x=\"{:.1}\" y=\"{:.0}\" text-anchor=\"middle\" class=\"txt\">{h}h</text>", x0 + h as f64 * cw + (cw - 2.0) / 2.0, 7.0 * ch + 14.0);
    }
    s.push_str("</svg>");
    s
}

#[cfg(test)]
mod testes {
    use super::*;

    fn barra(v: f64, st: &str) -> Barra {
        Barra { valor: v, status: st.into(), rotulo: "01/11 09:00".into() }
    }

    #[test]
    fn listas_vazias_nao_entram_em_panico() {
        assert!(barras_duracao(&[]).contains("Sem dados"));
        assert!(barras_percentual(&[]).contains("Sem dados"));
        assert!(barras_empilhadas(&[]).contains("Sem dados"));
        assert!(barras_horizontais(&[], "%", 100.0, "x").contains("Sem dados"));
        assert!(mapa_calor(&[[0; 24]; 7]).contains("<svg"));
    }

    #[test]
    fn dados_geram_formas_eixos_e_escapam_texto() {
        let s = barras_duracao(&[barra(10.0, "sucesso"), barra(0.0, "falha")]);
        assert!(s.contains("s-sucesso") && s.contains("s-falha"));
        assert!(s.contains("class=\"grade\"") && s.contains("10s"), "eixo Y com rótulos");
        let h = barras_horizontais(&[("<b>&".into(), 5.0)], "", 0.0, "r");
        assert!(h.contains("&lt;b&gt;&amp;"));
        let e = barras_empilhadas(&[DiaStatus { dia: "01/11".into(), sucesso: 2, falha: 1, rodando: 0, pulada: 0 }]);
        assert!(e.contains("s-falha"));
        assert!(barras_percentual(&[("a".into(), Some(100.0)), ("b".into(), None)]).contains("100%"));
    }

    #[test]
    fn tetos_redondos() {
        assert_eq!(teto(0.0), 1.0);
        assert_eq!(teto(7.0), 10.0);
        assert_eq!(teto(11.0), 20.0);
        assert_eq!(teto(45.0), 50.0);
        assert_eq!(teto_tempo(95.0), 120.0);
    }

    #[test]
    fn duracao_formatada() {
        assert_eq!(formatar_dur(45.0), "45s");
        assert_eq!(formatar_dur(125.0), "2min05s");
        assert_eq!(formatar_dur(3725.0), "1h02min");
        assert_eq!(dur_eixo(0.0), "0");
        assert_eq!(dur_eixo(90.0), "1min30");
        assert_eq!(dur_eixo(7200.0), "2h");
        assert_eq!(dur_eixo(5400.0), "1h30");
    }
}
