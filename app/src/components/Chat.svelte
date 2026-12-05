<script lang="ts">
  import { tick, untrack } from 'svelte';
  import type { FileInfo, Message } from '../lib/api';
  import * as files from '../lib/files.svelte';
  import { app, message as errorText } from '../lib/state.svelte';
  import { avatarColor, copy, formatDay, formatTime, sameDay, statusLabel } from '../lib/format';
  import Attachment from './Attachment.svelte';
  import Avatar from './Avatar.svelte';
  import ComposerMenu, { type ComposerOption } from './ComposerMenu.svelte';
  import Icon from './Icon.svelte';
  import MediaViewer from './MediaViewer.svelte';
  import MessageMenu from './MessageMenu.svelte';
  import Modal from './Modal.svelte';

  /** Mensajes seguidos del mismo autor se agrupan si distan menos de esto. */
  const GROUP_MS = 5 * 60_000;

  let scroller = $state<HTMLElement>();
  let input = $state<HTMLTextAreaElement>();
  let draft = $state('');
  let loadingOlder = $state(false);
  /** Si la vista está pegada al final, los mensajes nuevos la arrastran. */
  let pinned = true;

  let replyingTo = $state<Message | null>(null);
  let editing = $state<Message | null>(null);
  let deleting = $state<Message | null>(null);
  const ATTACH: ComposerOption[] = [
    { id: 'image', icon: 'image', label: 'Imagen', hint: 'Fotos y capturas' },
    { id: 'video', icon: 'video', label: 'Video', hint: 'Clips y grabaciones' },
    { id: 'file', icon: 'file', label: 'Archivo', hint: 'Cualquier archivo, hasta 100 MB' },
  ];
  const ACCEPT: Record<string, string> = {
    image: 'image/jpeg,image/png,image/webp,image/gif',
    video: 'video/mp4,video/webm,video/ogg',
    file: '',
  };

  let picker = $state<HTMLInputElement>();
  /** Archivo elegido, a la espera de enviarse. */
  let staged = $state<files.Staged | null>(null);
  let staging = $state(false);
  /** Envío en curso: fracción entregada y cómo cancelarlo. */
  let upload = $state<{ fraction: number; abort: AbortController } | null>(null);
  let viewing = $state<FileInfo | null>(null);
  /** Hay un archivo arrastrándose sobre el chat. */
  let dragging = $state(0);
  const ARTIFACTS: ComposerOption[] = [
    { id: 'board', icon: 'board', label: 'Tablero', hint: 'Un espacio compartido en este chat', soon: true },
  ];

  let extras = $state<'attach' | 'artifacts' | null>(null);
  let attachBtn = $state<HTMLButtonElement>();
  let artifactsBtn = $state<HTMLButtonElement>();

  let menu = $state<{ msg: Message; x: number; y: number; emojiOnly: boolean } | null>(null);
  /** Mensaje resaltado un momento tras saltar a él desde una cita. */
  let flashed = $state<string | null>(null);

  const title = $derived(app.contact?.name ?? app.channel?.name ?? '');
  const placeholder = $derived(
    app.view.kind === 'dm' ? `Escribe a ${title}` : `Escribe en #${title}`,
  );

  // Al cambiar de chat: ir al final y enfocar el cuadro de texto.
  $effect(() => {
    void app.chatKey;
    pinned = true;
    draft = '';
    replyingTo = null;
    editing = null;
    menu = null;
    staged = null;
    viewing = null;
    dragging = 0;
    // Sin `untrack`, empezar un envío contaría como cambiar de chat.
    untrack(() => upload?.abort.abort());
    void tick().then(() => input?.focus());
  });

  // Al llegar mensajes: seguir abajo solo si ya estábamos abajo.
  $effect(() => {
    void app.arrivals;
    if (pinned) void tick().then(toBottom);
  });

  // Si eliminan el mensaje al que respondía o que editaba, se cancela.
  $effect(() => {
    const ids = new Set(app.messages.map((m) => m.id));
    if (replyingTo && !ids.has(replyingTo.id)) replyingTo = null;
    if (editing && !ids.has(editing.id)) cancelCompose();
  });

  function toBottom() {
    if (scroller) scroller.scrollTop = scroller.scrollHeight;
  }

  function onScroll() {
    if (!scroller) return;
    pinned = scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight < 80;
  }

  async function loadOlder() {
    if (!scroller || loadingOlder) return;
    loadingOlder = true;
    const before = scroller.scrollHeight;
    await app.loadOlder();
    await tick();
    // Mantiene a la vista el mensaje que se estaba leyendo.
    scroller.scrollTop += scroller.scrollHeight - before;
    loadingOlder = false;
  }

  async function setDraft(text: string) {
    draft = text;
    await tick();
    resize();
    input?.focus();
  }

  // ── Adjuntos ────────────────────────────────────────────────────────

  function pickFile(kind: string) {
    if (!picker) return;
    picker.accept = ACCEPT[kind] ?? '';
    picker.value = '';
    picker.click();
  }

  async function attach(file: File | undefined | null) {
    if (!file || upload || staging) return;
    if (editing) {
      app.notify('Termina de editar antes de adjuntar un archivo.', 'error');
      return;
    }
    const problem = files.rejection(file);
    if (problem) {
      app.notify(problem, 'error');
      return;
    }
    staging = true;
    try {
      staged = await files.stage(file);
    } finally {
      staging = false;
    }
    input?.focus();
  }

  function onPaste(e: ClipboardEvent) {
    const file = Array.from(e.clipboardData?.files ?? [])[0];
    if (!file) return;
    e.preventDefault();
    void attach(file);
  }

  const hasFiles = (e: DragEvent) => e.dataTransfer?.types.includes('Files') ?? false;

  function onDrop(e: DragEvent) {
    if (!hasFiles(e)) return;
    e.preventDefault();
    dragging = 0;
    const dropped = e.dataTransfer?.files;
    if (dropped && dropped.length > 1) app.notify('Los archivos se envían de uno en uno.');
    void attach(dropped?.[0]);
  }

  async function sendFile() {
    const target = app.target;
    const item = staged;
    if (!target || !item || upload) return;
    const text = draft.trim();
    const reply = replyingTo;
    const abort = new AbortController();
    upload = { fraction: 0, abort };
    try {
      await files.send(target, item, text, reply?.id, (f) => upload && (upload.fraction = f), abort.signal);
      pinned = true;
      // Solo se limpia si sigue siendo el mismo borrador.
      if (staged === item) {
        staged = null;
        replyingTo = null;
        await setDraft('');
      }
    } catch (e) {
      if (!abort.signal.aborted) app.notify(errorText(e), 'error');
    } finally {
      upload = null;
    }
  }

  async function send() {
    if (staged) return sendFile();
    const text = draft.trim();
    if (!text) return;
    const edit = editing;
    const reply = replyingTo;
    // Se vacía antes de enviar para no borrar lo que se escriba mientras tanto.
    editing = null;
    replyingTo = null;
    await setDraft('');
    try {
      if (edit) {
        if (text !== edit.text) await app.edit(edit.id, text);
      } else {
        pinned = true;
        await app.send(text, reply?.id);
      }
    } catch (e) {
      if (!draft) {
        editing = edit;
        replyingTo = reply;
        await setDraft(text);
      }
      app.notify(errorText(e), 'error');
    }
  }

  function onKey(e: KeyboardEvent) {
    if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) {
      e.preventDefault();
      void send();
    } else if (e.key === 'Escape' && (editing || replyingTo)) {
      e.preventDefault();
      cancelCompose();
    } else if (e.key === 'Escape' && staged && !upload) {
      e.preventDefault();
      staged = null;
    }
  }

  function resize() {
    if (!input) return;
    input.style.height = 'auto';
    input.style.height = `${Math.min(input.scrollHeight, 200)}px`;
  }

  // ── Acciones sobre un mensaje ───────────────────────────────────────

  function startReply(msg: Message) {
    if (editing) void setDraft('');
    editing = null;
    replyingTo = msg;
    input?.focus();
  }

  function startEdit(msg: Message) {
    replyingTo = null;
    editing = msg;
    void setDraft(msg.text);
  }

  function cancelCompose() {
    if (editing) void setDraft('');
    editing = null;
    replyingTo = null;
    input?.focus();
  }

  async function copyText(msg: Message) {
    if (await copy(msg.text)) app.notify('Mensaje copiado');
    else app.notify('No se pudo copiar el mensaje', 'error');
  }

  function react(msg: Message, emoji: string) {
    app.toggleReaction(msg, emoji).catch((e) => app.notify(errorText(e), 'error'));
  }

  async function confirmDelete() {
    const msg = deleting;
    deleting = null;
    if (!msg) return;
    try {
      await app.remove(msg.id);
    } catch (e) {
      app.notify(errorText(e), 'error');
    }
  }

  function openMenu(e: MouseEvent, msg: Message) {
    e.preventDefault();
    menu = { msg, x: e.clientX, y: e.clientY, emojiOnly: false };
  }

  /** Abre el menú pegado al botón que lo pide. */
  function openMenuAt(e: MouseEvent, msg: Message, emojiOnly: boolean) {
    const rect = (e.currentTarget as HTMLElement).getBoundingClientRect();
    menu = { msg, x: rect.left, y: rect.bottom + 4, emojiOnly };
  }

  function jumpTo(id: string) {
    const target = document.getElementById(`msg-${id}`);
    if (!target) {
      app.notify('Ese mensaje no está cargado. Sube para cargar mensajes anteriores.');
      return;
    }
    target.scrollIntoView({ block: 'center', behavior: 'smooth' });
    flashed = id;
    setTimeout(() => {
      if (flashed === id) flashed = null;
    }, 1600);
  }
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<section
  class="chat"
  ondragenter={(e) => hasFiles(e) && dragging++}
  ondragleave={(e) => hasFiles(e) && (dragging = Math.max(0, dragging - 1))}
  ondragover={(e) => hasFiles(e) && e.preventDefault()}
  ondrop={onDrop}
