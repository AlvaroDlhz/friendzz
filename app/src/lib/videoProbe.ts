// Prueba de lo que la vista web de este equipo sabe hacer con vídeo: cámara,
// compresión y descompresión a 1080p y 60 fps. Su informe decide por dónde se
// construyen las videollamadas; no forma parte de ellas.

import { t } from './i18n.svelte';
import { inTauri } from './api';

const WIDTH = 1920;
const HEIGHT = 1080;
const FPS = 60;
const BITRATE = 8_000_000;
/** Imágenes que se comprimen en cada medición: dos segundos de vídeo. */
const FRAMES = 120;
/** Lo más que se espera a cada paso antes de darlo por colgado. */
const STEP_TIMEOUT = 15_000;

// H.264 se prueba en sus dos empaquetados: no toda vista web descomprime ambos.
const CODECS: { name: string; codec: string; avc?: 'annexb' | 'avc' }[] = [
  { name: 'H.264 annexb', codec: 'avc1.64002A', avc: 'annexb' },
  { name: 'H.264 avc', codec: 'avc1.64002A', avc: 'avc' },
  { name: 'VP8', codec: 'vp8' },
  { name: 'VP9', codec: 'vp09.00.41.08' },
  { name: 'AV1', codec: 'av01.0.09M.08' },
  { name: 'H.265', codec: 'hvc1.1.6.L123.B0' },
];
const MODES: { label: string; value: HardwareAcceleration }[] = [
  { label: 'hardware', value: 'prefer-hardware' },
  { label: 'software', value: 'prefer-software' },
];

function timeout<T>(promise: Promise<T>, ms: number, what: string): Promise<T> {
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`sin respuesta en ${ms / 1000} s (${what})`)), ms);
    promise.then(
      (value) => {
        clearTimeout(timer);
        resolve(value);
      },
      (e) => {
        clearTimeout(timer);
        reject(e);
      },
    );
  });
}

const text = (e: unknown) => (e instanceof Error ? `${e.name}: ${e.message}` : String(e));
const yes = (on: boolean) => (on ? 'sí' : 'NO');

function encoderConfig(codec: (typeof CODECS)[number], mode: HardwareAcceleration): VideoEncoderConfig {
  return {
    codec: codec.codec,
    width: WIDTH,
    height: HEIGHT,
    framerate: FPS,
    bitrate: BITRATE,
    latencyMode: 'realtime',
    hardwareAcceleration: mode,
    ...(codec.avc ? { avc: { format: codec.avc } } : {}),
  };
}

/** Imagen de prueba con movimiento y detalle, para que comprimir cueste. */
function painter() {
  const canvas = document.createElement('canvas');
  canvas.width = WIDTH;
  canvas.height = HEIGHT;
  const ctx = canvas.getContext('2d', { alpha: false })!;
  return {
    canvas,
    draw(i: number) {
      const shade = ctx.createLinearGradient(0, 0, WIDTH, HEIGHT);
      shade.addColorStop(0, `hsl(${(i * 3) % 360} 60% 35%)`);
      shade.addColorStop(1, `hsl(${(i * 3 + 120) % 360} 60% 20%)`);
      ctx.fillStyle = shade;
      ctx.fillRect(0, 0, WIDTH, HEIGHT);
      for (let n = 0; n < 40; n++) {
        ctx.fillStyle = `hsl(${(n * 37 + i * 5) % 360} 80% 60%)`;
        const x = (n * 211 + i * (4 + (n % 7))) % WIDTH;
        const y = (n * 97 + i * (2 + (n % 5))) % HEIGHT;
        ctx.fillRect(x, y, 90, 90);
      }
      ctx.fillStyle = '#fff';
      ctx.font = '64px sans-serif';
      ctx.fillText(`friendzz ${i}`, 80, 120);
    },
  };
}

interface Encoded {
  chunks: EncodedVideoChunk[];
  config: VideoDecoderConfig | null;
  fps: number;
  mbps: number;
}

