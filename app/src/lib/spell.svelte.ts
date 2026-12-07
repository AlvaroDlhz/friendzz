// Corrector ortográfico: el del motor web de la app, con su subrayado y
// sus sugerencias en el menú del sistema.
//
// En Windows y macOS lo trae el sistema, con los idiomas que tenga puestos
// el usuario; aquí solo se enciende o se apaga. En Linux hay que decirle
// qué idiomas corregir, y solo valen los que tengan diccionario instalado.
import { invoke } from '@tauri-apps/api/core';
import { inTauri } from './api';
import { i18n } from './i18n.svelte';

const KEY = 'friendzz.ortografia';

interface Saved {
  on: boolean;
  /** Idiomas elegidos, como `es` o `en`; sin elegir, el de la app. */
  langs: string[] | null;
}

function load(): Saved {
  const saved: Saved = { on: true, langs: null };
  try {
    Object.assign(saved, JSON.parse(localStorage.getItem(KEY) ?? '{}'));
  } catch {
    // Sin ajustes guardados valen los de fábrica.
  }
  return saved;
}

/** El idioma de un diccionario como `es_MX`: `es`. */
const base = (dict: string) => dict.split('_')[0];

class Spell {
  #saved = $state(load());
  /** Diccionarios instalados, como `es_ES`. Vacío donde los pone el sistema. */
  #dicts = $state<string[]>([]);
  /** Aquí los idiomas se eligen en la app (Linux), no en el sistema. */
  picks = $state(false);

  get on() {
    return this.#saved.on;
  }

  /** Idiomas con diccionario instalado, sin repetir variantes. */
  get available(): string[] {
    return [...new Set(this.#dicts.map(base))].sort();
  }

  /** Los idiomas que se corrigen, de entre los que tienen diccionario. */
  get langs(): string[] {
    const wanted = this.#saved.langs ?? [i18n.locale];
    return wanted.filter((lang) => this.available.includes(lang));
  }

  /** El idioma de la app no tiene diccionario y no se ha elegido otro. */
  get missing(): boolean {
    return this.picks && this.on && this.langs.length === 0;
  }

  async init(): Promise<void> {
    if (!inTauri) return;
    try {
      const found = await invoke<{ picks: boolean; dicts: string[] }>('spellcheck_info');
      this.picks = found.picks;
      this.#dicts = found.dicts;
    } catch {
      // Sin esa orden, queda el corrector tal como lo traiga el sistema.
    }
  }

  setOn(on: boolean) {
    this.#save({ ...this.#saved, on });
  }

  toggle(lang: string) {
    const langs = this.langs.includes(lang)
      ? this.langs.filter((l) => l !== lang)
      : [...this.langs, lang];
    this.#save({ ...this.#saved, langs });
  }

  #save(saved: Saved) {
    this.#saved = saved;
    try {
      localStorage.setItem(KEY, JSON.stringify(saved));
    } catch {
      // Sin dónde guardarlo, vale hasta cerrar.
    }
  }

  /**
   * De las variantes de un idioma, la de mi región si está; si no, la del
   * país que da nombre al idioma (`es_ES`) o la primera que haya.
   */
  #variant(lang: string): string | undefined {
    const options = this.#dicts.filter((d) => base(d) === lang);
    const region = navigator.language.split('-')[1]?.toUpperCase();
    return (
      options.find((d) => navigator.language.startsWith(lang) && d === `${lang}_${region}`) ??
      options.find((d) => d === `${lang}_${lang.toUpperCase()}`) ??
      options.find((d) => d === `${lang}_US`) ??
      options[0]
    );
  }

  /** Le dice a la app qué corregir. Se llama al cambiar cualquier ajuste. */
  apply() {
    const on = this.on;
    const langs = this.langs.map((lang) => this.#variant(lang)).filter((d) => d !== undefined);
    if (!inTauri) return;
    void invoke('spellcheck_set', { on, langs }).catch(() => {});
  }
}

export const spell = new Spell();
