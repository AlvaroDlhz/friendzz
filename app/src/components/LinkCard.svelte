<script lang="ts">
  // Vista previa de un enlace bajo el mensaje que lo trae. La adjuntó quien
  // lo envió: enseñarla no visita ninguna página.
  import { openLink, type LinkInfo } from '../lib/api';

  let { link }: { link: LinkInfo } = $props();
</script>

<button class="card" onclick={() => openLink(link.url)} title={link.url}>
  {#if link.image}
    <img src={link.image} alt="" draggable="false" />
  {/if}
  <span class="body">
    <span class="site">{link.site || link.host}</span>
    {#if link.title}<span class="title">{link.title}</span>{/if}
    {#if link.description}<span class="description">{link.description}</span>{/if}
  </span>
</button>

<style>
  .card {
    display: flex;
    align-items: stretch;
    width: 100%;
    max-width: 380px;
    margin-top: var(--s-2);
    overflow: hidden;
    text-align: left;
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    background: var(--quote);
    transition:
      background var(--fast),
      border-color var(--fast);
  }
  .card:hover {
    background: var(--quote-hover);
    border-color: var(--line-strong);
  }
  img {
    flex: none;
    width: 88px;
    min-height: 88px;
    object-fit: cover;
  }
  .body {
    min-width: 0;
    display: flex;
    flex-direction: column;
    justify-content: center;
    gap: 2px;
    padding: var(--s-2) var(--s-3);
  }
  .site {
    font-size: var(--t-xs);
    color: var(--n-6);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .title {
    font-size: var(--t-sm);
    font-weight: var(--w-strong);
    color: var(--n-8);
    line-height: 1.3;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }
  .description {
    font-size: var(--t-xs);
    color: var(--n-7);
    line-height: 1.35;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }
</style>
