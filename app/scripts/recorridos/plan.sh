#!/usr/bin/env bash
# Lo usa pruebas-completas.yml: escribe qué grupos se pasan, a partir de
# $PEDIDOS o de la línea «Grupos:» del mensaje del commit en $MENSAJE.
#
# Los grupos son «nodo», «interfaz» y cada archivo .mjs de esta carpeta: añadir
# un recorrido es añadir un archivo. Si lleva una línea «// necesita: ruta…» y ni
# la rama ni main tienen esas rutas, la tanda entera lo salta y avisa; pedido por
# su nombre, falla.
#
# Una línea «// partes: una otra» reparte un recorrido largo en varias máquinas:
# cada una recibe su parte en la variable PARTE.
#
# Con una línea «// aparte: por qué», la tanda entera de cada día no lo pasa: hay
# que pedirlo por su nombre. La de antes de publicar lo lleva siempre.
#
# Una línea «// repite: 3» lo pasa entero en ese número de máquinas, solo con la
# web optimizada, que es la tanda de antes de publicar: es para los que cortan
# algo a medias, porque una pasada en verde no basta para ver un fallo que sale a veces.
#
# La versión anterior es la de main. Con «// anterior: sin-motor» es la última que
# tenía los datos como antes: hay quien salta de ella a la nueva.
#
# Los que llevan «// primero: por qué» cogen máquina antes que los demás, para que
# un recorrido largo no empiece cuando los otros ya acaban.
#
# Con «Compilar: rapida» u «optimizada» en el mensaje, solo se compila la web.
set -euo pipefail
cd "$(dirname "$0")/../../.."

# El commit de main del que sale lo que se prueba.
base="$(git merge-base origin/main HEAD)"
sin_motor=95ea5b7b2e581e7314de47e139672216dcce5737
pedidos="${PEDIDOS:-$(sed -n 's/^Grupos: *//p' <<<"${MENSAJE:-}" | head -1)}"

# «Modo: optimizada»: los recorridos usan la web tal como se publica, no la rápida.
modo="$(sed -n 's/^Modo: *//p' <<<"${MENSAJE:-}" | head -1)"
modo="${modo:-rapida}"
[[ "$modo" = rapida || "$modo" = optimizada ]] || { echo "::error::no conozco ese modo" >&2; exit 1; }
compilar="$(sed -n 's/^Compilar: *//p' <<<"${MENSAJE:-}" | head -1)"

# La huella de lo que decide un motor compilado: el código de Rust y sus recetas.
huella() {
  git ls-tree -r "$1" -- crates Cargo.toml Cargo.lock .cargo .config rust-toolchain.toml app/scripts/build-wasm.sh |
    sha256sum | cut -c1-20
}

