<script lang="ts">
  import { t } from '../lib/i18n.svelte';
  import { app } from '../lib/state.svelte';
  import Avatar from './Avatar.svelte';
  import Icon from './Icon.svelte';

  const online = $derived(app.members.filter((m) => m.online));
  const offline = $derived(app.members.filter((m) => !m.online));
</script>

<div class="members" role="tabpanel" aria-label={t('Miembros')}>
  {#each [{ title: t('En línea'), list: online }, { title: t('Desconectados'), list: offline }] as group, g (g)}
    {#if group.list.length > 0}
      <span class="label">{group.title} — {group.list.length}</span>
      <ul>
        {#each group.list as member (member.id)}
          <li class:off={!member.online}>
            <Avatar id={member.id} name={member.name} size={28} status={member.status} />
            <span class="who">
              <span class="name">{member.name}{member.isMe ? ` ${t('(tú)')}` : ''}</span>
              {#if member.statusText}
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
    display: flex;
    align-items: center;
    gap: var(--s-3);
    height: 40px;
    padding: 0 var(--s-2);
    color: var(--n-7);
  }
  li.off {
    color: var(--n-6);
  }
  li.off :global(.face) {
    opacity: 0.5;
  }
  .who {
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
  .owner {
    color: var(--accent);
    flex: none;
  }
</style>
