<script lang="ts">
  // Primeros pasos: lo que conviene hacer al llegar. Ocupa toda la pantalla
  // de Inicio cuando aún no hay nada, y después queda como una tarjeta con
  // lo que falte, que se puede ocultar.
  import { t } from '../lib/i18n.svelte';
  import { call } from '../lib/api';
  import { app, message as errorText } from '../lib/state.svelte';
  import CodeBox from './CodeBox.svelte';
  import Icon from './Icon.svelte';

  let { compact = false, onhide }: { compact?: boolean; onhide?: () => void } = $props();

  const profile = $derived(!!app.me?.avatar || !!app.me?.handleSet);
  const contact = $derived(app.contacts.length > 0);
  const server = $derived(app.servers.length > 0);
  const done = $derived([profile, contact, server].filter(Boolean).length);

  let code = $state<string | null>(null);
  let codeError = $state('');
  function loadCode() {
    codeError = '';
    call<string>('friendCode').then(
      (c) => (code = c),
      (e) => (codeError = errorText(e)),
    );
  }
  // El código solo hace falta mientras no haya ningún contacto.
  $effect(() => {
    if (!contact && code === null && !codeError) loadCode();
  });

  function openProfile() {
    app.settingsSection = 'profile';
    app.dialog = 'settings';
  }
</script>

{#snippet step(n: number, ok: boolean, title: string, hint: string)}
  <span class="num" class:ok aria-hidden="true">
    {#if ok}<Icon name="check" size={14} />{:else}{n}{/if}
  </span>
  <span class="text">
    <span class="title">
      {title}{#if ok}<span class="sr"> — {t('hecho')}</span>{/if}
    </span>
    {#if !ok}<span class="hint">{hint}</span>{/if}
  </span>
{/snippet}

<section class="steps" class:compact aria-labelledby="first-steps">
  <div class="head">
    <h2 id="first-steps">
      {t('Primeros pasos')}<span class="n">{t('{done} de {total}', { done, total: 3 })}</span>
    </h2>
    {#if compact && onhide}
      <button class="btn quiet small" onclick={onhide}>{t('Ocultar')}</button>
    {/if}
  </div>
  <ol>
    {#if !compact || !profile}
      <li class:ok={profile}>
        {@render step(
          1,
          profile,
          t('Deja tu perfil a tu gusto'),
          t('Pon una foto y revisa tu @, que es como te mencionan y te encuentran.'),
        )}
        {#if !profile}
          <div class="act">
            <button class="btn quiet" onclick={openProfile}>{t('Abrir mi perfil')}</button>
          </div>
        {/if}
      </li>
    {/if}
    {#if !compact || !contact}
      <li class:ok={contact}>
        {@render step(
          2,
          contact,
          t('Añade a alguien'),
          t('Pásale tu código, o pega el suyo. Basta con que lo haga uno de los dos.'),
        )}
        {#if !contact}
          <div class="act wide">
            {#if codeError}
              <p class="hint">{codeError}</p>
              <button class="btn quiet" onclick={loadCode}>{t('Reintentar')}</button>
            {:else}
              <CodeBox label={t('Tu código de contacto')} {code} />
            {/if}
            <button class="btn quiet" onclick={() => (app.dialog = 'contact')}>
              <Icon name="userPlus" size={16} /> {t('Tengo el código de otra persona')}
            </button>
          </div>
        {/if}
      </li>
    {/if}
    {#if !compact || !server}
      <li class:ok={server}>
        {@render step(
          3,
          server,
          t('Entra en un servidor'),
          t('Un servidor es un grupo con canales de texto y de voz. Crea el tuyo o entra en uno con una invitación.'),
        )}
        {#if !server}
          <div class="act">
            <button class="btn quiet" onclick={() => (app.dialog = 'server')}>
              <Icon name="users" size={16} /> {t('Crear o unirme a un servidor')}
            </button>
          </div>
        {/if}
      </li>
    {/if}
  </ol>
</section>

<style>
  .steps {
    display: flex;
    flex-direction: column;
    gap: var(--s-2);
    width: 100%;
    text-align: left;
  }
  .head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--s-3);
    min-height: 28px;
  }
  h2 {
    display: flex;
    align-items: center;
    gap: var(--s-2);
    font-size: var(--t-xs);
    font-weight: 600;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    color: var(--n-6);
  }
  h2 .n {
    color: var(--n-5);
  }
  .small {
    padding: var(--s-1) var(--s-2);
    font-size: var(--t-xs);
  }
  ol {
    list-style: none;
    margin: 0;
    padding: 0;
    border-radius: var(--r-md);
    background: var(--n-2);
    overflow: hidden;
  }
  li {
    display: grid;
    grid-template-columns: 28px minmax(0, 1fr);
    column-gap: var(--s-3);
    row-gap: var(--s-3);
    padding: var(--s-4);
  }
  li + li {
    border-top: 1px solid var(--n-3);
  }
  li.ok {
    padding-block: var(--s-3);
    align-items: center;
  }
  .num {
    width: 28px;
    height: 28px;
    display: grid;
    place-items: center;
    border-radius: 50%;
    background: var(--n-3);
    color: var(--n-7);
    font-size: var(--t-sm);
    font-weight: 700;
  }
  .num.ok {
    background: var(--accent-soft);
    color: var(--accent);
  }
  .text {
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .title {
    color: var(--n-8);
    font-weight: 600;
  }
  li.ok .title {
    color: var(--n-6);
    font-weight: 400;
  }
  .hint {
    margin: 0;
    font-size: var(--t-sm);
    line-height: 1.5;
  }
  .act {
    grid-column: 2;
    display: flex;
    flex-wrap: wrap;
    align-items: flex-start;
    gap: var(--s-2);
    min-width: 0;
  }
  .act.wide {
    flex-direction: column;
    align-items: stretch;
  }
  /* El código es una línea larga: que se recorte, no que ensanche la tarjeta. */
  .act.wide > :global(.field) {
    min-width: 0;
    max-width: 100%;
  }
  .act.wide > .btn {
    align-self: flex-start;
  }
  .act .btn {
    display: inline-flex;
    align-items: center;
    gap: var(--s-2);
  }
  .sr {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
    white-space: nowrap;
  }
</style>
