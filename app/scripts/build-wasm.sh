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

# Los avisos de error de Rust y de C llevan dentro la ruta de cada archivo: sin
# esto, lo publicado enseñaría la carpeta personal de quien compila. Va de lo
# más general a lo más concreto, porque gana la última que coincide.
root="$(pwd -P)"
cargo_home="${CARGO_HOME:-$HOME/.cargo}"
rust_home="$(rustc --print sysroot)"
sep=$'\x1f'
# getrandom necesita saber que en wasm la aleatoriedad sale del navegador.
rust="--cfg${sep}getrandom_backend=\"wasm_js\""
c=""
for par in "$HOME=/casa" "$rust_home=/rust" "$cargo_home=/cargo" "$root=/friendzz"; do
  rust+="${sep}--remap-path-prefix=$par"
  c+=" -ffile-prefix-map=$par"
done
# Con separadores propios, una carpeta con espacios no rompe los argumentos de
# Rust. Cargo no lee RUSTFLAGS si existe esta variable, así que se suma aquí.
for flag in ${RUSTFLAGS:-}; do rust+="${sep}$flag"; done
export CARGO_ENCODED_RUSTFLAGS="$rust"
export CFLAGS_wasm32_unknown_unknown="${CFLAGS_wasm32_unknown_unknown:-}$c"
export CC_wasm32_unknown_unknown="${CC_wasm32_unknown_unknown:-clang}"
export AR_wasm32_unknown_unknown="${AR_wasm32_unknown_unknown:-llvm-ar}"

cargo build -p friendzz-web --target wasm32-unknown-unknown "${flags[@]}"
wasm="target/wasm32-unknown-unknown/$profile/friendzz_web.wasm"
if [[ "$profile" == release ]]; then
  # Lo publicado va sin la sección de nombres de funciones (unos 2 MB, un 7 %
  # menos al descargar) ni la de versiones del compilador. Solo cambia que los
  # errores de la consola dicen wasm-function[1234] en vez del nombre. Para
  # traducir esos números queda aquí una copia con nombres, que no se publica:
  # numera las funciones igual.
  wasm-bindgen --target web --out-dir target/wasm-con-nombres "$wasm"
  wasm-bindgen --target web --out-dir app/src/lib/web/pkg \
    --remove-name-section --remove-producers-section "$wasm"
else
  wasm-bindgen --target web --out-dir app/src/lib/web/pkg "$wasm"
fi
echo "listo: app/src/lib/web/pkg"
