-- 0007: agentes dentro da Tower (piloto Reliability), execuções, passos e evidências. Reexecutável.
-- O piloto é determinístico (sem IA): custo e tokens ficam em zero e a tela diz isso.

ALTER TABLE fluxos ADD COLUMN IF NOT EXISTS repositorio text;

CREATE TABLE IF NOT EXISTS agentes (
  org_id bigint NOT NULL REFERENCES organizacoes(id) ON DELETE CASCADE,
  slug text NOT NULL CHECK (slug IN ('reliability','devops','operations','security','finops')),
  ligado boolean NOT NULL DEFAULT false,
  oferta text NOT NULL CHECK (oferta IN ('piloto','proximo','planejado')),
  PRIMARY KEY (org_id, slug),
  CHECK (ligado = false OR slug = 'reliability')
);

-- As 5 linhas existem para toda organização, as atuais e as futuras.
CREATE OR REPLACE FUNCTION agentes_semear(p_org bigint) RETURNS void LANGUAGE sql AS $$
  INSERT INTO agentes (org_id, slug, ligado, oferta) VALUES
    (p_org, 'reliability', false, 'piloto'), (p_org, 'devops', false, 'proximo'), (p_org, 'operations', false, 'planejado'),
    (p_org, 'security', false, 'planejado'), (p_org, 'finops', false, 'planejado')
  ON CONFLICT DO NOTHING
$$;
CREATE OR REPLACE FUNCTION agentes_semear_gatilho() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN PERFORM agentes_semear(NEW.id); RETURN NEW; END $$;
DROP TRIGGER IF EXISTS agentes_semear_org ON organizacoes;
CREATE TRIGGER agentes_semear_org AFTER INSERT ON organizacoes FOR EACH ROW EXECUTE FUNCTION agentes_semear_gatilho();
SELECT agentes_semear(id) FROM organizacoes;

CREATE TABLE IF NOT EXISTS agente_execucoes (
  id bigserial PRIMARY KEY,
  org_id bigint NOT NULL REFERENCES organizacoes(id) ON DELETE CASCADE,
  agente text NOT NULL CHECK (agente IN ('reliability','devops','operations','security','finops')),
  objetivo text NOT NULL,
  alvo_tipo text NOT NULL,
  alvo_id bigint NOT NULL,
  estado text NOT NULL DEFAULT 'executando' CHECK (estado IN ('executando','concluida','falhou','pausada')),
  passo_atual int NOT NULL DEFAULT 1,
  passos_total int NOT NULL,
  iniciada_em timestamptz NOT NULL DEFAULT now(),
  terminada_em timestamptz,
  custo_usd numeric(12,4) NOT NULL DEFAULT 0,
  tokens int NOT NULL DEFAULT 0,
  proxima_acao text,
  erro text
);
CREATE INDEX IF NOT EXISTS agente_execucoes_org ON agente_execucoes (org_id, agente, iniciada_em DESC);
-- Idempotência: uma execução por alvo (por incidente).
CREATE UNIQUE INDEX IF NOT EXISTS agente_execucoes_um_por_alvo ON agente_execucoes (org_id, agente, alvo_tipo, alvo_id);

CREATE TABLE IF NOT EXISTS agente_passos (
  execucao_id bigint NOT NULL REFERENCES agente_execucoes(id) ON DELETE CASCADE,
  ordem int NOT NULL,
  titulo text NOT NULL,
  ferramenta text,
  credencial_id bigint REFERENCES credenciais(id) ON DELETE SET NULL,
  escopo text,
  estado text NOT NULL DEFAULT 'pendente' CHECK (estado IN ('pendente','executando','ok','falhou','pulado')),
  resultado text,
  ms int,
  em timestamptz,
  PRIMARY KEY (execucao_id, ordem)
);

CREATE TABLE IF NOT EXISTS agente_evidencias (
  execucao_id bigint NOT NULL REFERENCES agente_execucoes(id) ON DELETE CASCADE,
  codigo text NOT NULL,
  descricao text NOT NULL,
  ref text,
  PRIMARY KEY (execucao_id, codigo)
);
