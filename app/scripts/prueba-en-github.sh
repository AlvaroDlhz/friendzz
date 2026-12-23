#!/usr/bin/env bash
# Pasa las pruebas en GitHub, repartidas en varias máquinas a la vez, en vez de
# en este ordenador. Prueba lo que hay ahora mismo en la carpeta, también lo que
# no tiene commit, sin tocar la rama, el índice ni los archivos.
#
#   app/scripts/prueba-en-github.sh                    # todo
#   app/scripts/prueba-en-github.sh tablero ipad       # solo esos grupos
#   app/scripts/prueba-en-github.sh --rama otra nodo   # lo guardado en otra rama
#   app/scripts/prueba-en-github.sh --optimizada perfil  # con la web tal como se publica
#   app/scripts/prueba-en-github.sh --revisar          # solo mira qué subiría
#
# Para compilar en GitHub y no aquí, sin pasar pruebas:
#
#   app/scripts/prueba-en-github.sh --compilar                # deja aquí el motor
#   app/scripts/prueba-en-github.sh --compilar --dist         # y la web, app/dist
#   app/scripts/prueba-en-github.sh --compilar --optimizada   # como el publicado
#
# El motor queda en app/src/lib/web/pkg, listo para `pnpm dev`; con --salida, todo
# va a esa carpeta y no se toca la tuya. La optimizada trae además el motor con
# nombres de funciones (target/wasm-con-nombres), para medir. Es para ver y
# medir cambios: lo que se publica se construye siempre desde main.
# Tarda unos dos minutos, o uno si el Rust es el mismo que en otra pasada
# reciente. Con lo de aquí ya compilado, un cambio pequeño puede ir más rápido aquí.
#
# Grupos: nodo, interfaz y los recorridos de app/scripts/recorridos (tablero,
# convertible, ipad, escritorio, perfil, recargas). Las capturas y los
# registros quedan en <carpeta>/<número de pasada>, con la carpeta de --salida o
# una temporal; la orden dice cuál.
#
# Desde una rama que aún no tiene esta versión de la orden:
#
#   git fetch -q origin main
#   bash <(git show origin/main:app/scripts/prueba-en-github.sh) tablero
#
# EL REPOSITORIO ES PÚBLICO: lo que se prueba queda a la vista en una rama
# prueba/<nombre> hasta que acaba, y los registros y capturas, unos días más.
# Sube un solo commit temporal que sale de main (sin los commits intermedios ni
# sus autores) y solo con archivos de la lista permitida. Si algo parece una
# clave o un dato privado, para sin enseñarlo.
set -euo pipefail

# Lo único que puede subir: estas carpetas y archivos, con estas extensiones.
CARPETAS='^(app/(src|public|scripts|ejemplos|licenses)/|crates/|docs/|\.github/)'
EXTENSIONES='\.(svelte|ts|rs|js|mjs|json|css|html|md|txt|toml|sh|yml|yaml|sql|webmanifest|webp|png|gif|svg|ttf|woff2|webm|mp4|docx)$'
SUELTOS='^(Cargo\.(toml|lock)|README(\.es)?\.md|CONTRIBUTING\.md|CODE_OF_CONDUCT\.md|SECURITY\.md|LICENSE-(APACHE|MIT)|\.gitignore|\.coderabbit\.yaml|\.config/nextest\.toml|\.github/CODEOWNERS|app/(\.gitignore|app-icon\.png|index\.html|licenses\.ts|package\.json|pnpm-(lock|workspace)\.yaml|svelte\.config\.js|tsconfig\.json|vercel\.json|vite\.config\.ts))$'
# Ni siquiera dentro de esas carpetas.
NUNCA='(^|/)(\.env|\.vercel|\.claude|\.git/|node_modules/|target/|dist/|pkg/|perfil-)|(^|/)\.[^/]+/.*\.(json|txt)$|\.(key|pem|p12|pfx|db|sqlite)'
# Formas de claves y de rutas o correos personales, en lo que se añade.
SECRETOS='-----BEGIN [A-Z ]*PRIVATE KEY|gh[pousr]_[A-Za-z0-9]{30,}|github_pat_[A-Za-z0-9_]{30,}|sk-[A-Za-z0-9_-]{24,}|xox[abprs]-[A-Za-z0-9-]{10,}|AKIA[0-9A-Z]{16}|AIza[0-9A-Za-z_-]{35}|vc[pkar]_[A-Za-z0-9]{20,}|eyJ[A-Za-z0-9_-]{15,}\.eyJ[A-Za-z0-9_-]{15,}\.|[u]ntrusted comment: .*secret key|/(home|Users)/(?!web_user\b|runner\b)[A-Za-z0-9._-]+/|\.[c]laude/worktrees|/tmp/[c]laude-|[A-Za-z0-9._%+-]+@(gmail|hotmail|outlook|yahoo|icloud|proton|protonmail)\.[a-z]{2,}|(?i:api[_-]?key|secret|token|password|passwd)["'"'"']?\s*[:=]\s*["'"'"'][A-Za-z0-9+/_=-]{24,}["'"'"']'
# La propia automatización: si la rama no la ha cambiado, se usa la de main.
AUTOMATICA=(.github/workflows/pruebas-completas.yml .config/nextest.toml app/scripts/perfiles.mjs app/scripts/recorridos)
NOMBRE="Pruebas completas"

