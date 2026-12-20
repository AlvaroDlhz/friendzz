<script lang="ts">
  import { t } from '../lib/i18n.svelte';
  import { app } from '../lib/state.svelte';
  import { copy } from '../lib/format';
  import Icon from './Icon.svelte';

  let { label, code, primary = false }: { label: string; code: string | null; primary?: boolean } =
    $props();

  let copied = $state(false);

  async function onCopy() {
    if (!code) return;
    if (await copy(code)) {
      copied = true;
      setTimeout(() => (copied = false), 1800);
    } else {
      app.notify(t('No se pudo copiar. Selecciona el código y cópialo a mano.'), 'error');
    }
  }
</script>

<div class="field">
  <span class="label">{label}</span>
  <div class="box">
    {#if code}
      <code>{code}</code>
    {:else}
      <span class="wait"><span class="spinner"></span> {t('Generando…')}</span>
    {/if}
    <button class="btn {primary ? 'primary' : 'quiet'}" onclick={onCopy} disabled={!code}>
      <Icon name={copied ? 'check' : 'copy'} size={16} />
      {copied ? t('Copiado') : t('Copiar')}
    </button>
  </div>
</div>

<style>
  .box {
    display: flex;
    align-items: center;
    gap: var(--s-2);
    padding: var(--s-1) var(--s-1) var(--s-1) var(--s-3);
    background: var(--n-0);
    border: 1px solid var(--line-strong);
    border-radius: var(--r-md);
  }
  code {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font: var(--t-xs) / 1.4 var(--mono);
    color: var(--n-7);
    user-select: all;
  }
  .wait {
    flex: 1;
    display: flex;
    align-items: center;
    gap: var(--s-2);
    color: var(--n-6);
    font-size: var(--t-xs);
  }
</style>
