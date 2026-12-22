// El audio de las llamadas en el navegador.
//
// El nodo vive en un worker, que no puede usar micrófono ni altavoces. La
// página los abre con Web Audio y conecta su procesador de audio con el nodo
// por un `MessageChannel`: el micrófono sale en tramas de 20 ms y lo que hay
// que oír llega igual, mono a 48 kHz.

const RATE = 48_000;


interface Running {
  ctx: AudioContext;
  node: AudioWorkletNode;
  mic: MediaStream | null;
  speaker: HTMLAudioElement;
}

let running: Running | null = null;
let starting: Promise<void> | null = null;

type Connect = (port: MessagePort | null, micError: string | null) => void;

let beforeOpen = () => {};

/** Lo que hay que hacer justo antes de abrir el micrófono, como soltarlo. */
export function onAudioOpen(run: () => void) {
  beforeOpen = run;
}

/** Si el micrófono es de una llamada o de su prueba, o se está abriendo para ella. */
export function audioOpen(): boolean {
  return running !== null || starting !== null;
}

/** Abre micrófono y altavoces y los conecta al nodo. Si ya están, nada. */
export function startAudio(connect: Connect): Promise<void> {
  if (running) return Promise.resolve();
  if (!starting) beforeOpen();
  starting ??= open(connect).finally(() => (starting = null));
  return starting;
}

async function open(connect: Connect): Promise<void> {
  const ctx = new AudioContext({ sampleRate: RATE, latencyHint: 'interactive' });
  await ctx.audioWorklet.addModule(`${import.meta.env.BASE_URL}voice-worklet.js`);
  const node = new AudioWorkletNode(ctx, 'friendzz-voice', {
    numberOfInputs: 1,
    numberOfOutputs: 1,
    outputChannelCount: [1],
  });

  let mic: MediaStream | null = null;
  let micError: string | null = null;
  try {
    mic = await navigator.mediaDevices.getUserMedia({
      audio: {
        echoCancellation: true,
        noiseSuppression: true,
        autoGainControl: true,
        channelCount: 1,
      },
    });
    ctx.createMediaStreamSource(mic).connect(node);
  } catch (e) {
    console.warn('micrófono:', e);
    // Ya traducida en la interfaz, como el error del escritorio.
    micError = 'No se pudo abrir el micrófono';
  }

  // Lo que suena pasa por un <audio> y no directo a los altavoces: así el
  // navegador lo tiene en cuenta al quitar el eco del micrófono.
  const out = ctx.createMediaStreamDestination();
  node.connect(out);
  const speaker = new Audio();
  speaker.srcObject = out.stream;
  void speaker.play().catch(() => {});
  if (ctx.state === 'suspended') void ctx.resume().catch(() => {});

  const channel = new MessageChannel();
  node.port.postMessage(channel.port1, [channel.port1]);
  connect(channel.port2, micError);
  running = { ctx, node, mic, speaker };
}

/** Cierra micrófono y altavoces. */
export async function stopAudio(connect: Connect): Promise<void> {
  await starting?.catch(() => {});
  const r = running;
  if (!r) return;
  running = null;
  connect(null, null);
  r.node.port.postMessage('stop');
  r.mic?.getTracks().forEach((t) => t.stop());
  r.speaker.pause();
  r.speaker.srcObject = null;
  await r.ctx.close().catch(() => {});
}