async function encode(config: VideoEncoderConfig): Promise<Encoded> {
  const chunks: EncodedVideoChunk[] = [];
  let decoderConfig: VideoDecoderConfig | null = null;
  let failure: unknown = null;
  const encoder = new VideoEncoder({
    output(chunk, meta) {
      chunks.push(chunk);
      if (meta?.decoderConfig) decoderConfig = meta.decoderConfig;
    },
    error(e) {
      failure = e;
    },
  });
  encoder.configure(config);
  const { canvas, draw } = painter();
  const started = performance.now();
  try {
    for (let i = 0; i < FRAMES; i++) {
      if (failure) throw failure;
      draw(i);
      const frame = new VideoFrame(canvas, { timestamp: Math.round((i * 1e6) / FPS) });
      encoder.encode(frame, { keyFrame: i % FPS === 0 });
      frame.close();
      // Sin esperar, las imágenes se amontonan y la medida no vale.
      while (encoder.encodeQueueSize > 2) {
        if (failure) throw failure;
        if (performance.now() - started > STEP_TIMEOUT) throw new Error('demasiado lento');
        await new Promise((r) => setTimeout(r, 1));
      }
    }
    await timeout(encoder.flush(), STEP_TIMEOUT, 'terminar de comprimir');
    if (failure) throw failure;
  } finally {
    if (encoder.state !== 'closed') encoder.close();
  }
  const seconds = (performance.now() - started) / 1000;
  const bytes = chunks.reduce((sum, c) => sum + c.byteLength, 0);
  return {
    chunks,
    config: decoderConfig,
    fps: chunks.length / seconds,
    mbps: (bytes * 8) / (FRAMES / FPS) / 1e6,
  };
}

async function decode(encoded: Encoded, codec: string, mode: HardwareAcceleration): Promise<number> {
  let shown = 0;
  let failure: unknown = null;
  const decoder = new VideoDecoder({
    output(frame) {
      shown++;
      frame.close();
    },
    error(e) {
      failure = e;
    },
  });
  const started = performance.now();
  try {
    decoder.configure({
      ...(encoded.config ?? { codec }),
      hardwareAcceleration: mode,
      optimizeForLatency: true,
    });
    for (const chunk of encoded.chunks) {
      if (failure) throw failure;
      decoder.decode(chunk);
      while (decoder.decodeQueueSize > 4) {
        if (failure) throw failure;
        if (performance.now() - started > STEP_TIMEOUT) throw new Error('demasiado lento');
        await new Promise((r) => setTimeout(r, 1));
      }
    }
    await timeout(decoder.flush(), STEP_TIMEOUT, 'terminar de descomprimir');
    if (failure) throw failure;
  } finally {
    if (decoder.state !== 'closed') decoder.close();
  }
  if (shown === 0) throw new Error('no salió ninguna imagen');
  return shown / ((performance.now() - started) / 1000);
}

/** Cuántas imágenes por segundo entrega de verdad la cámara. */
async function cameraRate(stream: MediaStream): Promise<number | null> {
  const video = document.createElement('video');
  video.muted = true;
  video.playsInline = true;
  video.srcObject = stream;
  try {
    await timeout(video.play(), 5000, 'reproducir la cámara');
    if (!('requestVideoFrameCallback' in video)) return null;
    let frames = 0;
    let running = true;
    const count = () => {
      if (!running) return;
      frames++;
      video.requestVideoFrameCallback(count);
    };
    video.requestVideoFrameCallback(count);
    const started = performance.now();
    await new Promise((r) => setTimeout(r, 2000));
    running = false;
    return frames / ((performance.now() - started) / 1000);
  } finally {
    video.pause();
    video.srcObject = null;
  }
}

/**
 * Hace la prueba entera y devuelve el informe en texto. `step` recibe en qué
 * va, para enseñarlo mientras dura.
 */
