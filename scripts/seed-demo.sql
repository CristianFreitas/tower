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
-- as 113 confirmações chegaram dentro da janela (antes de fechar); os 7 faltantes não chegaram
INSERT INTO lote_confirmacoes (org_id, fluxo, lote, id_hash, em)
  SELECT (SELECT org FROM _d), 'sync-orders', 'L100', md5('i'||g)||md5('j'||g), now() - interval '35 minutes' + g * interval '10 seconds' FROM generate_series(1,113) g;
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

-- Agentes (0010): Reliability ligado, repositório do fluxo e três execuções para o painel (executando no passo 5, concluída, com falha).
UPDATE agentes SET ligado = true WHERE org_id = (SELECT org FROM _d) AND slug = 'reliability';
UPDATE fluxos SET repositorio = 'demo/portal' WHERE org_id = (SELECT org FROM _d) AND slug = 'sync-orders';
-- incidentes passados (recuperado e encerrado) para as execuções concluída e com falha
INSERT INTO lotes (org_id, fluxo, lote, esperado, aberto_em, janela_ate, fechado_em) VALUES
  ((SELECT org FROM _d), 'cobranca-lote', 'L77', 40, now() - interval '3 hours', now() - interval '170 minutes', now() - interval '2 hours'),
  ((SELECT org FROM _d), 'sync-estoque', 'L55', 60, now() - interval '5 hours', now() - interval '290 minutes', now() - interval '4 hours');
INSERT INTO incidentes (org_id, fluxo, lote, tipo, estado, esperado, confirmado, aberto_em, recuperado_em, encerrado_em, nota, notificado_em, recuperacao_notificada_em) VALUES
  ((SELECT org FROM _d), 'cobranca-lote', 'L77', 'resultado_parcial', 'recuperado', 40, 40, now() - interval '170 minutes', now() - interval '2 hours', NULL, NULL, now(), now()),
  ((SELECT org FROM _d), 'sync-estoque', 'L55', 'resultado_parcial', 'encerrado_manual', 60, 52, now() - interval '290 minutes', NULL, now() - interval '4 hours', 'Conferido à mão', now(), NULL);
CREATE TEMP TABLE _e (k text, id bigint);
INSERT INTO agente_execucoes (org_id, agente, objetivo, alvo_tipo, alvo_id, estado, passo_atual, passos_total, iniciada_em, terminada_em, proxima_acao, erro)
SELECT (SELECT org FROM _d), 'reliability', v.obj, 'incidente', i.id, v.est, v.passo, 7, now() - v.ini, v.fim, v.prox, v.erro
FROM (VALUES
  ('exec', 'sync-orders', 'L100', 'Conferir se os 120 itens do lote L100 de sync-orders foram confirmados e reunir evidências do incidente.', 'executando', 5, interval '72 seconds', NULL::timestamptz,
   'Terminar a leitura dos deploys. Depois, escrever a análise com fatos, hipóteses e incertezas e pedir a sua revisão. Não executa nada fora da leitura.', NULL::text),
  ('ok', 'cobranca-lote', 'L77', 'Conferir se os 40 itens do lote L77 de cobranca-lote foram confirmados e reunir evidências do incidente.', 'concluida', 7, interval '175 minutes', now() - interval '174 minutes',
   'Revisar a análise e decidir. Aprovar só registra a decisão; o agente não executa nada.', NULL),
  ('falha', 'sync-estoque', 'L55', 'Conferir se os 60 itens do lote L55 de sync-estoque foram confirmados e reunir evidências do incidente.', 'falhou', 5, interval '295 minutes', now() - interval '294 minutes',
   'Girar ou revisar a credencial da conexão e tentar de novo. Nada foi alterado.', 'passo 5 de 7: github respondeu 401')
) AS v(k, fluxo, lote, obj, est, passo, ini, fim, prox, erro)
JOIN incidentes i ON i.org_id = (SELECT org FROM _d) AND i.fluxo = v.fluxo AND i.lote = v.lote;
INSERT INTO agente_passos (execucao_id, ordem, titulo, ferramenta, credencial_id, escopo, estado, resultado, ms, em)
SELECT x.id, p.ordem, p.titulo, p.ferramenta,
  CASE WHEN p.ordem = 5 AND x.estado <> 'executando' OR p.ordem = 5 THEN (SELECT id FROM credenciais WHERE org_id = x.org_id AND nome = CASE WHEN x.estado = 'falhou' THEN 'github-deploys' ELSE 'github-leitura' END) END,
  p.escopo,
  CASE WHEN x.estado = 'concluida' THEN 'ok'
       WHEN x.estado = 'executando' THEN CASE WHEN p.ordem < 5 THEN 'ok' WHEN p.ordem = 5 THEN 'executando' ELSE 'pendente' END
       ELSE CASE WHEN p.ordem < 5 THEN 'ok' WHEN p.ordem = 5 THEN 'falhou' ELSE 'pendente' END END,
  CASE WHEN x.estado = 'executando' AND p.ordem >= 5 THEN NULL
       WHEN x.estado = 'falhou' AND p.ordem > 5 THEN NULL
       WHEN x.estado = 'falhou' AND p.ordem = 5 THEN 'github respondeu 401'
       ELSE p.res END,
  CASE WHEN (x.estado = 'executando' AND p.ordem >= 5) OR (x.estado = 'falhou' AND p.ordem > 5) THEN NULL ELSE p.ms END,
  x.iniciada_em
