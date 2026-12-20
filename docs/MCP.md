# Tower como servidor MCP

A Tower expõe, em `POST /mcp`, um servidor MCP (Streamable HTTP sem estado, resposta JSON, sem SSE). Todas as
ferramentas são de leitura e valem só para a organização do token.

## Token

Crie em `/config/tokens` (papel dono) um token com o escopo **leitura**. Token sem esse escopo recebe 403; sem token ou
inválido, 401. Limite: 60 chamadas por minuto por token (acima disso, 429 com `Retry-After`).

## Configuração do assistente

Exemplo (Claude Code, `.mcp.json`), sem token real:

```json
{
  "mcpServers": {
    "tower": {
      "type": "http",
      "url": "https://<seu-painel>/mcp",
      "headers": { "Authorization": "Bearer <TOKEN_DE_LEITURA>" }
    }
  }
}
```

Teste rápido:

```sh
curl -s https://<seu-painel>/mcp -H 'Authorization: Bearer <TOKEN_DE_LEITURA>' -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/list"}'
```

## Ferramentas

| Nome | Argumentos | Devolve |
|---|---|---|
| `listar_automacoes` | nenhum | slug, nome, estado (ativo/pausado) e última execução |
| `incidentes` | nenhum | abertos e recuperados/encerrados recentes, com esperado e confirmado |
| `status_execucao` | `id`, ou `fluxo` + `chave` | status, início, fim, duração e código de saída (sem o log) |
| `confiabilidade` | `fluxo` (opcional) | por fluxo, 7 e 30 dias: execuções, sucesso %, incidentes, tempo médio até recuperar |

Erros de protocolo seguem o JSON-RPC: -32700 (JSON quebrado), -32600 (requisição inválida, inclusive lote),
-32601 (método inexistente), -32602 (ferramenta ou argumento inválido). Notificações respondem 202 sem corpo.
Cada `tools/call` fica em `chamadas_ferramenta` com agente `mcp-externo`.
