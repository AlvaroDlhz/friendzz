<script lang="ts">
  // Crear un canal, por pasos: primero qué es y cómo se llama; después, lo que
  // lleva desde el principio. Si no hay nada que elegir en el segundo paso
  // (un canal de voz, o quien no es dueño), se crea desde el primero.
  import { tick } from 'svelte';
  import { call, channelIcon, type ChannelKind as Kind } from '../lib/api';
  import { t } from '../lib/i18n.svelte';
  import { READY } from '../lib/ready';
  import { app, message as errorText } from '../lib/state.svelte';
  import Icon from './Icon.svelte';
  import Modal from './Modal.svelte';

  let {
    server,
    onclose,
    oncreated,
  }: {
    server: { id: string; isOwner: boolean };
    onclose: () => void;
    /** El canal ya existe y la ventana se ha cerrado. */
    oncreated?: (id: string, kind: Kind) => void;
  } = $props();

  const KINDS: { id: Kind; label: () => string; hint: () => string }[] = [
    { id: 'text', label: () => t('Texto'), hint: () => t('Mensajes, imágenes y archivos') },
    {
      id: 'voice',
      label: () => t('Voz'),
      hint: () => t('Hablar en directo, hasta 8 personas'),
    },
    ...(READY.video
      ? [
          {
            id: 'video' as const,
            label: () => t('Vídeo'),
            hint: () => t('Verse y hablar, hasta 8 personas. La cámara la enciende cada uno'),
          },
        ]
      : []),
  ];
  /** Lo que puede llevar un canal de texto. En un servidor lo añade su dueño. */
  const TOOLS: { id: string; add: string; icon: string; label: () => string; hint: () => string }[] = [
    {
      id: 'board',
      add: 'addBoard',
      icon: 'board',
      label: () => t('Tablero'),
      hint: () => t('Un lienzo infinito para dibujar entre todos'),
    },
    {
      id: 'calendar',
      add: 'addCalendar',
      icon: 'calendar',
      label: () => t('Calendario'),
      hint: () => t('Eventos con fecha, para todos o para quien elijas'),
    },
    {
      id: 'tasks',
      add: 'addTasks',
      icon: 'tasks',
      label: () => t('Tareas'),
      hint: () => t('Reparte tareas entre los miembros'),
    },
    {
      id: 'wiki',
      add: 'addWiki',
      icon: 'wiki',
      label: () => t('Wiki'),
      hint: () => t('Artículos que escriben y validan entre todos'),
    },
    ...(READY.converter
      ? [
          {
            id: 'converter',
            add: 'addConverter',
            icon: 'convert',
            label: () => t('Conversor'),
            hint: () => t('Pasa imágenes, PDF y Word a otros formatos, sin subirlos'),
          },
        ]
      : []),
  ];

  let step = $state<1 | 2>(1);
  let kind = $state<Kind>('text');
  let name = $state('');
  let tools = $state<Record<string, boolean>>({});
  let busy = $state(false);
  let error = $state('');
  let form = $state<HTMLFormElement>();

  /** Los canales de texto se escriben como etiquetas; los de voz, libres. */
  const finalName = $derived(
    kind === 'text' ? name.trim().toLowerCase().replace(/\s+/g, '-') : name.trim(),
  );
  /** Si hay algo que elegir en el segundo paso. */
  const more = $derived(kind === 'text' && server.isOwner);

  async function go(to: 1 | 2) {
    step = to;
    error = '';
    await tick();
    form?.querySelector<HTMLElement>(to === 1 ? '#channel-name' : '[role=switch]')?.focus();
  }

  async function create() {
    busy = true;
    error = '';
    let id: string;
    try {
      id = await call<string>('createChannel', { server: server.id, name: finalName, kind });
    } catch (e) {
      error = errorText(e);
      busy = false;
      return;
    }
    // Desde aquí el canal ya existe: lo que falle se cuenta, pero no se
    // vuelve a este formulario, que crearía otro igual.
    const missing: string[] = [];
    for (const tool of more ? TOOLS.filter((x) => tools[x.id]) : []) {
      try {
        await call(tool.add, { chat: server.id, channel: id });
      } catch {
        missing.push(tool.label());
      }
    }
    await app.refresh().catch((e) => app.notify(errorText(e), 'error'));
    if (missing.length > 0) {
      app.notify(
        t('El canal está creado, pero no se pudo añadir: {tools}. Inténtalo desde el propio canal.', {
          tools: missing.join(', '),
        }),
        'error',
      );
    }
    onclose();
    oncreated?.(id, kind);
  }

  function submit(e: SubmitEvent) {
    e.preventDefault();
    if (busy || !finalName) return;
    if (step === 1 && more) void go(2);
    else void create();
  }

  /** Intro avanza también desde las opciones; con espacio se eligen. */
  function onKey(e: KeyboardEvent) {
    if (e.key !== 'Enter') return;
    // Intro mantenido no debe pasar los dos pasos de golpe.
    if (e.repeat) return e.preventDefault();
    if ((e.target as HTMLElement).matches('[role=radio], [role=switch]')) {
      e.preventDefault();
      form?.requestSubmit();
    }
  }

  function onKindKey(e: KeyboardEvent) {
    const by = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[e.key];
    if (!by) return;
    e.preventDefault();
    const at = (KINDS.findIndex((k) => k.id === kind) + by + KINDS.length) % KINDS.length;
    kind = KINDS[at].id;
    (e.currentTarget as HTMLElement).querySelectorAll<HTMLElement>('[role=radio]')[at]?.focus();
  }
