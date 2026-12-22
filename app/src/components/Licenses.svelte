<script lang="ts">
  // Las licencias de lo que friendzz usa de otros. Se piden al abrir la lista.
  import { tablet } from '../lib/tablet.svelte';
  import { onMount } from 'svelte';
  import { openLink } from '../lib/api';
  import { t } from '../lib/i18n.svelte';
  import Icon from './Icon.svelte';
  import Skeleton from './Skeleton.svelte';

  let { onback }: { onback: () => void } = $props();

  interface License {
    name: string;
    version: string;
    license: string;
    text: string;
    /** Dónde está el original, si hay que decirlo. */
    url?: string;
  }

  let list = $state.raw<{ ui: License[]; core: License[] } | null>(null);
  let query = $state('');
  let failed = $state(false);

  async function load() {
    failed = false;
    try {
      const [ui, core] = await Promise.all(
        ['licenses.json', 'licenses-core.json'].map(async (name) => {
          const res = await fetch(new URL(name, document.baseURI));
          if (!res.ok) throw new Error(String(res.status));
          return (await res.json()) as License[];
        }),
      );
      list = { ui, core };
    } catch {
      failed = true;
    }
  }
  void load();

  const wanted = $derived(query.trim().toLowerCase());
  const found = (items: License[]) =>
    items.filter((item) => `${item.name} ${item.license}`.toLowerCase().includes(wanted));
  const groups = $derived(
    list
      ? [
          { title: t('Interfaz'), items: found(list.ui) },
          { title: t('Núcleo'), items: found(list.core) },
        ].filter((group) => group.items.length > 0)
      : [],
  );
  /** Las abiertas. Los textos son medio mega: solo se pinta el que se lee. */
  let open = $state<string[]>([]);

  // El botón que abrió la lista ya no está: el foco sigue desde aquí.
  let back = $state<HTMLButtonElement>();
  onMount(() => back?.focus());
</script>

{#if !tablet.phone}
  <button class="back" bind:this={back} onclick={onback}>
    <Icon name="chevronLeft" size={16} />
    {t('Acerca de')}
  </button>
{/if}
<div class="intro">
  <span class="label">{t('Licencias de terceros')}</span>
  <p class="hint">{t('friendzz usa el trabajo de estos proyectos. Pulsa uno para leer su licencia.')}</p>
</div>

{#if failed}
  <div class="failed">
    <p class="error" role="alert">{t('No se pudieron cargar las licencias. Comprueba la conexión.')}</p>
    <button class="btn quiet small" onclick={load}>{t('Reintentar')}</button>
  </div>
{:else if !list}
  <Skeleton shape="rows" count={8} />
{:else}
  <input
    class="input"
    type="search"
    bind:value={query}
    placeholder={t('Buscar por nombre o licencia')}
    aria-label={t('Buscar por nombre o licencia')}
    spellcheck="false"
    onkeydown={(e) => {
      // Con algo escrito, Escape lo borra en vez de cerrar los ajustes.
      if (e.key !== 'Escape' || !query) return;
      e.preventDefault();
      e.stopPropagation();
      query = '';
    }}
  />
  {#each groups as group (group.title)}
    <section>
      <h3>{group.title} <span class="hint">{group.items.length}</span></h3>
      <ul>
        {#each group.items as item (`${item.name} ${item.version}`)}
          {@const key = `${group.title} ${item.name} ${item.version}`}
          <li>
            <details
              ontoggle={(e) => {
                open = e.currentTarget.open ? [...open, key] : open.filter((k) => k !== key);
              }}
            >
              <summary>
                <span class="name">{item.name}</span>
                {#if item.version}<span class="hint">{item.version}</span>{/if}
                <span class="kind">{item.license}</span>
              </summary>
              {#if item.url}
                <button class="source" onclick={() => openLink(item.url!)}>
                  {t('Proyecto de origen')}: {item.url.replace('https://', '')}
                </button>
              {/if}
              {#if open.includes(key)}
                <!-- Se enfoca para poder leerla entera con el teclado. -->
                <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
                <pre tabindex="0">{item.text}</pre>
              {/if}
            </details>
          </li>
        {/each}
      </ul>
    </section>
  {:else}
    <p class="hint">{t('Ningún proyecto coincide con «{query}».', { query: query.trim() })}</p>
  {/each}
{/if}

<style>
  .back {
    align-self: flex-start;
    display: inline-flex;
    align-items: center;
    gap: var(--s-1);
    border-radius: var(--r-sm);
    color: var(--n-6);
    font-size: var(--t-sm);
    font-weight: var(--w-medium);
  }
  .back:hover {
    color: var(--n-8);
  }
  .intro {
    display: flex;
    flex-direction: column;
    gap: var(--s-1);
  }
  .failed {
    display: flex;
    align-items: center;
    gap: var(--s-3);
  }
  /* La lista es larga: se encoge todo menos el buscador, que acompaña. */
  input {
    position: sticky;
    top: 0;
    z-index: 1;
    flex: none;
  }
  section {
    display: flex;
    flex-direction: column;
    gap: var(--s-2);
  }
  h3 {
    margin: 0;
    color: var(--n-8);
    font-size: var(--t-sm);
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
    border: 1px solid var(--line);
    border-radius: var(--r-md);
  }
  li + li {
    border-top: 1px solid var(--line);
  }
  summary {
    display: flex;
    align-items: baseline;
    gap: var(--s-2);
    padding: var(--s-2) var(--s-3);
    border-radius: var(--r-md);
    font-size: var(--t-sm);
    cursor: pointer;
  }
  summary:hover {
    background: var(--n-3);
  }
  .name {
    color: var(--n-8);
    font-weight: var(--w-medium);
  }
  .kind {
    margin-left: auto;
    color: var(--n-6);
    font-size: var(--t-xs);
    text-align: right;
  }
  .source {
    padding: var(--s-2) var(--s-3);
    color: var(--n-7);
    font-size: var(--t-xs);
    text-align: left;
    text-decoration: underline;
    overflow-wrap: anywhere;
  }
  .source:hover {
    color: var(--n-8);
  }
  pre {
    max-height: 260px;
    margin: 0;
    padding: var(--s-3);
    overflow: auto;
    border-top: 1px solid var(--line);
    color: var(--n-7);
    font-family: var(--mono);
    font-size: var(--t-xs);
    line-height: 1.5;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
</style>
