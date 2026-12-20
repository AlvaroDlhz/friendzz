# friendzz

[English](README.md) · **Español**

friendzz es un chat de grupos de código abierto, cifrado de extremo a extremo y
sin servidor central: servidores, canales, voz y vídeo, en tu navegador. Cada
pestaña abierta es un nodo que guarda sus propios datos cifrados y se
sincroniza con las personas con las que hablas, a través de un relay que no
puede leerlos.

**Pruébalo: <https://friendzz-gamma.vercel.app>** — sin instalar nada, sin
correo y sin número de teléfono.

![Un canal con mensajes, una foto, reacciones y una encuesta](docs/images/chat-es.webp)

> [!WARNING]
> friendzz es joven y **nadie de fuera del proyecto ha auditado su
> seguridad**. No te fíes de él si una filtración puede poner a alguien en
> peligro. Lee antes [lo que no protege](#lo-que-no-protege).

## Qué hace hoy

- **Mensajes directos y servidores** con canales, respuestas, conversaciones,
  edición, reacciones, menciones, encuestas, stickers y GIF.
- **Archivos** de hasta 100 MB cada uno, con visor de fotos y vídeos.
- **Canales de voz y de vídeo** para hasta 8 personas, con cámara y pantalla
  compartida.
- **Herramientas compartidas en cada canal:**
  - un **tablero** para dibujar entre todos,
  - una **wiki** cuyos artículos validan los miembros, y que también guarda
    **skills** (instrucciones en Markdown para asistentes de IA),
  - **tareas** y un **calendario**,
  - un **conversor** de imágenes, PDF, Word (a PDF o texto) y Markdown que trabaja
    dentro del navegador, sin subir el archivo a ningún sitio.
- **Moderación:** administradores, silencios, expulsiones y vetos, e
  invitaciones que caducan o se pueden revocar.
- **Seis idiomas:** español, inglés, francés, alemán, italiano y portugués.

| Tablero | Wiki |
| --- | --- |
| ![Un tablero con una ruta dibujada a mano y una imagen](docs/images/board-es.webp) | ![Un artículo de la wiki validado por dos personas](docs/images/wiki-es.webp) |

## Dónde funciona

| Navegador | Estado |
| --- | --- |
| Chrome y Edge en computadora | Compatible |
| Firefox y Safari | Sin probar todavía. [Cuéntanos cómo te va](CONTRIBUTING.md) |
| Teléfonos y tabletas | No compatible, ni está previsto |

Solo puede haber una pestaña de friendzz abierta a la vez en cada navegador.

## Lo que no protege

- **No hay copia de seguridad.** Tu perfil y tus mensajes solo están en tu
  navegador. Si borras los datos del sitio, se pierden y nadie puede
  recuperarlos.
- **Un perfil por navegador.** No puedes usar el mismo en dos computadoras.
- **Quien use tu navegador puede leerlo todo.** La base de datos está cifrada,
  pero su clave está en ese mismo navegador.
- **Todos los canales de un servidor están abiertos a todos sus miembros.** No
  hay canales privados.
- **Quien se va, o es expulsado, conserva lo que ya había recibido.**
- **El relay ve tu dirección IP** y quién se conecta con quién, pero no lo que
  escribes. Hoy es el relay público de [iroh](https://iroh.computer), de sus
  creadores. Tus contactos no ven tu IP.
- **Los nombres de servidores y canales y las listas de miembros** no van tan
  protegidos como los mensajes.
- **Te fías de la web.** Como en cualquier aplicación web, el código que se
  ejecuta es el de la página que cargas.

La lista completa, y cómo funciona el cifrado, está en
[How friendzz works](docs/how-it-works.md), en inglés. Para avisar de un fallo
de seguridad, mira [SECURITY.md](SECURITY.md): nunca en un issue público.

## Probarlo en tu computadora

Necesitas Rust (estable), Node 24, pnpm 11 y unas herramientas para compilar el
nodo a WebAssembly. Las órdenes exactas para instalarlas están en
[CONTRIBUTING.md](CONTRIBUTING.md#setting-up).

```bash
git clone https://github.com/AlvaroDlhz/friendzz.git
cd friendzz
pnpm --dir app install
app/scripts/build-wasm.sh --dev   # el nodo, a WebAssembly
pnpm --dir app dev                # http://localhost:5173
```

La primera compilación tarda. Para hablar contigo, abre también
`http://127.0.0.1:5173`: cada dirección es una persona distinta.

## Echar una mano

No hace falta saber Rust, y puedes escribir en español o en inglés.

- Empieza por un [`good first issue`](https://github.com/AlvaroDlhz/friendzz/labels/good%20first%20issue).
- Repasa la traducción de tu idioma.
- Cuéntanos cómo funciona en Firefox o Safari.
- Pregunta lo que quieras en [Discussions](https://github.com/AlvaroDlhz/friendzz/discussions).

[CONTRIBUTING.md](CONTRIBUTING.md) explica lo demás. Quien participa acepta el
[código de conducta](CODE_OF_CONDUCT.md).

## Licencia

[MIT](LICENSE-MIT) o [Apache 2.0](LICENSE-APACHE), a tu elección.
