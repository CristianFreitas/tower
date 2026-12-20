-- Chave de execução única por fluxo: um fluxo nunca sobrescreve a execução de outro.
CREATE UNIQUE INDEX IF NOT EXISTS execucoes_fluxo_chave ON execucoes (fluxo, chave);
ALTER TABLE execucoes DROP CONSTRAINT IF EXISTS execucoes_chave_key;

-- Sessão revogável: o cookie carrega só o id opaco.
CREATE TABLE IF NOT EXISTS sessoes (
  id text PRIMARY KEY,
  criada_em timestamptz NOT NULL DEFAULT now(),
  expira_em timestamptz NOT NULL,
  revogada_em timestamptz
);
CREATE INDEX IF NOT EXISTS sessoes_expira ON sessoes (expira_em);

-- Tentativas de login que falharam, por IP.
CREATE TABLE IF NOT EXISTS login_tentativas (
  id bigserial PRIMARY KEY,
  ip text NOT NULL,
  em timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS login_tentativas_ip_em ON login_tentativas (ip, em DESC);

-- Comando vence: o agente não recebe pedido velho.
ALTER TABLE comandos ADD COLUMN IF NOT EXISTS expira_em timestamptz NOT NULL DEFAULT now() + interval '1 hour';

-- Alertas da verificação agendada; no máximo um aberto por (fluxo, tipo).
CREATE TABLE IF NOT EXISTS alertas (
  id bigserial PRIMARY KEY,
  fluxo text NOT NULL REFERENCES fluxos(slug) ON DELETE CASCADE,
  tipo text NOT NULL,
  aberto_em timestamptz NOT NULL DEFAULT now(),
  resolvido_em timestamptz
);
CREATE UNIQUE INDEX IF NOT EXISTS alertas_um_aberto ON alertas (fluxo, tipo) WHERE resolvido_em IS NULL;
