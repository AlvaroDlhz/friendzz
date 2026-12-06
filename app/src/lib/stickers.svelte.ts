// Stickers: mis packs y los que he guardado, crearlos y cambiarlos.

import { t } from './i18n.svelte';
import { call, type StickerPack } from './api';
import { discard, formatSize, upload } from './files.svelte';

export const STICKER_TYPES = ['image/png', 'image/webp', 'image/gif', 'image/jpeg'];
export const MAX_STICKER_BYTES = 2 * 1024 * 1024;
export const MAX_PACK_STICKERS = 80;
/** Imágenes que se entregan al nodo de cada vez: no admite muchas a medias. */
const BATCH = 6;

/** Por qué una imagen no vale de sticker, o `null` si vale. */
export function stickerRejection(file: File): string | null {
  if (!STICKER_TYPES.includes(file.type)) {
    return t('«{name}» no es una imagen PNG, WebP, GIF o JPEG.', { name: file.name });
  }
  if (file.size === 0) return t('«{name}» está vacía.', { name: file.name });
  if (file.size > MAX_STICKER_BYTES) {
    return t('«{name}» ocupa {size}; un sticker puede ocupar 2 MB como mucho.', {
      name: file.name,
      size: formatSize(file.size),
    });
  }
  return null;
}

/** Nombre de un sticker para enseñarlo: el del archivo sin su extensión. */
export function stickerName(name: string): string {
  return name.replace(/\.[a-z0-9]{1,5}$/i, '');
}

interface Delivered {
  upload: string;
  name: string;
  mime: string;
  width: number;
  height: number;
}

async function deliver(files: File[]): Promise<Delivered[]> {
  const out: Delivered[] = [];
  try {
    for (const file of files) {
      let width = 0;
      let height = 0;
      try {
        const bitmap = await createImageBitmap(file);
        ({ width, height } = bitmap);
        bitmap.close();
      } catch {
        // Sin medidas se guarda igual.
      }
      out.push({ upload: await upload(file), name: file.name, mime: file.type, width, height });
    }
    return out;
  } catch (e) {
    for (const d of out) discard(d.upload);
    throw e;
  }
}

function batches(files: File[]): File[][] {
  const out: File[][] = [];
  for (let i = 0; i < files.length; i += BATCH) out.push(files.slice(i, i + BATCH));
  return out;
}

class Stickers {
  packs = $state<StickerPack[]>([]);
  loaded = $state(false);

  async load() {
    this.packs = await call<StickerPack[]>('stickerPacks');
    this.loaded = true;
  }

  has(pack: string): StickerPack | undefined {
    return this.packs.find((p) => p.id === pack);
  }

  /** Crea un pack con esas imágenes; `progress` recibe cuántas van. */
  async create(name: string, files: File[], progress: (done: number) => void = () => {}) {
    const [first, ...rest] = batches(files);
    let pack = await call<string>('stickerPackCreate', { name, stickers: await deliver(first) });
    let done = first.length;
    progress(done);
    for (const batch of rest) {
      pack = await call<string>('stickerPackEdit', { pack, stickers: await deliver(batch) });
      progress((done += batch.length));
    }
    await this.load();
    return pack;
  }

  /**
   * Cambia un pack mío. Devuelve el identificador con el que queda, que
   * cambia con cada cambio, o vacío si se quedó sin stickers y desapareció.
   */
  async edit(pack: string, change: { name?: string; add?: File[]; remove?: string[] }) {
    let id = pack;
    if (change.name !== undefined || change.remove?.length) {
      id = await call<string>('stickerPackEdit', { pack: id, name: change.name, ids: change.remove });
    }
    for (const batch of batches(change.add ?? [])) {
      id = await call<string>('stickerPackEdit', { pack: id, stickers: await deliver(batch) });
    }
    await this.load();
    return id;
  }

  async remove(pack: string) {
    await call('stickerPackDelete', { pack });
    await this.load();
  }

  /** Guarda el pack del sticker de un mensaje. */
  async save(chat: string, message: string) {
    await call('stickerPackSave', { chat, id: message });
    await this.load();
  }
}

export const stickers = new Stickers();
