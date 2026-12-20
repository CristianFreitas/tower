-- 0003: multiempresa. Reexecutável: cada passo confere o estado antes de agir.

CREATE TABLE IF NOT EXISTS organizacoes (
  id bigserial PRIMARY KEY,
  slug text NOT NULL UNIQUE,
  nome text NOT NULL,
  criada_em timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS usuarios (
  id bigserial PRIMARY KEY,
  email text NOT NULL UNIQUE,
  senha_hash text NOT NULL,
  criado_em timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS membros (
  org_id bigint NOT NULL REFERENCES organizacoes(id) ON DELETE CASCADE,
  usuario_id bigint NOT NULL REFERENCES usuarios(id) ON DELETE CASCADE,
  papel text NOT NULL CHECK (papel IN ('dono','operador','leitor')),
  PRIMARY KEY (org_id, usuario_id)
);
CREATE INDEX IF NOT EXISTS membros_usuario ON membros (usuario_id);

CREATE TABLE IF NOT EXISTS tokens (
  id bigserial PRIMARY KEY,
  org_id bigint NOT NULL REFERENCES organizacoes(id) ON DELETE CASCADE,
  nome text NOT NULL,
  hash text NOT NULL UNIQUE,
  escopos text[] NOT NULL CHECK (escopos <@ ARRAY['ingest','leitura','comandos']::text[] AND cardinality(escopos) > 0),
  criado_em timestamptz NOT NULL DEFAULT now(),
  ultimo_uso timestamptz,
  revogado_em timestamptz,
  expira_em timestamptz
);
CREATE INDEX IF NOT EXISTS tokens_org ON tokens (org_id, id DESC);

CREATE TABLE IF NOT EXISTS auditoria (
  id bigserial PRIMARY KEY,
  org_id bigint NOT NULL REFERENCES organizacoes(id) ON DELETE CASCADE,
  usuario_id bigint REFERENCES usuarios(id) ON DELETE SET NULL,
  token_id bigint REFERENCES tokens(id) ON DELETE SET NULL,
  acao text NOT NULL,
  alvo text NOT NULL DEFAULT '',
  detalhe jsonb NOT NULL DEFAULT '{}'::jsonb,
  em timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS auditoria_org_em ON auditoria (org_id, id DESC);

-- Tudo que existe hoje pertence à organização AxApps.
INSERT INTO organizacoes (slug, nome) VALUES ('axapps', 'AxApps') ON CONFLICT (slug) DO NOTHING;

-- org_id em toda tabela de dados (nullable, preenche, depois NOT NULL).
ALTER TABLE fluxos ADD COLUMN IF NOT EXISTS org_id bigint REFERENCES organizacoes(id) ON DELETE CASCADE;
ALTER TABLE execucoes ADD COLUMN IF NOT EXISTS org_id bigint REFERENCES organizacoes(id) ON DELETE CASCADE;
ALTER TABLE comandos ADD COLUMN IF NOT EXISTS org_id bigint REFERENCES organizacoes(id) ON DELETE CASCADE;
ALTER TABLE alertas ADD COLUMN IF NOT EXISTS org_id bigint REFERENCES organizacoes(id) ON DELETE CASCADE;
UPDATE fluxos SET org_id = (SELECT id FROM organizacoes WHERE slug = 'axapps') WHERE org_id IS NULL;
UPDATE execucoes SET org_id = (SELECT id FROM organizacoes WHERE slug = 'axapps') WHERE org_id IS NULL;
UPDATE comandos SET org_id = (SELECT id FROM organizacoes WHERE slug = 'axapps') WHERE org_id IS NULL;
UPDATE alertas SET org_id = (SELECT id FROM organizacoes WHERE slug = 'axapps') WHERE org_id IS NULL;
ALTER TABLE fluxos ALTER COLUMN org_id SET NOT NULL;
ALTER TABLE execucoes ALTER COLUMN org_id SET NOT NULL;
ALTER TABLE comandos ALTER COLUMN org_id SET NOT NULL;
ALTER TABLE alertas ALTER COLUMN org_id SET NOT NULL;

-- Chaves: o slug do fluxo passa a ser único por organização.
ALTER TABLE execucoes DROP CONSTRAINT IF EXISTS execucoes_fluxo_fkey;
ALTER TABLE comandos DROP CONSTRAINT IF EXISTS comandos_fluxo_fkey;
ALTER TABLE alertas DROP CONSTRAINT IF EXISTS alertas_fluxo_fkey;
ALTER TABLE fluxos DROP CONSTRAINT IF EXISTS fluxos_pkey;
ALTER TABLE fluxos ADD PRIMARY KEY (org_id, slug);
ALTER TABLE execucoes ADD CONSTRAINT execucoes_fluxo_fkey FOREIGN KEY (org_id, fluxo) REFERENCES fluxos(org_id, slug) ON DELETE CASCADE;
ALTER TABLE comandos ADD CONSTRAINT comandos_fluxo_fkey FOREIGN KEY (org_id, fluxo) REFERENCES fluxos(org_id, slug) ON DELETE CASCADE;
ALTER TABLE alertas ADD CONSTRAINT alertas_fluxo_fkey FOREIGN KEY (org_id, fluxo) REFERENCES fluxos(org_id, slug) ON DELETE CASCADE;

-- Índices recompostos com org_id na frente.
DROP INDEX IF EXISTS execucoes_fluxo_chave;
CREATE UNIQUE INDEX IF NOT EXISTS execucoes_org_fluxo_chave ON execucoes (org_id, fluxo, chave);
DROP INDEX IF EXISTS execucoes_fluxo_inicio;
CREATE INDEX IF NOT EXISTS execucoes_org_fluxo_inicio ON execucoes (org_id, fluxo, inicio DESC);
DROP INDEX IF EXISTS execucoes_inicio;
CREATE INDEX IF NOT EXISTS execucoes_org_inicio ON execucoes (org_id, inicio DESC);
DROP INDEX IF EXISTS comandos_pendentes;
CREATE INDEX IF NOT EXISTS comandos_org_pendentes ON comandos (org_id, id) WHERE entregue_em IS NULL;
DROP INDEX IF EXISTS comandos_um_pendente;
CREATE UNIQUE INDEX IF NOT EXISTS comandos_org_um_pendente ON comandos (org_id, fluxo, acao) WHERE entregue_em IS NULL;
DROP INDEX IF EXISTS alertas_um_aberto;
CREATE UNIQUE INDEX IF NOT EXISTS alertas_org_um_aberto ON alertas (org_id, fluxo, tipo) WHERE resolvido_em IS NULL;

-- Sessão passa a ter usuário e organização ativa; as antigas (só com senha única) são revogadas.
ALTER TABLE sessoes ADD COLUMN IF NOT EXISTS usuario_id bigint REFERENCES usuarios(id) ON DELETE CASCADE;
ALTER TABLE sessoes ADD COLUMN IF NOT EXISTS org_id bigint REFERENCES organizacoes(id) ON DELETE CASCADE;
UPDATE sessoes SET revogada_em = now() WHERE usuario_id IS NULL AND revogada_em IS NULL;
