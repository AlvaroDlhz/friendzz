// friendzz en el navegador: sirve los adjuntos a la propia página.
//
// Los archivos viven en el nodo, dentro de un worker, así que no tienen una
// dirección que un <img> o un <video> puedan pedir. Este service worker
// atiende `archivo/<id>`: le pide el tramo a la pestaña que lo quiere, que
// se lo pide al nodo, y lo devuelve como una respuesta normal, con tramos
// para que un vídeo largo no se cargue entero.

const PREFIX = new URL('archivo/', self.registration.scope).pathname;
const WAIT_MS = 30_000;

self.addEventListener('install', () => self.skipWaiting());
self.addEventListener('activate', (event) => event.waitUntil(self.clients.claim()));
// Una pestaña que se abrió sin pasar por aquí (recarga forzada) lo pide.
self.addEventListener('message', (event) => {
  if (event.data === 'claim') event.waitUntil(self.clients.claim());
});

// Avisos del sistema donde la página no puede crearlos (iPad y Android): los
// enseña este service worker y, al pulsarlos, lleva a la conversación. `data`
// es el destino tal como lo entiende `notices.svelte.ts`.
self.addEventListener('notificationclick', (event) => {
  event.notification.close();
  event.waitUntil(openNotice(event.notification.data));
});

async function openNotice(target) {
  const pages = await self.clients.matchAll({ type: 'window', includeUncontrolled: true });
  if (pages.length === 0) {
    // La página se cerró: se abre con el destino tras la almohadilla, que no
    // sale hacia el servidor. La página lo quita al leerlo.
    const hash = `#aviso=${encodeURIComponent(String(target))}`;
    await self.clients.openWindow(self.registration.scope + hash);
    return;
  }
  // Con varias pestañas solo una tiene el nodo en marcha; las demás no escuchan.
  for (const page of pages) page.postMessage({ kind: 'friendzz-notice', target });
  await pages[0].focus().catch(() => {});
}

self.addEventListener('fetch', (event) => {
  const url = new URL(event.request.url);
  if (url.origin !== self.location.origin || !url.pathname.startsWith(PREFIX)) return;
  const id = url.pathname.slice(PREFIX.length);
  event.respondWith(serve(event, id));
});

function empty(status) {
  return new Response(null, { status });
}

async function serve(event, id) {
  if (!/^[0-9a-f]{64}$/.test(id) || event.request.method !== 'GET') return empty(404);
  const client =
    (event.clientId && (await self.clients.get(event.clientId))) ||
    (await self.clients.matchAll({ type: 'window' }))[0];
  if (!client) return empty(503);

  const channel = new MessageChannel();
  const answer = new Promise((resolve) => {
    channel.port1.onmessage = (m) => resolve(m.data);
    setTimeout(() => resolve({ ok: false, error: 'sin respuesta' }), WAIT_MS);
  });
  const range = event.request.headers.get('Range');
  client.postMessage({ kind: 'friendzz-file', id, range }, [channel.port2]);
  const res = await answer;
  channel.port1.close();
  if (!res.ok) return empty(/tramo/.test(res.error) ? 416 : 404);

  const headers = {
    'Content-Type': res.mime,
    'Content-Length': String(res.body.byteLength),
    'Accept-Ranges': 'bytes',
    'X-Content-Type-Options': 'nosniff',
    // Si alguien lo abre como página, que no pueda ejecutar nada.
    'Content-Security-Policy': "default-src 'none'; img-src 'self'; media-src 'self'; sandbox",
    'Cache-Control': 'no-store',
  };
  if (res.status === 206) headers['Content-Range'] = `bytes ${res.from}-${res.to}/${res.size}`;
  return new Response(res.body, { status: res.status, headers });
}
