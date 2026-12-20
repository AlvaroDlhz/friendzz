# friendzz

Chat de escritorio sin servidor central. Cada app abierta es un nodo: guarda
sus datos en local (SQLite) y se sincroniza directamente con los demás sobre
[iroh](https://iroh.computer) (QUIC, cifrado de extremo a extremo entre nodos).

Estado actual: mensajes directos y servidores con canales de texto (con
respuestas, edición, borrado, reacciones y archivos adjuntos: imágenes,
vídeos y cualquier otro archivo) y canales de voz.

## Estructura

- `crates/core` — el nodo: identidad, eventos firmados, almacenamiento,
  sincronización y red. No depende de la interfaz.
- `app/src-tauri` — carcasa de escritorio (Tauri 2).
- `app/src` — interfaz (Svelte 5 + TypeScript).

## Requisitos

Rust, Node y pnpm. En Linux, además, las librerías de Tauri:

```bash
sudo apt install -y libwebkit2gtk-4.1-dev libsoup-3.0-dev libjavascriptcoregtk-4.1-dev librsvg2-dev libayatana-appindicator3-dev libxdo-dev libasound2-dev
```

La voz usa PulseAudio o PipeWire (con su capa de PulseAudio) en Linux.

## Uso

```bash
cd app
pnpm install
pnpm tauri dev      # desarrollo
pnpm tauri build    # ejecutable e instaladores en target/release/bundle
```

Para abrir una segunda identidad en el mismo equipo, elige otro perfil:

```bash
FRIENDZZ_PROFILE=beto ../target/debug/friendzz
```

## Publicar una versión

Las versiones publicadas se actualizan solas: la app mira la última release
de GitHub al abrirse y cada pocas horas, avisa, y al aceptar descarga la
nueva, comprueba su firma y se reinicia.

Preparación, una sola vez:

```bash
pnpm --dir app tauri signer generate -w ~/.tauri/friendzz.key
```

El contenido de `~/.tauri/friendzz.key.pub` va en `plugins.updater.pubkey`
de `app/src-tauri/tauri.release.conf.json`. La clave privada (`~/.tauri/friendzz.key`)
y su contraseña van en los secretos del repositorio en GitHub, como
`TAURI_SIGNING_PRIVATE_KEY` y `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`. Guarda
una copia: sin esa clave, las copias ya instaladas no aceptarán más
actualizaciones.

Para publicar, sube la versión en `Cargo.toml` (`[workspace.package]`) y
crea la etiqueta:

```bash
git tag v0.5.1
git push origin v0.5.1
```

GitHub compila el instalador de Windows y la AppImage y el `.deb` de Linux y
los publica. Las compilaciones hechas en tu equipo no se actualizan solas.

### Compatibilidad entre versiones

Como no hay servidor, conviven versiones distintas. Para que una anterior
siga funcionando con una nueva:

- Los tipos de evento (`Payload`) y de mensaje de red (`Msg`) nuevos se
  añaden siempre al final, y los que ya existen no se cambian nunca.
- Lo que una versión no entiende lo guarda sin leer, avisa de que hay que
  actualizar y lo aplica al arrancar la versión nueva.
- Al añadir cualquiera de los dos, se sube `PROTO_VERSION`.

## Versión del navegador

El mismo nodo, compilado a WebAssembly (`crates/web`), funciona en Chrome y
Edge de escritorio: <https://friendzz-gamma.vercel.app>. Habla con la app de
escritorio. Guarda la base cifrada en el almacenamiento privado del sitio
(OPFS) y se conecta siempre a través del relay. Es solo para computadora: no
hay versión para teléfonos ni tabletas, ni la habrá.

Necesita `clang`, `lld`, `llvm` y `wasm-bindgen-cli` (la misma versión que
`wasm-bindgen` en `Cargo.lock`):

```bash
rustup target add wasm32-unknown-unknown
app/scripts/build-wasm.sh --dev     # el nodo a WebAssembly
pnpm --dir app dev                  # http://localhost:5173
app/scripts/deploy-web.sh --prod    # compilar y publicar en Vercel
```

## Pruebas

```bash
cargo test
```

Levantan varios nodos reales en la misma máquina, sin relay ni internet.

### Probar la interfaz sin Tauri

El ejemplo `devserver` expone un nodo por HTTP en `127.0.0.1` (solo para
desarrollo, sin autenticación):

```bash
cargo run -p friendzz-core --example devserver -- /tmp/nodo-a 7701 local
cargo run -p friendzz-core --example devserver -- /tmp/nodo-b 7702 local
pnpm --dir app dev
```

Añade `mudo` al final para que el nodo no use el micrófono ni los altavoces
del equipo (los canales de voz funcionan igual, en silencio).

Después abre `http://localhost:5173/?api=7701` y `http://localhost:5173/?api=7702`.

## Cómo funciona

- **Identidad:** una clave Ed25519 creada en el primer arranque. No hay cuentas.
- **Registros:** cada conversación directa y cada servidor es un registro de
  eventos firmados. Cada autor numera los suyos sin huecos, así que dos nodos
  se ponen al día comparando el último número que tienen de cada autor.
- **Difusión:** los eventos nuevos se reenvían en vivo a los miembros
  conectados; lo que alguien se pierde lo recibe al reconectar con cualquier
  miembro que lo tenga.
- **Servidores:** el identificador se deriva de la clave de quien lo crea.
  Solo esa persona crea canales; cualquier miembro puede invitar.

## Seguridad

Solo se usan librerías existentes (RustCrypto, SQLCipher, iroh); el diseño que
las combina **no ha sido auditado por terceros**.

- **Conexiones:** sobre el TLS 1.3 de iroh, cada conexión acuerda una clave
  híbrida X25519 + ML-KEM-768 y cifra todo con XChaCha20-Poly1305. Quien grabe
  hoy el tráfico no podrá descifrarlo con un ordenador cuántico.
- **Firmas:** eventos y perfiles van firmados con Ed25519 y ML-DSA-65. La
  clave post-cuántica de cada contacto se fija la primera vez que se ve, y los
  códigos de contacto e invitación llevan su huella.
- **Mensajes:** el contenido (mensajes, ediciones, reacciones) se guarda y
  reenvía cifrado con una clave del autor que rota cada 7 días o 1000 usos.
  Las claves solo viajan por el canal cifrado, entre miembros.
- **Archivos:** cada adjunto se cifra con una clave propia que viaja dentro
  del mensaje. En disco y por la red solo existe cifrado; cualquier miembro
  puede servirlo, pero solo quien lee el mensaje puede abrirlo. Al eliminar
  el mensaje, los nodos que cooperan borran el archivo.
- **Voz:** el audio (Opus, 48 kHz mono) va directo entre los participantes
  de un canal, hasta 8, en datagramas QUIC cifrados otra vez con una clave
  propia de cada conexión. No se guarda nada.
- **En disco:** la base de datos se cifra con SQLCipher. La app de escritorio
  guarda la clave en el llavero del sistema; si no hay, en un archivo `db.key`
  junto a la base (protege menos si se copia la carpeta entera).
- **Ocultar la IP:** en Ajustes se puede forzar que todo pase por el relay.
  Los contactos dejan de ver tu IP; el relay sí la ve, pero no el contenido.

## Limitaciones conocidas

- Los nombres de servidores y canales y la lista de miembros no van cifrados
  por mensaje (sí por el canal).
- Las claves antiguas de los mensajes se conservan para que quien entra
  después lea el historial: si te roban el equipo desbloqueado, se lee todo.
- Al cifrar una base antigua, restos de los datos en claro pueden quedar en
  bloques libres del disco.
- Quien conoce tu código de contacto puede escribirte; no hay bloqueo.
- No se puede expulsar miembros ni revocar invitaciones: un miembro conserva
  todo lo que recibió.
- Sin el modo de ocultar la IP, los miembros de un servidor conocen las
  direcciones IP de los demás.
- Cada miembro se conecta con todos los demás, lo que no escala a servidores
  grandes.
- Solo puedes editar y eliminar tus propios mensajes; no hay moderación.
- Eliminar un mensaje lo quita de la vista, pero el evento original sigue en
  el registro de cada nodo.
- Los adjuntos van de uno en uno, hasta 100 MB, y los vídeos solo se
  reproducen cuando han terminado de descargarse.
- La voz no tiene cancelación de eco ni supresión de ruido (mejor con
  auriculares), ni volumen por persona, ni pulsar para hablar, ni llamadas
  en mensajes directos. Quien está en un canal de voz y a qué hora no va
  cifrado por mensaje (sí por el canal). Con la IP oculta, la voz pasa por
  el relay y llega con más retraso.
- Sin vídeo ni compartir pantalla.
- Los instaladores no llevan firma de código: Windows muestra el aviso de
  SmartScreen al instalar. No hay versión para macOS.
- Lo que una versión anterior descartó porque dependía de algo que no
  entendía no siempre se recupera al actualizar.

## Contribuir

Las contribuciones son bienvenidas, en español o en inglés. Lee
[CONTRIBUTING.md](CONTRIBUTING.md) antes de tu primer pull request, y
[SECURITY.md](SECURITY.md) para avisar de un fallo de seguridad (nunca en un
issue público). Quien participa acepta el
[código de conducta](CODE_OF_CONDUCT.md).

## Licencia

MIT o Apache 2.0, a tu elección: [LICENSE-MIT](LICENSE-MIT) y
[LICENSE-APACHE](LICENSE-APACHE).
