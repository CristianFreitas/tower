-- 0006: marca organizações de demonstração (selo "DADOS FICTÍCIOS" no painel). Reexecutável.
ALTER TABLE organizacoes ADD COLUMN IF NOT EXISTS demo boolean NOT NULL DEFAULT false;
