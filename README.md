# friendzz

Chat sin servidor central, cifrado y de código abierto, que funciona en el
navegador: <https://friendzz-gamma.vercel.app>. Cada pestaña abierta es un
nodo: guarda sus datos cifrados en el propio navegador (SQLite) y se
sincroniza con los demás sobre [iroh](https://iroh.computer) (QUIC, cifrado de
extremo a extremo entre nodos).

Es solo para computadora, con Chrome o Edge: no hay versión para teléfonos ni
tabletas, ni la habrá. Firefox y Safari están sin probar.

Estado actual: mensajes directos y servidores con canales de texto (con
respuestas, edición, borrado, reacciones y archivos adjuntos: imágenes,
vídeos y cualquier otro archivo) y canales de voz.

## Estructura

- `crates/core` — el nodo: identidad, eventos firmados, almacenamiento,
  sincronización y red. No depende de la interfaz.
- `crates/web` — el nodo compilado a WebAssembly para el navegador.
- `app/src` — interfaz (Svelte 5 + TypeScript). En `app/src/lib/web`, lo que
  la une con el nodo del navegador.

### La antigua app de escritorio

friendzz tuvo una app para Windows y Linux, que ya no se mantiene. Su último
código está en la etiqueta
[`ultimo-escritorio`](https://github.com/AlvaroDlhz/friendzz/tree/ultimo-escritorio)
(commit `b049cb9`). Las versiones que ya estén instaladas no recibirán más
actualizaciones, tampoco de seguridad, y sus perfiles y mensajes no se pueden
pasar al navegador.

## Requisitos

Rust, Node 24 y pnpm. Para compilar el nodo a WebAssembly, además, `clang`,
`lld`, `llvm` y `wasm-bindgen-cli` (la misma versión que `wasm-bindgen` en
`Cargo.lock`):

```bash
rustup target add wasm32-unknown-unknown
```

Las pruebas del nodo se compilan para tu equipo. En Linux necesitan las
librerías de sonido:

```bash
sudo apt install -y libasound2-dev libpulse-dev
```

## Uso

```bash
pnpm --dir app install
app/scripts/build-wasm.sh --dev     # el nodo a WebAssembly
pnpm --dir app dev                  # http://localhost:5173
```

Cada dirección guarda su propio perfil: para abrir una segunda identidad en el
mismo equipo, entra también en `http://127.0.0.1:5173`. Solo puede haber una
pestaña por dirección.

## Publicar

```bash
app/scripts/deploy-web.sh           # versión de prueba en Vercel
app/scripts/deploy-web.sh --prod    # la dirección principal
```

No hay nada que instalar ni actualizar: cada persona recibe la versión nueva
al recargar la página.

### Compatibilidad entre versiones

Como no hay servidor, conviven versiones distintas (la de quien aún no ha
recargado, por ejemplo). Para que una anterior siga funcionando con una nueva:

- Los tipos de evento (`Payload`) y de mensaje de red (`Msg`) nuevos se
  añaden siempre al final, y los que ya existen no se cambian nunca.
- Lo que una versión no entiende lo guarda sin leer, avisa de que hay que
  actualizar y lo aplica al arrancar la versión nueva.
- Al añadir cualquiera de los dos, se sube `PROTO_VERSION`.

## Pruebas

```bash
cargo test -p friendzz-core
```

Levantan varios nodos reales en la misma máquina, sin relay ni internet.

### Probar la interfaz con un nodo fuera del navegador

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
  Esa persona es la dueña y nombra administradores, que también gestionan los
  canales. Puede invitar cualquier miembro, salvo que se cierren las
  invitaciones. Cada cual puede revocar las suyas.
- **Moderación:** la dueña y los administradores pueden silenciar a un miembro
  y quitar mensajes ajenos (los de la dueña, solo ella). Expulsar y vetar es
  cosa de la dueña: quien es expulsado puede volver con otra invitación; quien
  está vetado, no.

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
- **Voz:** el audio (Opus, 48 kHz mono) va de cada participante a los demás
  del canal, hasta 8, en datagramas QUIC cifrados otra vez con una clave
  propia de cada conexión. No se guarda nada.
- **En disco:** la base de datos se cifra con SQLCipher y se guarda en el
  almacenamiento privado del sitio (OPFS). La clave está en el mismo
  navegador: protege si alguien copia los datos, no si usa ese navegador.
- **Tu IP:** una página no puede abrir conexiones directas, así que todo pasa
  siempre por el relay. Los contactos no ven tu IP; el relay sí la ve, pero no
  el contenido.

## Limitaciones conocidas

- Los nombres de servidores y canales y la lista de miembros no van cifrados
  por mensaje (sí por el canal).
- Las claves antiguas de los mensajes se conservan para que quien entra
  después lea el historial: si te roban el equipo desbloqueado, se lee todo.
- Al cifrar una base antigua, restos de los datos en claro pueden quedar en
  bloques libres del disco.
- Quien conoce tu código de contacto puede escribirte; no hay bloqueo.
- Quien sale de un servidor, o es expulsado o vetado, deja de recibir lo nuevo,
  pero conserva todo lo que ya había recibido.
- Los datos viven en el navegador de cada persona y no hay copia: si se borran
  los datos del sitio, se pierden el perfil y los mensajes.
- Cada miembro se conecta con todos los demás, lo que no escala a servidores
  grandes.
- Solo puedes editar tus propios mensajes.
- Eliminar un mensaje lo quita de la vista, pero el evento original sigue en
  el registro de cada nodo.
- Los adjuntos van de uno en uno, hasta 100 MB, y los vídeos solo se
  reproducen cuando han terminado de descargarse.
- Quien está en un canal de voz y a qué hora no va cifrado por mensaje (sí por
  el canal). La voz y el vídeo pasan por el relay, así que llegan con algo más
  de retraso, y el vídeo es modesto: cámara a 360p y pantalla a 720p.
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
