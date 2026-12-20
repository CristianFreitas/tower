-- Cenário de demonstração da 0011: organização `demo` (demo=true), 12 fluxos, lote 120/113 e estados da tela 1 da v3.
-- Pré-requisito: o servidor já subiu uma vez (migrações e administrador criados). Reexecutável: recria a org `demo`.
-- Uso: psql "$DATABASE_URL" -f scripts/seed-demo.sql
BEGIN;
DELETE FROM organizacoes WHERE slug = 'demo';
INSERT INTO organizacoes (slug, nome, demo) VALUES ('demo', 'Demo Logística', true);
INSERT INTO membros (org_id, usuario_id, papel)
  SELECT (SELECT id FROM organizacoes WHERE slug='demo'), id, 'dono' FROM usuarios ORDER BY usuarios.id LIMIT 1;

CREATE TEMP TABLE _d AS SELECT id AS org FROM organizacoes WHERE slug = 'demo';

INSERT INTO fluxos (org_id, slug, nome, projeto, agenda, comando, log_glob, pausado, ultimo_batimento, criado_em)
SELECT (SELECT org FROM _d), v.slug, v.slug, v.projeto, v.agenda, '', '', v.pausado, NULL, now() - interval '3 days' FROM (VALUES
  ('sync-orders','demo-logistica','*/15 * * * *',false),
  ('deploy-check','demo-portal','*/30 * * * *',false),
  ('backup-noturno','demo-infra','0 3 * * *',false),
  ('relatorio-semanal','demo-fiscal','*/30 * * * *',false),
  ('nfe-import','demo-fiscal','*/20 * * * *',false),
  ('whatsapp-avisos','demo-atendimento','*/20 * * * *',false),
  ('render-frames','demo-estudio','0 * * * *',false),
  ('sync-estoque','demo-logistica','*/15 * * * *',false),
  ('cobranca-lote','demo-financeiro','0 * * * *',false),
  ('limpeza-temporarios','demo-infra','0 4 * * *',true),
  ('conciliacao-bancaria','demo-financeiro','0 6 * * *',false)
) AS v(slug,projeto,agenda,pausado);

-- histórico curto (sucesso, 5 min) para dar um p90 normal a todos
INSERT INTO execucoes (org_id, chave, fluxo, inicio, fim, status, codigo_saida)
SELECT (SELECT org FROM _d), f.slug || '-h' || g, f.slug, now() - (g * interval '1 hour') - interval '1 day', now() - (g * interval '1 hour') - interval '1 day' + interval '5 minutes', 'sucesso', 0
FROM fluxos f, generate_series(1,8) g WHERE f.org_id = (SELECT org FROM _d) AND f.slug <> 'conciliacao-bancaria';

-- última execução de cada um (as mais recentes ficam por último)
INSERT INTO execucoes (org_id, chave, fluxo, inicio, fim, status, codigo_saida) SELECT (SELECT org FROM _d), v.slug||'-u', v.slug, now() - v.ini, CASE WHEN v.st='rodando' THEN NULL ELSE now() - v.ini + interval '4 minutes' END, v.st, CASE WHEN v.st='falha' THEN 1 WHEN v.st='sucesso' THEN 0 END FROM (VALUES
  ('sync-orders', interval '4 minutes','sucesso'),
  ('deploy-check', interval '22 minutes','falha'),
  ('backup-noturno', interval '6 hours 14 minutes','falha'),
  ('relatorio-semanal', interval '3 hours','sucesso'),
  ('nfe-import', interval '2 minutes','rodando'),
  ('whatsapp-avisos', interval '47 minutes','rodando'),
  ('render-frames', interval '12 minutes','rodando'),
  ('sync-estoque', interval '6 minutes','sucesso'),
  ('cobranca-lote', interval '20 minutes','sucesso'),
  ('limpeza-temporarios', interval '19 hours','sucesso')
) AS v(slug,ini,st);
-- as execuções de histórico não podem ser mais novas que a última
DELETE FROM execucoes WHERE org_id=(SELECT org FROM _d) AND chave LIKE '%-h%' AND inicio > now() - interval '1 minute';
UPDATE execucoes SET fim = inicio + interval '25 minutes' WHERE org_id=(SELECT org FROM _d) AND fluxo='render-frames' AND status='sucesso';
UPDATE execucoes SET log_final = E'inicio\nERROR: timeout ao falar com o servidor\n== EXIT=1' WHERE org_id=(SELECT org FROM _d) AND status='falha';

-- lote 120 esperados, 113 confirmados, janela fechou há 4 min
INSERT INTO lotes (org_id, fluxo, lote, esperado, aberto_em, janela_ate)
  VALUES ((SELECT org FROM _d), 'sync-orders', 'L100', 120, now() - interval '1 hour', now() - interval '4 minutes');
INSERT INTO lote_itens (org_id, fluxo, lote, id_hash)
  SELECT (SELECT org FROM _d), 'sync-orders', 'L100', md5('i'||g)||md5('j'||g) FROM generate_series(1,120) g;
INSERT INTO lote_confirmacoes (org_id, fluxo, lote, id_hash)
  SELECT (SELECT org FROM _d), 'sync-orders', 'L100', md5('i'||g)||md5('j'||g) FROM generate_series(1,113) g;
INSERT INTO incidentes (org_id, fluxo, lote, tipo, estado, esperado, confirmado, aberto_em)
  VALUES ((SELECT org FROM _d), 'sync-orders', 'L100', 'resultado_parcial', 'aberto', 120, 113, now() - interval '4 minutes');
INSERT INTO incidentes (org_id, fluxo, tipo, estado, aberto_em) VALUES ((SELECT org FROM _d), 'backup-noturno', 'falhou', 'aberto', now() - interval '6 hours');
INSERT INTO incidentes (org_id, fluxo, tipo, estado, aberto_em, recuperado_em)
  VALUES ((SELECT org FROM _d), 'cobranca-lote', 'atrasado', 'recuperado', now() - interval '2 days', now() - interval '2 days' + interval '35 minutes');
-- Credenciais de demonstração (segredo fictício, nunca decifrado): ok, falhando, vencida, sem uso e dado velho.
INSERT INTO credenciais (org_id, nome, tipo, escopos, agentes, segredo, nonce, final4, ultimo_uso, expira_em, ultimo_erro, ultimo_erro_em)
SELECT (SELECT org FROM _d), v.nome, v.tipo, v.escopos, ARRAY['reliability'], '\x00'::bytea, '\x00'::bytea, v.f4, v.uso, v.exp, v.erro, v.erro_em FROM (VALUES
  ('github-leitura','github',ARRAY['repo:demo/portal','leitura'],'a1b2', now() - interval '3 minutes', NULL::timestamptz, NULL::text, NULL::timestamptz),
  ('github-deploys','github',ARRAY['repo:demo/infra','leitura'],'c3d4', now() - interval '1 hour', NULL, 'HTTP 401 do GitHub', now() - interval '1 hour'),
  ('webhook-antigo','http',ARRAY['post'],'e5f6', now() - interval '20 days', now() - interval '2 days', NULL, NULL),
  ('banco-relatorios','postgres',ARRAY['select'],'g7h8', NULL, NULL, NULL, NULL),
  ('api-fiscal','http',ARRAY['get'],'i9j0', now() - interval '12 days', now() + interval '6 days', NULL, NULL)
) AS v(nome,tipo,escopos,f4,uso,exp,erro,erro_em);
COMMIT;
