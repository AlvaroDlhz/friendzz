// Lo que se está cambiando del perfil y aún no se ha guardado. Vive fuera de
// la ventana de Ajustes: sobrevive a cambiar de sección, a cerrarla y a
// recargar la página. Va con los demás borradores, en la base cifrada.
import { drafts, PROFILE } from './drafts.svelte';
import { app } from './state.svelte';

interface Draft {
  name: string;
  handle: string;
  phrase: string;
}

/** El @ tal como se guarda: sin arroba, espacios ni mayúsculas. */
const clean = (handle: string) => handle.trim().replace(/^@+/, '').toLowerCase();

class ProfileDraft {
  readonly #edited = $derived.by<Partial<Draft>>(() => {
    try {
      return JSON.parse(drafts.get(PROFILE)?.text || '{}');
    } catch {
      return {};
    }
  });

  get name() {
    return this.#edited.name ?? app.me?.name ?? '';
  }
  set name(value: string) {
    this.#write({ name: value });
  }
  get handle() {
    return this.#edited.handle ?? app.me?.handle ?? '';
  }
  set handle(value: string) {
    this.#write({ handle: value });
  }
  get phrase() {
    return this.#edited.phrase ?? app.me?.statusText ?? '';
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
    drafts.putText(PROFILE, '');
  }

  #write(part: Partial<Draft>) {
    const edited = { ...this.#edited, ...part };
    const me = app.me;
    // Si se ha dejado todo como estaba, no queda nada a medias.
    const same =
      !!me &&
      (edited.name ?? me.name) === me.name &&
      (edited.handle ?? me.handle) === me.handle &&
      (edited.phrase ?? me.statusText) === me.statusText;
    drafts.putText(PROFILE, same ? '' : JSON.stringify(edited));
  }
}

export const draft = new ProfileDraft();
