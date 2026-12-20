-- 0005: cofre de credenciais, trilha de chamadas de ferramentas e limite do servidor MCP. Reexecutável.
-- O segredo fica cifrado (AES-256-GCM, chave mestra fora do banco); só os 4 últimos caracteres ficam em claro.

CREATE TABLE IF NOT EXISTS credenciais (
  id bigserial PRIMARY KEY,
  org_id bigint NOT NULL REFERENCES organizacoes(id) ON DELETE CASCADE,
  nome text NOT NULL,
  tipo text NOT NULL CHECK (tipo IN ('github','http','postgres','whatsapp_web','outro')),
  escopos text[] NOT NULL DEFAULT '{}',
  agentes text[] NOT NULL DEFAULT '{}',
  segredo bytea NOT NULL,
  nonce bytea NOT NULL,
  final4 text NOT NULL DEFAULT '',
  criado_por bigint REFERENCES usuarios(id) ON DELETE SET NULL,
  criado_em timestamptz NOT NULL DEFAULT now(),
  ultimo_uso timestamptz,
  expira_em timestamptz,
  revogado_em timestamptz,
  ultimo_erro text,
  ultimo_erro_em timestamptz
);
CREATE INDEX IF NOT EXISTS credenciais_org ON credenciais (org_id, id DESC);

CREATE TABLE IF NOT EXISTS chamadas_ferramenta (
  id bigserial PRIMARY KEY,
  org_id bigint NOT NULL REFERENCES organizacoes(id) ON DELETE CASCADE,
  agente text NOT NULL,
  ferramenta text NOT NULL,
  credencial_id bigint REFERENCES credenciais(id) ON DELETE SET NULL,
  parametros jsonb NOT NULL DEFAULT '{}'::jsonb,
  resultado text NOT NULL DEFAULT '',
  ok boolean NOT NULL,
  ms int NOT NULL DEFAULT 0,
  em timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS chamadas_ferramenta_org_em ON chamadas_ferramenta (org_id, em DESC);
CREATE INDEX IF NOT EXISTS chamadas_ferramenta_cred ON chamadas_ferramenta (credencial_id, em DESC);

-- Contador por token e por minuto (a função do Vercel não guarda estado entre chamadas).
CREATE TABLE IF NOT EXISTS mcp_limite (
  token_id bigint NOT NULL REFERENCES tokens(id) ON DELETE CASCADE,
  janela bigint NOT NULL,
  n int NOT NULL DEFAULT 0,
  PRIMARY KEY (token_id, janela)
);
