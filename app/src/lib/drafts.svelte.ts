// Lo que se está escribiendo en cada conversación y aún no se ha enviado. El
// texto lo guarda el núcleo en su base cifrada: son mensajes privados y no
// deben quedar en el almacenamiento del navegador. Los archivos preparados solo
// duran lo que la página.
import { call, type Message } from './api';
import type { Staged } from './files.svelte';
import { READY } from './ready';

/** Dónde se escribe: un chat, uno de sus canales o la conversación de algo. */
export interface Place {
  chat: string;
  /** `null` en los mensajes directos. */
  channel: string | null;
  /** El mensaje, la tarea o el artículo del que cuelga la conversación. */
  thread: string | null;
  /**
   * Qué es, si no es un mensaje. En una skill o un artículo, `thread` es el
   * que se cambia, o `null` si es nuevo. El perfil va sin chat.
   */
  kind?: 'skill' | 'article' | 'profile' | null;
}

interface Content {
  text: string;
  /** El mensaje al que se responde. */
  replyTo: string | null;
  /** El mismo, si ya se tiene: lo recuperado solo trae su identificador. */
  reply: Message | null;
  files: Staged[];
}

export interface Draft extends Place, Content {
  caret: number;
}

/** Escribiendo sin parar, cada cuánto se guarda: lo más que se puede perder. */
const SAVE_MS = 400;

export const placeKey = (p: Place) =>
  `${p.chat}:${p.channel ?? ''}:${p.thread ?? ''}:${p.kind ?? ''}`;

const visible = (d: Draft) => !d.kind && (d.text.trim() !== '' || d.files.length > 0);

/** Donde quedaban antes las skills y el perfil a medias, sin cifrar. */
const OLD_SKILLS = 'friendzz.skill:';
const OLD_PROFILE = 'friendzz.perfil';

export const PROFILE: Place = { chat: '', channel: null, thread: null, kind: 'profile' };

const NONE: Staged[] = [];

const save = (p: Place, text: string, caret = 0, replyTo: string | null = null) =>
  call('setDraft', {
    chat: p.chat || undefined,
    channel: p.channel ?? undefined,
    thread: p.thread ?? undefined,
    kind: p.kind ?? undefined,
    text,
    caret,
    replyTo: replyTo ?? undefined,
  });

class Drafts {
  #all = $state.raw<Record<string, Draft>>({});
  /** Lo que ha cambiado desde que se guardó. */
  #dirty = new Map<string, Place>();
  /** Lo que el núcleo tiene tal como está aquí. */
  #saved = new Map<string, Draft>();
  #timer: ReturnType<typeof setTimeout> | undefined;
  #failing = false;
  /** Para avisar, una vez, de que no se está guardando. */
  onfail: (e: unknown) => void = () => {};

