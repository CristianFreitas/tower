// Capturas da 0015 frente B: node scripts/capturas-0015b.mjs http://127.0.0.1:8791 SENHA  (rodar de /home/usuario/axapps/site)
import { abrir } from "/home/usuario/axapps/site/scripts/_browser.mjs";
import { mkdirSync } from "node:fs";
const [base = "http://127.0.0.1:8791", senha = "demo123"] = process.argv.slice(2);
const saida = process.env.SAIDA ?? new URL("../.logs/0015b/shots/", import.meta.url).pathname;
mkdirSync(saida, { recursive: true });
const navegador = await abrir();
const problemas = [];
for (const esquema of ["light", "dark"]) {
  for (const [nome, largura, altura] of [["1440", 1440, 900], ["390", 390, 844]]) {
    const ctx = await navegador.newContext({ viewport: { width: largura, height: altura }, colorScheme: esquema });
    const p = await ctx.newPage();
    await p.goto(base + "/login");
    await p.fill("#senha", senha);
    await p.fill("#email", "admin@axapps.local");
    await Promise.all([p.waitForURL(base + "/"), p.click("button[type=submit]")]);
    await p.goto(base + "/fluxos/f00");
    const exec = await p.getAttribute("a[href^='/execucoes/']", "href");
    const falha = await p.evaluate(async () => { const t = await (await fetch("/fluxos/f00")).text(); const m = [...t.matchAll(/href="(\/execucoes\/\d+)"/g)].map((x) => x[1]); return m; });
    let alvo = exec;
    for (const h of falha) { const t = await (await p.request.get(base + h)).text(); if (t.includes("Primeira linha de erro")) { alvo = h; break; } }
    const paginas = { raiox: alvo, mapa: "/mapa", mapa_estacao: "/mapa?estacao=script%3A%2Fhome%2Fzatty%2Faxapps%2Fops%2Fcron%2Frodar.sh" };
    for (const [pg, caminho] of Object.entries(paginas)) {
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
