#!/usr/bin/env bash
# Un recorrido con su navegador y sus cuentas propias. Sale con error si algo falla.
# Uso: NUEVA=<app de la rama> [BASE=<app anterior>] [CHROME=…] [SALIDA=…] corre.sh <guion> [argumentos]
set -u
cd "$(dirname "$0")"
export SALIDA="${SALIDA:-$PWD/salida}"; mkdir -p "$SALIDA"; rm -f "$SALIDA/state.json"
guion=$1; shift
case $guion in perfil|no-leidos|escritorio)
  # Se sirve la anterior y el guion cambia a la nueva sobre las mismas cuentas.
  mkdir -p "$SALIDA/cambio"; rm -rf "$SALIDA/cambio/dist"; cp "$NUEVA/vercel.json" "$SALIDA/cambio/"
  ln -s "$BASE/dist" "$SALIDA/cambio/dist"; export SIRVE="$SALIDA/cambio";;
esac
node setup.mjs > "$SALIDA/setup.log" 2>&1 & servidor=$!
trap 'kill $servidor 2>/dev/null; wait $servidor 2>/dev/null; rm -rf "$SALIDA/cambio"' EXIT
for _ in $(seq 120); do grep -q LISTO "$SALIDA/setup.log" && break; kill -0 $servidor 2>/dev/null || break; sleep 1; done
grep -q LISTO "$SALIDA/setup.log" || { echo "No arrancó el navegador de prueba:"; cat "$SALIDA/setup.log"; exit 1; }
if [ "$guion" = perfil ]; then
  # El perfil anterior se llena primero con la versión anterior.
  timeout 300 node recorrido.mjs h || exit 1
  set -- ana "$(cat "$SALIDA/host.txt")"
fi
timeout "${TOPE:-600}" node "$guion.mjs" "$@" 2>&1 | tee "$SALIDA/resultado.log"; codigo=${PIPESTATUS[0]}
# Un guion que no comprueba nada no es un acierto.
if [ "$guion" != escritorio ] && [ "$guion" != arranque ] && ! grep -q '^  bien' "$SALIDA/resultado.log"; then echo "No comprobó nada"; codigo=1; fi
if [ "$guion" = escritorio ] && ! ./compara.sh; then codigo=1; fi
exit "$codigo"
