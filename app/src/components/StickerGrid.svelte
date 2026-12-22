<script lang="ts">
  import { t } from '../lib/i18n.svelte';
  // Pestaña de stickers: mis packs y los guardados, y crear o cambiar los míos.
  import { onDestroy } from 'svelte';
  import { call, type StickerInfo, type StickerPack } from '../lib/api';
  import { fold } from '../lib/emoji';
  import { transfers } from '../lib/files.svelte';
  import { app, message as errorText } from '../lib/state.svelte';
  import {
    MAX_PACK_STICKERS,
    STICKER_TYPES,
    stickerName,
    stickerRejection,
    stickers,
  } from '../lib/stickers.svelte';
  import Icon from './Icon.svelte';
  import Skeleton from './Skeleton.svelte';
  import Sticker from './Sticker.svelte';

  let {
    query,
    onpick,
  }: {
    query: string;
    onpick: (pack: string, sticker: string) => void;
  } = $props();

  interface Draft {
    file: File;
    url: string;
  }

  let scroller = $state<HTMLElement>();
  let chooser = $state<HTMLInputElement>();
  /** Pack nuevo que se está preparando. */
  let creating = $state<{ name: string; images: Draft[] } | null>(null);
  /** Pack mío que se está cambiando, con el nombre que se le va a poner. */
  let editing = $state<{ pack: string; name: string; confirmDelete: boolean } | null>(null);
  /** Lo que se está haciendo, para decirlo y no hacer dos cosas a la vez. */
  let busy = $state<string | null>(null);
  let failedLoad = $state(false);

  if (!stickers.loaded) stickers.load().catch(() => (failedLoad = true));

  onDestroy(() => creating?.images.forEach((d) => URL.revokeObjectURL(d.url)));

  const needle = $derived(fold(query.trim()));
  /** Con búsqueda, los stickers cuyo nombre o cuyo pack coincide. */
  const shown = $derived.by((): StickerPack[] => {
    if (!needle) return stickers.packs;
    return stickers.packs
      .map((p) =>
        fold(p.name).includes(needle)
          ? p
          : { ...p, stickers: p.stickers.filter((s) => fold(s.name).includes(needle)) },
      )
      .filter((p) => p.stickers.length > 0);
  });

  function here(s: StickerInfo): boolean {
    return s.ready || transfers[s.id]?.state === 'ready';
  }

  function jump(id: string) {
    scroller?.querySelector(`[data-pack="${id}"]`)?.scrollIntoView({ block: 'start' });
  }

  function choose() {
    if (chooser) {
      chooser.value = '';
      chooser.click();
    }
  }

  /** Las imágenes elegidas que valen; de las que no, se dice por qué. */
  function accepted(room: number): File[] {
    const good: File[] = [];
    let problem: string | null = null;
    for (const file of Array.from(chooser?.files ?? [])) {
      const why = stickerRejection(file);
      if (why) problem ??= why;
      else if (good.length < room) good.push(file);
      else problem ??= t('En un pack caben {max} stickers como mucho.', { max: MAX_PACK_STICKERS });
    }
    if (problem) app.notify(problem, 'error');
    return good;
  }

  async function chosen() {
    if (creating) {
      const files = accepted(MAX_PACK_STICKERS - creating.images.length);
      creating.images.push(...files.map((file) => ({ file, url: URL.createObjectURL(file) })));
    } else if (editing) {
      const pack = stickers.has(editing.pack);
      if (!pack) return;
      const files = accepted(MAX_PACK_STICKERS - pack.stickers.length);
      if (files.length > 0) await change(t('Añadiendo…'), { add: files });
    }
  }

  function startCreating() {
    editing = null;
    creating = { name: '', images: [] };
    choose();
  }

  function dropDraft(draft: Draft) {
    if (!creating) return;
    URL.revokeObjectURL(draft.url);
    creating.images = creating.images.filter((d) => d !== draft);
  }

  function cancelCreating() {
    creating?.images.forEach((d) => URL.revokeObjectURL(d.url));
    creating = null;
  }

  async function create() {
    if (!creating || busy) return;
    const { name, images } = creating;
    busy = t('Creando… {done} de {total}', { done: 0, total: images.length });
    try {
      const pack = await stickers.create(
        name.trim(),
        images.map((d) => d.file),
        (done) => (busy = t('Creando… {done} de {total}', { done, total: images.length })),
      );
      cancelCreating();
      app.notify(t('Pack «{name}» creado', { name: name.trim() }));
      requestAnimationFrame(() => jump(pack));
    } catch (e) {
      // Si se creó a medias, se enseña lo que haya.
      await stickers.load().catch(() => {});
      app.notify(errorText(e), 'error');
    } finally {
      busy = null;
    }
  }

  /** Aplica un cambio al pack que se está editando y sigue con el que queda. */
  async function change(label: string, what: { name?: string; add?: File[]; remove?: string[] }) {
    if (!editing || busy) return;
    busy = label;
    try {
      const id = await stickers.edit(editing.pack, what);
      editing = id && editing ? { ...editing, pack: id } : null;
    } catch (e) {
      await stickers.load().catch(() => {});
      // El pack pudo cambiar de identificador a medias: se deja de editar.
      if (editing && !stickers.has(editing.pack)) editing = null;
      app.notify(errorText(e), 'error');
    } finally {
      busy = null;
    }
  }

  async function finishEditing() {
    if (!editing || busy) return;
    const pack = stickers.has(editing.pack);
    const name = editing.name.trim();
    if (pack && name && name !== pack.name) await change(t('Guardando…'), { name });
    editing = null;
  }

  async function removePack(pack: StickerPack) {
    if (busy) return;
    busy = t('Quitando…');
    try {
      await stickers.remove(pack.id);
      editing = null;
      app.notify(
        pack.mine
          ? t('Pack «{name}» eliminado', { name: pack.name })
          : t('«{name}» ya no está en tus stickers', { name: pack.name }),
      );
    } catch (e) {
      app.notify(errorText(e), 'error');
    } finally {
      busy = null;
    }
  }

  function pick(pack: StickerPack, sticker: StickerInfo) {
    if (here(sticker)) onpick(pack.id, sticker.id);
    // Aún no ha llegado: se vuelve a pedir.
    else void call('download', { id: sticker.id }).catch(() => {});
  }
