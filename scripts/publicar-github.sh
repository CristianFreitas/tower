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
# Autor público: endereço anônimo do GitHub, nunca o e-mail de trabalho.
AUTOR="${TOWER_AUTOR_PUBLICO:-CristianFreitas <CristianFreitas@users.noreply.github.com>}"
git -C "$ORIGEM" log --format='%an <%ae>%n%cn <%ce>' | sort -u | sed "s|^|$AUTOR |" > "$TMP.mailmap"
(cd "$TMP" && uvx -q git-filter-repo --force --invert-paths --path tasks --path design --path-glob '.env*' --replace-text "$TMP.trocas" --replace-message "$TMP.trocas" --mailmap "$TMP.mailmap")
cd "$TMP"
PADRAO="$HOME|@gmail|@dex[.]co|npg_[A-Za-z0-9]{8}"
if git ls-files | grep -v '^scripts/publicar-github.sh$' | xargs grep -lE "$PADRAO" 2>/dev/null | grep -q .; then echo "abortado: sobrou dado local" >&2; exit 1; fi
if git log --format='%an <%ae> %cn <%ce>' | grep -qE "$PADRAO"; then echo "abortado: autor com e-mail local" >&2; exit 1; fi
git push "$DESTINO" main:main "$@"
