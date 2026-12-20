import { abrir } from "/home/usuario/axapps/site/scripts/_browser.mjs";
const base = "http://127.0.0.1:8787", saida = new URL("./shots/", import.meta.url).pathname;
const navegador = await abrir();
for (const [nome, w, h] of [["1440", 1440, 900], ["390", 390, 844]]) {
  const ctx = await navegador.newContext({ viewport: { width: w, height: h } });
  const p = await ctx.newPage();
  await p.goto(base + "/login");
  await p.fill("#senha", "demo123"); await p.fill("#email", "admin@axapps.local");
  await Promise.all([p.waitForURL(base + "/"), p.click("button[type=submit]")]);
  await p.click(".conta summary");
  const alvo = await p.$$eval("#org_id option", (os) => os.find((o) => o.textContent.includes("Demo"))?.value);
  if (alvo) { await p.selectOption("#org_id", alvo); await Promise.all([p.waitForNavigation(), p.click(".troca button")]).catch(() => {}); }
  for (const [pg, caminho] of Object.entries({ agentes: "/agentes", operations: "/agentes/operations", security: "/agentes/security", finops: "/agentes/finops", permissoes: "/permissoes" })) {
    await p.goto(base + caminho);
    const sobra = await p.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
    console.log(pg, nome, "sobra horizontal", sobra);
    await p.screenshot({ path: `${saida}${pg}-${nome}.png`, fullPage: true });
  }
}
await navegador.close?.();
