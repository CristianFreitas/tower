// Capturas da 0011: node scripts/capturas-0011.mjs http://127.0.0.1:8787 SENHA [filtro]
import { abrir } from "/home/usuario/axapps/site/scripts/_browser.mjs";
import { mkdirSync } from "node:fs";
const [base = "http://127.0.0.1:8787", senha = "demo123", filtro = ""] = process.argv.slice(2);
const saida = process.env.SAIDA ?? new URL("../.logs/0011/shots/", import.meta.url).pathname;
mkdirSync(saida, { recursive: true });
const navegador = await abrir();
const problemas = [];
const telas = {};
for (const esquema of ["light", "dark"]) {
  for (const [nome, largura, altura] of [["1440", 1440, 900], ["390", 390, 844]]) {
    const ctx = await navegador.newContext({ viewport: { width: largura, height: altura }, colorScheme: esquema });
    const p = await ctx.newPage();
    await p.goto(base + "/login");
    if (!filtro || "login".includes(filtro)) await p.screenshot({ path: `${saida}login-${nome}-${esquema}.png`, fullPage: true });
    await p.fill("#senha", senha);
    await p.fill("#email", "admin@axapps.local");
    await Promise.all([p.waitForURL(base + "/"), p.click("button[type=submit]")]);
    // trocar para a org demo se houver seletor
    await p.click(".conta summary");
    const sel = await p.$("#org_id");
    if (sel) {
      const alvo = await p.$$eval("#org_id option", (os) => os.find((o) => o.textContent.includes("Demo"))?.value);
      if (alvo) { await p.selectOption("#org_id", alvo); await Promise.all([p.waitForNavigation(), p.click(".troca button")]).catch(() => {}); }
    }
    const h = async (sel) => (await p.getAttribute(sel, "href").catch(() => null));
    await p.goto(base + "/");
    const fluxo = await h("a[href^='/fluxos/sync-orders']") ?? "/fluxos/sync-orders";
    const incid = await h(".nm span") ;
    await p.goto(base + "/incidentes");
    const inc = await h("td a[href^='/incidentes/']");
    await p.goto(base + "/fluxos/deploy-check");
    const exec = await h("a[href^='/execucoes/']");
    const execs = await p.evaluate(async (b) => { const r = {}; for (const id of [1,2,3,4,5,6,7,8]) { const t = await (await fetch(b + "/agentes/reliability?execucao=" + id)).text(); const m = t.match(/Conferir se os (\d+) itens do lote (L\d+)/); if (m) r[m[2]] = id; } return r; }, base);
    const ocioso = execs.L77 ? "/agentes/reliability?execucao=" + execs.L77 : null;
    const falha = execs.L55 ? "/agentes/reliability?execucao=" + execs.L55 : null;
    const paginas = { operacao: "/", incidentes: "/incidentes", incidente: inc, fluxo: "/fluxos/sync-orders", execucao: exec, agentes: "/agentes", agente: "/agentes/reliability", agente_ocioso: ocioso, agente_falha: falha, agente_nao_ligado: "/agentes/devops", conexoes: "/conexoes", permissoes: "/permissoes", conectar: "/conectar", tokens: "/config/tokens", membros: "/config/membros", auditoria: "/auditoria", analises: "/analises", comandos: "/comandos" };
    for (const [pg, caminho] of Object.entries(paginas)) {
      if (!caminho || (filtro && !pg.includes(filtro))) continue;
      const r = await p.goto(base + caminho);
      if (r.status() >= 400) problemas.push(`${pg}: HTTP ${r.status()}`);
      const sobra = await p.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
      if (sobra > 0) problemas.push(`${pg} ${nome} ${esquema}: rolagem lateral de ${sobra}px`);
      await p.screenshot({ path: `${saida}${pg}-${nome}-${esquema}.png`, fullPage: true });
    }
    await ctx.close();
  }
}
await navegador.close();
console.log(problemas.length ? problemas.join("\n") : "sem rolagem lateral nem erro HTTP");
