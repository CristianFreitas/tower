-- Seed das capturas da 0015 frente B: fluxos com os comandos reais do agent.example.toml na org `axapps`.
-- Uso: psql "$DATABASE_URL" -f scripts/seed-0015b.sql (depois de o servidor subir uma vez). Reexecutável.
BEGIN;
DELETE FROM execucoes WHERE fluxo LIKE 'f__' AND org_id=(SELECT id FROM organizacoes WHERE slug='axapps');
DELETE FROM fluxos WHERE slug LIKE 'f__' AND org_id=(SELECT id FROM organizacoes WHERE slug='axapps');
INSERT INTO fluxos (org_id, slug, nome, projeto, agenda, comando, log_glob)
SELECT (SELECT id FROM organizacoes WHERE slug='axapps'), v.slug, v.slug, v.projeto, '0 9 * * *', v.cmd, '/x/*.log' FROM (VALUES
  ('f00','axapps','/home/usuario/axapps/ops/cron/rodar.sh diario'),
  ('f01','axapps','/home/usuario/axapps/ops/cron/rodar.sh semanal'),
  ('f02','axapps','/home/usuario/axapps/ops/cron/rodar.sh social'),
  ('f03','axapps','/home/usuario/axapps/ops/cron/rodar.sh engajamento'),
  ('f04','axapps','cd /home/usuario/axapps && PATH=/home/usuario/.local/bin:/usr/local/bin:/usr/bin:/bin node scripts/atendente/motor.js >> ops/cron/logs/atendente-cron.log 2>&1'),
  ('f05','axapps','cd /home/usuario/axapps && PATH=/home/usuario/.local/bin:/usr/local/bin:/usr/bin:/bin node scripts/atendente/pesquisar.js --n 40 >> ops/cron/logs/$(date +%F)-pesquisa.log 2>&1'),
  ('f06','axapps','cd /home/usuario/axapps && flock -n /tmp/axapps-video-fila.lock sh -c ''node scripts/atendente/interessados.js >/dev/null && node scripts/video-lead/fila.js'' >> ops/cron/logs/$(date +%F)-video.log 2>&1'),
  ('f07','canal','/home/usuario/canal-animado/ops/rodar.sh diario'),
  ('f08','canal','/home/usuario/canal-animado/ops/rodar.sh semanal'),
  ('f09','canal','/home/usuario/canal-animado/ops/rodar.sh instagram'),
  ('f10','canal','/home/usuario/canal-animado/ops/rodar.sh tiktok'),
  ('f11','canal','/home/usuario/canal-animado/ops/rodar.sh carrossel'),
  ('f12','canal','/home/usuario/canal-animado/ops/rodar.sh compilado'),
  ('f13','canal','/home/usuario/canal-animado/ops/rodar.sh ig_respostas'),
  ('f14','canal','/home/usuario/canal-animado/ops/rodar.sh ig_lista')
) AS v(slug, projeto, cmd);
-- histórico de sucessos (p50/p90) para todos
INSERT INTO execucoes (org_id, chave, fluxo, inicio, fim, status, codigo_saida, log_final)
SELECT f.org_id, f.slug||'-h'||g, f.slug, now()-(g||' days')::interval-interval '2 hours', now()-(g||' days')::interval-interval '2 hours'+(20+g)*interval '1 second', 'sucesso', 0, 'ok'||E'\n'||'fim EXIT=0'
FROM fluxos f, generate_series(1,6) g WHERE f.slug LIKE 'f__' AND f.org_id=(SELECT id FROM organizacoes WHERE slug='axapps');
-- falhas de 3 fluxos do mesmo script (rodar.sh do axapps) nas últimas horas
INSERT INTO execucoes (org_id, chave, fluxo, inicio, fim, status, codigo_saida, log_final, arquivo)
SELECT f.org_id, f.slug||'-falha', f.slug, now()-interval '3 hours', now()-interval '3 hours'+interval '95 seconds', 'falha', 2,
 'iniciando'||E'\n'||'TOWER_PASSO=baixar '||to_char(now()-interval '3 hours','YYYY-MM-DD"T"HH24:MI:SS"Z"')||E'\n'||'baixando 12 itens'||E'\n'||'TOWER_PASSO=processar '||to_char(now()-interval '3 hours'+interval '12 seconds','YYYY-MM-DD"T"HH24:MI:SS"Z"')||E'\n'||'Error: conexao recusada em api.exemplo.com token=ghp_abcdefghijklmnopqrstuvwxyz0123456789'||E'\n'||'Traceback (most recent call last):'||E'\n'||'fim EXIT=2', '/x/a.log'
FROM fluxos f WHERE f.slug IN ('f00','f01','f02') AND f.org_id=(SELECT id FROM organizacoes WHERE slug='axapps');
INSERT INTO mudancas (org_id, projeto, sha, em, mensagem) SELECT id, 'axapps', 'a1b2c3d', now()-interval '5 hours', 'troca a chave do atendente' FROM organizacoes WHERE slug='axapps' ON CONFLICT DO NOTHING;
COMMIT;
