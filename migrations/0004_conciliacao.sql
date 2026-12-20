-- 0004: conciliação de lotes (esperado x confirmado), incidentes e alerta por e-mail.
-- A Tower guarda só sha256(fluxo + ":" + id) em hex, nunca o ID cru. Reexecutável.

ALTER TABLE organizacoes ADD COLUMN IF NOT EXISTS alerta_email text;

CREATE TABLE IF NOT EXISTS lotes (
  org_id bigint NOT NULL REFERENCES organizacoes(id) ON DELETE CASCADE,
  fluxo text NOT NULL,
  lote text NOT NULL,
  esperado int NOT NULL CHECK (esperado >= 0),
  aberto_em timestamptz NOT NULL DEFAULT now(),
  janela_ate timestamptz NOT NULL,
  fechado_em timestamptz,
  PRIMARY KEY (org_id, fluxo, lote)
);
CREATE INDEX IF NOT EXISTS lotes_org_abertos ON lotes (org_id, janela_ate) WHERE fechado_em IS NULL;

CREATE TABLE IF NOT EXISTS lote_itens (
  org_id bigint NOT NULL,
  fluxo text NOT NULL,
  lote text NOT NULL,
  id_hash text NOT NULL CHECK (id_hash ~ '^[0-9a-f]{64}$'),
  PRIMARY KEY (org_id, fluxo, lote, id_hash),
  FOREIGN KEY (org_id, fluxo, lote) REFERENCES lotes (org_id, fluxo, lote) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS lote_confirmacoes (
  org_id bigint NOT NULL,
  fluxo text NOT NULL,
  lote text NOT NULL,
  id_hash text NOT NULL,
  em timestamptz NOT NULL DEFAULT now(),
  PRIMARY KEY (org_id, fluxo, lote, id_hash),
  FOREIGN KEY (org_id, fluxo, lote, id_hash) REFERENCES lote_itens (org_id, fluxo, lote, id_hash) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS lote_confirmacoes_em ON lote_confirmacoes (org_id, fluxo, lote, em);

CREATE TABLE IF NOT EXISTS incidentes (
  id bigserial PRIMARY KEY,
  org_id bigint NOT NULL REFERENCES organizacoes(id) ON DELETE CASCADE,
  fluxo text NOT NULL,
  lote text,
  tipo text NOT NULL CHECK (tipo IN ('resultado_parcial','atrasado','falhou')),
  estado text NOT NULL DEFAULT 'aberto' CHECK (estado IN ('aberto','recuperado','encerrado_manual')),
  esperado int NOT NULL DEFAULT 0,
  confirmado int NOT NULL DEFAULT 0,
  aberto_em timestamptz NOT NULL DEFAULT now(),
  recuperado_em timestamptz,
  encerrado_por bigint REFERENCES usuarios(id) ON DELETE SET NULL,
  encerrado_em timestamptz,
  nota text,
  notificado_em timestamptz,
  recuperacao_notificada_em timestamptz
);
CREATE INDEX IF NOT EXISTS incidentes_org_estado ON incidentes (org_id, estado, id DESC);
-- Um incidente por lote (nunca reabre) e um incidente de atraso aberto por fluxo.
CREATE UNIQUE INDEX IF NOT EXISTS incidentes_um_por_lote ON incidentes (org_id, fluxo, lote) WHERE lote IS NOT NULL;
CREATE UNIQUE INDEX IF NOT EXISTS incidentes_um_atrasado_aberto ON incidentes (org_id, fluxo) WHERE tipo = 'atrasado' AND estado = 'aberto';

-- Os alertas de atraso da 0005 viram incidentes 'atrasado'. A tabela alertas fica (sem uso novo).
-- Já nascem como notificados: ninguém recebe e-mail retroativo do que já existia.
INSERT INTO incidentes (org_id, fluxo, tipo, estado, aberto_em, recuperado_em, notificado_em, recuperacao_notificada_em)
SELECT a.org_id, a.fluxo, a.tipo, CASE WHEN a.resolvido_em IS NULL THEN 'aberto' ELSE 'recuperado' END,
       a.aberto_em, a.resolvido_em, a.aberto_em, a.resolvido_em
FROM alertas a
WHERE a.tipo = 'atrasado'
  AND NOT EXISTS (SELECT 1 FROM incidentes i WHERE i.org_id = a.org_id AND i.fluxo = a.fluxo AND i.tipo = 'atrasado' AND i.aberto_em = a.aberto_em);
