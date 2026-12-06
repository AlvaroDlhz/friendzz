// Enlaces dentro del texto de un mensaje. Sigue las mismas reglas con las
// que el nodo los recoge (`links.rs`): si cambian allí, cambian aquí.

/** Un trozo de texto; si es un enlace, lleva su dirección completa. */
export interface Piece {
  text: string;
  url?: string;
}

/** Terminaciones que hacen de «ejemplo.org» un enlace aunque no lleve `https://`. */
const ENDINGS = new Set(
  (
    'com org net edu gov info biz io dev app ai tv gg fm xyz online site tech store shop blog ' +
    'cloud wiki news live link page club art design es mx ar cl pe ve uy ec bo cr gt hn ni pa ' +
    'sv cu co us uk de fr pt br ca au jp cn ru nl ch se dk fi ie eu cat gal eus'
  ).split(' '),
);
/** Las que también son palabras: solo cuentan con una ruta detrás («youtu.be/abc»). */
const ENDINGS_WITH_PATH = new Set(
  'be me ly to it in at do no is so cc pl sh rs py md ps gl im st la'.split(' '),
);
const OPENERS: Record<string, string> = { ')': '(', ']': '[', '}': '{' };
const LABEL = /^[a-z0-9]([a-z0-9-]*[a-z0-9])?$/;

function isBare(word: string): boolean {
  const cut = word.search(/[/?#]/);
  const name = (cut < 0 ? word : word.slice(0, cut)).toLowerCase();
  const rest = cut < 0 ? '' : word.slice(cut);
  const labels = name.split('.');
  if (labels.length < 2 || !labels.every((label) => LABEL.test(label))) return false;
  const ending = labels[labels.length - 1];
  if (!/^[a-z]{2,}$/.test(ending)) return false;
  return (
    (labels[0] === 'www' && labels.length >= 3) ||
    ENDINGS.has(ending) ||
    (ENDINGS_WITH_PATH.has(ending) && rest.length > 1 && rest.startsWith('/'))
  );
}

/**
 * La puntuación del final suele ser de la frase, no del enlace; un
 * paréntesis de cierre solo se conserva si se abrió dentro.
 */
function trimEnd(link: string): string {
  for (;;) {
    const last = [...link].at(-1);
    if (!last) return link;
    const open = OPENERS[last];
    const drop = open
      ? link.split(open).length < link.split(last).length
      : ".,;:!?'»…*_~".includes(last);
    if (!drop) return link;
    link = link.slice(0, -last.length);
  }
}

/** Parte un texto en trozos normales y enlaces. */
export function pieces(text: string): Piece[] {
  if (!text.includes('.')) return [{ text }];
  const out: Piece[] = [];
  let at = 0;
  const push = (start: number, shown: string, url: string) => {
    if (start > at) out.push({ text: text.slice(at, start) });
    out.push({ text: shown, url });
    at = start + shown.length;
  };
  for (const match of text.matchAll(/[^\s<>"`\p{Cc}]+/gu)) {
    const word = match[0];
    if (!word.includes('.')) continue;
    const scheme = /(?<![\p{L}\p{N}])https?:\/\//u.exec(word);
    if (scheme) {
      const link = trimEnd(word.slice(scheme.index));
      if (/^https?:\/\/[\p{L}\p{N}[]/u.test(link)) push(match.index + scheme.index, link, link);
      continue;
    }
    const lead = /^[([{¿¡'«*_~]*/.exec(word)![0].length;
    const bare = trimEnd(word.slice(lead));
    if (isBare(bare)) push(match.index + lead, bare, `https://${bare}`);
  }
  if (at < text.length) out.push({ text: text.slice(at) });
  return out;
}

/** Si en el texto hay algún enlace. */
export function hasLink(text: string): boolean {
  return pieces(text).some((piece) => piece.url);
}
