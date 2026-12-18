#!/usr/bin/env bash
# Compila el nodo para el navegador y deja los archivos que carga la
# interfaz en app/src/lib/web/pkg. Necesita clang (para SQLite y ring).
#
#   app/scripts/build-wasm.sh           # optimizado
#   app/scripts/build-wasm.sh --dev     # más rápido de compilar
set -euo pipefail
cd "$(dirname "$0")/../.."

profile=release
flags=(--release)
if [[ "${1:-}" == "--dev" ]]; then
  profile=debug
  flags=()
fi

# getrandom necesita saber que en wasm la aleatoriedad sale del navegador.
export RUSTFLAGS="${RUSTFLAGS:-} --cfg getrandom_backend=\"wasm_js\""
export CC_wasm32_unknown_unknown="${CC_wasm32_unknown_unknown:-clang}"
export AR_wasm32_unknown_unknown="${AR_wasm32_unknown_unknown:-llvm-ar}"

cargo build -p friendzz-web --target wasm32-unknown-unknown "${flags[@]}"
wasm-bindgen --target web --out-dir app/src/lib/web/pkg \
  "target/wasm32-unknown-unknown/$profile/friendzz_web.wasm"
echo "listo: app/src/lib/web/pkg"
