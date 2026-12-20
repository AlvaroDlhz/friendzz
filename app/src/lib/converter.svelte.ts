// El conversor de archivos de cada chat. Vive fuera de la pantalla para que
// cambiar de pestaña no pare ni pierda una conversión. Nada se guarda: al
// recargar se vacía.
import { t } from './i18n.svelte';
import { app } from './state.svelte';
import {
  ConvertError,
  detect,
  isImage,
  LIMITS,
  MIME,
  stem,
  targets,
  type Quality,
  type Source,
  type Target,
} from './convert/formats';
import { convertImage, imagesToPdf, thumb, type Paper } from './convert/images';
import { zip } from './convert/zip';

export interface Output {
  name: string;
  blob: Blob;
  /** Lo que conviene revisar en él. */
  notes?: string[];
}

export class Job {
  readonly id = crypto.randomUUID();
  readonly file: File;
  source = $state<Source | null>(null);
  to = $state<Target>('png');
  quality = $state<Quality>('medium');
  /** Solo para PDF: «1-3, 7». Vacío son todas. */
  pages = $state('');
  /** Cuántas páginas tiene el PDF, cuando se sabe. */
  total = $state(0);
  state = $state<'checking' | 'ready' | 'queued' | 'working' | 'done' | 'failed' | 'unusable'>('checking');
  /** Miniatura, si es una imagen. */
  thumb = $state('');
  progress = $state(0);
  /** Se están bajando las letras del PDF. */
  downloading = $state(false);
  error = $state('');
  outputs = $state.raw<Output[]>([]);
  abort: AbortController | null = null;

  constructor(file: File) {
    this.file = file;
  }

  get busy() {
    return this.state === 'queued' || this.state === 'working';
  }
  get image() {
    return this.source !== null && isImage(this.source);
  }
}

const isAbort = (e: unknown) => (e as Error)?.name === 'AbortError';

function explain(e: unknown): string {
  if (e instanceof ConvertError) return e.message;
  if (e instanceof RangeError) return t('Al navegador no le queda memoria para esto.');
  // Se borró o cambió en el disco después de elegirlo.
  if ((e as Error)?.name === 'NotReadableError' || (e as Error)?.name === 'NotFoundError') {
    return t('Ya no se puede leer el archivo. Vuelve a añadirlo.');
  }
  console.error(e);
  return t('No se pudo convertir.');
}

export class Converter {
  #chat: string;

  constructor(chat: string) {
    this.#chat = chat;
  }

  jobs = $state<Job[]>([]);
  /** Las imágenes que van a PDF, en un solo archivo. */
  join = $state(true);
  paper = $state<Paper>('a4');
  /** El PDF que las junta: es una conversión más, pero de varias. */
  joined = $state<Output | null>(null);
  #running = false;
  /** Se miran de uno en uno, que abrir muchas imágenes a la vez pesa. */
  #checks: Promise<void> = Promise.resolve();

  // Con `get` y no con `$derived`: un `$derived` pertenece a la pantalla que lo
  // creó y se queda congelado al cerrarla, y esto sigue trabajando sin ella.

  /** Las imágenes que saldrían juntas, en su orden. */
  get group(): Job[] {
    return this.join ? this.jobs.filter((j) => j.image && j.to === 'pdf' && j.state !== 'unusable') : [];
  }
  get busy(): boolean {
    return this.jobs.some((j) => j.busy);
  }
  get pending(): Job[] {
    return this.jobs.filter((j) => j.state === 'ready' || j.state === 'failed');
  }
  get results(): Output[] {
    return [
      ...(this.joined ? [this.joined] : []),
      ...this.jobs.flatMap((j) => (j.state === 'done' ? j.outputs : [])),
    ];
  }

  /** Añade archivos. Devuelve cuántos no cupieron en la lista. */
  add(files: File[]): number {
    const room = Math.max(0, LIMITS.files - this.jobs.length);
    for (const file of files.slice(0, room)) {
      const job = new Job(file);
      this.jobs.push(job);
      this.#checks = this.#checks.then(() => this.#check(job));
    }
    return Math.max(0, files.length - room);
  }

