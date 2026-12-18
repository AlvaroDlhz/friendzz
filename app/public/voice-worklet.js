// friendzz en el navegador: el procesador de audio de las llamadas.
//
// Corre en el hilo de audio del navegador (ver src/lib/web/audio.ts): manda
// el micrófono al nodo en tramas de 20 ms y reproduce lo que el nodo le
// envía, todo mono a 48 kHz. Es un archivo aparte, y no un Blob, para que la
// política de seguridad del sitio no tenga que admitir scripts de Blob.

const FRAME = 960;
// Lo que se deja acumular para reproducir (200 ms); lo que sobra se tira.
const MAX_QUEUE = 9600;
class FriendzzVoice extends AudioWorkletProcessor {
  constructor() {
    super();
    this.link = null;
    this.mic = new Float32Array(FRAME);
    this.filled = 0;
    this.queue = [];
    this.offset = 0;
    this.queued = 0;
    this.port.onmessage = (e) => {
      if (e.data === 'stop') {
        this.link?.close();
        this.link = null;
        return;
      }
      this.link = e.data;
      this.link.onmessage = (m) => {
        this.queue.push(m.data);
        this.queued += m.data.length;
        while (this.queued > MAX_QUEUE && this.queue.length > 1) {
          this.queued -= this.queue.shift().length - this.offset;
          this.offset = 0;
        }
      };
    };
  }
  process(inputs, outputs) {
    const input = inputs[0] && inputs[0][0];
    if (input && this.link) {
      let i = 0;
      while (i < input.length) {
        const n = Math.min(input.length - i, FRAME - this.filled);
        this.mic.set(input.subarray(i, i + n), this.filled);
        this.filled += n;
        i += n;
        if (this.filled === FRAME) {
          this.link.postMessage(this.mic, [this.mic.buffer]);
          this.mic = new Float32Array(FRAME);
          this.filled = 0;
        }
      }
    }
    const out = outputs[0][0];
    let j = 0;
    while (j < out.length && this.queue.length) {
      const head = this.queue[0];
      const n = Math.min(out.length - j, head.length - this.offset);
      out.set(head.subarray(this.offset, this.offset + n), j);
      j += n;
      this.offset += n;
      this.queued -= n;
      if (this.offset === head.length) {
        this.queue.shift();
        this.offset = 0;
      }
    }
    out.fill(0, j);
    return true;
  }
}
registerProcessor('friendzz-voice', FriendzzVoice);
