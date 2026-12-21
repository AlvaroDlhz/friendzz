#!/usr/bin/env bash
# Pasa la tanda completa de pruebas del nodo en GitHub, repartida en varias
# máquinas, en vez de en este ordenador.
#
#   app/scripts/prueba-en-github.sh [rama-local]   (por defecto, la actual)
#
# Sube la rama como prueba/<nombre>, espera al resultado, dice en una línea si
# salió bien y borra la rama de GitHub al acabar. Solo sube lo que ya está en
# commits: lo que no hayas guardado con commit no se prueba.
set -euo pipefail

rama="${1:-$(git rev-parse --abbrev-ref HEAD)}"
case "$rama" in
  HEAD) echo "Estás fuera de una rama: di cuál quieres probar." >&2; exit 2 ;;
  prueba/*) echo "Elige otra rama: «$rama» no se sube como prueba." >&2; exit 2 ;;
esac
commit="$(git rev-parse --verify "$rama^{commit}")"
remota="prueba/${rama//\//-}"
repo="$(gh repo view --json nameWithOwner -q .nameWithOwner)"
# El nombre que tiene en .github/workflows/pruebas-completas.yml.
nombre="Pruebas completas"

if [ -n "$(git status --porcelain --untracked-files=no)" ]; then
  echo "Aviso: hay cambios sin commit; se prueba solo lo guardado en «$rama»." >&2
fi

borra() { git push -q origin --delete "$remota" 2>/dev/null || true; }
trap borra EXIT

inicio=$(date +%s)
# Sustituye una prueba/<nombre> anterior, si la hay; main nunca se toca.
git push -q --force origin "$commit:refs/heads/$remota"
echo "Subida $remota ($(git rev-parse --short "$commit")). Esperando a GitHub…"

# Busca la pasada de este commit; tarda unos segundos en aparecer.
id=""
for _ in $(seq 1 30); do
  id="$(gh run list -R "$repo" --branch "$remota" --commit "$commit" \
        --json databaseId,workflowName \
        -q "[.[] | select(.workflowName == \"$nombre\")][0].databaseId // empty" \
        2>/dev/null || true)"
  [ -n "$id" ] && break
  sleep 4
done
if [ -z "$id" ]; then
  echo "✗ GitHub no empezó la pasada. Mira https://github.com/$repo/actions" >&2
  exit 1
fi
echo "https://github.com/$repo/actions/runs/$id"

gh run watch -R "$repo" "$id" --interval 20 > /dev/null || true
minutos=$(( ($(date +%s) - inicio + 30) / 60 ))
estado="$(gh run view -R "$repo" "$id" --json conclusion -q .conclusion)"
if [ "$estado" = success ]; then
  echo "✓ Todo bien en $minutos min."
else
  fallos="$(gh run view -R "$repo" "$id" --json jobs \
    -q '[.jobs[] | select(.conclusion != "success" and .conclusion != "skipped") | .name] | join(", ")')"
  echo "✗ Falló ($estado) en $minutos min: ${fallos:-sin detalle}. Detalle: gh run view $id --log-failed -R $repo" >&2
  exit 1
fi
