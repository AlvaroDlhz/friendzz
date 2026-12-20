#!/usr/bin/env bash
# Falla si en lo que se va a publicar queda alguna ruta de la computadora de
# quien compila: la carpeta personal lleva su nombre de usuario. Lo llama
# deploy-web.sh antes de subir nada.
#
#   app/scripts/check-paths.sh app/dist
#
# Dice en qué archivo está y cuántas veces, pero nunca la ruta: la salida puede
# acabar copiada en un sitio público.
set -euo pipefail
dir="${1:?falta la carpeta que hay que revisar}"
[[ -d "$dir" ]] || { echo "no existe la carpeta que hay que revisar" >&2; exit 2; }
root="$(cd "$(dirname "$0")/../.." && pwd -P)"

# Las de esta computadora, tal cual, y cualquier otra con la misma forma.
# /home/web_user es el usuario inventado que Emscripten pone en sus wasm.
fixed=(-e "$root")
[[ "${HOME:-/}" == "/" ]] || fixed+=(-e "$HOME")
shape='/(home|Users)/(?!web_user\b)[A-Za-z0-9._-]+/|[A-Za-z]:\\{1,2}Users\\{1,2}[A-Za-z0-9._-]+'

count() { # cuenta coincidencias; grep devuelve 1 si no hay y 2 si falla
  local out code=0
  out="$(LC_ALL=C grep -a -o "$@")" || code=$?
  ((code < 2)) || { echo "no se pudo revisar un archivo" >&2; exit 2; }
  [[ -z "$out" ]] && echo 0 || wc -l <<<"$out"
}

bad=0
files=0
while IFS= read -r -d '' file; do
  files=$((files + 1))
  a="$(count -F "${fixed[@]}" -- "$file")"
  b="$(count -P -e "$shape" -- "$file")"
  n=$((a > b ? a : b))
  if ((n > 0)); then
    echo "ruta privada en ${file#"$dir"/} ($n veces)" >&2
    bad=1
  fi
done < <(find "$dir" -type f -print0)

((files > 0)) || { echo "la carpeta que hay que revisar está vacía" >&2; exit 2; }
if ((bad)); then
  echo "No se publica: hay rutas de esta computadora en lo que se iba a subir." >&2
  exit 1
fi
echo "sin rutas privadas en $files archivos"
