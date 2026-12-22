#!/usr/bin/env bash
# Publica la versión del navegador en Vercel, tal cual la compiló GitHub: baja
# la web que dejaron las comprobaciones de main (trabajo «Web para publicar» de
# ci.yml), comprueba que es la de este commit y la sube. Aquí no se compila
# nada, y la llave de Vercel no sale de este ordenador.
#
#   app/scripts/deploy-web.sh              # versión de prueba (preview)
#   app/scripts/deploy-web.sh --prod       # la dirección principal
#   app/scripts/deploy-web.sh --comprobar  # baja y revisa todo, sin subir nada
#
# Hay que estar en el último commit de main, con sus comprobaciones en verde.
#
# Si GitHub falla, o para enseñar algo que no está en main, se compila aquí, lo
# que hay en la carpeta (necesita Rust, clang y pnpm):
#
#   app/scripts/deploy-web.sh --aqui [--prod]
#
# Lo demás que se le pase va a `vercel deploy`.
set -euo pipefail
cd "$(dirname "$0")/.."

para() { echo "✗ $*" >&2; exit 1; }

# Deja en dist la web de este commit que compiló GitHub.
baja() {
  local commit arbol repo pasada estado id huella
  git fetch -q origin main
  commit="$(git rev-parse HEAD)"
  arbol="$(git rev-parse 'HEAD^{tree}')"
  [ "$commit" = "$(git rev-parse FETCH_HEAD)" ] ||
    para "esta carpeta no está en el último commit de main. Ponte en él, o usa --aqui."

  repo="$(gh repo view --json nameWithOwner -q .nameWithOwner)"
  # Solo la pasada de un cambio ya en main: lo que compile un pull request o una
  # rama, aunque se llame igual, no se publica.
  read -r pasada estado < <(gh api \
    "repos/$repo/actions/workflows/ci.yml/runs?head_sha=$commit&branch=main&event=push" \
    -q '.workflow_runs[0] // empty | "\(.id) \(.conclusion // .status)"') || true
  [ -n "${pasada:-}" ] || para "GitHub no tiene comprobaciones de este commit."
  [ "$estado" = success ] ||
    para "las comprobaciones de este commit no están en verde ($estado): https://github.com/$repo/actions/runs/$pasada"

  read -r id huella < <(gh api "repos/$repo/actions/runs/$pasada/artifacts?name=web-para-publicar" \
    -q '[.artifacts[] | select(.expired | not)] | sort_by(.created_at) | last // empty | "\(.id) \(.digest)"') || true
  [ -n "${id:-}" ] ||
    para "GitHub ya no guarda esa web. Vuelve a lanzar allí la pasada $pasada, o usa --aqui."

  gh api "repos/$repo/actions/artifacts/$id/zip" > "$trabajo/web.zip"
  [ "sha256:$(sha256sum "$trabajo/web.zip" | cut -d' ' -f1)" = "$huella" ] ||
    para "lo que se ha bajado no es lo que guardó GitHub. Prueba otra vez."
  unzip -q "$trabajo/web.zip" -d "$trabajo/web"
  [ "$(cat "$trabajo/web/origen.txt")" = "$commit $arbol" ] ||
    para "esa web no salió de este commit."
  [ -f "$trabajo/web/app/dist/index.html" ] || para "esa web está incompleta."

  rm -rf dist ../target/wasm-con-nombres
  mkdir -p ../target
  mv "$trabajo/web/app/dist" dist
  # Para traducir los errores de la consola (ver build-wasm.sh). No se publica.
  mv "$trabajo/web/target/wasm-con-nombres" ../target/
  echo "Web de GitHub: commit ${commit:0:7}, pasada $pasada"
}

aqui=false subir=true opciones=()
for opcion in "$@"; do
  case "$opcion" in
    --aqui) aqui=true ;;
    --comprobar) subir=false ;;
    *) opciones+=("$opcion") ;;
  esac
done
# El proyecto de Vercel (lo crea `npx vercel link --project friendzz` en app/).
if $subir && [ ! -f .vercel/project.json ]; then
  para "falta app/.vercel/project.json: npx vercel link --project friendzz"
fi
trabajo="$(mktemp -d)"
trap 'rm -rf "$trabajo"' EXIT

if $aqui; then
  ./scripts/build-wasm.sh
  pnpm build
  cp vercel.json dist/vercel.json
else
  baja
  # Las cabeceras, las del commit, aunque aquí haya cambios sin guardar.
  git show HEAD:app/vercel.json > dist/vercel.json
fi
./scripts/check-paths.sh dist
if ! $subir; then
  echo "Todo bien en app/dist. No se ha subido nada."
  exit 0
fi
mkdir dist/.vercel
cp .vercel/project.json dist/.vercel/
cd dist
npx --yes vercel@latest deploy --yes "${opciones[@]}"
