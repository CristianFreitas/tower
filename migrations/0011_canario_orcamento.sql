-- 0011: canário de resultado (padrão que um sucesso precisa mostrar no log) e orçamento por fluxo (US$ e minutos por mês).
-- Reexecutável. O incidente `canario` é "sucesso sem o resultado esperado": um aberto por fluxo.

ALTER TABLE fluxos ADD COLUMN IF NOT EXISTS canario text;
ALTER TABLE fluxos ADD COLUMN IF NOT EXISTS orcamento_usd_mes numeric(12,2);
ALTER TABLE fluxos ADD COLUMN IF NOT EXISTS orcamento_min_mes int;

-- Novo tipo de incidente: troca a constraint de tipo (nome automático) por uma que aceita `canario`.
DO $$
DECLARE c text;
BEGIN
  FOR c IN SELECT conname FROM pg_constraint WHERE conrelid = 'incidentes'::regclass AND contype = 'c' AND pg_get_constraintdef(oid) LIKE '%resultado_parcial%' LOOP
    EXECUTE format('ALTER TABLE incidentes DROP CONSTRAINT %I', c);
  END LOOP;
END $$;
ALTER TABLE incidentes DROP CONSTRAINT IF EXISTS incidentes_tipo_valido;
ALTER TABLE incidentes ADD CONSTRAINT incidentes_tipo_valido CHECK (tipo IN ('resultado_parcial','atrasado','falhou','canario'));
CREATE UNIQUE INDEX IF NOT EXISTS incidentes_um_canario_aberto ON incidentes (org_id, fluxo) WHERE tipo = 'canario' AND estado = 'aberto';
