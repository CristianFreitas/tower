#!/usr/bin/env bash
# Publica a main no repositório público, sem tasks/ e design/ e sem caminhos da máquina local.
# Determinístico: o mesmo histórico gera os mesmos commits, então cada rodada só envia o que é novo.
set -euo pipefail
ORIGEM="$(cd "$(dirname "$0")/.." && pwd)"
DESTINO="${TOWER_REMOTO_PUBLICO:-git@github-pessoal:CristianFreitas/tower.git}"
TMP="${XDG_CACHE_HOME:-$HOME/.cache}/tower-publico"
rm -rf "$TMP"
git clone -q --no-local --single-branch --branch main "$ORIGEM" "$TMP"
printf '%s\n' "$HOME==>/home/usuario" > "$TMP.trocas"
(cd "$TMP" && uvx -q git-filter-repo --force --invert-paths --path tasks --path design --path-glob '.env*' --replace-text "$TMP.trocas" --replace-message "$TMP.trocas")
cd "$TMP"
if grep -rqE "$HOME|@gmail|@dex\.co|npg_[A-Za-z0-9]{8}" -- $(git ls-files); then echo "abortado: sobrou dado local" >&2; exit 1; fi
git push "$DESTINO" main:main "$@"
