<script lang="ts">
  // Una frase traducida con trozos destacados: cada hueco `{así}` se pinta
  // en negrita con su valor, esté donde esté en cada idioma.
  let { text, values }: { text: string; values: Record<string, string | number> } = $props();

  const parts = $derived(
    text.split(/(\{\w+\})/).map((part) => {
      const name = /^\{(\w+)\}$/.exec(part)?.[1];
      return name !== undefined && name in values
        ? { text: String(values[name]), strong: true }
        : { text: part, strong: false };
    }),
  );
</script>

{#each parts as part, i (i)}{#if part.strong}<strong>{part.text}</strong>{:else}{part.text}{/if}{/each}
