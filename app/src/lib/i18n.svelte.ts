// Idiomas. El texto del programa está escrito en español y esa frase es
// también su clave: `t('Guardar cambios')`. Cada idioma tiene una tabla que
// va del español a su traducción; lo que le falte sale en inglés.
import de from './locales/de';
import en from './locales/en';
import fr from './locales/fr';
import it from './locales/it';
import pt from './locales/pt';

/** Una frase, o sus formas según la cantidad («1 uso», «3 usos»). */
export type Entry = string | { one?: string; other: string; [form: string]: string | undefined };
export type Messages = Record<string, Entry>;

export const LOCALES = [
  { id: 'es', name: 'Español' },
  { id: 'en', name: 'English' },
  { id: 'fr', name: 'Français' },
  { id: 'de', name: 'Deutsch' },
  { id: 'pt', name: 'Português' },
  { id: 'it', name: 'Italiano' },
] as const;
export type Locale = (typeof LOCALES)[number]['id'];

const TABLES: Record<Locale, Messages> = { es: {}, en, fr, de, pt, it };
const KEY = 'friendzz.idioma';
/** Si el del equipo no es ninguno de los nuestros. */
const FALLBACK: Locale = 'en';

function known(id: string | null | undefined): Locale | null {
  return LOCALES.some((l) => l.id === id) ? (id as Locale) : null;
}

/** El idioma del equipo, si lo tenemos. */
function system(): Locale {
  for (const tag of navigator.languages ?? [navigator.language]) {
    const found = known(tag.toLowerCase().split('-')[0]);
    if (found) return found;
  }
  return FALLBACK;
}

function saved(): Locale | null {
  try {
    return known(localStorage.getItem(KEY));
  } catch {
    return null;
  }
}

class I18n {
  /** Lo elegido en Ajustes; `null` es seguir al equipo. */
  choice = $state<Locale | null>(saved());
  locale = $derived<Locale>(this.choice ?? system());

  set(choice: Locale | null) {
    this.choice = choice;
    try {
      if (choice) localStorage.setItem(KEY, choice);
      else localStorage.removeItem(KEY);
    } catch {
      // Sin almacenamiento, el cambio dura lo que dure la ventana.
    }
  }
}

export const i18n = new I18n();

type Params = Record<string, string | number>;

function fill(text: string, params?: Params): string {
  if (!params) return text;
  return text.replace(/\{(\w+)\}/g, (whole, name: string) =>
    name in params ? String(params[name]) : whole,
  );
}

function lookup(locale: Locale, key: string): Entry | undefined {
  if (locale === 'es') return undefined;
  return TABLES[locale][key] ?? TABLES[FALLBACK][key];
}

/** La frase en el idioma elegido, con sus huecos `{así}` rellenos. */
export function t(key: string, params?: Params): string {
  const entry = lookup(i18n.locale, key);
  const text = entry === undefined ? key : typeof entry === 'string' ? entry : entry.other;
  return fill(text, params);
}

const rules = new Map<Locale, Intl.PluralRules>();

/**
 * Una frase que depende de una cantidad: `tn(usos, '{n} uso', '{n} usos')`.
 * La clave es la forma plural; `{n}` se rellena sola.
 */
export function tn(n: number, one: string, other: string, params?: Params): string {
  const locale = i18n.locale;
  const all = { ...params, n };
  const entry = lookup(locale, other);
  if (entry === undefined) return fill(n === 1 ? one : other, all);
  if (typeof entry === 'string') return fill(entry, all);
  let rule = rules.get(locale);
  if (!rule) rules.set(locale, (rule = new Intl.PluralRules(locale)));
  return fill(entry[rule.select(n)] ?? entry.other, all);
}

/**
 * Un error del programa en el idioma elegido. Los errores llegan como
 * frases en español, a veces con un detalle detrás («red: …», «no se pudo
 * abrir la cámara (…)»): se traduce lo que se conoce y el detalle se deja
 * tal cual.
 */
export function tError(text: string): string {
  const locale = i18n.locale;
  if (locale === 'es' || lookup(locale, text) !== undefined) return t(text);
  const colon = text.indexOf(': ');
  if (colon !== -1 && lookup(locale, text.slice(0, colon)) !== undefined) {
    return `${t(text.slice(0, colon))}: ${tError(text.slice(colon + 2))}`;
  }
  const paren = text.indexOf(' (');
  if (paren !== -1 && text.endsWith(')') && lookup(locale, text.slice(0, paren)) !== undefined) {
    return `${t(text.slice(0, paren))}${text.slice(paren)}`;
  }
  return text;
}

/** Para ordenar nombres como se ordenan en el idioma elegido. */
export function compare(a: string, b: string): number {
  return a.localeCompare(b, i18n.locale);
}

/** Fechas y horas al estilo del idioma elegido. */
export function dateFormat(options: Intl.DateTimeFormatOptions): Intl.DateTimeFormat {
  return new Intl.DateTimeFormat(i18n.locale, options);
}
