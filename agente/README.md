# tower-agent

Agente local da Tower: le os logs das rotinas do cron, manda as execucoes ao painel, obedece pausa e executa "rodar agora".

## Instalar

```
cargo install --path agente          # a partir da raiz do repositorio
mkdir -p ~/.config/tower
cp agente/agent.example.toml ~/.config/tower/agent.toml   # troque url e token
tower-agent verificar                # imprime o JSON que seria enviado (sem rede)
```

Config: `~/.config/tower/agent.toml` (ou `--config ARQ`). Estado: `~/.local/state/tower/enviados.json` (ou `--estado ARQ`).
Cada `[[fluxo]]` tem `slug`, `nome`, `projeto`, `agenda`, `comando`, `log_glob`, `tipo` (`marcadores` ou `batimento`)
e opcional `limite_horas` (padrao 3; o compilado usa 6).

## Crontab

```
* * * * * $HOME/.cargo/bin/tower-agent sincronizar >> $HOME/.local/state/tower/agente.log 2>&1
```

## Guarda nas rotinas (falha aberta)

No inicio de cada `rodar.sh`, logo depois do `set -u`/definicao de `JOB`:

```
tower-agent pode-rodar "axapps-$JOB"; [ $? -eq 3 ] && exit 0
```

(no canal, use `canal-${JOB//_/-}`). Sai 3 so quando o fluxo esta pausado; qualquer erro (rede, config, timeout de 5 s) sai 0 e a rotina roda.

## Subcomandos

- `sincronizar`: varre os logs dos ultimos 30 dias, envia fluxos, execucoes novas ou alteradas (lotes de 200) e batimentos;
  busca `/api/agente/estado`, executa cada `rodar_agora` desanexado (`setsid sh -c`) e confirma com o pid. Fluxo pausado
  confirma `ok=false, "pausado"`. Falha de rede sai 1 sem perder estado. Trava por `flock`.
- `pode-rodar <slug>`: 0 livre, 3 pausado, 0 em qualquer erro.
- `verificar`: JSON da carga no stdout, contagem por status no stderr, sem rede.

## Testes

```
cargo test && cargo clippy --all-targets -- -D warnings
```
- `lote --fluxo X --lote L [--janela MIN] < ids.txt` e `confirmar --fluxo X --lote L < ids.txt`: conciliacao de lotes. Le um ID
  por linha da entrada padrao, calcula `sha256(fluxo:id)` e manda so o hash ao painel (`/api/lotes`, `/api/confirmacoes`), em
  blocos de 5.000. O token precisa do escopo `ingest`. Ver `docs/CONTRATO.md`.
