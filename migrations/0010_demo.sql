-- 0010: esquema do modo demonstração. Sem dados: a organização `demo` é semeada por demo::semear (TOWER_DEMO=1), nunca por migração.
-- `organizacoes.demo` já existe desde a 0006; aqui só a marca de quando a semente rodou. Reexecutável.
ALTER TABLE organizacoes ADD COLUMN IF NOT EXISTS demo_semeada_em timestamptz;
