<script lang="ts">
  // La lista de tareas de un canal. El dueño del servidor las crea y las
  // reparte; cada uno marca las suyas, y de cada tarea cuelga una
  // conversación como las de los mensajes.
  import type { Task } from '../lib/api';
  import { compare, t, tn } from '../lib/i18n.svelte';
  import { spell } from '../lib/spell.svelte';
  import { app, message as errorText } from '../lib/state.svelte';
  import Avatar from './Avatar.svelte';
  import Icon from './Icon.svelte';
  import Modal from './Modal.svelte';

  const owner = $derived(app.server?.isOwner ?? false);
  const silenced = $derived(app.server?.silenced ?? false);

  let onlyMine = $state(false);
  const shown = $derived(onlyMine ? app.tasks.filter((k) => k.mine) : app.tasks);
  const pending = $derived(shown.filter((k) => !k.done));
  const finished = $derived(
    shown.filter((k) => k.done).sort((a, b) => (b.doneAt ?? 0) - (a.doneAt ?? 0)),
  );
  const minePending = $derived(app.tasks.filter((k) => k.mine && !k.done).length);

  /** La tarea que se está creando (`'new'`) o cambiando. */
  let editing = $state<Task | 'new' | null>(null);
  let title = $state('');
  let note = $state('');
  let member = $state('');
  let busy = $state(false);
  let error = $state('');
  let deleting = $state<Task | null>(null);
  /** Tareas cuya marca se está enviando. */
  let marking = $state<Record<string, boolean>>({});

  const people = $derived([...app.members].sort((a, b) => compare(a.name, b.name)));
  const ready = $derived(title.trim() !== '' && member !== '');
  const unsaved = $derived(
    editing === 'new'
      ? (title + note).trim() !== ''
      : !!editing &&
          (title !== editing.title || note !== editing.note || member !== editing.assignee),
  );

  function startNew() {
    title = '';
    note = '';
    member = '';
    error = '';
    editing = 'new';
  }

  function startEdit(task: Task) {
    title = task.title;
    note = task.note;
    member = task.assignee;
    error = '';
    editing = task;
  }

  async function submit(e: SubmitEvent) {
    e.preventDefault();
    if (!ready || busy || !editing) return;
    busy = true;
    error = '';
    try {
      if (editing === 'new') await app.addTask(title.trim(), note.trim(), member);
      else await app.editTask(editing.id, title.trim(), note.trim(), member);
      editing = null;
    } catch (err) {
      error = errorText(err);
    } finally {
      busy = false;
    }
  }

  async function toggle(task: Task) {
    if (marking[task.id]) return;
    marking[task.id] = true;
    try {
      await app.setTaskDone(task.id, !task.done);
    } catch (e) {
      app.notify(errorText(e), 'error');
    } finally {
      delete marking[task.id];
    }
  }

  async function remove() {
    if (!deleting || busy) return;
    busy = true;
    try {
      await app.deleteTask(deleting.id);
      deleting = null;
    } catch (e) {
      app.notify(errorText(e), 'error');
    } finally {
      busy = false;
    }
  }

  function talk(task: Task) {
    app.openTaskThread(task).catch((e) => app.notify(errorText(e), 'error'));
  }
</script>

