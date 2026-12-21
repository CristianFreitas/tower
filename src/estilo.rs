//! CSS único, inline: direção "Fluxo vivo" v3. Claro e escuro por prefers-color-scheme; zero JavaScript.
//! A fonte (Hanken Grotesk variável, OFL) é servida em `/estatico/` com `display=swap`; a pilha do sistema cobre a espera.

pub const CSS: &str = r#"
@font-face{font-family:"Hanken Grotesk";font-style:normal;font-weight:400 800;font-display:swap;src:url(/estatico/HankenGrotesk-latin.woff2) format("woff2")}
:root{color-scheme:light dark;
--bg:#fff;--bg2:#f3f3f0;--plano:#d8d8d4;--plano2:#e9e9e6;--ink:#0d0d0c;--ink2:#45453f;--ink3:#66665f;--hair:#c4c4be;
--sinal:#ffe600;--no-sinal:#0d0d0c;--ok:#0b7a4b;--bad:#c4210f;--warn:#9a5200;--info:#1d4fd7;--bar:#0d0d0c;--no-bar:#fff;
--c-ok:var(--ok);--c-falha:var(--bad);--c-run:var(--warn);--c-skip:var(--ink3);--c-barra:var(--ink);--c-calor:var(--plano2)}
@media (prefers-color-scheme:dark){:root{
--bg:#1a1a19;--bg2:#222221;--plano:#2d2d2b;--plano2:#262624;--ink:#f4f4f1;--ink2:#c3c3bc;--ink3:#a09f98;--hair:#3b3b38;
--ok:#3ecf8e;--bad:#ff6f5a;--warn:#f2a73a;--info:#86a8ff;--bar:#000;--no-bar:#f4f4f1}}
*{box-sizing:border-box}
html{-webkit-text-size-adjust:100%}
body{margin:0;background:var(--bg);color:var(--ink);font:16px/1.5 "Hanken Grotesk",system-ui,-apple-system,"Segoe UI",Roboto,"Helvetica Neue",sans-serif;font-variant-numeric:tabular-nums;-webkit-font-smoothing:antialiased}
h1,h2,h3,h4,p,ul,ol,dl,dd,figure{margin:0}
ul,ol{padding:0;list-style:none}
a{color:var(--ink);text-underline-offset:3px;text-decoration-thickness:2px}
:focus-visible{outline:3px solid var(--info);outline-offset:2px}
.pular{position:absolute;left:-999px;top:0;background:var(--sinal);color:var(--no-sinal);padding:10px 14px;z-index:30;font-weight:700}
.pular:focus{left:0}
.so-leitor{position:absolute;width:1px;height:1px;overflow:hidden;clip:rect(0 0 0 0);white-space:nowrap}
code,.mono{font-family:ui-monospace,SFMono-Regular,Menlo,Consolas,monospace;font-size:.88em}
code{background:var(--plano2);padding:1px 6px;overflow-wrap:anywhere}
pre{margin:0;font:600 13px/1.55 ui-monospace,SFMono-Regular,Menlo,Consolas,monospace;background:var(--plano2);border-left:4px solid var(--ink);padding:10px 12px;white-space:pre-wrap;overflow-wrap:anywhere}
h1{font-size:40px;line-height:1.04;font-weight:800;letter-spacing:-.035em}
h2{font-size:20px;line-height:1.2;font-weight:800;letter-spacing:-.02em;margin:28px 0 10px}
h3{font-size:16px;font-weight:700}
.mudo{color:var(--ink2)}
.ic{width:18px;height:18px;flex:none;display:inline-block;vertical-align:middle}
@keyframes pulso{0%{box-shadow:0 0 0 0 var(--halo,rgba(29,79,215,.45))}100%{box-shadow:0 0 0 10px transparent}}
@keyframes giro{to{transform:rotate(360deg)}}
@media (prefers-reduced-motion:reduce){*{animation:none!important;transition:none!important}}

/* barra do topo */
.topo-app{background:var(--bar);color:var(--no-bar);display:flex;align-items:center;gap:20px;padding:0 24px;min-height:56px;position:sticky;top:0;z-index:20;flex-wrap:wrap}
.topo-app a,.topo-app summary,.topo-app button{color:var(--no-bar)}
.marca{display:flex;align-items:center;gap:10px;font-weight:800;font-size:19px;letter-spacing:-.02em;text-decoration:none;min-height:44px}
.marca .logo{width:26px;height:26px;display:grid;place-items:center}
.marca .logo svg{width:26px;height:26px}
.nav-desk{display:flex;gap:2px;flex:1;min-width:0}
.nav{color:var(--no-bar);text-decoration:none;font-size:14px;font-weight:600;padding:0 12px;min-height:44px;display:inline-flex;align-items:center;opacity:.82;white-space:nowrap}
.nav:hover{opacity:1;background:rgba(255,255,255,.14)}
.nav[aria-current=page]{opacity:1;background:var(--bg);color:var(--ink)}
.quem{display:flex;align-items:center;gap:12px;font-size:13px}
.conta .troca{display:grid;gap:6px;padding:10px;border-bottom:1.5px solid var(--hair)}
.conta .troca select{width:100%}
.conta .troca button{border:2px solid var(--ink);min-height:40px;justify-content:center;width:100%}
.conta .gaveta .troca button:hover{background:var(--plano2)}
.org-nome{font-weight:600}
.conta{position:relative}
.conta>summary,.menu-m>summary{list-style:none;cursor:pointer;min-height:44px;display:inline-flex;align-items:center;gap:6px;font-weight:600;font-size:13px;padding:0 4px}
.conta>summary::-webkit-details-marker,.menu-m>summary::-webkit-details-marker{display:none}
.conta>summary::after{content:"\25BE"}
.conta .gaveta{position:absolute;right:0;top:100%;min-width:230px;background:var(--bg);color:var(--ink);border:2px solid var(--ink);padding:6px;z-index:25;display:grid;gap:0}
.conta .gaveta p{padding:8px 10px;font-size:13px;color:var(--ink2);border-bottom:1.5px solid var(--hair);overflow-wrap:anywhere}
.conta .gaveta a,.conta .gaveta button{display:flex;align-items:center;min-height:44px;padding:0 10px;color:var(--ink);text-decoration:none;font-weight:600;font-size:14px;border:0;background:none;width:100%;text-align:left;cursor:pointer}
.conta .gaveta a:hover,.conta .gaveta button:hover{background:var(--plano2)}
.conta .gaveta form{margin:0}
.menu-m{display:none}
.fic{display:inline-block;font-size:12px;font-weight:800;letter-spacing:.06em;text-transform:uppercase;border:1.5px solid currentColor;padding:2px 8px;white-space:nowrap}
@media (max-width:860px){
 .topo-app{padding:0 16px;gap:10px;justify-content:space-between}
 .nav-desk{display:none}
 .menu-m{display:block;order:3;flex:0 0 100%}
 .menu-m>summary{border:1.5px solid var(--no-bar);padding:0 12px;margin:0 0 8px;width:100%;justify-content:space-between}
 .menu-m>summary::after{content:"\25BE"}
 .menu-m nav{display:grid;padding-bottom:8px}
 .menu-m .nav{opacity:1;min-height:48px}
 .org-nome{display:none}
 .conta>summary{max-width:46vw;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
}

/* página */
.conteudo{max-width:1400px;margin:0 auto;padding:28px 32px 64px}
.cab{display:flex;flex-direction:column;gap:6px;margin-bottom:24px}
.cab p{color:var(--ink2);max-width:68ch}
.voltar{display:inline-flex;align-items:center;gap:6px;min-height:44px;color:var(--ink2);font-size:14px;font-weight:600;text-decoration:none;margin:-8px 0 0 -4px;padding:0 4px}
.voltar:hover{color:var(--ink);text-decoration:underline}
.migalha{font-size:13px;color:var(--ink2);font-weight:500;display:flex;gap:8px;align-items:center;flex-wrap:wrap}
@media (max-width:860px){.conteudo{padding:20px 16px 48px}h1{font-size:30px}}

/* peças */
.painel,.cartao,.kpi{background:var(--bg);border:2px solid var(--ink);min-width:0}
.painel{padding:20px;margin-bottom:20px}
.painel>h2:first-child{margin-top:0}
.painel>h2+p{margin:2px 0 14px;color:var(--ink2);font-size:14px}
.rotulo{font-size:12px;font-weight:700;letter-spacing:.1em;text-transform:uppercase;color:var(--ink2)}
.pilula{display:inline-flex;align-items:center;gap:7px;border:2px solid var(--ink);background:var(--bg);padding:3px 11px 3px 6px;font-size:12.5px;font-weight:700;letter-spacing:.03em;text-transform:uppercase;border-radius:999px;white-space:nowrap;line-height:1.25;color:var(--ink)}
.pilula .ic{width:18px;height:18px}
.p-sucesso .ic{color:var(--ok)}.p-falha .ic,.p-parcial .ic{color:var(--bad)}.p-atrasado .ic,.p-rodando .ic,.p-pendente .ic{color:var(--warn)}
.p-aguardando{border-style:dashed}.p-aguardando .ic{color:var(--info)}
.p-pausado .ic,.p-pulada .ic,.p-vazio .ic,.p-velho .ic{color:var(--ink3)}
.p-vazio,.p-planejado{border-style:dotted;color:var(--ink2)}
.pilulas{display:flex;flex-wrap:wrap;gap:6px;align-items:center}
.selo{display:inline-flex;align-items:center;gap:6px;font-size:11px;font-weight:800;letter-spacing:.08em;text-transform:uppercase;padding:2px 8px 2px 6px;border:2px solid var(--ink);background:var(--bg);color:var(--ink);line-height:1.3;white-space:nowrap}
.selo::before{content:"";width:10px;height:10px;border-radius:50%;border:2px solid currentColor;flex:none}
.selo.existe{background:var(--ink);color:var(--bg)}.selo.existe::before{background:currentColor}
.selo.piloto::before{background:linear-gradient(90deg,currentColor 50%,transparent 50%)}
.selo.proximo{border-style:dashed}
.selo.planejado{border-style:dotted;color:var(--ink2);border-color:var(--ink3)}.selo.planejado::before{border-style:dotted}
.selo.aviso-s{border-color:var(--warn);color:var(--warn);border-style:dashed}.selo.aviso-s::before{display:none}
button,.botao{font:inherit;font-weight:700;font-size:15px;min-height:44px;padding:0 18px;border:2px solid var(--ink);background:var(--bg);color:var(--ink);cursor:pointer;display:inline-flex;align-items:center;justify-content:center;gap:8px;text-decoration:none;border-radius:2px;line-height:1.1}
button:hover,.botao:hover{background:var(--plano2)}
button.primario,.botao.primario{background:var(--ink);color:var(--bg)}
button.primario:hover,.botao.primario:hover{background:var(--ink2)}
.botao.sinal,button.sinal{background:var(--sinal);color:var(--no-sinal);border-color:#0d0d0c}
.botao.sinal:hover,button.sinal:hover{background:#ffef40}
.botao.pq,button.pq{min-height:36px;padding:0 12px;font-size:13px}
button:disabled{opacity:.45;cursor:not-allowed}
.acoes{display:flex;flex-wrap:wrap;gap:10px;align-items:center;margin-top:16px}
.acoes form{margin:0}
.aviso{background:var(--bg);border:2px solid var(--ink);border-left-width:8px;border-left-color:var(--warn);padding:12px 16px;margin:0 0 20px;font-weight:500}
input[type=text],input[type=email],input[type=password],input[type=number],input:not([type]),textarea,select{font:inherit;font-size:15px;width:100%;padding:10px 12px;border:2px solid var(--ink);background:var(--bg);color:var(--ink);min-height:44px;border-radius:2px}
select{width:auto}
textarea{min-height:96px;resize:vertical}
label{font-weight:700;font-size:14px}
input[type=checkbox],input[type=radio]{width:20px;height:20px;accent-color:var(--ink);vertical-align:middle}
form p{margin:0 0 12px}

/* Operação */
.cab-op{display:flex;justify-content:space-between;gap:24px;align-items:flex-end;flex-wrap:wrap;margin-bottom:22px}
.cab-op h1{max-width:30ch;margin-top:6px}
.cab-op p{color:var(--ink2);margin-top:8px;max-width:64ch}
.contadores{display:flex;flex-wrap:wrap;gap:12px 26px;margin:0 0 30px;align-items:center}
.contadores div{display:flex;align-items:center;gap:10px;font-size:15px}
.contadores b{font-size:34px;line-height:1;font-weight:800;letter-spacing:-.04em}
.faixa-ag{margin:0 0 30px}
.faixa-ag>header{display:flex;flex-wrap:wrap;align-items:baseline;gap:6px 14px;margin-bottom:12px}
.faixa-ag>header h2{margin:0}
.faixa-ag>header p{font-size:14px;color:var(--ink2);flex:1 1 280px}
.ag-grid{display:grid;grid-template-columns:repeat(5,minmax(0,1fr));gap:14px}
.ag-c{border:2px solid var(--ink);background:var(--bg);padding:14px;display:grid;gap:10px;align-content:start;min-width:0}
.ag-c.proximo{border-style:dashed}.ag-c.planejado{border-style:dashed;border-color:var(--ink3)}
.ag-c header{display:flex;justify-content:space-between;gap:8px;align-items:center;flex-wrap:wrap}
.ag-c h3{font-size:18px;letter-spacing:-.01em}
.ag-c p{font-size:14px;color:var(--ink2)}
.ag-c .rodape{display:flex;justify-content:space-between;gap:8px;font-size:13px;color:var(--ink2);border-top:1.5px dotted var(--hair);padding-top:8px}
.ag-kv{display:grid;gap:4px;font-size:13px;color:var(--ink2);margin:0}
.ag-kv div{display:flex;gap:8px;flex-wrap:wrap}.ag-kv dt{font-weight:700;color:var(--ink);min-width:6.5em}.ag-kv dd{margin:0;min-width:0}
.lista-ach{list-style:none;padding:0;margin:0;display:grid;gap:10px}
.lista-ach li{display:grid;grid-template-columns:5.5em minmax(0,1fr);gap:12px;border-top:1.5px dotted var(--hair);padding-top:10px}
.lista-ach .g{font-size:12px;font-weight:800;letter-spacing:.08em;text-transform:uppercase;border:2px solid var(--ink);padding:2px 6px;text-align:center;align-self:start}
.lista-ach .g-alta .g{background:var(--ink);color:var(--bg)}.lista-ach .g-info .g{border-style:dashed}
.lista-ach p{font-size:14px;color:var(--ink2);margin:2px 0}.lista-ach small{font-size:12px;color:var(--ink2)}
.ag-c.planejado h3,.ag-c.proximo h3{color:var(--ink2)}
@media (max-width:1100px){.ag-grid{grid-template-columns:repeat(auto-fit,minmax(220px,1fr))}}
.fila{border:2px solid var(--ink);background:var(--bg)}
.fila-cab,.fila-lin{display:grid;grid-template-columns:minmax(190px,1.1fr) minmax(0,1.5fr) minmax(0,1.6fr) 150px 110px;gap:16px;align-items:center;padding:14px 16px}
.fila-cab{background:var(--ink);color:var(--bg);font-size:12px;letter-spacing:.08em;text-transform:uppercase;font-weight:700;padding-top:10px;padding-bottom:10px}
.grupo-fila{padding:10px 16px;background:var(--plano);color:var(--ink);font-size:12px;font-weight:800;letter-spacing:.1em;text-transform:uppercase;display:flex;justify-content:space-between;gap:12px;border-top:2px solid var(--ink)}
.fila-cab+.grupo-fila{border-top:0}
.fila-lin{border-top:1.5px solid var(--hair)}
.grupo-fila+.fila-lin{border-top:0}
.fila-lin.alvo{background:var(--bg2);box-shadow:inset 6px 0 0 var(--ink)}
.fila-lin .nm b{display:block;font-size:16px;line-height:1.25;overflow-wrap:anywhere}
.fila-lin .nm b a{color:var(--ink);text-decoration:none}
.fila-lin .nm b a:hover{text-decoration:underline}
.fila-lin .nm span,.fila-lin .eo,.fila-lin .pd small{font-size:13px;color:var(--ink2);line-height:1.35}
.fila-lin .eo b{font-size:15px;color:var(--ink)}
.fila-lin .eo{display:grid;gap:2px}
.fila-lin .pd b{display:block;font-size:15px}
.fila-lin .pd small{display:block}
.fila-lin .ac{display:flex}
.fila-vazia{padding:22px 16px;border-top:1.5px solid var(--hair)}
.fila-lin>*{min-width:0}
@media (max-width:980px){
 .fila-cab{display:none}
 .fila-lin{grid-template-columns:1fr;gap:8px;padding:14px}
 .fila-lin .est{order:0}.fila-lin .nm{order:1}
 .fila-lin .eo{order:2;grid-template-columns:1fr 1fr;gap:6px 12px}
 .fila-lin .pd{order:3;display:flex;gap:8px;align-items:baseline;flex-wrap:wrap}
 .fila-lin .pd small{display:inline}
 .fila-lin .ac{order:4}
}
.vazio-estado{border:2px dashed var(--ink3);padding:22px;display:grid;gap:8px;justify-items:start;background:var(--bg);text-align:left}
.vazio-estado b{font-size:17px}
.vazio-estado p,.vazio-estado{color:var(--ink2);font-size:14px}
.vazio-estado b{color:var(--ink)}
.fila .vazio-estado{border:0;border-top:1.5px solid var(--hair)}

/* KPIs, detalhe */
.kpis,.nums{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,170px),1fr));gap:16px;margin:0 0 24px}
.kpi{padding:16px;display:grid;gap:4px;align-content:start}
.kpi b{font-size:40px;line-height:1;font-weight:800;letter-spacing:-.04em}
@media (max-width:600px){.kpi b{font-size:30px}.kpi{padding:12px}}
.kpi,.kpi *{overflow-wrap:anywhere}
.kpi span{color:var(--ink2);font-size:13px;font-weight:600}
.kpi a{text-decoration:none;display:grid;gap:4px}
.kpi.sinal{background:var(--sinal);color:var(--no-sinal);border-color:#0d0d0c}.kpi.sinal span{color:#2a2a26}
.ficha{display:grid;grid-template-columns:max-content minmax(0,1fr);gap:0 20px;margin:12px 0 0}
.ficha dt{color:var(--ink2);font-size:12px;font-weight:700;letter-spacing:.08em;text-transform:uppercase;padding:10px 0;border-top:1.5px solid var(--hair)}
.ficha dd{overflow-wrap:anywhere;padding:8px 0;border-top:1.5px solid var(--hair)}
.ficha dt:first-of-type,.ficha dt:first-of-type+dd{border-top:0}
.descricao{margin:12px 0 0;max-width:75ch}
@media (max-width:600px){.ficha{grid-template-columns:1fr}.ficha dd{border-top:0;padding-top:0}}
.cartoes{display:grid;grid-template-columns:repeat(auto-fill,minmax(310px,1fr));gap:16px}
.cartao{position:relative;padding:14px 16px;display:flex;flex-direction:column;gap:8px}
.faixa{display:flex;align-items:flex-end;gap:4px;height:30px;margin-top:4px}
.faixa a{position:relative;flex:1;max-width:20px;min-width:7px;display:block}
.faixa a.f-sucesso{height:55%;background:var(--ok)}
.faixa a.f-falha{height:100%;background:var(--bad)}
.faixa a.f-rodando{height:78%;background:repeating-linear-gradient(45deg,var(--warn) 0 3px,transparent 3px 5px);border:2px solid var(--warn)}
.faixa a.f-pulada{height:24%;background:var(--ink3)}
.faixa a:hover,.faixa a:focus-visible{outline:3px solid var(--info);outline-offset:1px}
.faixa .vazia{font-size:13px;color:var(--ink2);align-self:center}
.meta{display:grid;grid-template-columns:repeat(3,minmax(0,1fr));gap:8px;margin:2px 0 0}
.meta dt{font-size:12px;color:var(--ink2);font-weight:700}
.meta dd{font-weight:600;font-size:14px}
.agenda{display:flex;align-items:center;gap:6px;font-size:14px}
.desc{color:var(--ink2);font-size:14px}
.legenda{display:flex;flex-wrap:wrap;gap:6px 18px;margin:12px 0 0;font-size:13px;color:var(--ink2)}
.legenda li{display:flex;align-items:center;gap:8px}
.legenda i{width:14px;height:14px;display:inline-block}
.rolagem{overflow-x:auto;max-width:100%}
.hbarras{display:flex;flex-direction:column;gap:10px}
.hbarras li{display:grid;grid-template-columns:minmax(90px,200px) minmax(0,1fr) 62px;align-items:center;gap:10px;font-size:13px;font-weight:700}
.hn{color:var(--ink2);text-align:right;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.ht{background:var(--plano2);height:14px;display:block}
.hb{display:block;height:100%;background:var(--ink)}
@media(max-width:640px){.hbarras li{grid-template-columns:minmax(0,1fr) 56px;gap:2px 8px}.hbarras .hn{grid-column:1/-1;text-align:left}.grafico .txt{font-size:15px}.grafico .num{font-size:13px}.grafico .so-largo{display:none}}
.grafico{width:100%;height:auto;display:block}
.grafico .txt{fill:var(--ink2);font-size:12px}.grafico .num{fill:var(--ink);font-size:10.5px;font-weight:700}.grafico .val{fill:var(--ink)}
.grafico .eixo{stroke:var(--ink3)}.grafico .grade{stroke:var(--hair);stroke-dasharray:3 3}
.s-sucesso{fill:var(--ok);background:var(--ok)}.s-falha{fill:var(--bad);background:var(--bad)}.s-rodando{fill:var(--warn);background:var(--warn)}
.s-pulada{fill:var(--ink3);background:var(--ink3)}.s-barra{fill:var(--ink)}.calor-base{fill:var(--plano2)}

/* tabelas */
.tabela{width:100%;border-collapse:collapse;font-size:14px}
.tabela th{text-align:left;font-size:12px;font-weight:700;letter-spacing:.08em;text-transform:uppercase;padding:10px 12px;background:var(--ink);color:var(--bg);white-space:nowrap}
.tabela td{padding:12px;border-top:1.5px solid var(--hair);vertical-align:middle}
.tabela tbody tr:first-child td{border-top:0}
.tabela td a{display:inline-block;padding:6px 0;font-weight:700}
.tabela .num{text-align:right}
.painel.tab{padding:0;overflow:hidden}
@media (max-width:768px){
 .tabela thead{position:absolute;left:-9999px}
 .tabela,.tabela tbody,.tabela tr,.tabela td{display:block}
 .tabela tr{padding:10px 8px;border-top:1.5px solid var(--hair)}
 .tabela tr:first-child{border-top:0}
 .tabela td{border:0;padding:3px 8px;display:flex;justify-content:space-between;gap:16px;text-align:right}
 .tabela td::before{content:attr(data-r);color:var(--ink2);text-align:left;flex:none;font-weight:600}
 .tabela td[data-r=""]::before{content:none}
}
.pag{display:flex;gap:14px;align-items:center;margin:12px 4px 2px}

/* linha do tempo vertical */
.selos{display:inline-flex;flex-wrap:wrap;gap:6px;max-width:100%;vertical-align:top}
.selos .pilula{max-width:100%;white-space:normal}
.tempo{position:relative;margin:4px 0 0}
.tempo li{position:relative;padding:0 0 20px 40px;min-width:0}
.tempo li:not(:last-child)::before{content:"";position:absolute;left:7px;top:20px;bottom:-2px;width:4px;background:var(--ink)}
.tempo li.ruim:not(:last-child)::before{background:var(--bad)}
.tempo i{position:absolute;left:0;top:3px;width:18px;height:18px;border-radius:50%;border:4px solid var(--ink);background:var(--bg)}
.tempo li.feito i{background:var(--ink)}.tempo li.ruim i{background:var(--bad);border-color:var(--bad)}
.tempo li.espera i{border-color:var(--info);border-style:dashed;animation:pulso 1.8s ease-out infinite}
.tempo time,.tempo .q{font-size:13px;font-weight:700;color:var(--ink2);display:block}
.tempo p{font-size:15px;overflow-wrap:anywhere}
.chips{display:flex;gap:6px;flex-wrap:wrap}
.chip{display:inline-block;border:1.5px solid var(--ink);padding:3px 9px;font-size:13px;font-weight:700;background:var(--bg);overflow-wrap:anywhere}
.numeros{display:flex;gap:28px;flex-wrap:wrap;align-items:flex-end;margin:0 0 18px}
.numeros b{display:block;font-size:56px;line-height:.9;font-weight:800;letter-spacing:-.04em}
.numeros b.ruim{color:var(--bad)}
.numeros span{font-size:13px;color:var(--ink2);font-weight:700}
.matriz{display:grid;grid-template-columns:repeat(auto-fill,minmax(14px,1fr));gap:6px;max-width:560px}
.matriz i{aspect-ratio:1;display:block;border-radius:50%;background:var(--ink);display:block}
.matriz i.v{background:transparent;border:2.5px dashed var(--bad)}

/* log */
.logbar{display:flex;flex-wrap:wrap;gap:8px 18px;align-items:center;justify-content:space-between;margin-bottom:10px}
.logbar nav{display:flex;gap:16px}
.logbar nav a{display:inline-flex;align-items:center;min-height:44px;font-weight:700}
ol.log{margin:0;padding:10px 0;list-style:none;counter-reset:l;background:var(--plano2);border:2px solid var(--ink);max-height:72vh;overflow:auto;font:12.5px/1.55 ui-monospace,SFMono-Regular,Menlo,Consolas,monospace}
ol.log li{counter-increment:l;display:grid;grid-template-columns:54px minmax(0,1fr);gap:0 12px;padding:0 12px 0 0;min-height:1.55em;white-space:pre-wrap;overflow-wrap:anywhere;scroll-margin:40px}
ol.log li::before{content:counter(l);text-align:right;color:var(--ink2);user-select:none;padding-left:6px}
ol.log li.erro{background:var(--bg);color:var(--bad);font-weight:700;box-shadow:inset 5px 0 0 var(--bad)}
ol.log li:target{outline:3px solid var(--info);outline-offset:-3px}

[hidden]{display:none!important}
/* demonstração */
.faixa-demo{background:var(--plano2);color:var(--ink);border-bottom:6px solid var(--sinal);padding:8px 20px;font-size:14px}
.regras-demo{padding-left:20px;display:grid;gap:6px}
/* agentes, permissões, conectar */
.lista-ag{display:grid;gap:16px}
.ag-linha{display:grid;grid-template-columns:minmax(170px,.8fr) minmax(0,2fr) minmax(150px,.7fr);gap:20px;align-items:start;padding:18px 20px;border:2px solid var(--ink);background:var(--bg)}
.ag-linha.proximo{border-style:dashed}.ag-linha.planejado{border-style:dashed;border-color:var(--ink3)}
.ag-linha h2{margin:0 0 8px}
.ag-linha p{color:var(--ink2);font-size:15px}
.ag-linha dl{display:grid;gap:4px;font-size:14px}
.ag-linha dt{font-size:12px;font-weight:700;letter-spacing:.08em;text-transform:uppercase;color:var(--ink2)}
.preench{display:flex;gap:4px;margin:8px 0 4px}
.preench i{flex:1;height:12px;background:var(--ink)}.preench i.o{background:transparent;border:2px solid var(--ink3)}
@media (max-width:860px){.ag-linha{grid-template-columns:1fr;gap:12px}}
.perm-grade{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,420px),1fr));gap:20px;align-items:start}
.perm li{display:flex;gap:12px;align-items:flex-start;padding:10px 0;border-top:1.5px solid var(--hair);font-size:15px}
.perm li:first-child{border-top:0}
.perm li>span:first-child{flex:none;display:inline-flex;align-items:center;gap:6px;font-size:12px;font-weight:800;letter-spacing:.06em;text-transform:uppercase;border:2px solid var(--ink);padding:2px 8px;min-width:104px;justify-content:center}
.perm li.nao>span:first-child{border-style:dashed;color:var(--ink2);border-color:var(--ink3)}
.perm li.sim>span:first-child{background:var(--ink);color:var(--bg)}
.perm small{display:block;color:var(--ink2);font-size:13px}
.passo{position:relative;padding:0 0 28px 54px}
.passo:not(:last-child)::before{content:"";position:absolute;left:11px;top:30px;bottom:-4px;width:5px;background:var(--ink)}
.passo .n{position:absolute;left:0;top:2px;width:28px;height:28px;border-radius:50%;background:var(--ink);color:var(--bg);display:grid;place-items:center;font-weight:800;font-size:13px}
.passo h3{font-size:20px;font-weight:800;letter-spacing:-.02em;line-height:1.25}
.passo .sub{font-size:14px;color:var(--ink2);margin:2px 0 12px}
.passo.plan .n{background:var(--bg);color:var(--ink2);border:3px dotted var(--ink3)}
.passo.plan h3{color:var(--ink2)}
.copiar{position:relative}
.copiar .rotulo{display:block;margin-bottom:4px}
.discreto{font-size:14px;color:var(--ink2);border-top:1.5px dotted var(--hair);padding-top:12px;margin-top:8px}

/* login, confirmação */
.login{max-width:420px;margin:10vh auto 0;padding:0 16px}
.login .painel{padding:28px}
.login .marca{margin-bottom:14px;color:var(--ink)}
.login h1{font-size:34px;margin-bottom:8px}
.login p{margin:12px 0}
.confirma{max-width:640px}
.confirma .acoes{margin-top:20px}
ol.passos{display:flex;gap:8px;flex-wrap:wrap;margin:0 0 18px;counter-reset:p}
ol.passos li{counter-increment:p;border:2px solid var(--ink3);color:var(--ink2);padding:4px 12px;font-weight:700;font-size:13px}
ol.passos li::before{content:counter(p) ". "}
ol.passos li[aria-current=step]{background:var(--ink);color:var(--bg);border-color:var(--ink)}

/* painel do agente (0010) */
.ag-pa{border:2px solid var(--ink);background:var(--bg);margin-bottom:24px;min-width:0}
.ag-pa.ruim{border-color:var(--bad)}
.ag-ph{display:flex;gap:12px;align-items:center;flex-wrap:wrap;padding:14px 20px;background:var(--bg2);border-bottom:2px solid var(--ink)}
.ag-ph b{font-size:18px}.ag-ph .ao-vivo{margin-left:auto;font-size:12px;font-weight:700;letter-spacing:.06em;text-transform:uppercase;color:var(--ink2)}
.ag-pb{display:grid;grid-template-columns:minmax(0,1.15fr) minmax(0,1fr);gap:28px;padding:20px}
.ag-pb.ag-baixo{grid-template-columns:minmax(0,1.5fr) minmax(0,1fr);border-top:1.5px solid var(--hair)}
.ag-col{min-width:0}.ag-col.analise{grid-column:1/-1}.ag-col.analise p{margin:4px 0;max-width:80ch}
.ag-col .rot{display:block;font-size:12px;font-weight:700;letter-spacing:.1em;text-transform:uppercase;color:var(--ink2);margin-bottom:8px}
.ag-col .obj{font-size:20px;font-weight:700;line-height:1.3;letter-spacing:-.01em;margin-bottom:16px}
.kv4{display:grid;grid-template-columns:repeat(4,minmax(0,1fr));border:2px solid var(--ink)}
.kv4>div{padding:12px;border-left:1.5px solid var(--hair);min-width:0}.kv4>div:first-child{border-left:0}
.kv4 b{display:block;font-size:20px;line-height:1.2}.kv4 small{display:block;font-size:12px;color:var(--ink2)}
.prog{display:flex;gap:4px;margin:14px 0}
.prog i{flex:1;height:14px;border:2px solid var(--ink);background:var(--bg)}
.prog i.d{background:var(--ink)}.prog i.c{background:repeating-linear-gradient(135deg,var(--ink) 0 4px,var(--bg) 4px 8px)}
.prog i.x{background:var(--bad);border-color:var(--bad)}.prog i.s{border-style:dashed}
.prox{border:2px solid var(--ink);background:var(--bg2);padding:14px 16px;margin:14px 0}
.prox b{display:block;font-size:12px;letter-spacing:.1em;text-transform:uppercase;color:var(--ink2);margin-bottom:4px}
.razao{border:2px solid var(--bad);padding:12px 16px;margin:0 0 14px}
.ag-pa .btns{display:flex;gap:16px;flex-wrap:wrap;align-items:center}.ag-pa .btns form{margin:0}
.passos-l{display:grid;gap:14px}
.passos-l li{display:grid;grid-template-columns:30px minmax(0,1fr);gap:12px;align-items:start}
.passos-l .n{width:28px;height:28px;border-radius:50%;border:2px solid var(--ink);display:grid;place-items:center;font-weight:800;font-size:13px}
.passos-l .d .n{background:var(--ink);color:var(--bg)}.passos-l .c .n{border-style:dashed;border-color:var(--info);color:var(--info);animation:pulso 1.8s ease-out infinite}
.passos-l .x .n{background:var(--bad);border-color:var(--bad);color:#fff}.passos-l .s .n{border-style:dashed;color:var(--ink2)}
.passos-l b{display:block}.passos-l .s{font-size:13px;color:var(--ink2);overflow-wrap:anywhere}
.tc code{white-space:nowrap}
.chips{display:flex;gap:8px;flex-wrap:wrap}
.chip-id{display:inline-flex;border:2px solid var(--ink);font-size:13px;font-weight:600;max-width:100%}
.chip-id b{background:var(--ink);color:var(--bg);padding:4px 8px}.chip-id span{padding:4px 10px;overflow-wrap:anywhere}
.ag-nl,.ag-ocioso{border:2px dashed var(--ink);padding:18px 20px;margin-bottom:20px;display:grid;gap:10px;max-width:640px}
.ag-ocioso{border-style:solid}
/* orçamento por fluxo (0015) */
.orc{display:grid;gap:12px;margin:8px 0 20px}
.orc-lin{display:grid;grid-template-columns:minmax(0,1fr) minmax(0,2fr) auto;gap:16px;align-items:center;border:2px solid var(--ink);padding:12px 16px}
.orc-nm{display:grid;gap:2px;min-width:0}.orc-nm span{font-size:13px;color:var(--ink2)}
.orc-bs{display:grid;gap:10px;min-width:0}.orc-bs span{font-size:12px;font-weight:700;letter-spacing:.08em;text-transform:uppercase;color:var(--ink2)}
.orc-bs small{display:block;font-size:13px;color:var(--ink2);margin-top:2px}
.orc-b{position:relative;height:14px;border:2px solid var(--ink);background:var(--bg)}
.orc-b i{position:absolute;left:0;top:0;bottom:0;background:var(--ink)}
.orc-b em{position:absolute;top:-5px;bottom:-5px;width:0;border-left:3px solid var(--info)}
.orc-b.aviso i{background:var(--warn)}.orc-b.ruim{border-color:var(--bad)}.orc-b.ruim i{background:var(--bad)}
.orc-d{margin:0 0 16px}.orc-d .orc-t{display:flex;gap:12px;align-items:center;margin-bottom:6px}
.orc-form{display:flex;gap:16px;flex-wrap:wrap;align-items:end;margin-top:14px}.orc-form label{display:grid;gap:4px;font-size:13px;font-weight:700}
.orc-form input{border:2px solid var(--ink);padding:8px 10px;font:inherit;background:var(--bg);color:var(--ink);width:180px;max-width:100%}
@media (max-width:860px){.orc-lin{grid-template-columns:1fr}}
@media (max-width:860px){.ag-pb,.ag-pb.ag-baixo{grid-template-columns:1fr;gap:20px}.kv4{grid-template-columns:repeat(2,minmax(0,1fr))}.kv4>div:nth-child(3){border-left:0}.kv4>div:nth-child(n+3){border-top:1.5px solid var(--hair)}.ag-ph .ao-vivo{margin-left:0}}
"#;
