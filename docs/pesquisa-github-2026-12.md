# Pesquisa GitHub para a Tower (dezembro de 2026)

Conferido em 19 e 20/12/2026 pela API do GitHub (`gh api repos/...`): estrelas, licença (campo SPDX), data do último push (`pushed_at`, em UTC, por isso alguns aparecem como 20/12). Quando a API devolveu "NOASSERTION" ou "Other" (licença mista ou não reconhecida), está escrito assim e **não foi conferido o texto da licença**: abrir o LICENSE antes de copiar código. Nada abaixo foi instalado ou executado. A coluna "Como ajuda" é avaliação minha, não fato do repositório.

Contexto: Tower = painel de confiabilidade de automações e agentes (Rust axum + maud, HTML no servidor, Postgres/Neon, Vercel; agente local em Rust envia eventos), direção C "Fluxo vivo".

## 1. Observabilidade e tracing de agentes/LLM

| Projeto | O que faz | Licença | Estrelas | Último push | Como ajuda a Tower |
|---|---|---|---|---|---|
| [open-telemetry/semantic-conventions](https://github.com/open-telemetry/semantic-conventions) (pasta `docs/gen-ai`) | Convenções oficiais de atributos; GenAI tem spans, eventos, métricas, `gen-ai-agent-spans.md` e `mcp.md`. Release v1.46.0 de 14/12/2026 | Apache-2.0 | 705 | 19/12/2026 | **Reaproveitar formato**: nomes de atributos do "raio-x do agente" (modelo, tokens, ferramenta, agente) |
| [open-telemetry/opentelemetry-rust](https://github.com/open-telemetry/opentelemetry-rust) | Implementação Rust de OpenTelemetry (API/SDK/OTLP) | Apache-2.0 | 2.791 | 19/12/2026 | **Integrar** no agente local, se ele emitir/receber OTLP |
| [open-telemetry/opentelemetry-rust-contrib](https://github.com/open-telemetry/opentelemetry-rust-contrib) | Pacotes contrib do SDK Rust | Apache-2.0 | 109 | 19/12/2026 | Só inspiração, ver se há algo de GenAI |
| [Arize-ai/openinference](https://github.com/Arize-ai/openinference) | Instrumentação OpenTelemetry para IA (spans de LLM, agente, ferramenta) | Apache-2.0 | 1.370 | 19/12/2026 | Reaproveitar vocabulário de tipos de span (agent/tool/llm/retriever) |
| [traceloop/openllmetry](https://github.com/traceloop/openllmetry) | SDKs OTel que instrumentam LLM e frameworks; origem das convenções GenAI | Apache-2.0 | 7.587 | 17/12/2026 | **Integrar**: cliente que já emite OTLP vira fonte de eventos da Tower sem SDK nosso |
| [openlit/openlit](https://github.com/openlit/openlit) | Plataforma e SDK OTel-native para LLM, GPU e custo | Apache-2.0 | 3.169 | 16/12/2026 | Inspiração para custo por execução (FinOps); mesma porta OTLP |
| [langfuse/langfuse](https://github.com/langfuse/langfuse) | Plataforma de observabilidade, prompts e avaliação de LLM, self-host | API retornou NOASSERTION (licença mista; não conferi o texto) | 38.840 | 20/12/2026 | Inspiração de modelo de dados (trace, observation, score, versão de prompt); concorrente direto no raio-x, mas não em contrato de resultado |
| [Arize-ai/phoenix](https://github.com/Arize-ai/phoenix) | Observabilidade e avaliação de IA, OTel-native | API retornou NOASSERTION (não conferi; possivelmente licença com restrição, ler antes de reutilizar) | 12.735 | 20/12/2026 | Só inspiração de UI de trace e de anotação |
| [comet-ml/opik](https://github.com/comet-ml/opik) | Debug, avaliação e monitoramento de apps LLM | Apache-2.0 | 23.673 | 19/12/2026 | Inspiração (métricas de avaliação online em cima de traces) |
| [lmnr-ai/lmnr](https://github.com/lmnr-ai/lmnr) | Observabilidade feita para agentes (replay de trace) | Apache-2.0 | 3.578 | 18/12/2026 | Inspiração para "replay" e leitura de trace longo de agente |
| [pydantic/logfire](https://github.com/pydantic/logfire) | Observabilidade de IA/agentes sobre OTel; SDK é o open source | MIT | 4.604 | 19/12/2026 | Só inspiração (backend é produto fechado) |
| [Helicone/helicone](https://github.com/Helicone/helicone) | Observabilidade via proxy de LLM | Apache-2.0 | 6.320 | 17/12/2026 | Só inspiração de custo por usuário/cliente |
| [AgentOps-AI/agentops](https://github.com/AgentOps-AI/agentops) | SDK Python de monitoramento de agentes e custo | MIT | 6.020 | 25/06/2026 | Evitar como base: sem push em 2026 H2; inspiração de "session replay" |
| [langchain-ai/langsmith-sdk](https://github.com/langchain-ai/langsmith-sdk) | SDK LangSmith | MIT | 1.089 | 16/10/2026 | **Arquivado** em 16/10/2026. Evitar |
| [jaegertracing/jaeger](https://github.com/jaegertracing/jaeger) | Backend CNCF de tracing distribuído | Apache-2.0 | 23.538 | 20/12/2026 | Inspiração da UI de linha do tempo (gantt de spans) |
| [grafana/tempo](https://github.com/grafana/tempo) | Backend de traces em grande volume | AGPL-3.0 | 5.630 | 19/12/2026 | Evitar copiar código (AGPL); inspiração de TraceQL |
| [SigNoz/signoz](https://github.com/SigNoz/signoz), [openobserve/openobserve](https://github.com/openobserve/openobserve), [apache/skywalking](https://github.com/apache/skywalking) | Plataformas OTel completas | SigNoz: não li a licença (resposta cortada); Apache-2.0 skywalking; openobserve não li | skywalking 25.047; demais não anotei | skywalking 19/12/2026 | Só referência; pesadas demais para o nosso caso |

## 2. Avaliação de saída / LLM-as-judge ("segunda opinião")

| Projeto | O que faz | Licença | Estrelas | Último push | Como ajuda a Tower |
|---|---|---|---|---|---|
| [promptfoo/promptfoo](https://github.com/promptfoo/promptfoo) | Testes de prompts/agentes, asserts, LLM-as-judge, red team, CLI e YAML | MIT | 28.634 | 20/12/2026 | **Integrar**: usar como "avaliador externo" cujo resultado entra como evento de verificação; formato de assert (`llm-rubric`) serve de molde para a segunda opinião |
| [confident-ai/deepeval](https://github.com/confident-ai/deepeval) | Framework de métricas de LLM (G-Eval, faithfulness etc.) estilo pytest | Apache-2.0 | 20.344 | 15/12/2026 | Inspiração do catálogo de métricas e do critério G-Eval (rubrica + nota) |
| [UKGovernmentBEIS/inspect_ai](https://github.com/UKGovernmentBEIS/inspect_ai) | Framework de avaliação com solvers, scorers e sandbox, feito para agentes | MIT | 3.581 | 19/12/2026 | Inspiração do desenho de scorer separado de solver e de sandbox para replay |
| [vibrantlabsai/ragas](https://github.com/vibrantlabsai/ragas) (ex explodinggradients) | Métricas de avaliação para RAG/apps LLM | Apache-2.0 | 16.643 | 14/11/2026 | Só inspiração |
| [truera/trulens](https://github.com/truera/trulens) | Avaliação e rastreio de agentes (feedback functions) | MIT | 3.726 | 18/12/2026 | Só inspiração |
| [EleutherAI/lm-evaluation-harness](https://github.com/EleutherAI/lm-evaluation-harness) | Benchmarks de modelos | MIT | 14.707 | 18/12/2026 | Fora do escopo (benchmark de modelo, não de fluxo) |
| [openai/evals](https://github.com/openai/evals) | Framework e registro de evals | NOASSERTION | 19.954 | 14/04/2026 | Evitar (parado em 2026) |

## 3. Conciliação, diff de dados e verificação de resultado

| Projeto | O que faz | Licença | Estrelas | Último push | Como ajuda a Tower |
|---|---|---|---|---|---|
| [datafold/data-diff](https://github.com/datafold/data-diff) | Compara tabelas entre bancos | MIT | 2.980 | 17/05/2024 | **Arquivado**. Evitar; usar só como ideia (checksum por segmento) |
| reladiff (sucessor, de erezsh) | Fork mantido do data-diff | não conferi: a API respondeu 404/timeout para `erezsh/reladiff` e `reladiff/reladiff` | não conferi | não conferi | Verificar manualmente antes de citar |
| [fivetran/great_expectations](https://github.com/fivetran/great_expectations) (redirecionado de great-expectations/great_expectations) | Expectativas de qualidade de dados (suites, checkpoints, data docs) | Apache-2.0 | 11.995 | 15/12/2026 | Inspiração da ideia "expectation" = nosso contrato de sucesso; data docs = laudo |
| [sodadata/soda-core](https://github.com/sodadata/soda-core) | Motor de contratos de dados (checks, SQL) | NOASSERTION (não conferi o texto) | 2.474 | 19/12/2026 | Inspiração de contrato em YAML e de checks de contagem/frescor; possível padrão de formato do nosso contrato |
| [elementary-data/elementary](https://github.com/elementary-data/elementary) | Observabilidade de dados nativa de dbt (anomalias, relatório HTML) | Apache-2.0 | 2.450 | 14/12/2026 | Inspiração do relatório estático e de testes de volume/frescor |
| [dbt-labs/dbt](https://github.com/dbt-labs/dbt) (era dbt-core) | Transformação e testes de dados | Apache-2.0 | 14.313 | 19/12/2026 | Só referência dos testes `unique`, `not_null`, `relationships` como vocabulário |

Nota: nossa conciliação (120 enviados x 113 confirmados na janela de 5 min) é um diff de conjuntos de IDs com janela de tempo; nenhum projeto acima faz isso pronto. Faz sentido implementar em SQL próprio.

## 4. Jobs/cron, heartbeats e synthetic checks

| Projeto | O que faz | Licença | Estrelas | Último push | Como ajuda a Tower |
|---|---|---|---|---|---|
| [healthchecks/healthchecks](https://github.com/healthchecks/healthchecks) | Monitor de cron por ping (start/success/fail), com período e tolerância | BSD-3-Clause | 10.630 | 19/12/2026 | **Reaproveitar o contrato de ping** (`/start`, `/fail`, código de saída, corpo do log) para o "heartbeat de cron" planejado; ler o modelo de período + grace |
| [cronitorio/cronitor-cli](https://github.com/cronitorio/cronitor-cli) | CLI que embrulha comandos de cron e telemetria | NOASSERTION (não conferi) | 563 | 18/12/2026 | Inspiração do `cronitor exec` (wrapper) para o nosso agente local |
| [louislam/uptime-kuma](https://github.com/louislam/uptime-kuma) | Monitor de uptime self-hosted, incluindo push monitors | MIT | 95.740 | 20/12/2026 | Inspiração de UI de status; "push monitor" = heartbeat |
| [TwiN/gatus](https://github.com/TwiN/gatus) | Página de status com checks por condições declarativas e alertas | Apache-2.0 | 13.180 | 19/12/2026 | Inspiração do formato de condição (`[STATUS] == 200`) para canário de resultado |
| [prometheus/blackbox_exporter](https://github.com/prometheus/blackbox_exporter) | Sondas HTTP/TCP/DNS | Apache-2.0 | 6.008 | 17/12/2026 | Só referência |
| [grafana/synthetic-monitoring-agent](https://github.com/grafana/synthetic-monitoring-agent) | Agente de sondas sintéticas do Grafana Cloud | Apache-2.0 | 227 | 19/12/2026 | Inspiração: agente remoto que executa sondas e devolve resultados |
| [grafana/k6](https://github.com/grafana/k6) | Teste de carga e checks scriptados | AGPL-3.0 | 32.584 | 19/12/2026 | Evitar copiar (AGPL) |

## 5. MCP em Rust e servidores oficiais de leitura

| Projeto | O que faz | Licença | Estrelas | Último push | Como ajuda a Tower |
|---|---|---|---|---|---|
| [modelcontextprotocol/rust-sdk](https://github.com/modelcontextprotocol/rust-sdk) (crate `rmcp`) | SDK oficial Rust do MCP; release rmcp-v3.16.0 de 17/12/2026 | API retornou NOASSERTION/Other (não li o LICENSE) | 4.257 | 19/12/2026 | **Integrar**: expor a Tower como servidor MCP só leitura e/ou fazer o agente local ser cliente |
| [modelcontextprotocol/servers](https://github.com/modelcontextprotocol/servers) | Servidores de referência | NOASSERTION (não conferi) | 93.020 | 18/12/2026 | Referência de formato de ferramentas e anotações `readOnlyHint` |
| [modelcontextprotocol/registry](https://github.com/modelcontextprotocol/registry) | Registro comunitário de servidores MCP | NOASSERTION | 7.584 | 19/12/2026 | Referência para publicar a Tower como servidor |
| [github/github-mcp-server](https://github.com/github/github-mcp-server) | Servidor MCP oficial do GitHub (há modo `--read-only`) | MIT | 35.412 | 20/12/2026 | **Integrar** como fonte de deploys/PRs em modo leitura para o agente DevOps |
| [microsoft/playwright-mcp](https://github.com/microsoft/playwright-mcp) | MCP de navegador | Apache-2.0 | 41.243 | 17/12/2026 | Pode servir de canário de resultado por navegador (não é só leitura: cuidado) |
| [cloudflare/mcp-server-cloudflare](https://github.com/cloudflare/mcp-server-cloudflare) | Servidores MCP por produto Cloudflare | Apache-2.0 | 4.549 | 18/12/2026 | Só referência |
| [PrefectHQ/fastmcp](https://github.com/PrefectHQ/fastmcp), [mcp-use/mcp-use](https://github.com/mcp-use/mcp-use) | Frameworks MCP (Python / TS) | Apache-2.0 / MIT | 29.065 / 11.083 | 20/12 e 18/12/2026 | Só inspiração (não são Rust) |

## 6. Blender: automação e render monitorável

| Projeto | O que faz | Licença | Estrelas | Último push | Como ajuda a Tower |
|---|---|---|---|---|---|
| [ahujasid/mcp-for-blender](https://github.com/ahujasid/mcp-for-blender) (ex blender-mcp; o nome antigo redireciona/404 na API) | Plugin que liga Blender a um LLM por MCP | GPL-3.0 | 40.125 | 16/12/2026 | Só inspiração (GPL; controla a GUI, não é render headless monitorável) |
| [nirholas/blender-mcp](https://github.com/nirholas/blender-mcp) | MCP headless: inspeciona, converte, otimiza, renderiza e roda script | Apache-2.0 | 7 | 12/12/2026 | Só inspiração; projeto minúsculo, não adotar |
| [HKUDS/CLI-Anything](https://github.com/HKUDS/CLI-Anything) | Gera CLIs para apps de desktop (GIMP, Blender etc.) | Apache-2.0 | 74.800 | 20/11/2026 | Não adotar (conclusão de 19/12 mantida; último push 20/11 não é 2026 recente) |

Caminho mais simples para "render monitorável": `blender -b arquivo.blend -a` já imprime `Fra:N` no stdout. O agente local lê as linhas, emite evento por quadro e a conciliação compara quadros esperados x arquivos gerados. Isso é recomendação minha, não verificada com teste.

## 7. WhatsApp (estado da arte, só para saber)

| Projeto | O que faz | Licença | Estrelas | Último push | Como ajuda a Tower |
|---|---|---|---|---|---|
| [WhiskeySockets/Baileys](https://github.com/WhiskeySockets/Baileys) | Biblioteca TS não oficial (WebSocket, multi-dispositivo) | a API não devolveu campo de licença | 12.028 | 20/12/2026 | Só conhecer; risco de banimento de número |
| [tulir/whatsmeow](https://github.com/tulir/whatsmeow) | Biblioteca Go não oficial (multi-dispositivo) | MPL-2.0 | 8.156 | 16/12/2026 | Só conhecer; mais estável em Go, risco igual |
| [wwebjs/whatsapp-web.js](https://github.com/wwebjs/whatsapp-web.js) | Cliente Node sobre o WhatsApp Web via navegador | Apache-2.0 | 23.085 | 13/12/2026 | Só conhecer: é o caso "sessão do WhatsApp Web cai" do mapa de dependências |
| [devlikeapro/waha](https://github.com/devlikeapro/waha) | API HTTP com vários motores, sessões e webhooks de estado da sessão | Apache-2.0 | 8.128 | 16/12/2026 | **Inspiração**: eventos de estado de sessão (`session.status`) são o molde do monitor de sessão |
| [evolution-foundation/evolution-api](https://github.com/evolution-foundation/evolution-api) | API de integração WhatsApp (não oficial e Cloud API) | NOASSERTION (não conferi) | 10.396 | 18/12/2026 | Só conhecer |
| [open-wa/wa-automate-nodejs](https://github.com/open-wa/wa-automate-nodejs) | API/SDK self-hosted com webhooks e MCP | NOASSERTION (não conferi) | 3.688 | 19/12/2026 | Só conhecer |

Oficial: a WhatsApp Business Cloud API da Meta (não é repositório); estado de sessão ali é do número/qualidade, sem QR. Não consultei a documentação da Meta nesta pesquisa.

## 8. UI de linha do tempo/trace para o "Fluxo vivo"

Busca no GitHub por visualizador de trace de agente não trouxe nada pequeno e relevante (resultados irrelevantes). As melhores referências são os já listados: Jaeger (gantt de spans), Langfuse e Phoenix (árvore de observações com custo e latência por nó), Laminar (replay), Uptime Kuma e Gatus (faixa de barras de status por período). Para HTML sem JS no servidor, a faixa de barras (um bloco por janela) e a lista de passos com `<details>` são mais viáveis que gantt interativo. Não encontrei biblioteca que eu possa recomendar sem teste.

## Lacunas desta pesquisa

- Não li o texto de nenhuma licença marcada NOASSERTION/Other (rmcp, Langfuse, Phoenix, Soda, servers MCP, Evolution, open-wa, Cronitor CLI).
- Falhou ou não conferi: reladiff, Bearer/cronitor (nome errado), grafana tempo só na segunda tentativa, licença de SigNoz e openobserve, estrelas de SigNoz/openobserve.
- Não usei WebSearch; só a API do GitHub (rede com timeouts intermitentes). "Ativo em 2026" = push em 2026.
- Não conferi se `rmcp` suporta o que precisamos (servidor HTTP stateless em função da Vercel).

## Recomendação final (5 itens priorizados)

1. **Adotar as convenções OpenTelemetry GenAI como vocabulário do raio-x de agente** (`semantic-conventions/docs/gen-ai`, incluindo `gen-ai-agent-spans.md`). Custo zero, evita inventar nomes; no `docs/CONTRATO.md`, mapear nossos campos (modelo, tokens, ferramenta, versão de prompt) para esses atributos.
2. **Copiar o contrato de ping do Healthchecks** (start, success, fail com código de saída, período e tolerância) para o heartbeat de cron planejado, e a ideia do wrapper do Cronitor CLI para o agente local.
3. **Usar `rmcp` (SDK oficial Rust) para expor a Tower como servidor MCP só leitura**, depois de ler a licença e testar serviço sem estado na Vercel. Em paralelo, usar `github/github-mcp-server --read-only` como fonte de deploys para o agente DevOps.
4. **Aceitar OTLP via OpenLLMetry/OpenInference no `/api/ingest`** (ou um conversor) para ganhar clientes sem SDK nosso; começar só por spans de LLM/ferramenta.
5. **Segunda opinião: modelar o veredito no formato de assert do promptfoo** (rubrica + nota + razão) e deixar promptfoo como avaliador externo opcional; Inspect e DeepEval entram só como inspiração de scorer separado do executor. Conciliação (120 x 113) e canário de resultado ficam em implementação própria; Great Expectations e Soda servem de inspiração de contrato declarativo.
