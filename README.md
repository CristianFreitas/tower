# Tower (painel)

Painel web das rotinas com IA: Rust (axum + maud) em uma função do Vercel, Postgres (Neon). O agente local
(`agente/`) envia execuções e busca comandos; contrato em `docs/CONTRATO.md`. Interface em português, sem JavaScript.

## Variáveis de ambiente

| Nome | Uso |
|---|---|
| `DATABASE_URL` | Postgres (Neon com TLS; local com `?sslmode=disable`). A migração roda na partida a frio. |
| `TOWER_SENHA` | Senha única do login. |
| `TOWER_SEGREDO` | Segredo do HMAC do cookie `tower_sessao`. |
| `TOWER_TOKEN` | Bearer das rotas `/api/*` (agente). |

Sem alguma delas o painel responde 500 e nunca abre sem senha.

## Rodar local

```sh
docker run -d --name tower-pg -p 55432:5432 -e POSTGRES_PASSWORD=torre postgres:16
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
cargo test                    # sem DATABASE_URL_TEST os testes de integração são pulados
cargo clippy --all-targets -- -D warnings
```

## Publicar

A função é `api/painel.rs` (binário `painel`); `vercel.json` reescreve todas as rotas para ela. O builder Rust do
Vercel usa `cargo-zigbuild` e `zig` (`cargo install cargo-zigbuild`; `pip install ziglang`). Configure as quatro
variáveis no projeto do Vercel e rode `vercel deploy --prebuilt` (ou conecte o repositório).
