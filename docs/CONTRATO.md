# Torre: contrato entre o painel (Vercel) e o agente local

Painel = função Rust no Vercel (`api/`), banco Postgres (env `DATABASE_URL`).
Agente = CLI Rust local (`agente/`) rodado pelo cron a cada minuto.
Toda chamada do agente leva `Authorization: Bearer $TORRE_TOKEN`. Token errado, ausente, revogado ou vencido: 401. Cada token pertence a uma organização e a escopos: `/api/ingest`, `/api/lotes` e `/api/confirmacoes` exigem `ingest`, `/api/agente/estado` exige `leitura`, `/api/agente/comandos/{id}/confirmar` exige `comandos`; escopo faltando: 403. Todos os dados lidos e gravados são os da organização do token.
JSON em snake_case. Datas RFC 3339 com fuso.

## POST /api/ingest
Corpo:
{ "fluxos": [ { "slug": "axapps-diario", "nome": "AxApps diário", "projeto": "axapps",
               "agenda": "0 9 * * *", "descricao": "O que a automação faz (opcional)", "comando": "/home/usuario/axapps/ops/cron/rodar.sh diario",
               "log_glob": "/home/usuario/axapps/ops/cron/logs/*-diario.log",
               "canario": "enviados: [1-9]\\d*" } ],
  "execucoes": [ { "chave": "<sha256 hex de caminho+inicio>", "fluxo": "axapps-diario",
                   "inicio": "2026-11-30T09:00:07-03:00", "fim": "2026-11-30T09:12:40-03:00" | null,
                   "status": "sucesso" | "falha" | "rodando" | "pulada",
                   "codigo_saida": 0 | null, "log_final": "<últimas 200 linhas, máx 64 KiB>",
                   "arquivo": "/caminho/do/log",
                   "custo_usd": 0.42, "tokens": 18500 } ],
  "batimentos": [ { "fluxo": "axapps-atendente", "visto_em": "2026-11-30T10:05:00-03:00" } ],
  "mudancas": [ { "projeto": "axapps", "sha": "a1b2c3d", "em": "2026-11-30T08:40:00-03:00", "mensagem": "ajusta o diario (ate 120 caracteres)" } ] }
- fluxos: upsert por slug (não apaga campos do painel: pausado, notas). `descricao` é opcional: quando vem (não vazia), sobrescreve a do painel; quando falta, mantém a existente.
- canario (opcional, por fluxo): regex que o log final de uma execução de **sucesso** precisa conter (`agente.toml`: `canario = "..."`).
  Até 200 caracteres e compilável com o crate `regex` (sem retrocesso, limite de programa compilado de 256 KiB); vazio ou ausente
  remove o canário. Inválido: 400 com `canário do fluxo <slug>: <motivo>` e nada do lote é gravado. O agente local não envia
  padrão vazio nem acima de 200 caracteres (avisa no stderr). O painel confere o sucesso mais recente de cada fluxo com canário: sem o padrão abre um
  incidente `canario` ("Sucesso sem resultado", um aberto por fluxo, 7 dias de janela); um sucesso com o padrão o recupera; sem o
  campo no fluxo o incidente é encerrado. O Reliability trata como `falhou` e a Operação mostra "Sucesso sem resultado".
- orçamento por fluxo não vem do agente: é definido no painel (detalhe do fluxo, operador ou dono, auditado) em US$ e em minutos
  por mês. O FinOps compara com o gasto real (`custo_usd` informado e tempo das execuções) e a projeção linear do mês.
- execucoes: upsert por chave (rodando -> sucesso/falha atualiza a mesma linha).
- custo de IA (opcional, por execução): `custo_usd` (número entre 0 e 1.000.000) e `tokens` (inteiro entre 0 e 10^12). O fluxo informa
  escrevendo no log linhas `TOWER_CUSTO_USD=<n>` e `TOWER_TOKENS=<n>` (ponto decimal); o agente local lê a **última ocorrência** de cada
  uma no log inteiro (não só nas últimas 200 linhas), ignora valor inválido ou negativo e envia só os campos que achou. Reenviar a mesma
  execução sem os campos não apaga o que já foi gravado. O FinOps soma por mês e por fluxo; sem o dado, mostra "nenhum fluxo informa".
  Valor fora da faixa (teto `MAX_CUSTO_USD` = 1.000.000 e `MAX_TOKENS` = 10^12, o mesmo no painel e no agente): o agente local não envia o campo e, se chegar à API, o painel grava NULL nesse campo e aceita o resto do lote.
