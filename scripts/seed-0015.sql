-- Cenário da 0015 (canário e orçamento) sobre a org `demo`; rode depois de seed-demo.sql.
BEGIN;
CREATE TEMP TABLE _d AS SELECT id AS org FROM organizacoes WHERE slug = 'demo';
UPDATE agentes SET ligado = true WHERE org_id = (SELECT org FROM _d) AND slug IN ('reliability','finops');
-- canário: cobranca-lote tem sucesso sem o resultado; sync-estoque tem canário e está em dia
UPDATE fluxos SET canario = 'cobrancas enviadas: [1-9][0-9]*' WHERE org_id = (SELECT org FROM _d) AND slug IN ('cobranca-lote','sync-estoque');
UPDATE execucoes SET log_final = E'conectou no banco\ncobrancas enviadas: 0\n== EXIT=0' WHERE org_id = (SELECT org FROM _d) AND fluxo = 'cobranca-lote' AND chave = 'cobranca-lote-u';
UPDATE execucoes SET log_final = E'lote lido\ncobrancas enviadas: 87\n== EXIT=0' WHERE org_id = (SELECT org FROM _d) AND fluxo = 'cobranca-lote' AND chave LIKE '%-h%';
UPDATE execucoes SET log_final = E'cobrancas enviadas: 12\n== EXIT=0' WHERE org_id = (SELECT org FROM _d) AND fluxo = 'sync-estoque';
-- custo de IA informado no mês (alguns dias de histórico)
INSERT INTO execucoes (org_id, chave, fluxo, inicio, fim, status, codigo_saida, custo_usd, tokens, log_final)
SELECT (SELECT org FROM _d), v.slug || '-c' || g, v.slug, date_trunc('month', now()) + interval '1 hour' + g * interval '6 hours', date_trunc('month', now()) + interval '1 hour' + g * interval '6 hours' + v.dur, 'sucesso', 0, v.usd, 1000 * g, 'ok'
FROM (VALUES ('render-frames', 4.20, interval '25 minutes'), ('whatsapp-avisos', 0.35, interval '3 minutes'), ('nfe-import', 1.10, interval '8 minutes'), ('sync-orders', 0.05, interval '2 minutes')) AS v(slug, usd, dur), generate_series(1,6) g
WHERE date_trunc('month', now()) + interval '1 hour' + g * interval '6 hours' < now() - interval '1 hour';
-- orçamentos: estourado, perto do limite, folgado, só tempo
UPDATE fluxos SET orcamento_usd_mes = 15, orcamento_min_mes = 120 WHERE org_id = (SELECT org FROM _d) AND slug = 'render-frames';
UPDATE fluxos SET orcamento_usd_mes = 4 WHERE org_id = (SELECT org FROM _d) AND slug = 'nfe-import';
UPDATE fluxos SET orcamento_usd_mes = 100, orcamento_min_mes = 5000 WHERE org_id = (SELECT org FROM _d) AND slug = 'whatsapp-avisos';
UPDATE fluxos SET orcamento_min_mes = 600 WHERE org_id = (SELECT org FROM _d) AND slug = 'sync-orders';
COMMIT;
