// Mi cámara y mi pantalla en el navegador.
//
// En el escritorio el nodo abre la cámara y comprime con FFmpeg. Aquí lo
// hace la página: la abre el navegador y la comprime WebCodecs en H.264
// (Annex B), lo mismo que envía el escritorio, así que cualquiera de los
// dos lo muestra igual. El nodo solo numera cada imagen y la envía.

/**
 * Lo que se envía como mucho. En el navegador todo pasa por el relay, que
 * limita lo que deja enviar (no dice cuánto, y lo ajusta), así que el vídeo
 * es más modesto que en el escritorio: cámara a 360p y pantalla a 720p.
 */
const CAMERA = { width: 640, height: 360, fps: 24, bitrate: 500_000 };
const SCREEN = { width: 1280, height: 720, fps: 10, bitrate: 1_000_000 };
/** Una imagen completa cada tanto aunque nadie la pida (como el escritorio). */
const KEY_EVERY_FRAMES = 4;
/** Tiempo mínimo entre dos completas pedidas fuera de turno. */
const KEY_GAP_MS = 700;
/** Si la imagen no cambia (una pantalla quieta), se repite cada tanto. */
const IDLE_MS = 1000;
/** Imágenes que se dejan esperando al compresor antes de saltarse alguna. */
const MAX_QUEUE = 2;

/** Envía una imagen comprimida al nodo; contesta si la siguiente ha de ser completa. */
export type SendFrame = (frame: {
  screen: boolean;
  key: boolean;
  width: number;
  height: number;
  data: Uint8Array;
}) => Promise<boolean>;

class Capture {
  #stream: MediaStream;
  #video: HTMLVideoElement | null = null;
  #canvas: OffscreenCanvas;
  #encoder: VideoEncoder | null = null;
  #width = 0;
  #height = 0;
  #frames = 0;
  #wantKey = true;
  #lastKey = 0;
  #lastFrame = 0;
  #idle: ReturnType<typeof setInterval>;
  #stopped = false;

  constructor(
    stream: MediaStream,
    private screen: boolean,
    private send: SendFrame,
  ) {
    this.#stream = stream;
    this.#canvas = new OffscreenCanvas(2, 2);
    const track = stream.getVideoTracks()[0];
    if ('MediaStreamTrackProcessor' in window && track) {
      // Lee la cámara directamente: sigue aunque la pestaña quede detrás,
      // que es lo normal al compartir otra ventana.
      void this.#read(track);
    } else {
      // Sin eso, a través de un <video>, que solo avanza con la pestaña a la vista.
      const video = document.createElement('video');
      video.muted = true;
      video.playsInline = true;
      video.srcObject = stream;
      void video.play().catch(() => {});
      const tick = () => {
        if (this.#stopped) return;
        if (video.videoWidth > 0) this.#draw(video, video.videoWidth, video.videoHeight);
        video.requestVideoFrameCallback(tick);
      };
      video.requestVideoFrameCallback(tick);
      this.#video = video;
    }
    // Una pantalla quieta no da imágenes nuevas: se repite la última, para
    // quien llegue después y para las completas que se pidan.
    this.#idle = setInterval(() => {
      if (this.#width > 0 && performance.now() - this.#lastFrame > IDLE_MS) this.#emit();
    }, IDLE_MS / 2);
  }

  get fps() {
    return (this.screen ? SCREEN : CAMERA).fps;
  }

