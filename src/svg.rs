//! Gráficos em SVG inline, funções puras (sem I/O). Cores vêm de classes do CSS.

use std::fmt::Write;

pub struct DiaStatus {
    pub dia: String,
    pub sucesso: i64,
    pub falha: i64,
    pub rodando: i64,
    pub pulada: i64,
}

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

fn abrir(w: u32, h: u32, rotulo: &str) -> String {
    format!(
        "<svg class=\"grafico\" viewBox=\"0 0 {w} {h}\" role=\"img\" aria-label=\"{}\" preserveAspectRatio=\"xMidYMid meet\">",
        esc(rotulo)
    )
}

fn vazio(rotulo: &str) -> String {
    format!(
        "{}<text x=\"300\" y=\"60\" text-anchor=\"middle\" class=\"txt\">Sem dados</text></svg>",
        abrir(600, 120, rotulo)
    )
}

/// Mini-faixa de status (mais antigo à esquerda).
pub fn faixa(status: &[&str]) -> String {
    let mut s = abrir(14 * 8, 12, "Últimas execuções");
    for (i, st) in status.iter().enumerate() {
        let _ = write!(s, "<rect x=\"{}\" y=\"0\" width=\"6\" height=\"12\" rx=\"1\" class=\"{}\"/>", i * 8, classe(st));
    }
    s.push_str("</svg>");
    s
}

/// Barras da duração (segundos) por execução, coloridas por status.
pub fn barras_duracao(itens: &[(f64, &str)]) -> String {
    if itens.is_empty() {
        return vazio("Duração das execuções");
    }
    let (w, h, base) = (600.0, 180.0, 150.0);
    let max = itens.iter().map(|i| i.0).fold(1.0_f64, f64::max);
    let largura = w / itens.len() as f64;
    let mut s = abrir(600, 180, "Duração das últimas execuções");
    for (i, (d, st)) in itens.iter().enumerate() {
        let alt = (d / max * (base - 10.0)).max(1.0);
        let _ = write!(
            s,
            "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" class=\"{}\"><title>{:.0} s ({})</title></rect>",
            i as f64 * largura + 1.0,
            base - alt,
            (largura - 2.0).max(1.0),
            alt,
            classe(st),
            d,
            esc(st)
        );
    }
    let _ = write!(s, "<text x=\"2\" y=\"{}\" class=\"txt\">máx {} </text></svg>", h - 8.0, formatar_dur(max));
    s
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
    let (w, base, topo) = (600.0, 140.0, 10.0);
    let largura = w / dias.len() as f64;
    let mut s = abrir(600, 170, "Taxa de sucesso por dia");
    let _ = write!(s, "<line x1=\"0\" y1=\"{base}\" x2=\"600\" y2=\"{base}\" class=\"eixo\"/>");
    for (i, (dia, pct)) in dias.iter().enumerate() {
        if let Some(p) = pct {
            let alt = (p / 100.0 * (base - topo)).max(1.0);
            let _ = write!(
                s,
                "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" class=\"{}\"><title>{} : {:.0}%</title></rect>",
                i as f64 * largura + 1.0,
                base - alt,
                (largura - 2.0).max(1.0),
                alt,
                if *p >= 90.0 { "s-sucesso" } else if *p >= 60.0 { "s-rodando" } else { "s-falha" },
                esc(dia),
                p
            );
        }
    }
    if let (Some(a), Some(b)) = (dias.first(), dias.last()) {
        let _ = write!(
            s,
            "<text x=\"2\" y=\"162\" class=\"txt\">{}</text><text x=\"598\" y=\"162\" text-anchor=\"end\" class=\"txt\">{}</text>",
            esc(&a.0),
            esc(&b.0)
        );
    }
    s.push_str("</svg>");
    s
}

/// Execuções por dia, empilhadas por status.
pub fn barras_empilhadas(dias: &[DiaStatus]) -> String {
    if dias.is_empty() {
        return vazio("Execuções por dia");
    }
    let (w, base, topo) = (600.0, 140.0, 10.0);
    let max = dias
        .iter()
        .map(|d| d.sucesso + d.falha + d.rodando + d.pulada)
        .max()
        .unwrap_or(1)
        .max(1) as f64;
    let largura = w / dias.len() as f64;
    let mut s = abrir(600, 170, "Execuções por dia por status");
    let _ = write!(s, "<line x1=\"0\" y1=\"{base}\" x2=\"600\" y2=\"{base}\" class=\"eixo\"/>");
    for (i, d) in dias.iter().enumerate() {
        let mut y = base;
        for (n, st) in [(d.sucesso, "sucesso"), (d.falha, "falha"), (d.rodando, "rodando"), (d.pulada, "pulada")] {
            if n == 0 {
                continue;
            }
            let alt = n as f64 / max * (base - topo);
            y -= alt;
            let _ = write!(
                s,
                "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"{:.1}\" class=\"{}\"><title>{} : {} {}</title></rect>",
                i as f64 * largura + 1.0,
                y,
                (largura - 2.0).max(1.0),
                alt,
                classe(st),
                esc(&d.dia),
                n,
                st
            );
        }
    }
    if let (Some(a), Some(b)) = (dias.first(), dias.last()) {
        let _ = write!(
            s,
            "<text x=\"2\" y=\"162\" class=\"txt\">{}</text><text x=\"598\" y=\"162\" text-anchor=\"end\" class=\"txt\">{}</text>",
            esc(&a.dia),
            esc(&b.dia)
        );
    }
    s.push_str("</svg>");
    s
}

