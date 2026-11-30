//! CSS único, inline. Tema claro e escuro por prefers-color-scheme.

pub const CSS: &str = r#"
:root{--bg:#f6f7f9;--card:#fff;--tx:#1c2430;--mudo:#5d6b7d;--borda:#dde2e9;--ok:#2e8b57;--falha:#c8372d;--run:#d98a00;--skip:#8a94a3;--barra:#3b6fd4;--link:#1f56b8;--calor:#e9edf2}
@media (prefers-color-scheme:dark){:root{--bg:#10141a;--card:#181e27;--tx:#e6ebf2;--mudo:#9aa7b8;--borda:#2a3340;--ok:#4cc38a;--falha:#ff6b60;--run:#f0b03a;--skip:#7d8898;--barra:#6c9bff;--link:#8db4ff;--calor:#222b37}}
*{box-sizing:border-box}
body{margin:0;background:var(--bg);color:var(--tx);font:15px/1.45 system-ui,-apple-system,"Segoe UI",Roboto,sans-serif}
a{color:var(--link)}
header{background:var(--card);border-bottom:1px solid var(--borda);padding:10px 16px;display:flex;flex-wrap:wrap;gap:8px 18px;align-items:center}
header strong{font-size:18px}
nav{display:flex;flex-wrap:wrap;gap:6px 14px}
nav a{text-decoration:none;padding:2px 0;border-bottom:2px solid transparent}
nav a.ativo{border-color:var(--barra);font-weight:600}
main{max-width:1100px;margin:0 auto;padding:16px}
h1{font-size:22px;margin:4px 0 14px}h2{font-size:17px;margin:22px 0 8px}
.cards{display:grid;grid-template-columns:repeat(auto-fit,minmax(150px,1fr));gap:10px;margin-bottom:16px}
.card,.painel{background:var(--card);border:1px solid var(--borda);border-radius:8px;padding:12px}
.card b{display:block;font-size:24px}.card span{color:var(--mudo);font-size:13px}
.rolagem{overflow-x:auto}
table{border-collapse:collapse;width:100%;background:var(--card);border:1px solid var(--borda);border-radius:8px}
th,td{text-align:left;padding:7px 9px;border-bottom:1px solid var(--borda);vertical-align:middle;white-space:nowrap}
th{font-size:12px;color:var(--mudo);text-transform:uppercase;letter-spacing:.03em}
tr.grupo td{background:var(--bg);font-weight:600;color:var(--mudo)}
.selo{display:inline-block;border-radius:10px;padding:1px 9px;font-size:12px;font-weight:600;color:#fff}
.selo.s-sucesso{background:var(--ok)}.selo.s-falha{background:var(--falha)}.selo.s-rodando{background:var(--run)}.selo.s-pulada{background:var(--skip)}
.selo.atrasado{background:var(--falha)}.selo.pausado{background:var(--skip)}.selo.pendente{background:var(--run)}
.grafico{width:100%;height:auto;display:block}
.grafico .txt{fill:var(--mudo);font-size:11px}.grafico .eixo{stroke:var(--borda)}
.s-sucesso{fill:var(--ok)}.s-falha{fill:var(--falha)}.s-rodando{fill:var(--run)}.s-pulada{fill:var(--skip)}.s-barra{fill:var(--barra)}.calor-base{fill:var(--calor)}
.acoes{display:flex;flex-wrap:wrap;gap:8px;margin:10px 0}
button,.botao{font:inherit;padding:6px 14px;border-radius:6px;border:1px solid var(--borda);background:var(--card);color:var(--tx);cursor:pointer}
button.link{border:0;background:none;color:var(--link);padding:2px 0;text-decoration:underline}
header form{margin:0}
button.primario{background:var(--barra);border-color:var(--barra);color:#fff}
input[type=password],textarea{font:inherit;width:100%;padding:8px;border-radius:6px;border:1px solid var(--borda);background:var(--bg);color:var(--tx)}
textarea{min-height:90px}
dl{display:grid;grid-template-columns:max-content 1fr;gap:4px 14px;margin:0}dt{color:var(--mudo)}dd{margin:0;word-break:break-all}
pre{background:var(--card);border:1px solid var(--borda);border-radius:8px;padding:12px;overflow-x:auto;white-space:pre-wrap;word-break:break-word;font-size:13px}
.aviso{background:var(--card);border-left:4px solid var(--run);padding:8px 12px;margin-bottom:12px;border-radius:4px}
.login{max-width:340px;margin:12vh auto;padding:0 16px}
.mudo{color:var(--mudo)}
.pag{display:flex;gap:14px;margin:10px 0}
@media (max-width:600px){main{padding:10px}h1{font-size:19px}}
"#;