</script>

<input
  bind:this={chooser}
  type="file"
  multiple
  hidden
  accept={STICKER_TYPES.join(',')}
  onchange={chosen}
/>

{#if creating}
  <form
    class="new"
    onsubmit={(e) => {
      e.preventDefault();
      void create();
    }}
  >
    <label class="label" for="pack-name">{t('Pack nuevo')}</label>
    <!-- svelte-ignore a11y_autofocus -->
    <input
      id="pack-name"
      class="input"
      type="text"
      bind:value={creating.name}
      maxlength="40"
      placeholder={t('Nombre del pack')}
      autocomplete="off"
      disabled={!!busy}
    />
    <div class="scroll">
      <div class="grid">
        {#each creating.images as draft (draft.url)}
          <div class="cell">
            <img src={draft.url} alt={stickerName(draft.file.name)} draggable="false" />
            <button
              type="button"
              class="drop"
              onclick={() => dropDraft(draft)}
              disabled={!!busy}
              title={t('Quitar')}
              aria-label={t('Quitar {name}', { name: stickerName(draft.file.name) })}
            >
              <Icon name="x" size={12} />
            </button>
          </div>
        {/each}
        {#if creating.images.length < MAX_PACK_STICKERS}
          <button
            type="button"
            class="cell add"
            onclick={choose}
            disabled={!!busy}
            title={t('Añadir imágenes')}
            aria-label={t('Añadir imágenes')}
          >
            <Icon name="plus" size={22} />
          </button>
        {/if}
      </div>
      <p class="hint">
        {t('Imágenes PNG, WebP, GIF o JPEG de 2 MB como mucho. Las animadas se mueven.')}
      </p>
    </div>
    <div class="actions">
      {#if busy}<span class="busy" role="status">{busy}</span>{/if}
      <button type="button" class="btn quiet" onclick={cancelCreating} disabled={!!busy}>
        {t('Cancelar')}
      </button>
      <button
        type="submit"
        class="btn primary"
        disabled={!!busy || !creating.name.trim() || creating.images.length === 0}
      >
        {t('Crear pack')}
      </button>
    </div>
  </form>
{:else if failedLoad && !stickers.loaded}
  <p class="state">{t('No se pudieron cargar los stickers.')}</p>
{:else if !stickers.loaded}
  <Skeleton shape="pane" />
{:else if stickers.packs.length === 0}
  <div class="state empty">
    <p>
      {t(
        'Aún no tienes stickers. Crea un pack con tus imágenes, o toca un sticker que te envíen para guardar su pack.',
      )}
    </p>
    <button class="btn primary" onclick={startCreating}>{t('Crear un pack')}</button>
  </div>
{:else}
  {#if !needle}
    <nav class="nav" aria-label={t('Packs')}>
      {#each stickers.packs as pack (pack.id)}
        <button onclick={() => jump(pack.id)} title={pack.name} aria-label={t('Ir a {name}', { name: pack.name })}>
          {#if pack.stickers[0]}
            <Sticker id={pack.stickers[0].id} ready={pack.stickers[0].ready} />
          {:else}
            <span class="hole"><Skeleton /></span>
          {/if}
        </button>
      {/each}
      <button class="plus" onclick={startCreating} title={t('Crear un pack')} aria-label={t('Crear un pack')}>
        <Icon name="plus" size={18} />
      </button>
    </nav>
  {/if}
  <div class="scroll" bind:this={scroller}>
    {#if shown.length === 0}
      <p class="state">{t('Ningún sticker coincide con «{query}».', { query: query.trim() })}</p>
    {/if}
    {#each shown as pack (pack.id)}
      {@const edit = editing?.pack === pack.id ? editing : null}
      <section data-pack={pack.id}>
        <header>
          {#if edit}
            <input
              class="rename"
              type="text"
              bind:value={edit.name}
              maxlength="40"
              aria-label={t('Nombre del pack')}
              disabled={!!busy}
              onkeydown={(e) => {
                if (e.key === 'Enter') void finishEditing();
              }}
            />
            <button class="text" onclick={finishEditing} disabled={!!busy || !edit.name.trim()}>
              {t('Listo')}
            </button>
          {:else}
            <h3>{pack.name}</h3>
            {#if pack.mine}
              <button
                class="icon"
                onclick={() => (editing = { pack: pack.id, name: pack.name, confirmDelete: false })}
                disabled={!!busy}
                title={t('Cambiar este pack')}
                aria-label={t('Cambiar el pack {name}', { name: pack.name })}
              >
                <Icon name="pencil" size={14} />
              </button>
            {:else}
              <button
                class="icon"
                onclick={() => removePack(pack)}
                disabled={!!busy}
                title={t('Quitar de mis stickers')}
                aria-label={t('Quitar {name} de mis stickers', { name: pack.name })}
              >
                <Icon name="trash" size={14} />
              </button>
            {/if}
          {/if}
        </header>
        {#if edit}
          <div class="tools">
            {#if busy}
              <span class="busy" role="status">{busy}</span>
            {:else if edit.confirmDelete}
              <span class="busy">{t('¿Eliminar el pack entero?')}</span>
              <button class="text" onclick={() => (edit.confirmDelete = false)}>{t('No')}</button>
              <button class="text danger" onclick={() => removePack(pack)}>{t('Sí, eliminar')}</button>
            {:else}
              <button
                class="text"
                onclick={choose}
                disabled={pack.stickers.length >= MAX_PACK_STICKERS}
              >
                <Icon name="plus" size={14} /> {t('Añadir imágenes')}
              </button>
              <button class="text danger" onclick={() => (edit.confirmDelete = true)}>
                <Icon name="trash" size={14} /> {t('Eliminar pack')}
              </button>
            {/if}
          </div>
        {/if}
        {#if !pack.ready}
          <p class="saving"><span class="spinner"></span> {t('Guardando el pack…')}</p>
        {:else}
          <div class="grid">
            {#each pack.stickers as sticker (sticker.id)}
              {@const name = stickerName(sticker.name)}
              {#if edit}
                <div class="cell">
                  <Sticker id={sticker.id} {name} ready={sticker.ready} />
                  <button
                    class="drop"
                    onclick={() => change(t('Quitando…'), { remove: [sticker.id] })}
                    disabled={!!busy}
                    title={t('Quitar del pack')}
                    aria-label={t('Quitar {name} del pack', { name })}
                  >
                    <Icon name="x" size={12} />
                  </button>
                </div>
              {:else}
                <button
                  class="cell"
                  onclick={() => pick(pack, sticker)}
                  title={name}
                  aria-label={t('Enviar el sticker {name}', { name })}
                >
                  <Sticker id={sticker.id} {name} ready={sticker.ready} />
                </button>
              {/if}
            {/each}
          </div>
        {/if}
      </section>
    {/each}
  </div>
{/if}

<style>
  .nav {
    flex: none;
    display: flex;
    gap: 2px;
    padding: 0 var(--s-2) var(--s-1);
    overflow-x: auto;
    scrollbar-width: none;
    border-bottom: 1px solid var(--line);
  }
  .hole {
    position: relative;
    width: 100%;
    height: 100%;
    border-radius: var(--r-xs);
  }
  .nav button {
    flex: none;
    width: 36px;
    height: 36px;
    padding: 4px;
    display: grid;
    place-items: center;
    border-radius: var(--r-sm);
    color: var(--n-6);
  }
  .nav button:hover,
  .nav button:focus-visible {
    background: var(--n-3);
    color: var(--n-8);
  }
  .scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 0 var(--s-2) var(--s-2);
  }
  header {
    position: sticky;
    top: 0;
    z-index: 1;
    display: flex;
    align-items: center;
    gap: var(--s-1);
    min-height: 32px;
    padding: var(--s-1) var(--s-1) 0;
    background: var(--raised);
  }
  h3 {
    flex: 1;
    min-width: 0;
    margin: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: var(--t-xs);
    font-weight: var(--w-strong);
    color: var(--n-6);
  }
  .icon {
    flex: none;
    width: 26px;
    height: 26px;
    display: grid;
    place-items: center;
    border-radius: var(--r-sm);
    color: var(--n-6);
  }
  .icon:hover:not(:disabled),
  .icon:focus-visible {
    background: var(--n-3);
    color: var(--n-8);
  }
  .rename {
    flex: 1;
    min-width: 0;
    height: 28px;
    padding: 0 var(--s-2);
    background: var(--n-0);
    border: 1px solid var(--line-strong);
    border-radius: var(--r-sm);
    color: var(--n-8);
    font-size: var(--t-sm);
  }
  .rename:focus {
    outline: none;
    border-color: var(--line-focus);
  }
  .tools {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: var(--s-1);
    min-height: 30px;
    padding: var(--s-1);
  }
  .text {
    display: inline-flex;
    align-items: center;
    gap: var(--s-1);
    height: 28px;
    padding: 0 var(--s-2);
    border-radius: var(--r-sm);
    color: var(--n-8);
    transition: background var(--fast);
    font-size: var(--t-xs);
    font-weight: var(--w-strong);
  }
  .text:hover:not(:disabled),
  .text:focus-visible {
    background: var(--n-3);
  }
  .text.danger {
    color: var(--danger);
  }
  .text.danger:hover,
  .text.danger:focus-visible {
    background: var(--danger-soft);
  }
  .text:disabled,
  .icon:disabled {
    opacity: 0.45;
  }
  .busy {
    flex: 1;
    padding: 0 var(--s-1);
    color: var(--n-6);
    font-size: var(--t-xs);
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    gap: 2px;
  }
  .cell {
    position: relative;
    aspect-ratio: 1;
    padding: 6px;
    display: grid;
    place-items: center;
    border-radius: var(--r-md);
    min-width: 0;
  }
  button.cell:hover,
  button.cell:focus-visible {
    background: var(--n-3);
  }
  .cell img {
    width: 100%;
    height: 100%;
    object-fit: contain;
  }
  .cell.add {
    border: 1px dashed var(--n-5);
    color: var(--n-6);
  }
  .cell.add:hover:not(:disabled) {
    border-color: var(--n-6);
    color: var(--n-8);
  }
  .drop {
    position: absolute;
    top: 2px;
    right: 2px;
    width: 20px;
    height: 20px;
    display: grid;
    place-items: center;
    border-radius: var(--r-full);
    background: var(--n-4);
    color: var(--n-8);
  }
  .drop:hover:not(:disabled),
  .drop:focus-visible {
    background: var(--danger);
    color: var(--on-danger);
  }
  .saving {
    display: flex;
    align-items: center;
    gap: var(--s-2);
    margin: 0;
    padding: var(--s-3) var(--s-1);
    color: var(--n-6);
    font-size: var(--t-sm);
  }
  .state {
    flex: 1;
    display: grid;
    place-items: center;
    margin: 0;
    padding: var(--s-5);
    text-align: center;
    color: var(--n-6);
    font-size: var(--t-sm);
  }
  .state.empty {
    align-content: center;
    gap: var(--s-4);
  }
  .state.empty p {
    margin: 0;
  }
  .new {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    gap: var(--s-2);
    padding: 0 var(--s-2) var(--s-2);
  }
  .new .label {
    padding: 0 var(--s-1);
  }
  .new .input {
    flex: none;
  }
  .new .scroll {
    padding: 0;
  }
  .hint {
    margin: var(--s-2) var(--s-1) 0;
    color: var(--n-6);
    font-size: var(--t-xs);
  }
  .actions {
    flex: none;
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: var(--s-2);
  }
</style>
