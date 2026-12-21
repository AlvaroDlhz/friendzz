<script lang="ts">
  // Casillas para escribir las 12 palabras, o solo algunas. Pegar la frase
  // entera en una casilla la reparte desde ahí. Una palabra que no está en
  // ninguna lista se marca al salir de su casilla, sin esperar a las 12.
  import { i18n, t, tn } from '../lib/i18n.svelte';
  import { account } from '../lib/account.svelte';

  let {
    words = $bindable(),
    positions = Array.from({ length: 12 }, (_, i) => i),
    wrong = [],
    disabled = false,
    autofocus = false,
  }: {
    /** Siempre 12; solo se usan las de `positions`. */
    words: string[];
    /** Las que se piden, contando desde 0. */
    positions?: number[];
    /** Las que el núcleo dio por malas. */
    wrong?: number[];
    disabled?: boolean;
    autofocus?: boolean;
  } = $props();

  let inputs = $state<HTMLInputElement[]>([]);
  /** Las que no existen en ninguna lista; se miran al salir de la casilla. */
  let unknown = $state<number[]>([]);

  $effect(() => {
    if (autofocus) inputs[0]?.focus();
  });

  function paste(e: ClipboardEvent, at: number) {
    const parts = (e.clipboardData?.getData('text') ?? '').trim().split(/[\s,;.]+/).filter(Boolean);
    if (parts.length < 2) return;
    e.preventDefault();
    const from = positions.indexOf(at);
    parts.slice(0, positions.length - from).forEach((word, i) => (words[positions[from + i]] = word));
    unknown = [];
    inputs[Math.min(from + parts.length, positions.length) - 1]?.focus();
  }

  function leave(pos: number) {
    const bad = !account.wordExists(words[pos]);
    unknown = bad ? [...new Set([...unknown, pos])] : unknown.filter((p) => p !== pos);
  }
</script>

<div class="grid" class:few={positions.length < 12}>
  {#each positions as pos, i (pos)}
    {@const bad = wrong.includes(pos) || unknown.includes(pos)}
    <label class="cell" class:bad>
      <span class="n">{pos + 1}</span>
      <input
        bind:this={inputs[i]}
        bind:value={words[pos]}
        {disabled}
        aria-label={t('Palabra {n}', { n: pos + 1 })}
        aria-invalid={bad}
        autocomplete="off"
        autocapitalize="off"
        spellcheck="false"
        onpaste={(e) => paste(e, pos)}
        onblur={() => leave(pos)}
        oninput={() => (unknown = unknown.filter((p) => p !== pos))}
      />
    </label>
  {/each}
</div>
{#if unknown.length}
  <p class="error" role="alert">
    {tn(
      unknown.length,
      'Revisa la palabra {list}: no es de la lista de palabras.',
      'Revisa las palabras {list}: no son de la lista de palabras.',
      {
      list: new Intl.ListFormat(i18n.locale, { type: 'conjunction' }).format(
        [...unknown].sort((a, b) => a - b).map((p) => String(p + 1)),
      ),
      },
    )}
  </p>
{/if}

<style>
  .grid {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: var(--s-2);
  }
  .cell {
    display: flex;
    align-items: center;
    gap: var(--s-2);
    height: var(--control);
    padding: 0 var(--s-2);
    border: 1px solid var(--line-strong);
    border-radius: var(--r-sm);
    background: var(--n-0);
    transition: border-color var(--fast);
  }
  .cell:focus-within {
    border-color: var(--line-focus);
  }
  .cell.bad {
    border-color: var(--danger);
  }
  .n {
    flex: none;
    width: 2ch;
    color: var(--n-5);
    font-size: var(--t-xs);
    font-variant-numeric: tabular-nums;
    text-align: right;
  }
  input {
    flex: 1;
    min-width: 0;
    height: 100%;
    border: 0;
    outline: 0;
    background: none;
    color: var(--n-8);
    font: inherit;
    font-size: var(--t-sm);
  }
  .error {
    margin: 0;
  }
</style>
