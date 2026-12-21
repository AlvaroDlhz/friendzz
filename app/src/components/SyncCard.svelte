<script lang="ts">
  // En el dispositivo recién añadido: cómo va la copia de la cuenta. No
  // bloquea nada; si se corta, lo copiado se queda y sigue al volver.
  import { t, tn } from '../lib/i18n.svelte';
  import { account } from '../lib/account.svelte';
  import { formatSize } from '../lib/files.svelte';
  import Icon from './Icon.svelte';

  const sync = $derived(account.sync);
  const finished = $derived(!!sync && sync.done >= sync.total);
  const percent = $derived(sync ? Math.round((sync.done / Math.max(1, sync.total)) * 100) : 0);

  // Terminada, se va sola al rato.
  $effect(() => {
    if (!finished || sync?.filesCopy !== null && sync!.filesCopy < 1) return;
    const timer = setTimeout(() => account.dismissSync(), 12_000);
    return () => clearTimeout(timer);
  });
</script>

{#if sync}
  <section class="sync" class:paused={sync.paused} aria-labelledby="sync-title">
    <div class="head">
      <span class="badge">
        {#if finished}
          <Icon name="check" size={18} />
        {:else if sync.paused}
          <Icon name="alert" size={18} />
        {:else}
          <span class="spinner small"></span>
        {/if}
      </span>
      <div class="text">
        <strong id="sync-title">
          {#if finished}
            {t('Tu cuenta está al día en este dispositivo')}
          {:else if sync.paused}
            {t('Copia en pausa')}
          {:else}
            {t('Copiando tu cuenta a este dispositivo')}
          {/if}
        </strong>
        <span class="hint">
          {#if sync.paused}
            {t('Tu otro dispositivo se ha desconectado. Lo copiado se queda y sigue en cuanto vuelvas a abrirlo.')}
          {:else if !finished}
            {tn(sync.total, '{done} de {n} servidor o conversación', '{done} de {n} servidores y conversaciones', {
              done: sync.done,
            })}
            · {t('Puedes usar friendzz mientras tanto.')}
          {:else}
            {tn(sync.total, '{n} servidor o conversación copiado', '{n} servidores y conversaciones copiados')}
          {/if}
        </span>
      </div>
      {#if finished}
        <button class="icon-btn" aria-label={t('Cerrar')} onclick={() => account.dismissSync()}>
          <Icon name="x" size={16} />
        </button>
      {/if}
    </div>

    {#if !finished}
      <div
        class="bar"
        role="progressbar"
        aria-labelledby="sync-title"
        aria-valuemin="0"
        aria-valuemax="100"
        aria-valuenow={percent}
      >
        <span style:width="{percent}%"></span>
      </div>

      <details>
        <summary>{t('Ver qué se está copiando')}</summary>
        <ul>
          {#each sync.items as item (item.id)}
            <li>
              <Icon name={item.kind === 'server' ? 'users' : item.kind === 'notes' ? 'notes' : 'message'} size={14} />
              <span class="name">{item.name}</span>
              <span class="state {item.state}">
                {#if item.state === 'done'}
                  {t('Copiado')}
                {:else if item.state === 'copying'}
                  {sync.paused ? t('En pausa') : t('Copiando…')}
                {:else}
                  {t('En espera')}
                {/if}
              </span>
            </li>
          {/each}
        </ul>
      </details>
    {/if}

    {#if sync.files.count > 0 || sync.filesCopy !== null}
      <div class="files">
        <Icon name="image" size={16} />
        {#if sync.filesCopy !== null && sync.filesCopy < 1}
          <span class="text">
            {t('Copiando todos los archivos… {percent} %', { percent: Math.round(sync.filesCopy * 100) })}
          </span>
        {:else if sync.filesCopy === 1}
          <span class="text">{t('Todos los archivos están en este dispositivo.')}</span>
        {:else}
          <span class="text">
            {tn(
              sync.files.count,
              '{n} archivo ({size}) no está aquí todavía: se baja al abrirlo. Si no lo copias y nadie más lo conserva, no se podrá abrir.',
              '{n} archivos ({size}) no están aquí todavía: se bajan al abrirlos. Si no los copias y nadie más los conserva, no se podrán abrir.',
              { size: formatSize(sync.files.bytes) },
            )}
          </span>
          <button class="btn quiet small" onclick={() => account.copyAllFiles()} disabled={sync.paused}>
            {t('Copiar todos ({size})', { size: formatSize(sync.files.bytes) })}
          </button>
        {/if}
      </div>
    {/if}
  </section>
{/if}

<style>
  .sync {
    display: flex;
    flex-direction: column;
    gap: var(--s-3);
    padding: var(--s-4);
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    background: var(--panel);
    animation: fade-in var(--enter);
  }
  .sync.paused {
    border-color: color-mix(in srgb, var(--warning) 40%, transparent);
  }
  .head {
    display: flex;
    align-items: center;
    gap: var(--s-3);
  }
  .badge {
    flex: none;
    display: grid;
    place-items: center;
    width: 36px;
    height: 36px;
    border-radius: var(--r-sm);
    background: var(--accent-soft);
    color: var(--accent);
  }
  .paused .badge {
    background: color-mix(in srgb, var(--warning) 14%, transparent);
    color: var(--warning);
  }
  .spinner.small {
    width: 16px;
    height: 16px;
  }
  .text {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
    line-height: 1.35;
  }
  .text .hint {
    font-size: var(--t-xs);
  }
  .bar {
    height: 6px;
    overflow: hidden;
    border-radius: var(--r-full);
    background: var(--n-3);
  }
  .bar span {
    display: block;
    height: 100%;
    border-radius: inherit;
    background: var(--accent);
    transition: width var(--enter-slow);
  }
  .paused .bar span {
    background: var(--warning);
  }
  details summary {
    width: max-content;
    padding: var(--s-1) var(--s-2);
    margin-left: calc(var(--s-2) * -1);
    border-radius: var(--r-sm);
    color: var(--n-6);
    font-size: var(--t-xs);
    cursor: pointer;
  }
  details summary:hover {
    background: var(--n-3);
    color: var(--n-8);
  }
  ul {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: var(--s-1) var(--s-4);
    margin: var(--s-2) 0 0;
    padding: 0;
    list-style: none;
    font-size: var(--t-xs);
  }
  li {
    display: flex;
    align-items: center;
    gap: var(--s-2);
    min-width: 0;
    color: var(--n-6);
  }
  .name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--n-7);
  }
  .state.done {
    color: var(--success);
  }
  .state.copying {
    color: var(--n-8);
  }
  .files {
    display: flex;
    align-items: center;
    gap: var(--s-3);
    padding-top: var(--s-3);
    border-top: 1px solid var(--line);
    color: var(--n-6);
    font-size: var(--t-xs);
  }
  .files .text {
    color: var(--n-7);
  }
  .files .btn {
    flex: none;
  }
</style>