FROM agente_execucoes x
JOIN (VALUES
  (1,'Ler o contrato do fluxo','tower.ler_contrato','leitura','contrato lido, agenda e repositório conferidos',200),
  (2,'Ler os eventos do lote','tower.ler_eventos','leitura','itens esperados lidos',400),
  (3,'Contar confirmações','tower.contar_confirmacoes','leitura','confirmações contadas',300),
  (4,'Comparar os conjuntos e listar faltantes','calculo.local','leitura, sem IA','ausentes listados',50),
  (5,'Listar deploys na janela no GitHub','github.listar_deploys','leitura de deployments','1 deploy na janela',600),
  (6,'Escrever a análise','analise.local','leitura, sem IA','Fatos, hipóteses e incertezas escritos',20),
  (7,'Pedir revisão humana','tower.pedir_revisao','só registra','revisão humana pedida; nada foi executado',10)
) AS p(ordem, titulo, ferramenta, escopo, res, ms) ON true
WHERE x.org_id = (SELECT org FROM _d) AND x.agente = 'reliability';
UPDATE agente_passos SET resultado = '7 ausentes' , ms = 50 WHERE ordem = 4 AND execucao_id IN (SELECT id FROM agente_execucoes WHERE objetivo LIKE '%L100%');
UPDATE agente_passos SET resultado = '113 confirmados (113 dentro da janela)' WHERE ordem = 3 AND execucao_id IN (SELECT id FROM agente_execucoes WHERE objetivo LIKE '%L100%');
UPDATE agente_passos SET resultado = '120 IDs esperados no lote L100' WHERE ordem = 2 AND execucao_id IN (SELECT id FROM agente_execucoes WHERE objetivo LIKE '%L100%');
UPDATE agente_passos SET resultado = 'Fatos: o lote L77 de cobranca-lote esperava 40 itens e todos foram confirmados.
Hipóteses (baixa confiança): nenhum deploy na janela.
Incertezas: a Tower só vê hashes.' WHERE ordem = 6 AND execucao_id IN (SELECT id FROM agente_execucoes WHERE objetivo LIKE '%L77%');
INSERT INTO agente_evidencias (execucao_id, codigo, descricao, ref)
SELECT x.id, e.c, e.d, e.r FROM agente_execucoes x JOIN (VALUES
  ('E1','lote · itens esperados','lote'), ('E2','confirmações contadas','confirmacoes'), ('E3','itens sem confirmação (hashes curtos)','incidente')
) AS e(c, d, r) ON true WHERE x.org_id = (SELECT org FROM _d) AND (x.estado = 'executando' OR x.estado = 'concluida') AND (e.c <> 'E3' OR x.estado = 'executando');
-- 0012: DevOps ligado e commits recentes (sem autor nem e-mail) dos projetos; os agentes rodam de verdade na rota /api/tarefas/verificar.
UPDATE agentes SET ligado = true WHERE org_id = (SELECT org FROM _d) AND slug = 'devops';
INSERT INTO mudancas (org_id, projeto, sha, em, mensagem) VALUES
  ((SELECT org FROM _d), 'demo-infra', 'a1b2c3d', now() - interval '9 hours', 'troca o destino do backup noturno'),
  ((SELECT org FROM _d), 'demo-infra', 'b2c3d4e', now() - interval '30 hours', 'ajusta a retencao dos temporarios'),
  ((SELECT org FROM _d), 'demo-portal', 'c3d4e5f', now() - interval '2 hours', 'atualiza o cliente http do deploy-check'),
  ((SELECT org FROM _d), 'demo-logistica', 'd4e5f60', now() - interval '5 hours', 'corrige o filtro de pedidos');