# La pasada de este repositorio que ya compiló eso, o nada. Solo cuentan las de
# main y las ramas de prueba, nunca lo que venga de un pull request de fuera.
pasada() {
  [ -n "${GH_TOKEN:-}" ] || return 0
  gh api "repos/$GITHUB_REPOSITORY/actions/artifacts?name=$1&per_page=50" --jq "[.artifacts[]
    | select((.expired | not) and .workflow_run.head_repository_id == .workflow_run.repository_id
      and (.workflow_run.head_branch | startswith(\"prueba/\")) and (.expires_at | fromdate) > (now + 7200))
    ][0].workflow_run.id // empty" || true
}

# Una versión de la web para compilar: nombre, commit y modo.
version() {
  local h
  h="$(huella "$2")"
  printf '{"version":"%s","commit":"%s","modo":"%s","huella":"%s","pasada":"%s","guarda":%s}' \
    "$1" "$(git rev-parse "$2")" "$3" "$h" "$(pasada "motor-$3-$h")" "${4:-true}"
}

if [ -n "$compilar" ]; then
  [[ "$compilar" = rapida || "$compilar" = optimizada ]] || { echo "::error::no conozco ese modo de compilar" >&2; exit 1; }
  echo "nodo=false"
  echo "interfaz=false"
  echo "primeros=[]"
  echo "recorridos=[]"
  echo "versiones=[$(version rama HEAD "$compilar")]"
  exit 0
fi

declare -A existe=([nodo]=1 [interfaz]=1)
todos=()
for archivo in app/scripts/recorridos/*.mjs; do
  nombre="$(basename "$archivo" .mjs)"
  existe[$nombre]=1
  [ "$modo" = optimizada ] || ! grep -q '^// aparte: ' "$archivo" || continue
  todos+=("$nombre")
done
todo=false
[ -n "${pedidos// /}" ] || { todo=true; pedidos="nodo interfaz ${todos[*]}"; }

nodo=false interfaz=false recorridos=() primeros=() anteriores=' '
for grupo in $pedidos; do
  [[ "$grupo" =~ ^[a-z0-9-]+$ && -n "${existe[$grupo]:-}" ]] || { echo "::error::no existe un grupo pedido" >&2; exit 1; }
  case "$grupo" in
    nodo) nodo=true ;;
    interfaz) interfaz=true ;;
    *)
      falta=""
      for ruta in $(sed -n 's|^// necesita: ||p' "app/scripts/recorridos/$grupo.mjs"); do
        [ -e "$ruta" ] || git cat-file -e "$base:$ruta" 2>/dev/null || falta="$ruta"
      done
      if [ -n "$falta" ] && [ "$todo" = false ]; then
        echo "::error::no se puede pasar $grupo: esta versión no tiene $falta" >&2
        exit 1
      elif [ -n "$falta" ]; then
        echo "::notice title=Sin pasar: $grupo::Esta versión no tiene $falta" >&2
      else
        partes="$(sed -n 's|^// partes: *||p' "app/scripts/recorridos/$grupo.mjs" | head -1)"
        [[ "$partes" =~ ^[a-z0-9\ -]*$ ]] || { echo "::error::partes mal escritas en $grupo" >&2; exit 1; }
        anterior="$(sed -n 's|^// anterior: *||p' "app/scripts/recorridos/$grupo.mjs" | head -1)"
        anterior="${anterior:-main}"
        [[ "$anterior" = main || "$anterior" = sin-motor ]] || { echo "::error::no conozco la anterior de $grupo" >&2; exit 1; }
        anteriores+="$anterior "
        repite=1
        if [ "$modo" = optimizada ]; then
          repite="$(sed -n 's|^// repite: *||p' "app/scripts/recorridos/$grupo.mjs" | head -1)"
          repite="${repite:-1}"
          [[ "$repite" =~ ^[1-9]$ ]] || { echo "::error::repite mal escrito en $grupo" >&2; exit 1; }
        fi
        for vez in $(seq "$repite"); do
          otra=""
          [ "$vez" = 1 ] || otra="-vez$vez"
          for parte in ${partes:--}; do
            [ "$parte" != - ] || parte=""
            uno="{\"nombre\":\"$grupo${parte:+-$parte}$otra\",\"recorrido\":\"$grupo\",\"parte\":\"$parte\",\"anterior\":\"$anterior\"}"
            if grep -q '^// primero: ' "app/scripts/recorridos/$grupo.mjs"; then primeros+=("$uno"); else recorridos+=("$uno"); fi
          done
        done
      fi ;;
  esac
done

versiones='[]'
if [ $((${#recorridos[@]} + ${#primeros[@]})) -gt 0 ]; then
  # Con el mismo motor en las dos, solo lo guarda una.
  guarda=true
  [ "$(huella HEAD)" != "$(huella "$base")" ] || guarda=false
  versiones="$(version rama HEAD "$modo")"
  [[ "$anteriores" != *" main "* ]] || versiones+=",$(version main "$base" "$modo" $guarda)"
  [[ "$anteriores" != *" sin-motor "* ]] || versiones+=",$(version sin-motor "$sin_motor" "$modo")"
  versiones="[$versiones]"
elif [ "$interfaz" = true ]; then
  versiones="[$(version rama HEAD "$modo")]"
fi
if [ "$nodo" = true ]; then
  h="$(huella HEAD)"
  echo "nodo_huella=$h"
  echo "nodo_pasada=$(pasada "nodo-$h")"
fi
echo "nodo=$nodo"
echo "interfaz=$interfaz"
# Los nombres solo llevan letras, cifras y guiones: no hay nada que escapar.
echo "primeros=[$(IFS=,; echo "${primeros[*]}")]"
echo "recorridos=[$(IFS=,; echo "${recorridos[*]}")]"
echo "versiones=$versiones"
