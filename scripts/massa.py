#!/usr/bin/env python3
"""Massa de exemplo para os prints: 16 fluxos de agente/agent.example.toml, 30 dias de execuções, com falhas,
um atrasado, um rodando além do normal e um pausado. Uso: massa.py http://127.0.0.1:8787 TOKEN [SENHA]"""
import json, random, sys, tomllib, urllib.request
from datetime import datetime, timedelta, timezone
from pathlib import Path
from zoneinfo import ZoneInfo

base, token = sys.argv[1], sys.argv[2]
senha = sys.argv[3] if len(sys.argv) > 3 else None
SP = ZoneInfo("America/Sao_Paulo")
rnd = random.Random(7)
cfg = tomllib.loads((Path(__file__).parent.parent / "agente/agent.example.toml").read_text())
agora = datetime.now(timezone.utc)


def campo(txt, lo, hi):
    out = set()
    for p in txt.split(","):
        passo = 1
        if "/" in p:
            p, passo = p.split("/"); passo = int(passo)
        if p == "*": a, b = lo, hi
        elif "-" in p: a, b = map(int, p.split("-"))
        else: a = int(p); b = hi if passo > 1 else a
        out.update(range(a, b + 1, passo))
    return sorted(out)


def ocorrencias(cron, desde, ate):
    m, h, _, _, w = cron.split()
    ms, hs, ws = campo(m, 0, 59), campo(h, 0, 23), {x % 7 for x in campo(w, 0, 7)}
    d = desde.astimezone(SP).replace(hour=0, minute=0, second=0, microsecond=0)
    while d.astimezone(timezone.utc) <= ate:
        if (d.weekday() + 1) % 7 in ws or w == "*":
            for hh in hs:
                for mm in ms:
                    t = d.replace(hour=hh, minute=mm).astimezone(timezone.utc)
                    if desde <= t <= ate:
                        yield t
        d += timedelta(days=1)


def log(slug, ini, ok, run=False):
    f = lambda t: t.astimezone(SP).strftime("%Y-%m-%d %H:%M:%S")
    l = [f"== {f(ini)} {slug.upper()} iniciando", "[1/4] lendo fila de trabalho", "[2/4] chamando o Claude (sonnet)", "[3/4] gravando saída em ops/diario"]
    if run:
        return "\n".join(l)
    if ok:
        l += ["[4/4] concluído sem pendências", f"== EXIT=0 {f(ini + timedelta(minutes=9))}"]
    else:
        l += ["[4/4] falhou ao publicar: Error: ETIMEDOUT 142.250.0.1:443", "Traceback (most recent call last):",
              '  File "publicar.py", line 88, in <module>', "    r.raise_for_status()", "requests.exceptions.HTTPError: 502 Server Error",
              "falha na etapa de publicação, abortando", f"== EXIT=1 {f(ini + timedelta(minutes=9))}"]
    return "\n".join(l)


# O exemplo tem 15; o 16o é sintético, de outro projeto, para ver o agrupamento.
cfg["fluxo"].append({"slug": "ops-backup", "nome": "Backup noturno", "projeto": "ops", "agenda": "0 3 * * *", "comando": "/home/x/backup.sh",
                     "log_glob": "/home/x/backup-*.log", "tipo": "marcadores", "descricao": "Copia os bancos e as pastas de projetos para o disco externo e confere o tamanho do arquivo gerado."})
fluxos, execs, bats = [], [], []
for fl in cfg["fluxo"]:
    slug = fl["slug"]
    fluxos.append({k: fl[k] for k in ("slug", "nome", "projeto", "agenda", "comando", "log_glob") } | {"descricao": fl.get("descricao", "")})
    base_s = {"axapps-diario": 780, "axapps-semanal": 1500, "axapps-social": 900, "axapps-engajamento": 700, "canal-diario": 2400,
              "canal-compilado": 1500, "axapps-atendente": 40, "axapps-video": 420}.get(slug, 240)
    falha_p = {"axapps-video": 0.12, "canal-tiktok": 0.2}.get(slug, 0.05)
    ocs = list(ocorrencias(fl["agenda"], agora - timedelta(days=30), agora - timedelta(minutes=5)))
    if slug == "axapps-atendente":
        ocs = ocs[::6]  # amostra: uma a cada 30 min
    for t in ocs:
        if slug == "canal-diario" and t > agora - timedelta(days=2):
            continue  # atrasado: parou há dois dias
        if slug == "canal-compilado" and t > agora - timedelta(hours=3):
            continue
        ok = rnd.random() > falha_p
        status = "sucesso" if ok else "falha"
        if slug == "axapps-atendente" and rnd.random() < 0.15:
            status = "pulada"
        dur = max(5, rnd.gauss(base_s, base_s * 0.18))
        ini = t + timedelta(seconds=rnd.randint(2, 20))
        execs.append({"chave": f"{slug}-{int(ini.timestamp())}", "fluxo": slug, "inicio": ini.isoformat(),
                      "fim": (ini + timedelta(seconds=dur)).isoformat(), "status": status,
                      "codigo_saida": 0 if status != "falha" else 1,
                      "log_final": "== outra rotina rodando, pulando" if status == "pulada" else log(slug, ini, ok), "arquivo": f"/home/x/logs/{ini:%F}-{slug}.log"})
    if slug == "axapps-video":  # última execução falhou
        execs[-1].update(status="falha", codigo_saida=1, log_final=log(slug, agora, False))
    if slug == "canal-compilado":  # rodando além do normal
        ini = agora - timedelta(hours=2, minutes=40)
        execs.append({"chave": f"{slug}-run", "fluxo": slug, "inicio": ini.isoformat(), "fim": None, "status": "rodando",
                      "codigo_saida": None, "log_final": log(slug, ini, True, run=True), "arquivo": "/home/x/logs/run.log"})
    if fl["tipo"] == "batimento" and slug != "axapps-pesquisa":
        bats.append({"fluxo": slug, "visto_em": (agora - timedelta(minutes=2)).isoformat()})


def chamar(caminho, corpo=None, bearer=True, form=None, cookie=None):
    h = {}
    if bearer: h["Authorization"] = f"Bearer {token}"
    dados = None
    if corpo is not None:
        dados = json.dumps(corpo).encode(); h["Content-Type"] = "application/json"
    if form is not None:
        dados = form.encode(); h["Content-Type"] = "application/x-www-form-urlencoded"
    if cookie: h["Cookie"] = cookie
    rq = urllib.request.Request(base + caminho, data=dados, headers=h, method="POST" if dados else "GET")
    class Nao(urllib.request.HTTPRedirectHandler):
        def redirect_request(self, *a, **k): return None
    op = urllib.request.build_opener(Nao)
    try:
        return op.open(rq)
    except urllib.error.HTTPError as e:
        return e


for i in range(0, len(execs), 40):
    r = chamar("/api/ingest", {"fluxos": fluxos if i == 0 else [], "execucoes": execs[i:i + 40], "batimentos": bats if i == 0 else []})
    assert r.status == 200, r.read()
print(f"{len(fluxos)} fluxos, {len(execs)} execuções")
if senha:
    r = chamar("/login", form=f"senha={senha}", bearer=False)
    ck = r.headers["Set-Cookie"].split(";")[0]
    r = chamar("/fluxos/axapps-pesquisa/pausar", form="pausado=true", bearer=False, cookie=ck)
    print("pausado axapps-pesquisa:", r.status)
# Depois do massa.py, para o fluxo parado contar como atrasado (criado_em antigo):
# psql -c "UPDATE fluxos SET criado_em = now() - interval '31 days'"
