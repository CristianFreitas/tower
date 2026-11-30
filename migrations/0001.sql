CREATE TABLE IF NOT EXISTS fluxos (
  slug text PRIMARY KEY,
  nome text NOT NULL,
  projeto text NOT NULL DEFAULT '',
  agenda text NOT NULL DEFAULT '',
  comando text NOT NULL DEFAULT '',
  log_glob text NOT NULL DEFAULT '',
  pausado boolean NOT NULL DEFAULT false,
  notas text NOT NULL DEFAULT '',
  ultimo_batimento timestamptz,
  atualizado_em timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS execucoes (
  id bigserial PRIMARY KEY,
  chave text NOT NULL UNIQUE,
  fluxo text NOT NULL REFERENCES fluxos(slug) ON DELETE CASCADE,
  inicio timestamptz NOT NULL,
  fim timestamptz,
  status text NOT NULL CHECK (status IN ('sucesso','falha','rodando','pulada')),
  codigo_saida integer,
  log_final text NOT NULL DEFAULT '',
  arquivo text NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS execucoes_fluxo_inicio ON execucoes (fluxo, inicio DESC);
CREATE INDEX IF NOT EXISTS execucoes_inicio ON execucoes (inicio DESC);

CREATE TABLE IF NOT EXISTS comandos (
  id bigserial PRIMARY KEY,
  fluxo text NOT NULL REFERENCES fluxos(slug) ON DELETE CASCADE,
  acao text NOT NULL,
  criado_em timestamptz NOT NULL DEFAULT now(),
  entregue_em timestamptz,
  ok boolean,
  detalhe text,
  criado_por text NOT NULL DEFAULT 'painel'
);
CREATE INDEX IF NOT EXISTS comandos_pendentes ON comandos (id) WHERE entregue_em IS NULL;
CREATE UNIQUE INDEX IF NOT EXISTS comandos_um_pendente ON comandos (fluxo, acao) WHERE entregue_em IS NULL;
-- O ALTER só roda se faltar a coluna: ele pega lock exclusivo e, a cada partida a frio, travaria o ingest em curso.
DO $$
BEGIN
  IF NOT EXISTS (SELECT 1 FROM information_schema.columns
                 WHERE table_schema = current_schema() AND table_name = 'fluxos' AND column_name = 'criado_em') THEN
    ALTER TABLE fluxos ADD COLUMN criado_em timestamptz NOT NULL DEFAULT now();
  END IF;
END $$;
DO $$
BEGIN
  IF NOT EXISTS (SELECT 1 FROM information_schema.columns
                 WHERE table_schema = current_schema() AND table_name = 'fluxos' AND column_name = 'descricao') THEN
    ALTER TABLE fluxos ADD COLUMN descricao text NOT NULL DEFAULT '';
  END IF;
END $$;