- tempo por passo (opcional, raio-x de `/execucoes/{id}`): o comando imprime no log, no começo de cada etapa, uma linha
  `TOWER_PASSO=<nome> <horário RFC 3339>` (ex.: `echo "TOWER_PASSO=baixar $(date -Iseconds)"`; nome sem espaço, até 60 caracteres). O painel lê os pares
  na ordem em que aparecem no log final (as últimas 200 linhas): cada passo dura até o início do seguinte e o último, até o fim da execução.
  Linha sem nome ou com horário inválido é ignorada. Sem essas linhas, a seção mostra como ativar. Nada é executado pelo painel.
- batimentos: atualiza ultimo_batimento do fluxo (fluxos sem marcador de execução).
- mudancas: commits recentes do diretório do fluxo, lidos pelo agente com `git -C <dir> log --since=30.days --no-merges`
  (diretório do `cd <dir>` do `comando`; sem `cd`, o do `log_glob` subindo até achar `.git`). Só projeto, `sha` (7 caracteres),
  data e mensagem (redigida, até 120 caracteres): sem autor nem e-mail. Upsert por (organização, projeto, sha). O agente
  manda em POSTs de até 200 e guarda no estado a chave `mudanca:<projeto>:<sha>` para não reenviar.
  Os Reliability e DevOps usam como hipótese de baixa confiança, nunca como causa.
Resposta 200: { "fluxos": n, "execucoes": n, "batimentos": n, "mudancas": n, "ignoradas": n }. Corpo inválido: 400 com { "erro": "..." }.
Validação (400 com o motivo): no máximo 500 itens (fluxos + execuções + batimentos + mudanças) por requisição; `slug` só `[a-z0-9-]`,
até 128 caracteres; `nome` até 128; `inicio`/`visto_em` até 5 min à frente do relógio do painel; `fim` não anterior a `inicio`.
`log_final` acima de 64 KiB é cortado (fica o final).
A chave da execução é única por fluxo: a mesma `chave` em outro fluxo é outra execução. Um "rodando" que chega depois de
um estado final (sucesso, falha, pulada) não rebaixa a execução.

## Conciliação de lotes (esperado x confirmado)
Privacidade: a Tower nunca recebe o ID cru. O cliente envia `sha256(fluxo + ":" + id)` em hexadecimal (64 caracteres,
minúsculo; maiúsculo é aceito e normalizado). `tower-agent lote` e `tower-agent confirmar` fazem o hash localmente.
O `fluxo` segue a regra do slug (`[a-z0-9-]`, até 128); `lote` é texto de 1 a 128 caracteres, sem controle. A organização é
sempre a do token: outra organização nunca vê, confirma nem soma itens ao lote.

### POST /api/lotes
Corpo: { "fluxo": "pedidos", "lote": "L100", "ids_hash": ["<sha256 hex>", ...], "janela_min": 5 }
- `janela_min` de 1 a 1440 (padrão 5): quanto tempo, a partir da primeira chamada, os itens têm para ser confirmados.
- Idempotente: reenviar o mesmo lote soma só os hashes novos (repetidos somem) e mantém a janela original.
- Resposta 200: { "fluxo", "lote", "esperado": 120, "novos": 120, "criado": true, "janela_ate": "..." }.
- 400 com o motivo: `ids_hash` vazio, mais de 5.000 hashes por requisição, hash que não é hex de 64, `janela_min` fora do intervalo.

### POST /api/confirmacoes
Corpo: { "fluxo": "pedidos", "lote": "L100", "ids_hash": [...] }
- Hash que não é do lote não confirma nada e conta em `ignorados`. Resposta 200:
  { "recebidos", "confirmados" (novos), "ja_confirmados", "ignorados", "esperado", "confirmado_total" }.
- Lote que não existe para a organização do token: 404. Mesmos 400 do `/api/lotes`.
- Cada confirmação avalia o lote na hora: com tudo confirmado, o incidente aberto vira `recuperado`.

### Incidentes
Regra determinística (sem IA), avaliada ao receber confirmação e na rota agendada:
- janela vencida e `confirmado < esperado`: abre um incidente `resultado_parcial` (um por lote; nunca reabre);
- `confirmado == esperado`: o lote fecha e o incidente vira `recuperado` (`recuperado_em` = recuperação comprovada);
- até a janela vencer, o lote aparece como "Aguardando confirmação" (não é incidente);
- encerrar à mão (`POST /incidentes/{id}/encerrar`, papel operador ou dono, nota obrigatória) grava `encerrado_manual` e a
  auditoria `incidente_encerrado`; depois disso o lote não reabre nem recupera;