  async #check(job: Job) {
    try {
      const source = await detect(job.file);
      if (isImage(source)) job.thumb = await thumb(job.file, source);
      if (source === 'pdf') {
        const { countPages } = await import('./convert/pdf');
        job.total = await countPages(job.file, new AbortController().signal);
      }
      job.source = source;
      job.to = targets(source)[0];
      job.state = 'ready';
    } catch (e) {
      job.error = explain(e);
      job.state = 'unusable';
    }
  }

  /** Al cambiar una opción, lo ya convertido deja de valer. */
  touch(job: Job) {
    if (job.busy) return;
    if (job.image) this.joined = null;
    if (job.state === 'done' || job.state === 'failed') {
      job.state = 'ready';
      job.outputs = [];
      job.error = '';
    }
  }

  /** Cambian las opciones del PDF que junta imágenes. */
  touchGroup() {
    for (const job of this.jobs) if (job.image && job.to === 'pdf') this.touch(job);
    this.joined = null;
  }

  remove(job: Job) {
    job.abort?.abort();
    if (this.group.includes(job)) this.touchGroup();
    this.jobs = this.jobs.filter((j) => j !== job);
  }

  clear() {
    for (const job of this.jobs) job.abort?.abort();
    this.jobs = [];
    this.joined = null;
  }

  /** Pone `job` en el sitio de la imagen que está `by` puestos más allá. */
  move(job: Job, by: number) {
    const other = this.group[this.group.indexOf(job) + by];
    if (other) this.place(job, other);
  }

  place(job: Job, target: Job) {
    if (job === target) return;
    const list = [...this.jobs];
    const to = list.indexOf(target);
    list.splice(list.indexOf(job), 1);
    list.splice(to, 0, job);
    this.touchGroup();
    this.jobs = list;
  }

  cancel(job: Job) {
    if (job.state === 'queued') job.state = 'ready';
    job.abort?.abort();
  }

  start(only?: Job) {
    const list = only ? [only, ...(this.group.includes(only) ? this.group : [])] : this.pending;
    const group = this.group;
    for (const job of new Set(list)) {
      // Si falta una del grupo, el PDF se hace entero otra vez.
      if (job.state === 'ready' || job.state === 'failed') job.state = 'queued';
    }
    if (group.some((j) => j.state === 'queued')) {
      for (const job of group) if (!job.busy) job.state = 'queued';
    }
    void this.#run();
  }

  /** De uno en uno: varios a la vez se disputarían la memoria. */
  async #run() {
    if (this.#running) return;
    this.#running = true;
    try {
      for (;;) {
        const job = this.jobs.find((j) => j.state === 'queued');
        if (!job) {
          // Quien se fue a otra pantalla se entera de que ya está.
          if (this.results.length > 0 && (app.tab !== 'converter' || app.chatKey !== this.#chat)) {
            app.notify(t('Conversión terminada. Está en el conversor.'));
          }
          return;
        }
        if (this.group.includes(job)) await this.#runGroup();
        else await this.#one(job);
      }
    } finally {
      this.#running = false;
    }
  }

  async #one(job: Job) {
    const abort = (job.abort = new AbortController());
    job.state = 'working';
    job.progress = 0;
    job.error = '';
    try {
      job.outputs = await this.#convert(job, (f) => (job.progress = f), abort.signal);
      job.state = 'done';
    } catch (e) {
      if (isAbort(e) || abort.signal.aborted) job.state = 'ready';
      else {
        job.error = explain(e);
        job.state = 'failed';
      }
    } finally {
      job.abort = null;
      job.downloading = false;
    }
  }

  async #convert(job: Job, progress: (f: number) => void, signal: AbortSignal): Promise<Output[]> {
    const { file, source, to } = job;
    const name = stem(file.name);
    const text = (body: string) => [{ name: `${name}.${to}`, blob: new Blob([body], { type: MIME[to] }) }];
    if (source === 'pdf') {
      const pdf = await import('./convert/pdf');
      if (to === 'txt') return text(await pdf.pdfText(file, job.pages, progress, signal));
      const pages = await pdf.pdfToImages(file, to as 'png' | 'jpg', job.quality, job.pages, progress, signal);
      return pages.map(({ page, total, blob }) => ({
        name:
          total === 1 ? `${name}.${to}` : `${name}-${String(page).padStart(String(total).length, '0')}.${to}`,
        blob,
      }));
    }
    if (source === 'docx' && to === 'pdf') {
      const { wordToPdf } = await import('./convert/wordpdf').catch(() => {
        throw new ConvertError(t('No se pudo descargar el conversor de Word. Comprueba la conexión y vuelve a probar.'));
      });
      const { blob, notes } = await wordToPdf(file, name, progress, (busy) => (job.downloading = busy), signal);
      return [{ name: `${name}.pdf`, blob, notes }];
    }
    if (source === 'docx') return text(await (await import('./convert/docx')).docxText(file));
    if (source === 'md') {
      if (file.size > LIMITS.text) {
        throw new ConvertError(t('Es demasiado grande: caben hasta {n} MB.', { n: LIMITS.text / 1048576 }));
      }
      const md = await import('./convert/markdown');
      const body = await file.text();
      return text(to === 'html' ? md.markdownHtml(body, name) : md.markdownText(body));
    }
    if (to === 'pdf') {
      const blob = await imagesToPdf([{ file, source: source! }], this.paper, progress, signal);
      return [{ name: `${name}.pdf`, blob }];
    }
    const blob = await convertImage(file, source!, to as 'png' | 'jpg' | 'webp', job.quality, signal);
    return [{ name: `${name}.${to}`, blob }];
  }

  async #runGroup() {
    const group = this.group;
    const abort = new AbortController();
    for (const job of group) {
      job.abort = abort;
      job.state = 'working';
      job.progress = 0;
      job.error = '';
    }
    let at = 0;
    try {
      const blob = await imagesToPdf(
        group.map((j) => ({ file: j.file, source: j.source! })),
        this.paper,
        (f) => {
          at = Math.round(f * group.length);
          for (const job of group.slice(0, at)) job.progress = 1;
        },
        abort.signal,
      );
      this.joined = { name: `${stem(group[0].file.name)}.pdf`, blob };
      for (const job of group) job.state = 'done';
    } catch (e) {
      const stopped = isAbort(e) || abort.signal.aborted;
      for (const job of group) job.state = 'ready';
      // El fallo es de una imagen: que se vea en la suya.
      if (!stopped && group[at]) {
        group[at].error = explain(e);
        group[at].state = 'failed';
      }
    } finally {
      for (const job of group) job.abort = null;
    }
  }
}

const open = new Map<string, Converter>();

/** El conversor de un chat, con lo que se dejó a medias. */
export function converterOf(chat: string): Converter {
  let found = open.get(chat);
  if (!found) open.set(chat, (found = new Converter(chat)));
  return found;
}

// Recargar o cerrar sí para lo que esté en marcha: que el navegador pregunte.
addEventListener('beforeunload', (e) => {
  if ([...open.values()].some((c) => c.busy)) e.preventDefault();
});

/** Un archivo tal cual; varios, en un ZIP. */
export async function bundle(outputs: Output[], name: string): Promise<Output> {
  return outputs.length === 1 ? outputs[0] : { name: `${name}.zip`, blob: await zip(outputs) };
}

export function save({ name, blob }: Output) {
  const url = URL.createObjectURL(blob);
  const link = document.createElement('a');
  link.href = url;
  link.download = name;
  link.click();
  setTimeout(() => URL.revokeObjectURL(url), 60_000);
}