</script>

<Modal title={t('Crear canal')} {onclose}>
  <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
  <form bind:this={form} onsubmit={submit} onkeydown={onKey}>
    {#if more}
      <p class="hint count" role="status">{t('Paso {n} de {total}', { n: step, total: 2 })}</p>
    {/if}
    {#if step === 1}
      <div class="step">
        <div class="field">
          <span class="label" id="kind-label">{t('Tipo de canal')}</span>
          <!-- svelte-ignore a11y_interactive_supports_focus -->
          <div class="options" role="radiogroup" aria-labelledby="kind-label" onkeydown={onKindKey}>
            {#each KINDS as k (k.id)}
              <button
                type="button"
                class="option"
                class:on={kind === k.id}
                role="radio"
                aria-checked={kind === k.id}
                tabindex={kind === k.id ? 0 : -1}
                onclick={() => (kind = k.id)}
              >
                <Icon name={channelIcon(k.id)} size={20} />
                <span class="text">
                  <strong>{k.label()}</strong>
                  <span>{k.hint()}</span>
                </span>
              </button>
            {/each}
          </div>
        </div>
        <div class="field">
          <label for="channel-name">{t('Nombre del canal')}</label>
          <!-- svelte-ignore a11y_autofocus -->
          <input
            id="channel-name"
            class="input"
            bind:value={name}
            maxlength="64"
            placeholder={kind !== 'text' ? t('Sala de estar') : t('planes')}
            autocomplete="off"
            aria-describedby={error ? 'channel-error' : undefined}
            autofocus
          />
        </div>
      </div>
    {:else}
      <div class="step">
        <p class="summary"><Icon name={channelIcon(kind)} size={16} /> <span>{finalName}</span></p>
        <div class="field">
          <span class="label" id="tools-label">{t('Herramientas')}</span>
          <div class="options" role="group" aria-labelledby="tools-label">
            {#each TOOLS as tool (tool.id)}
              <button
                type="button"
                class="option"
                role="switch"
                aria-checked={!!tools[tool.id]}
                disabled={busy}
                onclick={() => (tools[tool.id] = !tools[tool.id])}
              >
                <Icon name={tool.icon} size={20} />
                <span class="text">
                  <strong>{tool.label()}</strong>
                  <span>{tool.hint()}</span>
                </span>
                <span class="switch" class:on={tools[tool.id]} aria-hidden="true"></span>
              </button>
            {/each}
          </div>
          <p class="hint">{t('Son opcionales: también puedes añadirlas después, desde el canal.')}</p>
        </div>
        <!-- Aquí irá «Quién puede entrar», cuando el núcleo tenga permisos por
             canal. Hasta entonces no se enseña: sería una privacidad falsa. -->
      </div>
    {/if}
    {#if error}<p class="error" id="channel-error" role="alert">{error}</p>{/if}
    <div class="actions">
      {#if step === 2}
        <button class="btn quiet" type="button" disabled={busy} onclick={() => go(1)}>{t('Atrás')}</button>
      {/if}
      <button class="btn primary" type="submit" disabled={!finalName || busy}>
        {#if busy}<span class="spinner"></span>{/if}
        {step === 1 && more ? t('Siguiente') : t('Crear canal')}
      </button>
    </div>
  </form>
</Modal>

<style>
  form,
  .step {
    display: flex;
    flex-direction: column;
    gap: var(--s-4);
  }
  .step {
    animation: fade-in var(--enter);
  }
  p {
    margin: 0;
  }
  /* Pegado al título, como su segunda línea. */
  .count {
    margin-top: calc(var(--s-3) * -1);
  }
  .summary {
    display: flex;
    align-items: center;
    gap: var(--s-2);
    min-width: 0;
    color: var(--n-6);
  }
  .summary span {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--n-8);
    font-weight: var(--w-strong);
  }
  .options {
    display: grid;
    gap: var(--s-2);
  }
  .option {
    display: flex;
    align-items: center;
    gap: var(--s-3);
    padding: var(--s-2) var(--s-3);
    border-radius: var(--r-sm);
    background: var(--n-0);
    box-shadow: inset 0 0 0 1px var(--line);
    color: var(--n-6);
    text-align: left;
    transition:
      background var(--fast),
      color var(--fast);
  }
  .option:hover:not(:disabled) {
    background: var(--n-3);
  }
  .option.on {
    background: var(--n-3);
    box-shadow: inset 0 0 0 1px var(--line-focus);
    color: var(--n-8);
  }
  .text {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    line-height: 1.35;
  }
  .text strong {
    color: var(--n-8);
    font-weight: var(--w-strong);
  }
  .text span {
    color: var(--n-6);
    font-size: var(--t-xs);
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: var(--s-2);
  }
  .actions .btn {
    display: inline-flex;
    align-items: center;
    gap: var(--s-2);
  }
</style>
