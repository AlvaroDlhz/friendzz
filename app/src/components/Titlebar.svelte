<script lang="ts">
  import { t } from '../lib/i18n.svelte';
  // Barra superior propia: sustituye a la del gestor de ventanas.
  import { onMount } from 'svelte';
  import { getCurrentWindow } from '@tauri-apps/api/window';
  import Icon from './Icon.svelte';

  const win = getCurrentWindow();
  let title = $state('friendzz');
  let maximized = $state(false);

  onMount(() => {
    void win.title().then((t) => (title = t));
    void win.isMaximized().then((m) => (maximized = m));
    const stop = win.onResized(async () => (maximized = await win.isMaximized()));
    return () => void stop.then((off) => off());
  });
</script>

<!-- La zona marcada arrastra la ventana; doble clic la maximiza. -->
<header class="titlebar" data-tauri-drag-region>
  <span class="title" data-tauri-drag-region>
    <img src="/icon.png" alt="" draggable="false" data-tauri-drag-region />
    {title}
  </span>
  <div class="controls">
    <button onclick={() => win.minimize()} title={t('Minimizar')} aria-label={t('Minimizar')}>
      <Icon name="minus" size={16} />
    </button>
    <button
      onclick={() => win.toggleMaximize()}
      title={maximized ? t('Restaurar') : t('Maximizar')}
      aria-label={maximized ? t('Restaurar') : t('Maximizar')}
    >
      <Icon name={maximized ? 'restore' : 'square'} size={14} />
    </button>
    <button class="close" onclick={() => win.close()} title={t('Cerrar')} aria-label={t('Cerrar')}>
      <Icon name="x" size={16} />
    </button>
  </div>
</header>

<style>
  .titlebar {
    flex: none;
    display: flex;
    align-items: center;
    justify-content: space-between;
    height: 32px;
    background: var(--n-0);
    user-select: none;
    -webkit-user-select: none;
  }
  .title {
    display: flex;
    align-items: center;
    gap: var(--s-2);
    padding-left: var(--s-2);
    color: var(--n-6);
    font-size: var(--t-xs);
    font-weight: var(--w-strong);
    letter-spacing: 0.04em;
  }
  .title img {
    width: 18px;
    height: 18px;
    border-radius: 5px;
  }
  .controls {
    display: flex;
    height: 100%;
  }
  button {
    display: grid;
    place-items: center;
    width: 44px;
    height: 100%;
    color: var(--n-6);
    transition:
      background var(--fast),
      color var(--fast);
  }
  button:hover {
    background: var(--n-3);
    color: var(--n-8);
  }
  button.close:hover {
    background: var(--danger);
    color: var(--on-danger);
  }
  button:focus-visible {
    outline-offset: -2px;
  }
</style>
