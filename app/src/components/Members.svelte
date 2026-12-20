<script lang="ts">
  import { t } from '../lib/i18n.svelte';
  import type { Member } from '../lib/api';
  import { copy, playingFor, playingLabel } from '../lib/format';
  import { app, message as errorText } from '../lib/state.svelte';
  import Avatar from './Avatar.svelte';
  import Icon from './Icon.svelte';

  const online = $derived(app.members.filter((m) => m.online));
  const offline = $derived(app.members.filter((m) => !m.online));

  /** Miembro con su ficha desplegada. */
  let open = $state<string | null>(null);
  let busy = $state(false);
  const contactById = $derived(new Map(app.contacts.map((c) => [c.id, c])));

  async function copyHandle(member: Member) {
    if (await copy(`@${member.handle}`)) app.notify(t('@ copiado'));
  }

  /** Abre el chat con ese miembro; si aún no es contacto, lo añade. */
  async function write(member: Member) {
    if (busy) return;
    busy = true;
    try {
      const contact = contactById.get(member.id);
      if (contact) await app.openDm(contact.chat);
      else await app.addPerson(member.id);
    } catch (e) {
      app.notify(errorText(e), 'error');
    } finally {
      busy = false;
    }
  }
</script>

<div class="members" role="tabpanel" aria-label={t('Miembros')}>
  {#each [{ title: t('En línea'), list: online }, { title: t('Desconectados'), list: offline }] as group, g (g)}
    {#if group.list.length > 0}
      <span class="label">{group.title} — {group.list.length}</span>
      <ul>
        {#each group.list as member (member.id)}
          <li class:off={!member.online} class:open={open === member.id}>
            <button
              class="row"
              aria-expanded={open === member.id}
              onclick={() => (open = open === member.id ? null : member.id)}
            >
              <Avatar id={member.id} name={member.name} size={28} status={member.status} />
              <span class="who">
                <span class="name">{member.name}{member.isMe ? ` ${t('(tú)')}` : ''}</span>
                {#if member.activity}
                  <span class="hint phrase" title={playingLabel(member.activity)}>
                    {playingLabel(member.activity)}
                  </span>
                {:else if member.statusText}
                  <span class="hint phrase" title={member.statusText}>{member.statusText}</span>
                {/if}
              </span>
              {#if member.isOwner}
                <span class="owner" title={t('Creó el servidor')}><Icon name="crown" size={14} /></span>
              {:else if member.isAdmin}
                <span class="owner" title={t('Administra el servidor')}>
                  <Icon name="shield" size={14} />
                </span>
              {/if}
            </button>
            {#if open === member.id}
              <div class="card">
                {#if member.activity}
                  <p class="game">
                    <Icon name="gamepad" size={16} />
                    <span>
                      <strong>{member.activity.name}</strong>
                      <span class="hint">{playingFor(member.activity)}</span>
                    </span>
                  </p>
                {/if}
                <button class="handle" onclick={() => copyHandle(member)} title={t('Copiar su @')}>
                  <span>@{member.handle}</span>
                  <Icon name="copy" size={14} />
                </button>
                {#if !member.isMe}
                  <button class="btn quiet act" onclick={() => write(member)} disabled={busy}>
                    {#if contactById.has(member.id)}
                      <Icon name="message" size={14} /> {t('Enviar mensaje')}
                    {:else}
                      <Icon name="userPlus" size={14} /> {t('Añadir contacto')}
                    {/if}
                  </button>
                {/if}
              </div>
            {/if}
          </li>
        {/each}
      </ul>
    {/if}
  {/each}
</div>

<style>
  .members {
    flex: 1;
    min-height: 0;
    padding: var(--s-2) var(--s-2) 0;
    overflow-y: auto;
  }
  .label {
    display: block;
    padding: 0 var(--s-2);
    margin-bottom: var(--s-2);
    text-transform: uppercase;
    letter-spacing: 0.06em;
  }
  ul {
    list-style: none;
    margin: 0 0 var(--s-5);
    padding: 0;
  }
  li {
    border-radius: var(--r-sm);
    color: var(--n-7);
  }
  li.open {
    background: var(--n-2);
    box-shadow: inset 0 0 0 1px var(--line);
  }
  .row {
    display: flex;
    align-items: center;
    gap: var(--s-3);
    width: 100%;
    height: 44px;
    padding: 0 var(--s-2);
    border-radius: var(--r-sm);
    color: inherit;
    text-align: left;
    transition: background var(--fast);
  }
  .row:hover {
    background: var(--n-2);
  }
  .card {
    display: flex;
    flex-direction: column;
    gap: var(--s-2);
    padding: var(--s-1) var(--s-2) var(--s-2);
  }
  .handle {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--s-2);
    min-width: 0;
    height: 28px;
    padding: 0 var(--s-2);
    border-radius: var(--r-sm);
    color: var(--n-6);
    font-size: var(--t-xs);
  }
  .handle:hover {
    background: var(--n-3);
    color: var(--n-8);
  }
  .handle span {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .act {
    height: 30px;
    justify-content: center;
    gap: var(--s-2);
    font-size: var(--t-xs);
  }
  li.off {
    color: var(--n-6);
  }
  li.off :global(.face) {
    opacity: 0.5;
  }
  .who {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    line-height: 1.25;
  }
  .phrase {
    font-size: var(--t-xs);
  }
  .name,
  .phrase {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .game {
    display: flex;
    align-items: flex-start;
    gap: var(--s-2);
    margin: 0;
    color: var(--n-6);
    font-size: var(--t-sm);
  }
  .game > span {
    display: flex;
    flex-direction: column;
    min-width: 0;
    line-height: 1.3;
  }
  .game strong {
    color: var(--n-8);
    font-weight: var(--w-strong);
    overflow-wrap: anywhere;
  }
  .game .hint {
    font-size: var(--t-xs);
  }
  .owner {
    color: var(--n-6);
    flex: none;
  }
</style>
