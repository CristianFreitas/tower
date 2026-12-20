# Torre: contrato entre o painel (Vercel) e o agente local

Painel = função Rust no Vercel (`api/`), banco Postgres (env `DATABASE_URL`).
Agente = CLI Rust local (`agente/`) rodado pelo cron a cada minuto.
Toda chamada do agente leva `Authorization: Bearer $TORRE_TOKEN`. Token errado, ausente, revogado ou vencido: 401. Cada token pertence a uma organização e a escopos: `/api/ingest` exige `ingest`, `/api/agente/estado` exige `leitura`, `/api/agente/comandos/{id}/confirmar` exige `comandos`; escopo faltando: 403. Todos os dados lidos e gravados são os da organização do token.
JSON em snake_case. Datas RFC 3339 com fuso.

## POST /api/ingest
Corpo:
{ "fluxos": [ { "slug": "axapps-diario", "nome": "AxApps diário", "projeto": "axapps",
               "agenda": "0 9 * * *", "descricao": "O que a automação faz (opcional)", "comando": "/home/usuario/axapps/ops/cron/rodar.sh diario",
               "log_glob": "/home/usuario/axapps/ops/cron/logs/*-diario.log" } ],
  "execucoes": [ { "chave": "<sha256 hex de caminho+inicio>", "fluxo": "axapps-diario",
                   "inicio": "2026-11-30T09:00:07-03:00", "fim": "2026-11-30T09:12:40-03:00" | null,
                   "status": "sucesso" | "falha" | "rodando" | "pulada",
                   "codigo_saida": 0 | null, "log_final": "<últimas 200 linhas, máx 64 KiB>",
                   "arquivo": "/caminho/do/log" } ],
  "batimentos": [ { "fluxo": "axapps-atendente", "visto_em": "2026-11-30T10:05:00-03:00" } ] }
- fluxos: upsert por slug (não apaga campos do painel: pausado, notas). `descricao` é opcional: quando vem (não vazia), sobrescreve a do painel; quando falta, mantém a existente.
- execucoes: upsert por chave (rodando -> sucesso/falha atualiza a mesma linha).
- batimentos: atualiza ultimo_batimento do fluxo (fluxos sem marcador de execução).
Resposta 200: { "fluxos": n, "execucoes": n, "batimentos": n, "ignoradas": n }. Corpo inválido: 400 com { "erro": "..." }.
Validação (400 com o motivo): no máximo 500 itens (fluxos + execuções + batimentos) por requisição; `slug` só `[a-z0-9-]`,
até 128 caracteres; `nome` até 128; `inicio`/`visto_em` até 5 min à frente do relógio do painel; `fim` não anterior a `inicio`.
`log_final` acima de 64 KiB é cortado (fica o final).
A chave da execução é única por fluxo: a mesma `chave` em outro fluxo é outra execução. Um "rodando" que chega depois de
um estado final (sucesso, falha, pulada) não rebaixa a execução.

## GET /api/agente/estado
Resposta 200: { "pausados": ["slug", ...],
                "comandos": [ { "id": 12, "fluxo": "axapps-diario", "acao": "rodar_agora", "criado_em": "...", "expira_em": "..." } ] }
Comandos pendentes (não confirmados) e ainda dentro da validade (1 h após a criação), mais antigos primeiro.

## GET|POST /api/tarefas/verificar
Rota do cron do painel, não do agente: exige `Authorization: Bearer $CRON_SECRET` (o token do agente não vale aqui; sem
`CRON_SECRET` configurado: 503). Resposta 200: { "atrasados": n, "abertos": n, "resolvidos": n, "comandos_expirados": n, "execucoes_apagadas": n }.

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
