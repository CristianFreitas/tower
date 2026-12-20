//! CSS único, inline. Tema claro e escuro por prefers-color-scheme; zero JavaScript.

pub const CSS: &str = r#"
:root{color-scheme:light dark;
--bg:#f6f7f9;--surf:#fff;--surf2:#eff2f6;--tx:#141a23;--mudo:#566274;--borda:#e0e5ec;--forte:#c6cdd8;
--acc:#3358d4;--acc-tx:#fff;--link:#2547b8;--foco:#3358d4;
--ok-fg:#11663a;--ok-bg:#def3e6;--falha-fg:#a4221a;--falha-bg:#fde7e5;--run-fg:#7a4a00;--run-bg:#fdefd0;
--skip-fg:#475262;--skip-bg:#e8ecf1;--atraso-fg:#8a3700;--atraso-bg:#ffe5d0;
--c-ok:#2f9e6b;--c-falha:#d6392d;--c-run:#cf8a00;--c-skip:#8792a2;--c-barra:#4a6fe0;--c-calor:#e8ecf1;
--sombra:0 1px 2px rgba(20,26,35,.05)}
@media (prefers-color-scheme:dark){:root{
--bg:#0d1117;--surf:#151b23;--surf2:#1c232d;--tx:#e8edf3;--mudo:#9ba7b6;--borda:#263040;--forte:#364255;
--acc:#4766e8;--link:#8fb0ff;--foco:#8fb0ff;
--ok-fg:#5fd49a;--ok-bg:#12301f;--falha-fg:#ff9087;--falha-bg:#3a1714;--run-fg:#f5bd52;--run-bg:#38290a;
--skip-fg:#aab4c2;--skip-bg:#262d38;--atraso-fg:#ffa66b;--atraso-bg:#3a2008;
--c-ok:#3fbf86;--c-falha:#ff6b60;--c-run:#f0b03a;--c-skip:#7d8898;--c-barra:#6c8cff;--c-calor:#222b37;--sombra:none}}
*{box-sizing:border-box}
html{-webkit-text-size-adjust:100%}
body{margin:0;background:var(--bg);color:var(--tx);font:15px/1.5 system-ui,-apple-system,"Segoe UI",Roboto,"Helvetica Neue",sans-serif;font-variant-numeric:tabular-nums}
a{color:var(--link);text-underline-offset:2px}
:focus-visible{outline:2px solid var(--foco);outline-offset:2px;border-radius:4px}
.pular{position:absolute;left:-999px;top:0;background:var(--acc);color:var(--acc-tx);padding:10px 14px;z-index:20;border-radius:0 0 6px 0}
.pular:focus{left:0}
code,.mono{font-family:ui-monospace,SFMono-Regular,Menlo,Consolas,monospace;font-size:.9em}
code{background:var(--surf2);border-radius:4px;padding:1px 6px;overflow-wrap:anywhere}
h1{font-size:24px;line-height:1.25;margin:0;letter-spacing:-.01em}
h2{font-size:16px;margin:0;letter-spacing:-.005em}
h3{font-size:15px;margin:0}
.mudo{color:var(--mudo)}
.ic{width:1em;height:1em;flex:none;vertical-align:-.12em}

/* layout */
.lateral{position:sticky;top:0;height:100vh;flex:none;width:236px;background:var(--surf);border-right:1px solid var(--borda);display:flex;flex-direction:column;padding:16px 12px;gap:18px;z-index:10}
.marca{display:flex;align-items:center;gap:10px;color:var(--tx);text-decoration:none;font-weight:650;font-size:17px;letter-spacing:-.01em;padding:4px 8px;min-height:44px}
.marca .logo{width:30px;height:30px;border-radius:8px;background:var(--acc);color:var(--acc-tx);display:grid;place-items:center}
.marca .logo svg{width:19px;height:19px}
.lateral nav{display:flex;flex-direction:column;gap:2px;flex:1}
.nav,.lateral .sair button{display:flex;align-items:center;gap:10px;min-height:44px;padding:0 12px;border-radius:8px;color:var(--mudo);text-decoration:none;font:inherit;font-weight:500;background:none;border:0;width:100%;cursor:pointer;text-align:left}
.nav .ic,.lateral .sair .ic{width:18px;height:18px}
.nav:hover,.lateral .sair button:hover{background:var(--surf2);color:var(--tx)}
.nav[aria-current=page]{background:var(--surf2);color:var(--tx);font-weight:650;box-shadow:inset 3px 0 0 var(--acc)}
.lateral form{margin:0}
.conteudo{flex:1;min-width:0;padding:28px 32px 56px;max-width:1240px}
.cab{display:flex;flex-direction:column;gap:4px;margin-bottom:20px}
.cab p{margin:0;color:var(--mudo);max-width:68ch}
.voltar{display:inline-flex;align-items:center;gap:6px;min-height:44px;color:var(--mudo);text-decoration:none;margin:-10px 0 0 -4px;padding:0 4px}
.voltar:hover{color:var(--tx)}
@media (min-width:769px){body:has(.lateral){display:flex;align-items:flex-start}}
@media (max-width:768px){
 body:has(.lateral){display:block}
 .lateral{position:sticky;top:0;height:auto;inset:auto;width:auto;flex-direction:row;flex-wrap:wrap;align-items:center;justify-content:space-between;gap:0 8px;padding:6px 12px;border-right:0;border-bottom:1px solid var(--borda)}
 .marca{min-height:44px}
 .lateral nav{order:3;flex:0 0 100%;flex-direction:row;gap:4px;padding:2px 0 6px}
 .nav{flex:1;justify-content:center;padding:0 4px;font-size:13.5px;gap:5px;white-space:nowrap}
 .nav .ic{width:16px;height:16px}
 .nav[aria-current=page]{box-shadow:inset 0 -3px 0 var(--acc);border-radius:8px 8px 4px 4px}
 .lateral .sair{order:2}
 .lateral .sair button{width:auto;padding:0 10px}
 .conteudo{padding:18px 16px 48px}
 h1{font-size:21px}
}

/* peças */
.painel,.cartao,.kpi{background:var(--surf);border:1px solid var(--borda);border-radius:12px;box-shadow:var(--sombra)}
.painel{padding:16px 18px;margin-bottom:16px}
.painel>h2+p{margin:2px 0 12px;color:var(--mudo);font-size:14px}
.pilula{display:inline-flex;align-items:center;gap:5px;border-radius:999px;padding:2px 10px 2px 8px;font-size:12.5px;font-weight:600;line-height:1.5;white-space:nowrap}
.pilula .ic{width:13px;height:13px}
.p-sucesso{background:var(--ok-bg);color:var(--ok-fg)}.p-falha{background:var(--falha-bg);color:var(--falha-fg)}
.p-rodando,.p-pendente{background:var(--run-bg);color:var(--run-fg)}
.p-pulada,.p-pausado,.p-vazio{background:var(--skip-bg);color:var(--skip-fg)}
.p-atrasado{background:var(--atraso-bg);color:var(--atraso-fg)}
.pilulas{display:flex;flex-wrap:wrap;gap:6px;align-items:center}
button,.botao{font:inherit;font-weight:550;min-height:44px;padding:0 18px;border-radius:8px;border:1px solid var(--forte);background:var(--surf);color:var(--tx);cursor:pointer;display:inline-flex;align-items:center;justify-content:center;gap:8px;text-decoration:none}
button:hover,.botao:hover{background:var(--surf2)}
button.primario,.botao.primario{background:var(--acc);border-color:var(--acc);color:var(--acc-tx)}
button.primario:hover,.botao.primario:hover{filter:brightness(1.1);background:var(--acc)}
button:disabled{opacity:.55;cursor:not-allowed}
.acoes{display:flex;flex-wrap:wrap;gap:10px;align-items:center;margin-top:16px}
.acoes form{margin:0}
.aviso{background:var(--surf);border:1px solid var(--borda);border-left:4px solid var(--c-run);padding:10px 14px;margin:0 0 16px;border-radius:8px}
input[type=password],textarea{font:inherit;width:100%;padding:10px 12px;border-radius:8px;border:1px solid var(--forte);background:var(--bg);color:var(--tx);min-height:44px}
textarea{min-height:96px;resize:vertical}
label{font-weight:550}

/* visão geral */
.resumo{display:flex;align-items:center;gap:12px;margin:0 0 20px}
.resumo .selo-grande{width:40px;height:40px;border-radius:12px;display:grid;place-items:center;flex:none}
.resumo .selo-grande .ic{width:22px;height:22px}
.resumo h1{font-size:26px}
.resumo p{margin:0;color:var(--mudo);font-size:14px}
.kpis{display:grid;grid-template-columns:repeat(6,minmax(0,1fr));gap:12px;margin-bottom:24px}
.kpi{padding:14px 16px}
.kpi b{display:block;font-size:26px;line-height:1.15;font-weight:650;letter-spacing:-.02em}
.kpi span{color:var(--mudo);font-size:13px}
@media (max-width:900px){.kpis{grid-template-columns:repeat(2,minmax(0,1fr))}.kpi:last-child:nth-child(odd){grid-column:1/-1}.resumo h1{font-size:22px}}
.atencao{border:1px solid var(--borda);border-left:4px solid var(--c-falha);background:var(--surf);border-radius:12px;padding:14px 18px 6px;margin-bottom:26px}
.atencao h2{display:flex;align-items:center;gap:8px;margin-bottom:6px}
.atencao ul{list-style:none;margin:0;padding:0}
.atencao li{display:flex;flex-wrap:wrap;align-items:center;gap:6px 12px;padding:10px 0;border-top:1px solid var(--borda)}
.atencao li:first-child{border-top:0}
.atencao li a{font-weight:600}
.atencao li span.mudo{font-size:14px}
.grupo{margin-bottom:28px}
.grupo>h2{display:flex;align-items:baseline;gap:10px;margin-bottom:10px;text-transform:capitalize}
.grupo>h2 small{font-size:13px;font-weight:400;color:var(--mudo);text-transform:none}
.cartoes{display:grid;grid-template-columns:repeat(auto-fill,minmax(310px,1fr));gap:12px}
.cartao{position:relative;padding:14px 16px;display:flex;flex-direction:column;gap:8px;min-width:0}
.cartao:hover{border-color:var(--forte)}
.cartao.problema{border-color:var(--c-falha)}
.cartao .topo{display:flex;justify-content:space-between;align-items:flex-start;gap:10px}
.cartao h3 a{color:var(--tx);text-decoration:none;overflow-wrap:anywhere}
.cartao h3 a::after{content:"";position:absolute;inset:0;border-radius:12px}
.cartao h3 a:focus-visible{outline:0}
.cartao:has(h3 a:focus-visible){outline:2px solid var(--foco);outline-offset:2px}
.desc{margin:0;color:var(--mudo);font-size:14px;display:-webkit-box;-webkit-line-clamp:2;-webkit-box-orient:vertical;overflow:hidden}
.agenda{margin:0;display:flex;align-items:center;gap:6px;font-size:13.5px;color:var(--tx)}
.agenda .ic{color:var(--mudo)}
.meta{display:grid;grid-template-columns:repeat(3,minmax(0,1fr));gap:8px;margin:2px 0 0}
.meta div{min-width:0}
.meta dt{font-size:12px;color:var(--mudo)}
.meta dd{margin:0;font-weight:550;font-size:14px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.faixa{display:flex;align-items:flex-end;gap:3px;height:26px;margin-top:4px}
.faixa a{position:relative;z-index:1;flex:1;max-width:18px;min-width:6px;border-radius:2px;display:block}
.faixa a.f-sucesso{height:58%;background:var(--c-ok)}
.faixa a.f-falha{height:100%;background:var(--c-falha)}
.faixa a.f-rodando{height:78%;background:repeating-linear-gradient(45deg,var(--c-run) 0 3px,transparent 3px 5px);border:1px solid var(--c-run)}
.faixa a.f-pulada{height:22%;background:var(--c-skip)}
.faixa a:hover,.faixa a:focus-visible{outline:2px solid var(--foco);outline-offset:1px}
.faixa .vazia{font-size:13px;color:var(--mudo);align-self:center}

/* detalhe */
.ficha{display:grid;grid-template-columns:max-content minmax(0,1fr);gap:8px 18px;margin:14px 0 0}
.ficha dt{color:var(--mudo);font-size:14px}.ficha dd{margin:0;overflow-wrap:anywhere}
.descricao{margin:12px 0 0;max-width:75ch}
@media (max-width:600px){.ficha{grid-template-columns:1fr;gap:0}.ficha dt{margin-top:10px}}
.nums{display:grid;grid-template-columns:repeat(4,minmax(0,1fr));gap:12px;margin:0 0 16px}
@media (max-width:900px){.nums{grid-template-columns:repeat(2,minmax(0,1fr))}}
.legenda{display:flex;flex-wrap:wrap;gap:6px 16px;margin:10px 0 0;padding:0;list-style:none;font-size:13px;color:var(--mudo)}
.legenda li{display:flex;align-items:center;gap:6px}
.legenda i{width:12px;height:12px;border-radius:3px;display:inline-block}
.rolagem{overflow-x:auto;max-width:100%}
.rolagem:focus-visible{outline-offset:-2px}
.hbarras{list-style:none;margin:0;padding:0;display:flex;flex-direction:column;gap:8px}
.hbarras li{display:grid;grid-template-columns:minmax(90px,200px) minmax(0,1fr) 56px;align-items:center;gap:10px;font-size:13px}
.hn{color:var(--mudo);text-align:right;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.ht{background:var(--surf2);border-radius:3px;height:16px;display:block;overflow:hidden}
.hb{display:block;height:100%;background:var(--c-barra);border-radius:3px}
.hv{font-weight:600;font-variant-numeric:tabular-nums}
@media(max-width:640px){.hbarras li{grid-template-columns:minmax(0,1fr) 52px;gap:2px 8px}.hbarras .hn{grid-column:1/-1;text-align:left}.hbarras .ht{grid-column:1}.hbarras .hv{grid-column:2;text-align:right}.grafico .txt{font-size:15px}.grafico .num{font-size:13px}.grafico .so-largo{display:none}}
.grafico{width:100%;height:auto;display:block}
.grafico .txt{fill:var(--mudo);font-size:12px}.grafico .num{fill:var(--tx);font-size:10.5px;font-weight:600}.grafico .val{fill:var(--tx)}
.grafico .eixo{stroke:var(--forte)}.grafico .grade{stroke:var(--borda);stroke-dasharray:3 3}
.s-sucesso{fill:var(--c-ok);background:var(--c-ok)}.s-falha{fill:var(--c-falha);background:var(--c-falha)}.s-rodando{fill:var(--c-run);background:var(--c-run)}
.s-pulada{fill:var(--c-skip);background:var(--c-skip)}.s-barra{fill:var(--c-barra)}.calor-base{fill:var(--c-calor)}
.vazio-estado{text-align:center;padding:26px 12px;color:var(--mudo)}
.vazio-estado b{display:block;color:var(--tx);margin-bottom:4px}

/* tabelas */
.tabela{width:100%;border-collapse:collapse;font-size:14px}
.tabela th{text-align:left;font-size:12px;font-weight:600;color:var(--mudo);padding:8px 12px;border-bottom:1px solid var(--borda);white-space:nowrap}
.tabela td{padding:10px 12px;border-bottom:1px solid var(--borda);vertical-align:middle}
.tabela tr:last-child td{border-bottom:0}
.tabela td a{display:inline-block;padding:8px 0}
.tabela .num{text-align:right}
.painel.tab{padding:6px 6px}
@media (max-width:768px){
 .tabela thead{position:absolute;left:-9999px}
 .tabela,.tabela tbody,.tabela tr,.tabela td{display:block}
 .tabela tr{padding:10px 8px;border-bottom:1px solid var(--borda)}
 .tabela tr:last-child{border-bottom:0}
 .tabela td{border:0;padding:3px 8px;display:flex;justify-content:space-between;gap:16px;text-align:right}
 .tabela td::before{content:attr(data-r);color:var(--mudo);text-align:left;flex:none}
 .tabela td[data-r=""]::before{content:none}
}
.pag{display:flex;gap:14px;align-items:center;margin:12px 4px 2px}

/* log */
.logbar{display:flex;flex-wrap:wrap;gap:8px 18px;align-items:center;justify-content:space-between;margin-bottom:10px}
.logbar nav{display:flex;gap:16px}
.logbar nav a{display:inline-flex;align-items:center;min-height:44px}
ol.log{margin:0;padding:10px 0;list-style:none;counter-reset:l;background:var(--surf2);border:1px solid var(--borda);border-radius:10px;max-height:72vh;overflow:auto;font:12.5px/1.55 ui-monospace,SFMono-Regular,Menlo,Consolas,monospace}
ol.log li{counter-increment:l;display:grid;grid-template-columns:54px minmax(0,1fr);gap:0 12px;padding:0 12px 0 0;min-height:1.55em;white-space:pre-wrap;overflow-wrap:anywhere;scroll-margin:40px}
ol.log li::before{content:counter(l);text-align:right;color:var(--mudo);user-select:none;padding-left:6px}
ol.log li.erro{background:var(--falha-bg);color:var(--falha-fg);box-shadow:inset 3px 0 0 var(--c-falha)}
ol.log li:target{outline:2px solid var(--foco);outline-offset:-2px}

/* login */
.login{max-width:380px;margin:12vh auto 0;padding:0 16px}
.login .painel{padding:24px}
.login .marca{padding:0;margin-bottom:12px}
.login p{margin:12px 0}
.confirma{max-width:620px}
.confirma .acoes{margin-top:20px}
@media (prefers-reduced-motion:no-preference){a,button,.botao,.nav{transition:background-color .12s,color .12s}}
"#;
