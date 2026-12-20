# Tower (painel)

Painel web das rotinas com IA: Rust (axum + maud) em uma função do Vercel, Postgres (Neon). O agente local
(`agente/`) envia execuções e busca comandos; contrato em `docs/CONTRATO.md`. Interface em português, sem JavaScript.

## Variáveis de ambiente

| Nome | Uso |
|---|---|
| `DATABASE_URL` | Postgres (Neon com TLS; local com `?sslmode=disable`). A migração roda na partida a frio. |
| `TOWER_SENHA` | Senha do administrador criado na primeira partida (banco sem usuários). Depois o login usa a tabela `usuarios` (e-mail + senha argon2id). |
| `TOWER_ADMIN_EMAIL` | Opcional (padrão `admin@axapps.local`). E-mail desse administrador, dono da organização `axapps`. |
| `TOWER_SEGREDO` | Segredo do HMAC do cookie `tower_sessao`. |
| `TOWER_TOKEN` | Bearer do agente atual; na primeira partida sem tokens é registrado (só o hash) como token de `axapps` com os escopos ingest, leitura e comandos. |
| `CRON_SECRET` | Bearer da rota agendada `/api/tarefas/verificar` (o Vercel o envia sozinho nos crons). Sem ele a rota responde 503. |
| `RESEND_API_KEY`, `TOWER_ALERTA_DE` | Opcionais. Com os dois, a Tower manda e-mail (API HTTP do Resend) ao abrir e ao recuperar um incidente; sem eles, só registra no log. |
| `TOWER_ALERTA_PARA` | Opcional. Destino padrão dos e-mails; cada organização pode ter o seu em `organizacoes.alerta_email` (vence o padrão). |
| `TOWER_URL_BASE` | Opcional. Base dos links do e-mail (ex.: `https://torre-fluxos.vercel.app`); sem ela usa `VERCEL_PROJECT_PRODUCTION_URL`. |
| `TOWER_CHAVE_COFRE` | Opcional. 32 bytes em base64 (`openssl rand -base64 32`): chave mestra do cofre de credenciais (AES-256-GCM). Sem ela o cofre fica desligado e nada é salvo nem usado; perder a chave inutiliza os segredos guardados. |
| `TOWER_RETENCAO_DIAS` | Opcional. Execuções mais velhas que isso são apagadas pela rota agendada (padrão 90). |

As quatro primeiras são obrigatórias: sem alguma delas o painel responde 500 e nunca abre sem senha.

## Banco e migrações

`migrations/` tem arquivos numerados (`0001.sql`, `0002_seguro.sql`, ...) e a tabela `schema_migrations` guarda o que já
foi aplicado. Na partida a frio só roda o que falta, sob `pg_advisory_xact_lock`. Nunca edite uma migração publicada:
mudança nova vira o próximo arquivo e entra na lista `MIGRACOES` de `src/db.rs`.

## Verificação agendada

`vercel.json` tem um cron diário (06h00 UTC, reserva; plano Hobby) chamando `/api/tarefas/verificar` (o Vercel chama por GET; POST também
vale, ambos com `Authorization: Bearer $CRON_SECRET`). A rota abre e resolve alertas de fluxo atrasado (tabela
`alertas`, um aberto por fluxo e tipo), encerra comandos vencidos e apaga execuções além da retenção. O aviso passa pela
interface `Notificador` (`src/alertas.rs`); hoje só há a implementação que registra no log, o envio de e-mail fica para
depois. Cada alerta novo gera uma linha de log `alerta aberto: fluxo=... tipo=...`.

Atenção: no plano Hobby do Vercel o cron roda no máximo uma vez por dia e o deploy com `*/5` pode ser recusado. Para a
frequência de 5 minutos é preciso o plano Pro; no Hobby, troque o `schedule` por um diário ou chame a rota de fora
(`curl -H "Authorization: Bearer $CRON_SECRET" https://<painel>/api/tarefas/verificar`).

## Multiempresa

