-- 0009: Operations, Security e FinOps como agentes ligáveis (piloto), custo de IA informado pelos fluxos,
-- último login dos usuários, falha de login ligada ao usuário e registro dos ciclos de verificação.
-- Aplicada uma vez (schema_migrations); o UPDATE de ligar vale só na org axapps, na primeira vez.

ALTER TABLE agentes DROP CONSTRAINT IF EXISTS agentes_ligavel;
ALTER TABLE agentes ADD CONSTRAINT agentes_ligavel CHECK (ligado = false OR slug IN ('reliability','devops','operations','security','finops'));

CREATE OR REPLACE FUNCTION agentes_semear(p_org bigint) RETURNS void LANGUAGE sql AS $$
  INSERT INTO agentes (org_id, slug, ligado, oferta) VALUES
    (p_org, 'reliability', false, 'piloto'), (p_org, 'devops', false, 'piloto'), (p_org, 'operations', false, 'piloto'),
    (p_org, 'security', false, 'piloto'), (p_org, 'finops', false, 'piloto')
  ON CONFLICT DO NOTHING
$$;
UPDATE agentes SET oferta = 'piloto' WHERE slug IN ('operations','security','finops');

-- Custo de IA que o fluxo informa (opcional): o agente local lê TOWER_CUSTO_USD e TOWER_TOKENS do log.
ALTER TABLE execucoes ADD COLUMN IF NOT EXISTS custo_usd numeric(12,4);
ALTER TABLE execucoes ADD COLUMN IF NOT EXISTS tokens bigint;

-- Security: último login (sessões vencidas somem em 1 dia) e falha de login atribuída ao usuário que existe.
ALTER TABLE usuarios ADD COLUMN IF NOT EXISTS ultimo_login timestamptz;
UPDATE usuarios u SET ultimo_login = (SELECT max(s.criada_em) FROM sessoes s WHERE s.usuario_id = u.id) WHERE ultimo_login IS NULL;
ALTER TABLE login_tentativas ADD COLUMN IF NOT EXISTS usuario_id bigint REFERENCES usuarios(id) ON DELETE CASCADE;

-- FinOps: um registro por ciclo da rota de verificação (proxy do uso do banco).
CREATE TABLE IF NOT EXISTS ciclos_verificacao (
  em timestamptz PRIMARY KEY DEFAULT now()
);

UPDATE agentes SET ligado = true, oferta = 'piloto'
WHERE slug IN ('operations','security','finops') AND org_id = (SELECT id FROM organizacoes WHERE slug = 'axapps');