  async #read(track: MediaStreamTrack) {
    const Processor = (window as any).MediaStreamTrackProcessor;
    const reader: ReadableStreamDefaultReader<VideoFrame> = new Processor({ track }).readable.getReader();
    const gap = 1000 / this.fps - 2;
    while (!this.#stopped) {
      const { value: frame, done } = await reader.read().catch(() => ({ value: undefined, done: true }));
      if (done || !frame) break;
      try {
        if (performance.now() - this.#lastFrame >= gap) {
          this.#draw(frame, frame.displayWidth, frame.displayHeight);
        }
      } finally {
        frame.close();
      }
    }
    void reader.cancel().catch(() => {});
  }

  /** Lo que mide la imagen al enviarla: cabe en el máximo y es par. */
  #size(w: number, h: number): [number, number] {
    const max = this.screen ? SCREEN : CAMERA;
    const scale = Math.min(1, max.width / w, max.height / h);
    const even = (n: number) => Math.max(2, Math.round((n * scale) / 2) * 2);
    return [even(w), even(h)];
  }

  /** Pasa una imagen de la fuente al lienzo, a su tamaño de envío, y la envía. */
  #draw(source: CanvasImageSource, w: number, h: number) {
    if (this.#stopped || w === 0 || h === 0) return;
    const [width, height] = this.#size(w, h);
    if (width !== this.#width || height !== this.#height || !this.#encoder) {
      if (!this.#open(width, height)) return;
    }
    if (this.#encoder!.encodeQueueSize > MAX_QUEUE) return;
    this.#canvas.getContext('2d')!.drawImage(source, 0, 0, width, height);
    this.#emit();
  }

  /** Comprime lo que hay en el lienzo. */
  #emit() {
    const encoder = this.#encoder;
    if (this.#stopped || !encoder || encoder.state !== 'configured') return;
    if (encoder.encodeQueueSize > MAX_QUEUE) return;
    const now = performance.now();
    this.#lastFrame = now;
    const frame = new VideoFrame(this.#canvas, { timestamp: Math.round(now * 1000) });
    const key =
      this.#frames % (this.fps * KEY_EVERY_FRAMES) === 0 ||
      (this.#wantKey && now - this.#lastKey >= KEY_GAP_MS);
    if (key) {
      this.#wantKey = false;
      this.#lastKey = now;
    }
    this.#frames++;
    try {
      encoder.encode(frame, { keyFrame: key });
    } finally {
      frame.close();
    }
  }

  #open(width: number, height: number): boolean {
    try {
      this.#encoder?.close();
    } catch {
      // Ya estaba cerrado.
    }
    this.#width = width;
    this.#height = height;
    this.#canvas.width = width;
    this.#canvas.height = height;
    this.#frames = 0;
    const encoder = new VideoEncoder({
      output: (chunk) => {
        const data = new Uint8Array(chunk.byteLength);
        chunk.copyTo(data);
        this.send({ screen: this.screen, key: chunk.type === 'key', width, height, data }).then(
          (want) => (this.#wantKey ||= want),
          () => {},
        );
      },
      error: (e) => {
        console.warn('vídeo:', e);
        if (this.#encoder === encoder) this.#encoder = null;
      },
    });
    // Como mucho el caudal fijado; menos si la imagen es más pequeña.
    const max = this.screen ? SCREEN : CAMERA;
    const bitrate = Math.round(
      Math.max(150_000, (max.bitrate * width * height) / (max.width * max.height)),
    );
    encoder.configure({
      // H.264 Baseline, nivel 5.1: el que cualquier descompresor entiende.
      codec: 'avc1.42E033',
      width,
      height,
      bitrate,
      framerate: this.fps,
      latencyMode: 'realtime',
      avc: { format: 'annexb' },
    });
    this.#encoder = encoder;
    return true;
  }

  stop() {
    this.#stopped = true;
    clearInterval(this.#idle);
    this.#stream.getTracks().forEach((t) => t.stop());
    if (this.#video) this.#video.srcObject = null;
    try {
      this.#encoder?.close();
    } catch {
      // Ya estaba cerrado.
    }
    this.#encoder = null;
  }
}

const running: { camera: Capture | null; screen: Capture | null } = { camera: null, screen: null };

/**
 * Abre la cámara (o pide al navegador qué pantalla compartir) y empieza a
 * enviar. Devuelve `false` si la persona canceló la elección de pantalla.
 * `ended` se llama si se corta desde fuera, por ejemplo con el «Dejar de
 * compartir» del propio navegador.
 */
export async function startCapture(
  screen: boolean,
  send: SendFrame,
  ended: () => void,
): Promise<boolean> {
  // Los mismos errores que en el escritorio, ya traducidos en la interfaz.
  const failed = screen ? 'no se pudo leer la pantalla' : 'no se pudo abrir la cámara';
  if (typeof VideoEncoder === 'undefined' || (screen && !navigator.mediaDevices?.getDisplayMedia)) {
    throw new Error(screen ? 'compartir pantalla todavía no funciona en este sistema' : failed);
  }
  stopCapture(screen);
  const max = screen ? SCREEN : CAMERA;
  let stream: MediaStream;
  try {
    stream = screen
      ? await navigator.mediaDevices.getDisplayMedia({
          video: { frameRate: { ideal: max.fps } },
          audio: false,
        })
      : await navigator.mediaDevices.getUserMedia({
          video: {
            width: { ideal: max.width },
            height: { ideal: max.height },
            frameRate: { ideal: max.fps },
          },
          audio: false,
        });
  } catch (e) {
    // Cerrar la ventana de elegir pantalla no es un error.
    if (screen && e instanceof DOMException && e.name === 'NotAllowedError') return false;
    console.warn('vídeo:', e);
    throw new Error(failed);
  }
  const capture = new Capture(stream, screen, send);
  stream.getVideoTracks()[0]?.addEventListener('ended', () => {
    if (running[screen ? 'screen' : 'camera'] !== capture) return;
    stopCapture(screen);
    ended();
  });
  running[screen ? 'screen' : 'camera'] = capture;
  return true;
}

export function stopCapture(screen: boolean) {
  const which = screen ? 'screen' : 'camera';
  running[which]?.stop();
  running[which] = null;
}

export function capturing(screen: boolean): boolean {
  return running[screen ? 'screen' : 'camera'] !== null;
}