-- 0013: Operations, Security e FinOps ligados, com dado para cada regra (rodam de verdade na rota /api/tarefas/verificar).
UPDATE agentes SET ligado = true WHERE org_id = (SELECT org FROM _d) AND slug IN ('operations','security','finops');
INSERT INTO tokens (org_id, nome, hash, escopos, criado_em, ultimo_uso, expira_em) VALUES
  ((SELECT org FROM _d), 'coletor-antigo', 'demo-seed-hash-1', '{ingest}', now() - interval '90 days', now() - interval '45 days', NULL),
  ((SELECT org FROM _d), 'painel-comandos', 'demo-seed-hash-2', '{comandos}', now() - interval '60 days', NULL, now() + interval '200 days'),
  ((SELECT org FROM _d), 'coletor-atual', 'demo-seed-hash-3', '{ingest}', now() - interval '10 days', now() - interval '1 hour', now() + interval '80 days');
INSERT INTO credenciais (org_id, nome, tipo, escopos, agentes, segredo, nonce, final4, ultimo_uso)
  VALUES ((SELECT org FROM _d), 'whatsapp-loja', 'whatsapp_web', ARRAY['envio'], ARRAY['reliability','devops','finops'], '\x00'::bytea, '\x00'::bytea, 'k1l2', now() - interval '2 hours');
INSERT INTO login_tentativas (ip, em, usuario_id)
  SELECT '203.0.113.45', now() - g * interval '3 minutes', (SELECT usuario_id FROM membros WHERE org_id = (SELECT org FROM _d) ORDER BY usuario_id LIMIT 1) FROM generate_series(1, 8) g;
INSERT INTO chamadas_ferramenta (org_id, agente, ferramenta, ok, em)
  SELECT (SELECT org FROM _d), 'reliability', 'github.listar_deploys', false, now() - g * interval '20 minutes' FROM generate_series(1, 4) g;
INSERT INTO incidentes (org_id, fluxo, tipo, estado, aberto_em, recuperado_em, notificado_em, recuperacao_notificada_em) VALUES
  ((SELECT org FROM _d), 'whatsapp-avisos', 'atrasado', 'recuperado', now() - interval '1 day', now() - interval '1 day' + interval '40 minutes', now(), now()),
  ((SELECT org FROM _d), 'whatsapp-avisos', 'atrasado', 'recuperado', now() - interval '3 days', now() - interval '3 days' + interval '50 minutes', now(), now());
-- nfe-import ficou mais lento (2 min nos 30 dias anteriores, 5 min na última semana) e o whatsapp-avisos informa custo de IA
INSERT INTO execucoes (org_id, chave, fluxo, inicio, fim, status, codigo_saida)
  SELECT (SELECT org FROM _d), 'nfe-import-v' || g, 'nfe-import', now() - (12 + g) * interval '1 day', now() - (12 + g) * interval '1 day' + interval '2 minutes', 'sucesso', 0 FROM generate_series(1, 4) g;
UPDATE execucoes SET custo_usd = 0.35, tokens = 12000 WHERE org_id = (SELECT org FROM _d) AND fluxo = 'whatsapp-avisos' AND chave LIKE '%-h%';
COMMIT;
