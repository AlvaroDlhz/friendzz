#!/usr/bin/env bash
# Publica la versión del navegador en Vercel: compila el nodo a wasm, la
# interfaz con Vite, y sube la carpeta resultante tal cual (Vercel no
# compila nada: no tiene Rust ni clang).
#
#   app/scripts/deploy-web.sh            # versión de prueba (preview)
#   app/scripts/deploy-web.sh --prod     # la dirección principal
set -euo pipefail
cd "$(dirname "$0")/.."

./scripts/build-wasm.sh
pnpm build
./scripts/check-paths.sh dist
cp vercel.json dist/vercel.json
# El proyecto de Vercel (lo crea `npx vercel link --project friendzz` en app/).
cp -r .vercel dist/.vercel
cd dist
npx --yes vercel@latest deploy --yes "$@"