  constructor() {
    // Al ocultarse o cerrarse la pestaña ya no habrá otra ocasión.
    document.addEventListener('visibilitychange', () => {
      if (document.visibilityState === 'hidden') this.flush();
    });
    addEventListener('pagehide', () => this.flush());
    // Los archivos no se pueden conservar: que el navegador pregunte.
    addEventListener('beforeunload', (e) => {
      if (Object.values(this.#all).some((d) => d.files.length > 0)) e.preventDefault();
    });
  }

  get(place: Place): Draft | undefined {
    return this.#all[placeKey(place)];
  }

  /** Si hay algo a medias en un chat o canal, también en sus conversaciones. */
  pending(chat: string, channel: string | null = null): boolean {
    return Object.values(this.#all).some(
      (d) => d.chat === chat && d.channel === channel && visible(d),
    );
  }

  /** Si hay algo a medias en la conversación que cuelga de un mensaje. */
  pendingThread(chat: string, thread: string): boolean {
    return Object.values(this.#all).some(
      (d) => d.chat === chat && d.thread === thread && visible(d),
    );
  }

  put(place: Place, content: Content, caret: number) {
    const key = placeKey(place);
    const old = this.#all[key];
    const { text, replyTo, reply, files } = content;
    if (old?.text === text && old.replyTo === replyTo && old.reply === reply && old.files === files) {
      return;
    }
    if (!text && !replyTo && files.length === 0) {
      if (!old) return;
      const { [key]: _, ...rest } = this.#all;
      this.#all = rest;
    } else {
      this.#all = { ...this.#all, [key]: { ...place, text, replyTo, reply, files, caret } };
    }
    const before = old?.text ?? '';
    if (before === text && (!text || old?.replyTo === replyTo)) return;
    const { chat, channel, thread, kind } = place;
    this.#dirty.set(key, { chat, channel, thread, kind });
    this.#timer ??= setTimeout(() => this.flush(), SAVE_MS);
  }

  /** Para lo que es solo texto. Vacío, se borra. */
  putText(place: Place, text: string) {
    this.put(place, { text, replyTo: null, reply: null, files: NONE }, 0);
  }

  /** Lo que hay a medias en un chat o servidor, por si hay que devolverlo. */
  of(chat: string): Draft[] {
    return Object.values(this.#all).filter((d) => d.chat === chat);
  }

  /** Devuelve lo que se apartó con `of`, salvo donde ya haya otra cosa. */
  restore(list: Draft[]) {
    for (const draft of list) {
      const key = placeKey(draft);
      if (this.#all[key]) continue;
      this.#all = { ...this.#all, [key]: draft };
      this.#dirty.set(key, draft);
    }
    this.flush();
  }

  /** Apunta dónde está el cursor. Se guarda con lo demás, sin prisa. */
  move(place: Place, caret: number) {
    const key = placeKey(place);
    const draft = this.#all[key];
    if (!draft || draft.caret === caret) return;
    draft.caret = caret;
    if (draft.text) this.#dirty.set(key, place);
  }

  /** Guarda ya todo lo que falte. */
  flush() {
    clearTimeout(this.#timer);
    this.#timer = undefined;
    const keys = [...this.#dirty];
    this.#dirty.clear();
    if (READY.drafts) for (const [key, place] of keys) void this.#write(key, place);
  }

  async #write(key: string, { chat, channel, thread, kind }: Place) {
    const draft = this.#all[key];
    const text = draft?.text.trim() ? draft.text : '';
    this.#saved.delete(key);
    try {
      await save({ chat, channel, thread, kind }, text, draft?.caret, draft?.replyTo);
      this.#failing = false;
      if (draft && text && this.#all[key] === draft) this.#saved.set(key, draft);
    } catch (e) {
      // Se vuelve a intentar con el siguiente cambio.
      if (!this.#dirty.has(key)) this.#dirty.set(key, { chat, channel, thread, kind });
      if (!this.#failing) this.onfail(e);
      this.#failing = true;
    }
  }

  /** Trae lo guardado, al abrir la app. `me`, de quién es el perfil abierto. */
  async load(me: string) {
    if (!READY.drafts) return;
    const all: Record<string, Draft> = {};
    for (const d of await call<Omit<Draft, 'reply' | 'files'>[]>('drafts')) {
      const draft = { ...d, chat: d.chat ?? '', reply: null, files: NONE };
      all[placeKey(draft)] = draft;
      this.#saved.set(placeKey(draft), draft);
    }
    this.#all = all;
    await this.#adoptOld(me);
  }

  /** Pasa a la base lo que antes quedaba sin cifrar, y lo quita de allí. */
  async #adoptOld(me: string) {
    for (const store of [sessionStorage, localStorage]) {
      for (const name of Object.keys(store).filter((k) => k.startsWith(OLD_SKILLS))) {
        const text = store.getItem(name) ?? '';
        // servidor:canal:artículo, o conversación:artículo.
        const parts = name.slice(OLD_SKILLS.length).split(':');
        const id = parts.pop();
        const [chat, channel = null] = parts;
        const place: Place = { chat, channel, thread: id === 'new' ? null : (id ?? null), kind: 'skill' };
        const done = !chat || !text.trim() || (await this.#adopt(place, JSON.stringify({ body: text })));
        if (done) store.removeItem(name);
      }
      const profile = store.getItem(OLD_PROFILE);
      if (!profile) continue;
      let old: { id?: string; edited?: object } | null = null;
      try {
        old = JSON.parse(profile);
      } catch {
        // Ilegible: no hay nada que pasar.
      }
      if (old?.id === me && old.edited && Object.keys(old.edited).length > 0) {
        if (!(await this.#adopt(PROFILE, JSON.stringify(old.edited)))) continue;
      }
      store.removeItem(OLD_PROFILE);
    }
  }

  /** Dice si ya está en la base. Si no, se queda donde estaba hasta la próxima vez. */
  async #adopt(place: Place, text: string): Promise<boolean> {
    if (this.get(place)) return true;
    try {
      await save(place, text);
    } catch {
      return false;
    }
    const draft = { ...place, text, caret: 0, replyTo: null, reply: null, files: NONE };
    this.#all = { ...this.#all, [placeKey(place)]: draft };
    this.#saved.set(placeKey(place), draft);
    return true;
  }

  /**
   * Olvida lo que el núcleo ha borrado por su cuenta: lo de un canal o una
   * tarea eliminados, o lo de un servidor del que salí.
   */
  async sync() {
    if (!READY.drafts || this.#saved.size === 0) return;
    const before = [...this.#saved];
    const kept = new Set(
      (await call<Place[]>('drafts')).map((d) => placeKey({ ...d, chat: d.chat ?? '' })),
    );
    const gone = before.filter(([key, d]) => !kept.has(key) && this.#all[key] === d);
    if (gone.length === 0) return;
    const rest = { ...this.#all };
    for (const [key] of gone) {
      delete rest[key];
      this.#saved.delete(key);
      this.#dirty.delete(key);
    }
    this.#all = rest;
  }
}

export const drafts = new Drafts();
