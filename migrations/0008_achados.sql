-- 0008: achados dos agentes, mudanças de código vindas do agente local, incidente de falha e DevOps ligável.
-- Aplicada uma vez (schema_migrations); o UPDATE final liga os agentes só na org axapps, na primeira vez.

-- Reliability e DevOps podem ser ligados (a constraint antiga só aceitava o Reliability).
DO $$
DECLARE c text;
BEGIN
  FOR c IN SELECT conname FROM pg_constraint WHERE conrelid = 'agentes'::regclass AND contype = 'c' AND pg_get_constraintdef(oid) LIKE '%ligado = false%' LOOP
    EXECUTE format('ALTER TABLE agentes DROP CONSTRAINT %I', c);
  END LOOP;
END $$;
ALTER TABLE agentes ADD CONSTRAINT agentes_ligavel CHECK (ligado = false OR slug IN ('reliability','devops'));

CREATE OR REPLACE FUNCTION agentes_semear(p_org bigint) RETURNS void LANGUAGE sql AS $$
  INSERT INTO agentes (org_id, slug, ligado, oferta) VALUES
    (p_org, 'reliability', false, 'piloto'), (p_org, 'devops', false, 'piloto'), (p_org, 'operations', false, 'planejado'),
    (p_org, 'security', false, 'planejado'), (p_org, 'finops', false, 'planejado')
  ON CONFLICT DO NOTHING
$$;
UPDATE agentes SET oferta = 'piloto' WHERE slug = 'devops';

-- Incidente de falha: um aberto por fluxo e a execução que o abriu (para a recuperação comprovada).
ALTER TABLE incidentes ADD COLUMN IF NOT EXISTS execucao_id bigint;
CREATE UNIQUE INDEX IF NOT EXISTS incidentes_um_falhou_aberto ON incidentes (org_id, fluxo) WHERE tipo = 'falhou' AND estado = 'aberto';

CREATE TABLE IF NOT EXISTS agente_achados (
  id bigserial PRIMARY KEY,
  org_id bigint NOT NULL REFERENCES organizacoes(id) ON DELETE CASCADE,
  agente text NOT NULL CHECK (agente IN ('reliability','devops','operations','security','finops')),
  execucao_id bigint REFERENCES agente_execucoes(id) ON DELETE SET NULL,
  gravidade text NOT NULL CHECK (gravidade IN ('alta','media','baixa','info')),
  titulo text NOT NULL,
  detalhe text NOT NULL DEFAULT '',
  fluxo text,
  chave text NOT NULL,
  criado_em timestamptz NOT NULL DEFAULT now(),
  resolvido_em timestamptz
);
-- Achado repetido não duplica enquanto está aberto.
CREATE UNIQUE INDEX IF NOT EXISTS agente_achados_um_aberto ON agente_achados (org_id, agente, chave) WHERE resolvido_em IS NULL;
CREATE INDEX IF NOT EXISTS agente_achados_org ON agente_achados (org_id, agente, resolvido_em);

-- Commits recentes dos diretórios dos fluxos, lidos pelo agente local. Sem autor nem e-mail.
CREATE TABLE IF NOT EXISTS mudancas (
  org_id bigint NOT NULL REFERENCES organizacoes(id) ON DELETE CASCADE,
  projeto text NOT NULL,
  sha text NOT NULL,
  em timestamptz NOT NULL,
  mensagem text NOT NULL DEFAULT '',
  PRIMARY KEY (org_id, projeto, sha)
);
CREATE INDEX IF NOT EXISTS mudancas_em ON mudancas (org_id, em DESC);

UPDATE agentes SET ligado = true, oferta = 'piloto'
WHERE slug IN ('reliability','devops') AND org_id = (SELECT id FROM organizacoes WHERE slug = 'axapps');
