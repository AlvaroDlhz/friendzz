<script lang="ts">
  import { t } from '../lib/i18n.svelte';
  // La imagen de un sticker, o cómo va su descarga si aún no está aquí.
  import { call, fileUrl } from '../lib/api';
  import { transfers } from '../lib/files.svelte';
  import Icon from './Icon.svelte';
  import Skeleton from './Skeleton.svelte';

  let {
    id,
    name = '',
    ready = false,
  }: {
    id: string;
    name?: string;
    /** Lo que el nodo dijo al listar; las descargas posteriores se siguen aquí. */
    ready?: boolean;
  } = $props();

  const transfer = $derived(transfers[id]);
  const here = $derived(ready || transfer?.state === 'ready');
  const failed = $derived(!here && transfer?.state === 'failed');
  let broken = $state(false);

  /** Vuelve a pedirlo, por si ahora hay alguien conectado que lo tenga. */
  export function retry() {
    if (!here) void call('download', { id }).catch(() => {});
  }
</script>

{#if here && !broken}
  <img src={fileUrl(id)} alt={name} draggable="false" loading="lazy" onerror={() => (broken = true)} />
{:else if failed || broken}
  <span class="missing" title={t('No disponible ahora: nadie conectado lo tiene')}>
    <Icon name="image" size={22} />
  </span>
{:else}
  <span class="missing wait"><Skeleton /></span>
{/if}

<style>
  img {
    width: 100%;
    height: 100%;
    object-fit: contain;
    display: block;
  }
  .missing {
    width: 100%;
    height: 100%;
    display: grid;
    place-items: center;
    border-radius: var(--r-md);
    background: var(--n-2);
    color: var(--n-6);
  }
  .wait {
    position: relative;
    background: none;
  }
</style>
