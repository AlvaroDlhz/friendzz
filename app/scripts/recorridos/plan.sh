#!/usr/bin/env bash
# Lo usa pruebas-completas.yml: escribe qué grupos se pasan, a partir de
# $PEDIDOS o de la línea «Grupos:» del mensaje del commit en $MENSAJE.
#
# Los grupos son «nodo», «interfaz» y cada archivo .mjs de esta carpeta: añadir
# un recorrido es añadir un archivo. Si lleva una línea «// necesita: ruta…» y ni
# la rama ni main tienen esas rutas, la tanda entera lo salta y avisa; pedido por
# su nombre, falla.
set -euo pipefail
cd "$(dirname "$0")/../../.."

# El commit de main del que sale lo que se prueba.
base="$(git merge-base origin/main HEAD)"
pedidos="${PEDIDOS:-$(sed -n 's/^Grupos: *//p' <<<"${MENSAJE:-}" | head -1)}"

declare -A existe=([nodo]=1 [interfaz]=1)
todos=()
for archivo in app/scripts/recorridos/*.mjs; do
  nombre="$(basename "$archivo" .mjs)"
  existe[$nombre]=1
  todos+=("$nombre")
done
todo=false
[ -n "${pedidos// /}" ] || { todo=true; pedidos="nodo interfaz ${todos[*]}"; }

nodo=false interfaz=false recorridos=()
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
        recorridos+=("$grupo")
      fi ;;
  esac
done

versiones='[]'
rama="{\"version\":\"rama\",\"commit\":\"$(git rev-parse HEAD)\"}"
if [ ${#recorridos[@]} -gt 0 ]; then
  versiones="[$rama,{\"version\":\"main\",\"commit\":\"$base\"}]"
elif [ "$interfaz" = true ]; then
  versiones="[$rama]"
fi
echo "nodo=$nodo"
echo "interfaz=$interfaz"
# Los nombres solo llevan letras, cifras y guiones: no hay nada que escapar.
echo "recorridos=[$(printf '"%s",' "${recorridos[@]}" | sed 's/"",//; s/,$//')]"
echo "versiones=$versiones"