{#snippet row(task: Task)}
  {@const can = (task.mine || owner) && !silenced}
  <li class:done={task.done} class:open={app.thread?.task?.id === task.id}>
    <button
      class="check"
      role="checkbox"
      aria-checked={task.done}
      aria-label={task.done
        ? t('Marcar «{title}» como pendiente', { title: task.title })
        : t('Marcar «{title}» como hecha', { title: task.title })}
      title={can ? undefined : t('Solo puede marcarla quien la tiene asignada')}
      disabled={!can || marking[task.id]}
      onclick={() => toggle(task)}
    >
      {#if task.done}<Icon name="check" size={14} />{/if}
    </button>
    <div class="body">
      <p class="title">{task.title}</p>
      {#if task.note}<p class="note">{task.note}</p>{/if}
      <div class="meta">
        <span class="who" class:me={task.mine}>
          <Avatar id={task.assignee} name={task.assigneeName} size={18} />
          {task.mine ? t('Para ti') : task.assigneeName}
        </span>
        <button
          class="talk"
          class:unread={!!task.thread?.unread}
          onclick={() => talk(task)}
          aria-label={t('Conversación de «{title}»', { title: task.title })}
        >
          <Icon name="thread" size={14} />
          {#if task.thread}
            {tn(task.thread.count, '{n} respuesta', '{n} respuestas')}
          {:else}
            {t('Conversar')}
          {/if}
        </button>
      </div>
    </div>
    {#if owner}
      <div class="tools">
        <button
          class="icon-btn"
          onclick={() => startEdit(task)}
          title={t('Cambiar')}
          aria-label={t('Cambiar «{title}»', { title: task.title })}
        >
          <Icon name="pencil" size={16} />
        </button>
        <button
          class="icon-btn"
          onclick={() => (deleting = task)}
          title={t('Quitar')}
          aria-label={t('Quitar «{title}»', { title: task.title })}
        >
          <Icon name="trash" size={16} />
        </button>
      </div>
    {/if}
  </li>
{/snippet}

<section class="tasks">
  <div class="inner">
    <div class="bar">
      <div class="filter" role="group" aria-label={t('Qué tareas ver')}>
        <button aria-pressed={!onlyMine} onclick={() => (onlyMine = false)}>{t('Todas')}</button>
        <button aria-pressed={onlyMine} onclick={() => (onlyMine = true)}>
          {t('Las mías')}
          {#if minePending > 0}<span class="count">{minePending}</span>{/if}
        </button>
      </div>
      <span class="grow"></span>
      {#if owner}
        <button class="btn primary" onclick={startNew}>
          <Icon name="plus" size={16} />
          {t('Nueva tarea')}
        </button>
      {/if}
    </div>

    {#if shown.length === 0}
      <div class="empty">
        <Icon name="tasks" size={28} />
        {#if app.tasks.length > 0}
          <strong>{t('No tienes tareas')}</strong>
          <p class="hint">{t('Cuando te asignen alguna, aparecerá aquí.')}</p>
        {:else if owner}
          <strong>{t('Aún no hay tareas')}</strong>
          <p class="hint">{t('Crea la primera y asígnasela a alguien del servidor.')}</p>
        {:else}
          <strong>{t('Aún no hay tareas')}</strong>
          <p class="hint">{t('Las crea y las reparte quien lleva el servidor.')}</p>
        {/if}
      </div>
    {:else}
      {#if pending.length > 0}
        <h2>{t('Por hacer')} <span>{pending.length}</span></h2>
        <ul>
          {#each pending as task (task.id)}{@render row(task)}{/each}
        </ul>
      {:else}
        <p class="hint clear">{t('Todo hecho. No queda nada por hacer.')}</p>
      {/if}
      {#if finished.length > 0}
        <h2>{t('Hechas')} <span>{finished.length}</span></h2>
        <ul>
          {#each finished as task (task.id)}{@render row(task)}{/each}
        </ul>
      {/if}
    {/if}
  </div>
</section>

{#if editing}
  <Modal
    title={editing === 'new' ? t('Nueva tarea') : t('Cambiar tarea')}
    {unsaved}
    onclose={() => (editing = null)}
  >
    <form onsubmit={submit}>
      <div class="field">
        <label for="task-title">{t('Qué hay que hacer')}</label>
        <!-- svelte-ignore a11y_autofocus -->
        <input
          id="task-title"
          class="input"
          spellcheck={spell.on}
          bind:value={title}
          maxlength="200"
          autocomplete="off"
          autofocus
        />
      </div>
      <div class="field">
        <label for="task-note">{t('Detalles (opcional)')}</label>
        <textarea
          id="task-note"
          class="input"
          rows="3"
          spellcheck={spell.on}
          bind:value={note}
          maxlength="2000"
        ></textarea>
      </div>
      <div class="field">
        <label for="task-member">{t('Para quién')}</label>
        <select id="task-member" class="input" bind:value={member}>
          <option value="" disabled>{t('Elige a alguien')}</option>
          {#each people as p (p.id)}
            <option value={p.id}>{p.isMe ? t('{name} (tú)', { name: p.name }) : p.name}</option>
          {/each}
        </select>
      </div>
      {#if error}<p class="error" role="alert">{error}</p>{/if}
      <button class="btn primary send" type="submit" disabled={!ready || busy}>
        {editing === 'new' ? t('Crear tarea') : t('Guardar cambios')}
      </button>
    </form>
  </Modal>
{/if}

{#if deleting}
  <Modal title={t('¿Quitar esta tarea?')} onclose={() => (deleting = null)}>
    <div class="confirm">
      <p>
        {t('Se quitará «{title}» para todos, con su conversación. No se puede deshacer.', {
          title: deleting.title,
        })}
      </p>
      <div class="actions">
        <button class="btn quiet" onclick={() => (deleting = null)}>{t('Cancelar')}</button>
        <button class="btn danger" onclick={remove} disabled={busy}>{t('Quitar tarea')}</button>
      </div>
    </div>
  </Modal>
{/if}

<style>
  .tasks {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    animation: fade-in var(--enter);
  }
  .inner {
    width: 100%;
    max-width: 760px;
    margin: 0 auto;
    padding: var(--s-4);
    display: flex;
    flex-direction: column;
    gap: var(--s-3);
  }
  .bar {
    display: flex;
    align-items: center;
    gap: var(--s-3);
  }
  .grow {
    flex: 1;
  }
  .filter {
    display: flex;
    gap: 2px;
    padding: 3px;
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: var(--r-md);
  }
  .filter button {
    display: flex;
    align-items: center;
    gap: var(--s-2);
    height: 28px;
    padding: 0 var(--s-3);
    border: 1px solid transparent;
    border-radius: var(--r-sm);
    color: var(--n-6);
    font-size: var(--t-sm);
    font-weight: var(--w-medium);
    transition:
      background var(--fast),
      border-color var(--fast),
      color var(--fast);
  }
  .filter button:hover {
    color: var(--n-8);
  }
  .filter button[aria-pressed='true'] {
    background: var(--n-3);
    border-color: var(--line);
    color: var(--n-8);
  }
  .count {
    min-width: 18px;
    padding: 0 5px;
    border-radius: var(--r-xs);
    font-variant-numeric: tabular-nums;
    background: var(--accent);
    color: var(--on-accent);
    font-size: var(--t-xs);
    line-height: 18px;
    text-align: center;
  }
  .btn {
    display: inline-flex;
    align-items: center;
    gap: var(--s-2);
  }

  h2 {
    display: flex;
    align-items: baseline;
    gap: var(--s-2);
    margin-top: var(--s-3);
    font-size: var(--t-xs);
    font-weight: var(--w-strong);
    letter-spacing: 0.06em;
    text-transform: uppercase;
    color: var(--n-6);
  }
  h2 span {
    font-weight: var(--w-strong);
    letter-spacing: 0;
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: var(--s-2);
  }
  li {
    display: flex;
    align-items: flex-start;
    gap: var(--s-3);
    padding: var(--s-3);
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    background: var(--panel);
    transition: border-color var(--fast);
  }
  li:hover {
    border-color: var(--line-strong);
  }
  li.open {
    border-color: var(--line-focus);
  }

  .check {
    flex: none;
    width: 22px;
    height: 22px;
    margin-top: 1px;
    display: grid;
    place-items: center;
    border: 1.5px solid var(--n-5);
    border-radius: var(--r-xs);
    color: var(--on-accent);
    transition:
      background var(--fast),
      border-color var(--fast);
  }
  .check:hover:not(:disabled) {
    border-color: var(--n-7);
  }
  .check[aria-checked='true'] {
    background: var(--accent);
    border-color: var(--accent);
  }
  .check:disabled {
    cursor: not-allowed;
    opacity: 0.55;
  }

  .body {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: var(--s-1);
  }
  .title {
    margin: 0;
    font-weight: var(--w-strong);
    overflow-wrap: anywhere;
  }
  .done .title {
    color: var(--n-6);
    font-weight: var(--w-medium);
    text-decoration: line-through;
  }
  .note {
    margin: 0;
    color: var(--n-7);
    font-size: var(--t-sm);
    line-height: 1.5;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
  .done .note {
    color: var(--n-6);
  }
  .meta {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--s-2) var(--s-4);
    margin-top: var(--s-1);
    font-size: var(--t-xs);
    color: var(--n-6);
  }
  .who {
    display: inline-flex;
    align-items: center;
    gap: var(--s-2);
    min-width: 0;
  }
  .who.me {
    color: var(--n-8);
    font-weight: var(--w-strong);
  }
  .talk {
    position: relative;
    display: inline-flex;
    align-items: center;
    gap: var(--s-1);
    padding: 2px var(--s-2);
    margin: -2px calc(-1 * var(--s-2));
    border-radius: var(--r-sm);
    color: var(--n-6);
    font-size: var(--t-xs);
    font-weight: var(--w-strong);
    transition:
      background var(--fast),
      color var(--fast);
  }
  .talk:hover {
    background: var(--n-3);
    color: var(--n-8);
  }
  .talk.unread {
    color: var(--accent);
  }
  .talk.unread::after {
    content: '';
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--accent);
  }
  .tools {
    flex: none;
    display: flex;
    gap: 2px;
    margin: -4px -4px 0 0;
  }

  .empty {
    margin: var(--s-6) auto;
    max-width: 360px;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--s-2);
    text-align: center;
    color: var(--n-6);
  }
  .empty strong {
    color: var(--n-8);
    font-size: var(--t-lg);
  }
  .clear {
    margin-top: var(--s-3);
  }

  form,
  .confirm {
    display: flex;
    flex-direction: column;
    gap: var(--s-4);
  }
  textarea {
    resize: vertical;
    min-height: 72px;
    font: inherit;
    line-height: 1.5;
  }
  .send {
    align-self: flex-end;
  }
  .error {
    margin: 0;
    color: var(--danger);
    font-size: var(--t-sm);
  }
  .confirm p {
    margin: 0;
    line-height: 1.5;
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: var(--s-2);
  }
</style>