export async function probeVideo(step: (doing: string) => void): Promise<string> {
  const out: string[] = [];
  const line = (s = '') => out.push(s);
  const has = (name: string) => name in window;

  line('PRUEBA DE VÍDEO DE FRIENDZZ');
  line(`Objetivo: ${WIDTH}x${HEIGHT} a ${FPS} fps, ${BITRATE / 1e6} Mbps`);
  line();
  line('== Entorno ==');
  line(`Vista: ${inTauri ? 'app (Tauri)' : 'navegador'}`);
  line(`Agente: ${navigator.userAgent}`);
  line(`Contexto seguro: ${yes(window.isSecureContext)}`);
  line(`Núcleos: ${navigator.hardwareConcurrency ?? '?'}`);
  line(`Pantalla: ${screen.width}x${screen.height} @${window.devicePixelRatio}x`);
  line();

  line('== Funciones disponibles ==');
  const media = navigator.mediaDevices;
  line(`Cámara (getUserMedia): ${yes(!!media?.getUserMedia)}`);
  line(`Pantalla (getDisplayMedia): ${yes(!!media?.getDisplayMedia)}`);
  for (const name of [
    'VideoEncoder',
    'VideoDecoder',
    'VideoFrame',
    'MediaStreamTrackProcessor',
    'MediaStreamTrackGenerator',
    'OffscreenCanvas',
    'RTCPeerConnection',
    'RTCRtpScriptTransform',
  ]) {
    line(`${name}: ${yes(has(name))}`);
  }
  line();

  line('== Cámara ==');
  if (!media?.getUserMedia) {
    line('La vista web no ofrece acceso a la cámara.');
  } else {
    step(t('Pidiendo la cámara…'));
    let stream: MediaStream | null = null;
    try {
      stream = await timeout(
        media.getUserMedia({
          video: { width: { ideal: WIDTH }, height: { ideal: HEIGHT }, frameRate: { ideal: FPS } },
          audio: false,
        }),
        STEP_TIMEOUT,
        'permiso de cámara',
      );
      const track = stream.getVideoTracks()[0];
      const got = track.getSettings();
      line(`Nombre: ${track.label || '(sin nombre)'}`);
      line(`Entrega: ${got.width}x${got.height} a ${got.frameRate?.toFixed(0) ?? '?'} fps (según la cámara)`);
      const caps = track.getCapabilities?.();
      if (caps) {
        line(
          `Máximo: ${caps.width?.max ?? '?'}x${caps.height?.max ?? '?'} a ${caps.frameRate?.max?.toFixed(0) ?? '?'} fps`,
        );
      }
      step(t('Midiendo la cámara…'));
      const rate = await cameraRate(stream).catch(() => null);
      line(`Medido: ${rate === null ? 'no se pudo medir' : `${rate.toFixed(1)} fps`}`);
    } catch (e) {
      line(`No se pudo abrir: ${text(e)}`);
    } finally {
      stream?.getTracks().forEach((t) => t.stop());
    }
    try {
      const devices = await media.enumerateDevices();
      line(`Cámaras detectadas: ${devices.filter((d) => d.kind === 'videoinput').length}`);
    } catch (e) {
      line(`No se pudieron listar: ${text(e)}`);
    }
  }
  line();

  line('== Compresión y descompresión a 1080p60 ==');
  if (!has('VideoEncoder') || !has('VideoDecoder') || !has('VideoFrame')) {
    line('La vista web no tiene WebCodecs: no puede comprimir ni descomprimir vídeo por sí misma.');
  } else {
    line(`Cada medida comprime ${FRAMES} imágenes de prueba; hace falta llegar a ${FPS} fps.`);
    for (const codec of CODECS) {
      for (const mode of MODES) {
        const tag = `${codec.name} (${mode.label})`;
        step(t('Probando {what}…', { what: tag }));
        const config = encoderConfig(codec, mode.value);
        let canEncode = false;
        let canDecode = false;
        try {
          canEncode = !!(await timeout(VideoEncoder.isConfigSupported(config), 5000, tag)).supported;
        } catch {
          canEncode = false;
        }
        try {
          canDecode = !!(
            await timeout(
              VideoDecoder.isConfigSupported({
                codec: codec.codec,
                codedWidth: WIDTH,
                codedHeight: HEIGHT,
                hardwareAcceleration: mode.value,
              }),
              5000,
              tag,
            )
          ).supported;
        } catch {
          canDecode = false;
        }
        if (!canEncode) {
          line(`${tag}: comprimir NO · descomprimir ${yes(canDecode)}`);
          continue;
        }
        try {
          const encoded = await encode(config);
          let shown = 'NO';
          if (canDecode) {
            try {
              shown = `${(await decode(encoded, codec.codec, mode.value)).toFixed(0)} fps`;
            } catch (e) {
              shown = `falló (${text(e)})`;
            }
          }
          line(
            `${tag}: comprimir ${encoded.fps.toFixed(0)} fps, ${encoded.mbps.toFixed(1)} Mbps · descomprimir ${shown}`,
          );
        } catch (e) {
          line(`${tag}: comprimir falló (${text(e)}) · descomprimir ${yes(canDecode)}`);
        }
      }
    }
    // Referencia: lo que tarda solo dibujar la imagen de prueba, que va
    // incluido en las cifras de comprimir.
    const { draw } = painter();
    const started = performance.now();
    for (let i = 0; i < FRAMES; i++) draw(i);
    const drawFps = FRAMES / ((performance.now() - started) / 1000);
    line(`Solo dibujar la imagen de prueba: ${drawFps.toFixed(0)} fps (techo de las cifras de comprimir)`);
  }
  line();
  line(`Hecho: ${new Date().toISOString()}`);
  return out.join('\n');
}