/// Barras horizontais com rótulo e valor; `max` = fundo de escala (se 0, usa o maior valor).
pub fn barras_horizontais(itens: &[(String, f64)], sufixo: &str, max: f64, rotulo: &str) -> String {
    if itens.is_empty() {
        return vazio(rotulo);
    }
    let max = if max > 0.0 { max } else { itens.iter().map(|i| i.1).fold(1.0_f64, f64::max) };
    let linha = 22;
    let h = itens.len() as u32 * linha + 6;
    let mut s = abrir(600, h, rotulo);
    for (i, (nome, v)) in itens.iter().enumerate() {
        let y = i as u32 * linha + 3;
        let larg = (v / max * 300.0).clamp(1.0, 300.0);
        let nome_curto: String = nome.chars().take(28).collect();
        let _ = write!(
            s,
            "<text x=\"190\" y=\"{}\" text-anchor=\"end\" class=\"txt\">{}</text><rect x=\"196\" y=\"{}\" width=\"{:.1}\" height=\"14\" rx=\"2\" class=\"s-barra\"/><text x=\"{:.1}\" y=\"{}\" class=\"txt\">{:.1}{}</text>",
            y + 12,
            esc(&nome_curto),
            y,
            larg,
            196.0 + larg + 6.0,
            y + 12,
            v,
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
    let mut s = abrir(600, 7 * 20 + 22, "Falhas por hora do dia e dia da semana");
    for (d, linha) in m.iter().enumerate() {
        let y = d * 20;
        let _ = write!(s, "<text x=\"28\" y=\"{}\" text-anchor=\"end\" class=\"txt\">{}</text>", y + 14, dias[d]);
        for (h, &n) in linha.iter().enumerate() {
            let op = if max == 0 || n == 0 { 0.0 } else { 0.2 + 0.8 * n as f64 / max as f64 };
            let _ = write!(
                s,
                "<rect x=\"{}\" y=\"{}\" width=\"21\" height=\"17\" rx=\"2\" class=\"calor-base\"/><rect x=\"{}\" y=\"{}\" width=\"21\" height=\"17\" rx=\"2\" class=\"s-falha\" fill-opacity=\"{:.2}\"><title>{} {}h : {} falha(s)</title></rect>",
                34 + h * 23,
                y,
                34 + h * 23,
                y,
                op,
                dias[d],
                h,
                n
            );
        }
    }
    for h in (0..24).step_by(3) {
        let _ = write!(s, "<text x=\"{}\" y=\"158\" class=\"txt\">{h}h</text>", 34 + h * 23);
    }
    s.push_str("</svg>");
    s
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn listas_vazias_nao_entram_em_panico() {
        assert!(faixa(&[]).contains("<svg"));
        assert!(barras_duracao(&[]).contains("Sem dados"));
        assert!(barras_percentual(&[]).contains("Sem dados"));
        assert!(barras_empilhadas(&[]).contains("Sem dados"));
        assert!(barras_horizontais(&[], "%", 100.0, "x").contains("Sem dados"));
        assert!(mapa_calor(&[[0; 24]; 7]).contains("<svg"));
    }

    #[test]
    fn dados_geram_formas_e_escapam_texto() {
        let s = barras_duracao(&[(10.0, "sucesso"), (0.0, "falha")]);
        assert!(s.contains("s-sucesso") && s.contains("s-falha"));
        let h = barras_horizontais(&[("<b>&".into(), 5.0)], "", 0.0, "r");
        assert!(h.contains("&lt;b&gt;&amp;"));
        let e = barras_empilhadas(&[DiaStatus { dia: "01/11".into(), sucesso: 2, falha: 1, rodando: 0, pulada: 0 }]);
        assert!(e.contains("s-falha"));
        assert!(barras_percentual(&[("a".into(), Some(100.0)), ("b".into(), None)]).contains("rect"));
    }

    #[test]
    fn duracao_formatada() {
        assert_eq!(formatar_dur(45.0), "45s");
        assert_eq!(formatar_dur(125.0), "2min05s");
        assert_eq!(formatar_dur(3725.0), "1h02min");
    }
}
