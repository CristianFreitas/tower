// Prints do painel com Playwright (fora do build). Uso:
//   PLAYWRIGHT_CORE=/caminho/node_modules/playwright-core node scripts/prints.mjs http://127.0.0.1:8787 SENHA
// Gera em .logs/prints/: visao-geral, detalhe, log, analises, comandos, rodar x 1440/390 x claro/escuro.
import { createRequire } from "node:module";
import { mkdirSync } from "node:fs";
const require = createRequire(import.meta.url);
const { chromium } = require(process.env.PLAYWRIGHT_CORE || "playwright-core");
const [base = "http://127.0.0.1:8787", senha = "senha"] = process.argv.slice(2);
const saida = new URL("../.logs/prints/", import.meta.url).pathname;
mkdirSync(saida, { recursive: true });
// PLAYWRIGHT_CHROMIUM aponta o binário quando a revisão do playwright-core não é a instalada.
const browser = await chromium.launch(process.env.PLAYWRIGHT_CHROMIUM ? { executablePath: process.env.PLAYWRIGHT_CHROMIUM } : {});
const problemas = [];
for (const esquema of ["light", "dark"]) {
  for (const [nome, largura, altura] of [["1440", 1440, 900], ["390", 390, 844]]) {
    const ctx = await browser.newContext({ viewport: { width: largura, height: altura }, colorScheme: esquema, deviceScaleFactor: 1 });
    const p = await ctx.newPage();
    await p.goto(base + "/login");
    if (esquema === "light" && nome === "1440") await p.screenshot({ path: `${saida}login-${nome}-${esquema}.png` });
    await p.fill("#senha", senha);
    await Promise.all([p.waitForURL(base + "/"), p.click("button[type=submit]")]);
    const href = async (sel) => p.getAttribute(sel, "href");
    const fluxo = await href("a[href^='/fluxos/axapps-video']");
    const exec = await href(".faixa a.f-falha");
    const paginas = { "visao-geral": "/", detalhe: fluxo, log: exec, analises: "/analises", comandos: "/comandos", rodar: fluxo + "/rodar" };
    for (const [pg, caminho] of Object.entries(paginas)) {
      await p.goto(base + caminho);
      const sobra = await p.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
      if (sobra > 0) problemas.push(`${pg} ${nome} ${esquema}: rolagem horizontal de ${sobra}px`);
      await p.screenshot({ path: `${saida}${pg}-${nome}-${esquema}.png`, fullPage: true });
    }
    await ctx.close();
  }
}
await browser.close();
console.log(problemas.length ? problemas.join("\n") : "sem rolagem horizontal em nenhuma pagina");