para() { echo "✗ $*" >&2; exit 1; }

main() {
  local rama="" salida="" revisar=false grupos=() optimizada=false
  compilar="" modo="" con_dist=false
  while [ $# -gt 0 ]; do
    case "$1" in
      --rama) rama="${2:?falta la rama}"; shift ;;
      --salida) salida="${2:?falta la carpeta}"; shift ;;
      --revisar) revisar=true ;;
      --compilar) compilar="${compilar:-rapida}" ;;
      --optimizada) optimizada=true ;;
      --dist) con_dist=true ;;
      -h | --help) echo "Uso: prueba-en-github.sh [--rama rama] [--salida carpeta] [--revisar] [--optimizada] [--compilar [--dist]] [grupo…]"; exit 0 ;;
      -*) para "no conozco la opción $1" ;;
      *) [[ "$1" =~ ^[a-z0-9-]+$ ]] || para "«$1» no es un grupo. Para otra rama: --rama $1"; grupos+=("$1") ;;
    esac
    shift
  done

  if $optimizada; then
    modo=optimizada
    [ -z "$compilar" ] || compilar=optimizada
  fi
  [ -z "$compilar" ] || [ ${#grupos[@]} -eq 0 ] || para "--compilar no pasa pruebas: quita los grupos."
  [ -n "$compilar" ] || ! $con_dist || para "--dist va con --compilar."
  salida="${salida:+$(realpath -m "$salida")}"
  cd "$(git rev-parse --show-toplevel)"
  trabajo="$(mktemp -d)"
  remota="" pasada="" acabada=false
  trap limpia EXIT
  trap 'exit 130' INT
  trap 'exit 143' TERM HUP
  git fetch -q origin main

  arma "$rama" "${grupos[*]}"
  revisa
  if $revisar; then
    echo "Subiría, además de lo que ya está en main ($(git rev-parse --short "$base")):"
    git diff --stat=100 "$base" "$commit"
    return
  fi
  sube "${rama:-$(git rev-parse --abbrev-ref HEAD)}"
  espera
}

# Construye el commit temporal en $commit, con un índice aparte.
arma() {
  local rama="$1" grupos="$2" ruta fuera=()
  export GIT_INDEX_FILE="$trabajo/indice"
  local punta="${rama:-HEAD}"
  punta="$(git rev-parse --verify -q "$punta^{commit}")" || para "no existe la rama «$rama»."
  base="$(git merge-base origin/main "$punta")"
  git read-tree "$punta"
  if [ -z "$rama" ]; then
    git add -u
    # Los archivos nuevos, solo los de la lista permitida. Los demás se dicen.
    while IFS= read -r -d '' ruta; do
      if permitida "$ruta"; then git add -- "$ruta"; else fuera+=("$ruta"); fi
    done < <(git ls-files -z --others --exclude-standard)
    [ ${#fuera[@]} -eq 0 ] || printf 'Aviso: no se sube, no está en la lista permitida: %s\n' "${fuera[@]}" >&2
  fi
  # La automatización al día, salvo lo que la rama haya cambiado en ella.
  while IFS= read -r ruta; do
    [ "$(objeto "" "$ruta")" = "$(objeto "$base" "$ruta")" ] || continue
    if [ -n "$(objeto origin/main "$ruta")" ]; then
      git update-index --add --cacheinfo "$(git ls-tree origin/main -- "$ruta" | awk '{print $1","$3}'),$ruta"
    else
      git update-index --force-remove -- "$ruta"
    fi
  done < <({ git ls-files -- "${AUTOMATICA[@]}"; git ls-tree -r --name-only origin/main -- "${AUTOMATICA[@]}"; } | sort -u)
  # Sin el nombre ni el correo de nadie.
  local quien=friendzz correo=pruebas@friendzz.invalid
  commit="$(printf 'Prueba temporal\n\nGrupos: %s\nCompilar: %s\nModo: %s\n' "$grupos" "$compilar" "$modo" |
    GIT_AUTHOR_NAME=$quien GIT_AUTHOR_EMAIL=$correo GIT_COMMITTER_NAME=$quien GIT_COMMITTER_EMAIL=$correo \
      git commit-tree --no-gpg-sign -p "$base" "$(git write-tree)")"
  unset GIT_INDEX_FILE
}

permitida() { [[ ! "$1" =~ $NUNCA ]] && { [[ "$1" =~ $SUELTOS ]] || [[ "$1" =~ $CARPETAS && "$1" =~ $EXTENSIONES ]]; }; }

# El archivo tal como está en un commit o, sin commit, en el índice temporal.
objeto() { git rev-parse -q --verify "$1:$2" 2>/dev/null || true; }

# Lo que se añade a main tiene que ser de la lista y no parecer privado.
revisa() {
  local modo tipo ruta mal=0 codigo
  while IFS= read -r -d '' tipo && IFS= read -r -d '' ruta; do
    modo="$(cut -d' ' -f2 <<<"$tipo")"
    [ "$modo" != 000000 ] || continue
    if ! permitida "$ruta" || [[ "$modo" != 100644 && "$modo" != 100755 ]]; then
      echo "No está en la lista permitida: $ruta" >&2
      mal=1
      continue
    fi
    # Solo lo que cambia: lo demás ya es público. De un binario, entero.
    codigo=0
    if [ "$(git diff --numstat "$base" "$commit" -- "$ruta" | cut -f1)" = - ]; then
      git cat-file blob "$commit:$ruta" > "$trabajo/trozo"
    else
      git diff --no-ext-diff --no-textconv -U0 "$base" "$commit" -- "$ruta" | grep -a '^+' > "$trabajo/trozo" || true
    fi
    LC_ALL=C grep -a -q -P -e "$SECRETOS" "$trabajo/trozo" || codigo=$?
    case $codigo in
      0) echo "Parece llevar una clave o un dato privado: $ruta" >&2; mal=1 ;;
      1) ;;
      *) para "no se pudo revisar $ruta" ;;
    esac
  done < <(git diff-tree -r -z --no-renames "$base" "$commit")
  [ $mal -eq 0 ] || para "No se sube nada. Quita eso de la rama o avisa a Publicación y GitHub."
}