Dados pertencem a uma organização (`org_id` em fluxos, execuções, comandos e alertas; slug único por organização). O tipo
`Org` é obrigatório em toda função de `src/dados.rs` e vem da sessão (painel) ou do token (API), nunca do pedido. Papéis:
`leitor` vê; `operador` pausa, roda e anota; `dono` também gerencia `/config/tokens`, `/config/membros` e `/auditoria`
(403 para os demais). Tokens da API têm escopos: `ingest` (`/api/ingest`), `leitura` (`/api/agente/estado`), `comandos`
(confirmar); revogado, vencido ou desconhecido é 401, escopo faltando é 403. Organização nova só pelo comando:

```sh
DATABASE_URL=... cargo run --bin torre-admin -- criar-org <slug> <nome> <email-dono>   # imprime a senha inicial
```

## Cofre, ferramentas GitHub e MCP

`/conexoes` (operador vê, dono gerencia) guarda credenciais cifradas; o segredo nunca volta para tela, log, auditoria ou API.
O assistente `/conexoes/nova/github` guarda um token fine-grained, define repositórios e agentes permitidos e testa a conexão.
As ferramentas GitHub (`src/ferramentas/github.rs`) só fazem `GET`, no host `api.github.com`, em caminhos de uma lista fechada, e
cada chamada grava uma linha em `chamadas_ferramenta` (trilha em `/conexoes/{id}`). Token recusado (401) marca a credencial como
falhando. Como conectar um assistente ao servidor MCP da Tower: `docs/MCP.md`.

## Segurança

- Sessão: cookie `tower_sessao` opaco (`<id>.<hmac>`), validade de 7 dias, revogável (`/sair` revoga no banco).
- Login por e-mail e senha (argon2id), com ação gravada em `auditoria`. Corpo de até 4 KB e 10 senhas erradas em 15 minutos por IP viram 429 (IP vindo de `x-real-ip` / `x-forwarded-for`).
- POSTs do painel (`pausar`, `rodar`, `notas`, `sair`) exigem `Sec-Fetch-Site: same-origin` ou `Origin` igual ao `Host` ou ao `x-forwarded-host`;
  a CSP tem `form-action 'self'`.
- Erros de banco vão para o log do servidor; a tela e o JSON mostram só um código de correlação.

## Rodar local

```sh
docker run --rm -d --name tower-pg -p 55432:5432 -e POSTGRES_PASSWORD=torre postgres:16
export DATABASE_URL='postgres://postgres:torre@127.0.0.1:55432/postgres?sslmode=disable'
export TOWER_SENHA=senha TOWER_SEGREDO=segredo TOWER_TOKEN=token
cargo run --bin dev          # http://127.0.0.1:8787 (cookie sem Secure)
```

Exemplo de ingest:

```sh
curl -X POST localhost:8787/api/ingest -H 'Authorization: Bearer token' -H 'Content-Type: application/json' \
  -d '{"fluxos":[{"slug":"x","nome":"Fluxo X","projeto":"demo","agenda":"0 9 * * *"}]}'
```

## Testes

```sh
export DATABASE_URL_TEST='postgres://postgres:torre@127.0.0.1:55432/postgres?sslmode=disable'
cargo test                    # sem DATABASE_URL_TEST os testes de integração são pulados (com CI definido, falham)
cargo clippy --all-targets -- -D warnings
```

## Publicar

A função é `api/painel.rs` (binário `painel`); `vercel.json` reescreve todas as rotas para ela. O builder Rust do
Vercel usa `cargo-zigbuild` e `zig` (`cargo install cargo-zigbuild`; `pip install ziglang`). Configure as quatro
variáveis no projeto do Vercel e rode `vercel deploy --prebuilt` (ou conecte o repositório).


No plano Hobby a frequência de 5 minutos vem de fora: o crontab da máquina do agente chama
`curl -fsS -H "Authorization: Bearer $CRON_SECRET" https://torre-fluxos.vercel.app/api/tarefas/verificar` a cada 5 minutos
(segredo em `~/.config/tower/credenciais`, fora do git).

`TOWER_DATABASE_URL` (opcional) vence o `DATABASE_URL`. Desde 20/12/2026 a produção usa o banco Neon `tower-db-2`
(variáveis `TOWER2_*` da integração); o `tower-db` antigo estourou a cota de computação do plano gratuito porque o
agente acordava o banco a cada minuto. Por isso o agente sincroniza a cada 15 minutos e chama a verificação na mesma janela.