>
  <header>
    {#if app.view.kind === 'dm' && app.contact}
      <Avatar id={app.contact.id} name={app.contact.name} size={28} status={app.contact.status} />
      <h1>{app.contact.name}</h1>
      <span class="hint">
        {statusLabel(app.contact.status)}{app.contact.statusText
          ? ` · ${app.contact.statusText}`
          : ''}
      </span>
    {:else}
      <span class="hash"><Icon name="hash" size={20} /></span>
      <h1>{title}</h1>
    {/if}
  </header>

  <div class="scroller" bind:this={scroller} onscroll={onScroll}>
    {#if app.messagesLoading}
      <div class="state"><span class="spinner"></span></div>
    {:else if app.messages.length === 0}
      <div class="state">
        {#if app.view.kind === 'dm'}
          <h2>Aquí empieza tu conversación con {title}</h2>
          <p class="hint">
            {#if app.contact?.online}
              Los mensajes viajan directamente entre vuestros equipos.
            {:else}
              {title} no está en línea. Lo que escribas se guardará aquí y le llegará cuando
              coincidáis conectados.
            {/if}
          </p>
        {:else}
          <h2>Este es el principio de #{title}</h2>
          <p class="hint">Aún no hay mensajes. Escribe el primero.</p>
        {/if}
      </div>
    {:else}
      <div class="messages">
        {#if app.hasOlder}
          <button class="btn quiet older" onclick={loadOlder} disabled={loadingOlder}>
            {loadingOlder ? 'Cargando…' : 'Cargar mensajes anteriores'}
          </button>
        {/if}
        {#each app.messages as msg, i (msg.id)}
          {@const prev = app.messages[i - 1]}
          {@const newDay = !prev || !sameDay(prev.ts, msg.ts)}
          {@const head = newDay || prev.author !== msg.author || msg.ts - prev.ts > GROUP_MS}
          {#if newDay}
            <div class="day"><span>{formatDay(msg.ts)}</span></div>
          {/if}
          <article
            id="msg-{msg.id}"
            class="msg"
            class:head
            class:mine={msg.mine}
            class:flash={flashed === msg.id}
            class:active={menu?.msg.id === msg.id || editing?.id === msg.id}
          >
            {#if !msg.mine}
              <span class="gutter">
                {#if head}<Avatar id={msg.author} name={msg.authorName} size={32} />{/if}
              </span>
            {/if}
            <!-- svelte-ignore a11y_no_static_element_interactions -->
            <div class="stack" oncontextmenu={(e) => openMenu(e, msg)}>
              {#if head && !msg.mine && app.view.kind === 'server'}
                <span class="author" style:color={avatarColor(msg.author)}>{msg.authorName}</span>
              {/if}
              <div class="bubble">
                {#if msg.replyTo}
                  {@const quote = msg.replyTo}
                  <button
                    class="quote"
                    disabled={quote.missing}
                    onclick={() => jumpTo(quote.id)}
                    title={quote.missing ? undefined : 'Ir al mensaje'}
                  >
                    {#if quote.missing}
                      <span class="quote-text">Mensaje eliminado</span>
                    {:else}
                      <span class="quote-author">{quote.authorName}</span>
                      <span class="quote-text">{quote.text}</span>
                    {/if}
                  </button>
                {/if}
                {#if msg.file}
                  <Attachment file={msg.file} onview={(f) => (viewing = f)} />
                {/if}
                <div class="line">
                  <span class="text">{msg.text}</span>
                  <span class="meta">
                    {#if msg.edited}editado ·{/if}
                    <time>{formatTime(msg.ts)}</time>
                  </span>
                </div>
              </div>
              {#if msg.reactions.length > 0}
                <div class="reactions">
                  {#each msg.reactions as reaction (reaction.emoji)}
                    <button
                      class="chip"
                      class:on={reaction.mine}
                      onclick={() => react(msg, reaction.emoji)}
                      title={reaction.mine ? 'Quitar tu reacción' : 'Reaccionar también'}
                      aria-pressed={reaction.mine}
                    >
                      <span class="emoji">{reaction.emoji}</span>
                      {reaction.count}
                    </button>
                  {/each}
                </div>
              {/if}
            </div>
            <div class="tools">
              <button
                onclick={(e) => openMenuAt(e, msg, true)}
                title="Reaccionar"
                aria-label="Reaccionar"
              >
                <Icon name="smile" size={16} />
              </button>
              <button onclick={() => startReply(msg)} title="Responder" aria-label="Responder">
                <Icon name="reply" size={16} />
              </button>
              <button
                onclick={(e) => openMenuAt(e, msg, false)}
                title="Más acciones"
                aria-label="Más acciones"
                aria-haspopup="menu"
              >
                <Icon name="more" size={16} />
              </button>
            </div>
          </article>
        {/each}
      </div>
    {/if}
  </div>

  <div class="compose">
    <button
      bind:this={artifactsBtn}
      class="extra"
      class:open={extras === 'artifacts'}
      type="button"
      onclick={() => (extras = extras === 'artifacts' ? null : 'artifacts')}
      title="Artefactos"
      aria-label="Artefactos"
      aria-haspopup="menu"
      aria-expanded={extras === 'artifacts'}
    >
      <Icon name="plus" size={20} />
    </button>
    <button
      bind:this={attachBtn}
      class="extra"
      class:open={extras === 'attach'}
      type="button"
      onclick={() => (extras = extras === 'attach' ? null : 'attach')}
      title="Adjuntar"
      aria-label="Adjuntar"
      aria-haspopup="menu"
      aria-expanded={extras === 'attach'}
    >
      <Icon name="paperclip" size={20} />
    </button>
    <div class="bar">
    {#if editing || replyingTo}
      <div class="banner">
        <Icon name={editing ? 'pencil' : 'reply'} size={16} />
        <span class="banner-text">
          {#if editing}
            Editando tu mensaje
          {:else if replyingTo}
            Respondiendo a <strong>{replyingTo.mine ? 'ti' : replyingTo.authorName}</strong>:
            {replyingTo.text || replyingTo.file?.name}
          {/if}
        </span>
        <button class="icon-btn" onclick={cancelCompose} title="Cancelar (Esc)" aria-label="Cancelar">
          <Icon name="x" size={16} />
        </button>
      </div>
    {/if}
    {#if staged}
      {@const item = staged}
      <div class="staged" class:joined={editing || replyingTo}>
        <span class="staged-thumb">
          {#if item.preview}
            <img src={item.preview} alt="" />
          {:else}
            <Icon name={item.kind} size={20} />
          {/if}
        </span>
        <span class="staged-info">
          <span class="staged-name">{item.file.name}</span>
          <span class="staged-sub">
            {#if upload}
              Enviando… {Math.round(upload.fraction * 100)} %
            {:else}
              {files.formatSize(item.file.size)}
            {/if}
          </span>
          {#if upload}
            <span class="track"><span class="fill" style:width="{upload.fraction * 100}%"></span></span>
          {/if}
        </span>
        <button
          class="icon-btn"
          onclick={() => (upload ? upload.abort.abort() : (staged = null))}
          title={upload ? 'Cancelar envío' : 'Quitar archivo (Esc)'}
          aria-label={upload ? 'Cancelar envío' : 'Quitar archivo'}
        >
          <Icon name="x" size={16} />
        </button>
      </div>
    {/if}
    <form
      class="composer"
      onsubmit={(e) => {
        e.preventDefault();
        void send();
      }}
    >
      <textarea
        bind:this={input}
        bind:value={draft}
        oninput={resize}
        onkeydown={onKey}
        onpaste={onPaste}
        rows="1"
        maxlength="4000"
        disabled={!!upload}
        placeholder={staged ? 'Añade un mensaje (opcional)' : placeholder}
        aria-label={placeholder}
      ></textarea>
      <button
        class="send"
        type="submit"
        disabled={upload !== null || (!staged && !draft.trim())}
        title={editing ? 'Guardar (Intro)' : 'Enviar (Intro)'}
        aria-label={editing ? 'Guardar cambios' : 'Enviar mensaje'}
      >
        <Icon name={editing ? 'check' : 'send'} />
      </button>
    </form>
    </div>
  </div>
  <input
    bind:this={picker}
    type="file"
    hidden
    onchange={() => attach(picker?.files?.[0])}
  />
  {#if dragging > 0}
    <div class="dropzone">
      <Icon name="paperclip" size={28} />
      <strong>Suelta el archivo para adjuntarlo</strong>
      <span>Hasta 100 MB. Podrás añadir un mensaje antes de enviarlo.</span>
    </div>
  {/if}
</section>

{#if extras === 'attach' && attachBtn}
  <ComposerMenu
    title="Adjuntar"
    options={ATTACH}
    anchor={attachBtn}
    onpick={(o) => pickFile(o.id)}
    onclose={() => (extras = null)}
  />
{:else if extras === 'artifacts' && artifactsBtn}
  <ComposerMenu
    title="Artefactos"
    options={ARTIFACTS}
    anchor={artifactsBtn}
    onpick={(o) => app.notify(`${o.label}: todavía no disponible`)}
    onclose={() => (extras = null)}
  />
{/if}

{#if menu}
  {@const target = menu.msg}
  <MessageMenu
    msg={target}
    x={menu.x}
    y={menu.y}
    emojiOnly={menu.emojiOnly}
    onreact={(emoji) => react(target, emoji)}
    onreply={() => startReply(target)}
    oncopy={() => copyText(target)}
    onedit={() => startEdit(target)}
    ondelete={() => (deleting = target)}
    onclose={() => (menu = null)}
  />
{/if}

{#if viewing}
  <MediaViewer file={viewing} onclose={() => (viewing = null)} />
{/if}

{#if deleting}
  <Modal title="Eliminar mensaje" onclose={() => (deleting = null)}>
    <p class="preview">{deleting.text || deleting.file?.name}</p>
    <p class="hint">
      {#if deleting.file}El archivo adjunto también se borrará de sus equipos.{/if}
      Se borrará para todos los miembros, también para quienes se conecten más tarde. No se puede
      deshacer.
    </p>
    <div class="confirm">
      <button class="btn quiet" onclick={() => (deleting = null)}>Cancelar</button>
      <button class="btn danger" onclick={confirmDelete}>Eliminar mensaje</button>
    </div>
  </Modal>
{/if}

<style>
  .chat {
    position: relative;
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    background: var(--n-2);
  }
  header {
    flex: none;
    display: flex;
    align-items: center;
    gap: var(--s-3);
    height: 52px;
    padding: 0 var(--s-4);
    border-bottom: 1px solid var(--n-0);
  }
  h1 {
    font-size: var(--t-md);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .hash {
    color: var(--n-6);
    margin-right: calc(var(--s-2) * -1);
  }
  header :global(.dot) {
    border-color: var(--n-2);
  }
  .scroller {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
  }
  .state {
    margin: auto;
    max-width: 440px;
    padding: var(--s-6);
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--s-2);
    text-align: center;
  }
  .state h2 {
    font-size: var(--t-lg);
  }
  .state .hint {
    font-size: var(--t-sm);
  }
  .messages {
    width: 100%;
    max-width: 920px;
    margin: auto auto 0;
    padding: var(--s-4) var(--s-4) var(--s-2);
    display: flex;
    flex-direction: column;
  }
  .older {
    align-self: center;
    margin-bottom: var(--s-4);
  }
  .day {
    display: flex;
    align-items: center;
    gap: var(--s-3);
    margin: var(--s-4) 0 var(--s-1);
    color: var(--n-6);
    font-size: var(--t-xs);
    font-weight: 600;
  }
  .day::before,
  .day::after {
    content: '';
    flex: 1;
    height: 1px;
    background: var(--n-4);
  }
  /* Los mensajes ajenos van a la izquierda con avatar; los míos, a la
     derecha y sin él. */
  .msg {
    display: flex;
    align-items: flex-start;
    gap: var(--s-2);
    margin-top: 2px;
    border-radius: var(--r-md);
    transition: background 400ms ease-out;
  }
  .msg.flash {
    background: var(--accent-soft);
  }
  .msg.head {
    margin-top: var(--s-3);
  }
  .msg.mine {
    justify-content: flex-end;
  }
  .gutter {
    flex: none;
    width: 32px;
  }
  .stack {
    min-width: 0;
    max-width: min(72%, 560px);
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: var(--s-1);
  }
  .mine .stack {
    align-items: flex-end;
  }
  .author {
    padding-left: var(--s-3);
    font-size: var(--t-xs);
    font-weight: 600;
    line-height: 1.3;
  }
  .bubble {
    display: flex;
    flex-direction: column;
    gap: var(--s-1);
    max-width: 100%;
    padding: var(--s-2) var(--s-3);
    border-radius: var(--r-lg);
    background: var(--bubble-other);
    color: var(--n-8);
  }
  .mine .bubble {
    background: var(--bubble-mine);
  }
  /* La esquina junto al autor se afila en el primer mensaje del grupo. */
  .head:not(.mine) .bubble {
    border-top-left-radius: var(--s-1);
  }
  .head.mine .bubble {
    border-top-right-radius: var(--s-1);
  }
  .line {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    justify-content: flex-end;
    column-gap: var(--s-3);
  }
  .text {
    flex: 1 1 auto;
    min-width: 0;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    user-select: text;
  }
  .meta {
    flex: none;
    font-size: 11px;
    line-height: 1.6;
    color: var(--n-6);
    font-variant-numeric: tabular-nums;
  }
  .mine .meta {
    color: #a8c2af;
  }

  /* Cita del mensaje al que se responde */
  .quote {
    display: flex;
    flex-direction: column;
    min-width: 0;
    max-width: 100%;
    padding: 2px var(--s-2);
    border-left: 2px solid var(--accent);
    border-radius: 2px var(--r-sm) var(--r-sm) 2px;
    background: rgba(0, 0, 0, 0.18);
    text-align: left;
    font-size: var(--t-xs);
    line-height: 1.4;
    transition: background var(--fast);
  }
  .quote:hover:not(:disabled) {
    background: rgba(0, 0, 0, 0.3);
  }
  .quote:disabled {
    border-left-color: var(--n-5);
    font-style: italic;
  }
  .quote-author {
    color: var(--accent);
    font-weight: 600;
  }
  .quote-text {
    color: var(--n-7);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  /* Reacciones bajo la burbuja */
  .reactions {
    display: flex;
    flex-wrap: wrap;
    gap: var(--s-1);
  }
  .mine .reactions {
    justify-content: flex-end;
  }
  .chip {
    display: inline-flex;
    align-items: center;
    gap: var(--s-1);
    height: 24px;
    padding: 0 var(--s-2);
    border: 1px solid transparent;
    border-radius: var(--r-full);
    background: var(--n-3);
    color: var(--n-7);
    font-size: var(--t-xs);
    font-weight: 600;
    font-variant-numeric: tabular-nums;
    transition:
      background var(--fast),
      border-color var(--fast);
  }
  .chip:hover {
    background: var(--n-4);
  }
  .chip.on {
    background: var(--accent-soft);
    border-color: var(--accent);
    color: var(--accent);
  }
  .emoji {
    font-size: 14px;
    line-height: 1;
  }

  /* Botones que aparecen al pasar el ratón, en el lado libre de la burbuja */
  .tools {
    flex: none;
    align-self: center;
    display: flex;
    padding: 2px;
    border-radius: var(--r-sm);
    background: var(--n-1);
    border: 1px solid var(--n-4);
    opacity: 0;
    transition: opacity var(--fast);
  }
  .mine .tools {
    order: -1;
  }
  .msg:hover .tools,
  .msg:focus-within .tools,
  .msg.active .tools {
    opacity: 1;
  }
  .tools button {
    display: grid;
    place-items: center;
    width: 28px;
    height: 28px;
    border-radius: 4px;
    color: var(--n-6);
    transition:
      background var(--fast),
      color var(--fast);
  }
  .tools button:hover {
    background: var(--n-3);
    color: var(--n-8);
  }

  /* Zona de escritura */
  .compose {
    flex: none;
    display: flex;
    align-items: flex-end;
    gap: var(--s-2);
    width: calc(100% - 2 * var(--s-4));
    max-width: calc(920px - 2 * var(--s-4));
    margin: 0 auto var(--s-4);
  }
  .banner {
    display: flex;
    align-items: center;
    gap: var(--s-2);
    padding: var(--s-1) var(--s-1) var(--s-1) var(--s-3);
    background: var(--n-1);
    border: 1px solid var(--n-4);
    border-bottom: 0;
    border-radius: var(--r-md) var(--r-md) 0 0;
    color: var(--n-6);
    font-size: var(--t-xs);
  }
  .banner-text {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .banner strong {
    color: var(--n-8);
    font-weight: 600;
  }
  .banner .icon-btn {
    width: 24px;
    height: 24px;
  }
  .banner + .composer {
    border-top-left-radius: 0;
    border-top-right-radius: 0;
  }
  .staged {
    display: flex;
    align-items: center;
    gap: var(--s-3);
    padding: var(--s-2);
    background: var(--n-1);
    border: 1px solid var(--n-4);
    border-bottom: 0;
    border-radius: var(--r-md) var(--r-md) 0 0;
  }
  .staged.joined {
    border-radius: 0;
  }
  .staged + .composer {
    border-top-left-radius: 0;
    border-top-right-radius: 0;
  }
  .staged-thumb {
    flex: none;
    display: grid;
    place-items: center;
    width: 48px;
    height: 48px;
    overflow: hidden;
    border-radius: var(--r-sm);
    background: var(--n-3);
    color: var(--accent);
  }
  .staged-thumb img {
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
  .staged-info {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .staged-name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-weight: 500;
    color: var(--n-8);
  }
  .staged-sub {
    font-size: var(--t-xs);
    color: var(--n-6);
  }
  .track {
    display: block;
    height: 3px;
    margin-top: 2px;
    border-radius: 2px;
    background: var(--n-4);
    overflow: hidden;
  }
  .fill {
    display: block;
    height: 100%;
    background: var(--accent);
    transition: width var(--fast);
  }
  .dropzone {
    position: absolute;
    inset: var(--s-3);
    z-index: 5;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: var(--s-2);
    border: 2px dashed var(--accent);
    border-radius: var(--r-lg);
    background: rgb(13 16 18 / 0.86);
    color: var(--accent);
    text-align: center;
    pointer-events: none;
  }
  .dropzone strong {
    color: var(--n-8);
    font-size: var(--t-md);
  }
  .dropzone span {
    color: var(--n-6);
    font-size: var(--t-xs);
  }
  .preview {
    padding: var(--s-2) var(--s-3);
    border-radius: var(--r-sm);
    background: var(--n-0);
    color: var(--n-7);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    max-height: 120px;
    overflow-y: auto;
  }
  .confirm {
    display: flex;
    justify-content: flex-end;
    gap: var(--s-2);
  }
  .bar {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }
  .extra {
    flex: none;
    display: grid;
    place-items: center;
    width: 48px;
    height: 48px;
    border-radius: var(--r-md);
    background: var(--n-3);
    color: var(--n-6);
    transition:
      background var(--fast),
      color var(--fast);
  }
  .extra:hover,
  .extra.open {
    background: var(--n-4);
    color: var(--n-8);
  }
  .extra.open {
    color: var(--accent);
  }
  .composer {
    flex: none;
    display: flex;
    align-items: flex-end;
    gap: var(--s-2);
    padding: var(--s-1) var(--s-1) var(--s-1) var(--s-3);
    background: var(--n-3);
    border: 1px solid transparent;
    border-radius: var(--r-md);
    transition: border-color var(--fast);
  }
  .composer:focus-within {
    border-color: var(--n-5);
  }
  textarea {
    flex: 1;
    min-width: 0;
    resize: none;
    border: 0;
    outline: 0;
    background: none;
    color: var(--n-8);
    padding: 9px 0;
    line-height: 1.4;
    max-height: 200px;
  }
  textarea::placeholder {
    color: var(--n-6);
  }
  .send {
    flex: none;
    display: grid;
    place-items: center;
    width: 38px;
    height: 38px;
    border-radius: var(--r-sm);
    background: var(--accent);
    color: var(--on-accent);
    transition:
      background var(--fast),
      color var(--fast);
  }
  .send:hover:not(:disabled) {
    background: var(--accent-hover);
  }
  .send:disabled {
    background: transparent;
    color: var(--n-5);
  }
</style>