sube() {
  repo="$(gh repo view --json nameWithOwner -q .nameWithOwner)"
  hueco
  # Un nombre por pasada: dos a la vez de la misma rama no se estorban.
  remota="prueba/$(tr -c 'A-Za-z0-9\n' - <<<"${1#prueba/}" | cut -c1-40)-$(date +%H%M%S)-$$"
  inicio=$(date +%s)
  git push -q origin "$commit:refs/heads/$remota" 2> "$trabajo/push" || { cat "$trabajo/push" >&2; exit 1; }
  echo "Subida $remota. Esperando a GitHub…"
  local _
  for _ in $(seq 1 30); do
    pasada="$(gh run list -R "$repo" --branch "$remota" --commit "$commit" --json databaseId,workflowName \
      -q "[.[] | select(.workflowName == \"$NOMBRE\")][0].databaseId // empty" 2>/dev/null || true)"
    [ -z "$pasada" ] || break
    sleep 4
  done
  [ -n "$pasada" ] || para "GitHub no empezó la pasada. Mira https://github.com/$repo/actions"
  echo "https://github.com/$repo/actions/runs/$pasada"
}

# GitHub da 20 máquinas a la vez para toda la cuenta. Si ya hay trabajos de
# sobra para llenarlas, se espera aquí en vez de alargar la cola: así las
# comprobaciones de main solo esperan a que acabe algún trabajo, y nadie cancela a
# nadie. Tras un cuarto de hora se entra igual.
hueco() {
  local id pendientes dicho=false fin=$(($(date +%s) + 900))
  while [ "$(date +%s)" -lt $fin ]; do
    pendientes=0
    for id in $(gh run list -R "$repo" -L 30 --json databaseId,status -q '.[] | select(.status != "completed") | .databaseId' 2>/dev/null); do
      pendientes=$((pendientes + $(gh run view -R "$repo" "$id" --json jobs -q '[.jobs[] | select(.status != "completed")] | length' 2>/dev/null || echo 0)))
    done
    [ $pendientes -ge 20 ] || return 0
    $dicho || echo "Hay $pendientes trabajos de otras pasadas y 20 máquinas: espero a que haya sitio…"
    dicho=true
    sleep $((15 + RANDOM % 15))
  done
}

espera() {
  local estado="" trabajos fallos
  # Un corte de red no da la pasada por acabada.
  until [ "$estado" = completed ]; do
    sleep 15
    [ $(($(date +%s) - inicio)) -lt 7200 ] || para "Lleva dos horas: se cancela."
    estado="$(gh run view -R "$repo" "$pasada" --json status -q .status 2>/dev/null || true)"
  done
  acabada=true
  local segundos=$(($(date +%s) - inicio))
  local dura="$((segundos / 60)) min $((segundos % 60)) s"
  trabajos="$(gh run view -R "$repo" "$pasada" --json jobs \
    -q '.jobs[] | select(.conclusion != "skipped") | [.conclusion, .name] | @tsv')"
  sort <<<"$trabajos" | sed 's/^success\t/  ✓ /; s/^\([a-z_]*\)\t/  ✗ (\1) /'

  if [ -n "$compilar" ] && grep -q '^success.Compila la web' <<<"$trabajos"; then trae; fi
  if grep -q 'Recorrido (' <<<"$trabajos"; then
    salida="${salida:-${TMPDIR:-/tmp}/friendzz-pruebas}/$pasada"
    if gh run download -R "$repo" "$pasada" -p 'recorrido-*' -D "$salida" 2>/dev/null; then
      echo "Capturas y registros: $salida"
      # Todo lo que fue mal y los avisos, con el recorrido delante y sin alargarse.
      (cd "$salida" && grep -rs -e '^  MAL ' -e '^  AVISO ' -e '^ *✗' --include=registro.txt . |
        sed 's|^\./recorrido-||; s|/registro.txt: *|: |' | cut -c1-300 | head -60) || true
    else
      echo "Aviso: no se pudieron descargar las capturas." >&2
    fi
  fi
  estado="$(gh run view -R "$repo" "$pasada" --json conclusion -q .conclusion)"
  if [ "$estado" = success ]; then
    echo "✓ Todo bien en $dura."
  else
    fallos="$(grep -v ^success <<<"$trabajos" | cut -f2 | paste -sd, | sed 's/,/, /g')"
    para "Falló ($estado) en $dura: ${fallos:-sin detalle}. Detalle: gh run view $pasada --log-failed -R $repo"
  fi
}

# Baja lo compilado a su sitio, o a la carpeta de --salida.
trae() {
  local destino="${salida:-$PWD}" que cosas=(app/src/lib/web/pkg)
  gh run download -R "$repo" "$pasada" -n web-rama -D "$trabajo/web" || para "no se pudo bajar lo compilado."
  if $con_dist || [ -n "$salida" ]; then cosas+=(app/dist); fi
  [ "$compilar" = rapida ] || cosas+=(target/wasm-con-nombres)
  for que in "${cosas[@]}"; do
    [ -d "$trabajo/web/$que" ] || para "la compilación no trae $que."
    # Se cambia de golpe: un servidor abierto no ve una carpeta a medias.
    mkdir -p "$(dirname "$destino/$que")"
    rm -rf "$destino/$que.nuevo"
    cp -r "$trabajo/web/$que" "$destino/$que.nuevo"
    rm -rf "$destino/$que"
    mv "$destino/$que.nuevo" "$destino/$que"
    echo "Bajado: $destino/$que"
  done
}

# Al acabar, fallar o interrumpirse: fuera la rama y, si sigue, la pasada.
limpia() {
  local codigo=$?
  trap '' INT TERM HUP
  set +e
  if [ -n "$pasada" ] && ! $acabada; then gh run cancel -R "$repo" "$pasada" > /dev/null 2>&1; fi
  if [ -n "$remota" ] && [ -n "$(git ls-remote origin "refs/heads/$remota")" ]; then
    git push -q origin --delete "$remota" ||
      echo "¡Atención! No se pudo borrar $remota: git push origin --delete $remota" >&2
  fi
  rm -rf "$trabajo"
  exit $codigo
}

# En una línea con su salida: bash lee el archivo a trozos, y así da igual que
# cambie mientras se espera.
main "$@"; exit
