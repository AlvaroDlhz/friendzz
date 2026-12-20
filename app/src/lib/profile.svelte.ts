// Lo que se está cambiando del perfil y aún no se ha guardado. Vive fuera de
// la ventana de Ajustes: sobrevive a cambiar de sección, a cerrarla y a
// recargar la página en esta misma pestaña.
import { app } from './state.svelte';

interface Draft {
  name: string;
  handle: string;
  phrase: string;
}

const KEY = 'friendzz.perfil';

/** El @ tal como se guarda: sin arroba, espacios ni mayúsculas. */
const clean = (handle: string) => handle.trim().replace(/^@+/, '').toLowerCase();

class ProfileDraft {
  #edited = $state<Partial<Draft>>({});
  #owner = '';

  get name() {
    return this.#read().name ?? app.me?.name ?? '';
  }
  set name(value: string) {
    this.#write({ name: value });
  }
  get handle() {
    return this.#read().handle ?? app.me?.handle ?? '';
  }
  set handle(value: string) {
    this.#write({ handle: value });
  }
  get phrase() {
    return this.#read().phrase ?? app.me?.statusText ?? '';
  }
  set phrase(value: string) {
    this.#write({ phrase: value });
  }

  readonly cleanHandle = $derived(clean(this.handle));
  readonly changed = $derived(
    !!app.me &&
      (this.name.trim() !== app.me.name ||
        this.phrase.trim() !== app.me.statusText ||
        this.cleanHandle !== app.me.handle),
  );

  clear() {
    this.#edited = {};
    try {
      sessionStorage.removeItem(KEY);
    } catch {
      // Sin almacenamiento, el borrador solo dura lo que la página.
    }
  }

  /** Recupera, si lo hay, el borrador de antes de recargar. */
  restore() {
    const id = app.me?.id;
    if (!id || this.#owner === id) return;
    this.#owner = id;
    try {
      const saved = JSON.parse(sessionStorage.getItem(KEY) ?? 'null');
      this.#edited = saved?.id === id ? saved.edited : {};
    } catch {
      this.#edited = {};
    }
  }

  #read() {
    return this.#edited;
  }

  #write(part: Partial<Draft>) {
    this.#edited = { ...this.#edited, ...part };
    try {
      sessionStorage.setItem(KEY, JSON.stringify({ id: app.me?.id, edited: this.#edited }));
    } catch {
      // Igual que arriba.
    }
  }
}

export const draft = new ProfileDraft();