- execução com status `falha` abre um incidente `falhou` (um aberto por fluxo, mesmo índice do `atrasado`); a próxima execução
  `sucesso` do fluxo o marca `recuperado` (recuperação comprovada). O aviso por e-mail segue a regra abaixo (abertura e recuperação);
- os alertas de atraso de fluxo são incidentes `atrasado` (a tabela `alertas` da 0005 foi migrada e não recebe mais gravações).
Telas: `/incidentes` e `/incidentes/{id}` (esperado, confirmado, faltando, os 8 primeiros caracteres de cada hash que falta, linha do tempo).

### Alerta por e-mail
Um e-mail ao abrir e um ao recuperar, nunca repetidos (`incidentes.notificado_em` e `recuperacao_notificada_em`, reservados
antes do envio). O texto traz só fluxo, lote, esperado, confirmado e o link. Falha do provedor não derruba a rota: o aviso
fica pendente e a próxima verificação tenta de novo. Variáveis em `README.md`.

### Exemplo com curl e sha256sum
```sh
FLUXO=pedidos; LOTE=L100
# ids.txt: um ID por linha. O hash é de "fluxo:id", igual ao que o tower-agent calcula.
HASHES=$(while read -r id; do printf '%s:%s' "$FLUXO" "$id" | sha256sum | cut -d' ' -f1; done < ids.txt | jq -R . | jq -sc .)
curl -fsS -X POST "$TOWER_URL/api/lotes" -H "Authorization: Bearer $TORRE_TOKEN" -H 'Content-Type: application/json' \
  -d "{\"fluxo\":\"$FLUXO\",\"lote\":\"$LOTE\",\"ids_hash\":$HASHES,\"janela_min\":5}"
# depois, os IDs que o destino confirmou:
curl -fsS -X POST "$TOWER_URL/api/confirmacoes" -H "Authorization: Bearer $TORRE_TOKEN" -H 'Content-Type: application/json' \
  -d "{\"fluxo\":\"$FLUXO\",\"lote\":\"$LOTE\",\"ids_hash\":$HASHES}"
```
Com o agente: `tower-agent lote --fluxo pedidos --lote L100 --janela 5 < ids.txt` e `tower-agent confirmar --fluxo pedidos --lote L100 < ids.txt`
(um ID por linha, espaços nas pontas e linhas vazias ignorados; blocos de 5.000; usa `url` e `token` do `agent.toml`).

## GET /api/agente/estado
Resposta 200: { "pausados": ["slug", ...],
                "comandos": [ { "id": 12, "fluxo": "axapps-diario", "acao": "rodar_agora", "criado_em": "...", "expira_em": "..." } ] }
Comandos pendentes (não confirmados) e ainda dentro da validade (1 h após a criação), mais antigos primeiro.

## GET|POST /api/tarefas/verificar
Rota do cron do painel, não do agente: exige `Authorization: Bearer $CRON_SECRET` (o token do agente não vale aqui; sem
`CRON_SECRET` configurado: 503). Resposta 200: { "atrasados": n, "abertos": n, "resolvidos": n, "comandos_expirados": n, "execucoes_apagadas": n, "lotes_abertos": n, "lotes_recuperados": n, "falhas_abertas": n, "falhas_recuperadas": n }.

## POST /api/agente/comandos/{id}/confirmar
Corpo: { "ok": true, "detalhe": "pid 1234" }. Marca o comando como entregue. 200 { "id": 12 }. Id inexistente: 404.

## Regras do agente
- Antes de executar um comando o agente grava o id em `comandos-disparados.json` (ao lado do arquivo de estado); se a
  confirmação falhar, o próximo ciclo só reenvia a confirmação, nunca executa de novo.
- Recusa `url` http, exceto localhost/127.0.0.1/[::1] (o token iria em texto puro).
- Redige segredos óbvios do `log_final` (Bearer, `password=`/`token=`/`secret=`, chaves AWS, tokens de provedor) antes de enviar.

## Regras de status (do lado do agente)
- Log com `== <data> <JOB> ...` e `== EXIT=<n> <data>`: sucesso se n=0, falha se n!=0.
- Só a linha de início e o arquivo modificado há menos de 3 h: rodando; mais de 3 h sem EXIT (6 h p/ compilado): falha (codigo_saida null).
- Log com só "outra rotina rodando": pulada.
