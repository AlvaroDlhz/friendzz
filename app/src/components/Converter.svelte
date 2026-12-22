<script lang="ts">
  // El conversor de archivos de un chat. Todo pasa dentro del navegador: ningún
  // archivo sale de la computadora salvo que la persona lo envíe al chat.
  import { drags, tablet } from '../lib/tablet.svelte';
  import { onMount, tick } from 'svelte';
  import { bundle, converterOf, save, type Job, type Output } from '../lib/converter.svelte';
  import { LABEL, LIMITS, targets, type Quality } from '../lib/convert/formats';
  import * as files from '../lib/files.svelte';
  import { t, tn } from '../lib/i18n.svelte';
  import { app, message as errorText } from '../lib/state.svelte';
  import Icon from './Icon.svelte';

  let { limit }: { limit: number } = $props();

  const chat = app.chatKey ?? '';
  const conv = converterOf(chat);
  /** A dónde va «Enviar al chat»: se fija al abrir, no al pulsar. */
  const target = app.target;
  const silenced = $derived(app.server?.silenced ?? false);

  let picker = $state<HTMLInputElement>();
  /** Se arrastran archivos por encima. */
  let over = $state(0);
  /** La imagen que se está cambiando de sitio. */
  let dragged = $state<Job | null>(null);
  let sending = $state<string | null>(null);

  const pdfImages = $derived(
    conv.jobs.filter((j) => j.image && j.to === 'pdf' && j.state !== 'unusable').length,
  );
  /** Queda algún Word por pasar a PDF: se avisa una vez, no en cada uno. */
  const wordToPdf = $derived(
    conv.jobs.some((j) => j.source === 'docx' && j.to === 'pdf' && (j.busy || j.state === 'ready')),
  );
  const QUALITIES: { id: Quality; label: () => string }[] = [
    { id: 'high', label: () => t('Calidad alta') },
    { id: 'medium', label: () => t('Calidad media') },
    { id: 'low', label: () => t('Calidad baja') },
  ];

  function add(list: Iterable<File> | null | undefined) {
    const found = [...(list ?? [])];
    if (found.length === 0) return;
    const left = conv.add(found);
    if (left > 0) {
      app.notify(t('Caben {max} archivos a la vez: {n} se quedaron fuera.', { max: LIMITS.files, n: left }), 'error');
    }
  }

  const hasFiles = (e: DragEvent) => e.dataTransfer?.types.includes('Files') ?? false;

  onMount(() => {
    const paste = (e: ClipboardEvent) => {
      const pasted = e.clipboardData?.files;
      if (!pasted?.length || app.dialog) return;
      e.preventDefault();
      add(pasted);
    };
    addEventListener('paste', paste);
    return () => removeEventListener('paste', paste);
  });

  const total = (outputs: Output[]) => outputs.reduce((sum, o) => sum + o.blob.size, 0);

  async function download(outputs: Output[], name: string) {
    try {
      save(await bundle(outputs, name));
    } catch (e) {
      app.notify(errorText(e), 'error');
    }
  }

  /** Solo al pulsarlo: nada convertido se comparte solo. */
  async function send(id: string, outputs: Output[], name: string) {
    if (!target || sending) return;
    sending = id;
    try {
      const { name: label, blob } = await bundle(outputs, name);
      const file = new File([blob], label, { type: blob.type.split(';')[0] });
      const problem = files.rejection(file, limit);
      if (problem) throw new Error(problem);
      await files.send(target, await files.stage(file), '', undefined, () => {}, new AbortController().signal);
      app.notify(t('Enviado al chat'));
    } catch (e) {
      app.notify(errorText(e), 'error');
    } finally {
      sending = null;
    }
  }

  const bare = (name: string) => name.replace(/\.[^.]{1,8}$/, '') || name;

  function meta(job: Job): string {
    const parts = [files.formatSize(job.file.size)];
    if (job.source) parts.unshift(LABEL[job.source]);
    if (job.total) parts.push(tn(job.total, '{n} página', '{n} páginas'));
    return parts.join(' · ');
  }

  /** Alt y las flechas mueven la imagen sin soltar el foco. */
  function moveKeys(e: KeyboardEvent, job: Job) {
    const by = e.key === 'ArrowUp' ? -1 : e.key === 'ArrowDown' ? 1 : 0;
    if (!by) return;
    e.preventDefault();
    const button = e.currentTarget as HTMLElement;
    conv.move(job, by);
    void tick().then(() => button.focus());
  }

  /**
   * Con el dedo, la lista se ordena arrastrando el asa. Se escucha en la
   * ventana: al cambiar la fila de sitio, el asa deja de recibir el gesto.
   */
  function lift(e: PointerEvent, job: Job) {
    if (!tablet.on || e.pointerType === 'mouse' || job.busy) return;
    const finger = e.pointerId;
    dragged = job;
    const carry = (e: PointerEvent) => {
      if (e.pointerId !== finger) return;
      const over = document.elementFromPoint(e.clientX, e.clientY)?.closest<HTMLElement>('[data-job]');
      const target = conv.group.find((other) => String(other.id) === over?.dataset.job);
      if (target && target !== job) conv.place(job, target);
    };
    const drop = (e: PointerEvent) => {
      if (e.pointerId !== finger) return;
      dragged = null;
      removeEventListener('pointermove', carry);
      removeEventListener('pointerup', drop);
      removeEventListener('pointercancel', drop);
    };
    addEventListener('pointermove', carry);
    addEventListener('pointerup', drop);
    addEventListener('pointercancel', drop);
  }
</script>

{#snippet result(id: string, outputs: Output[], name: string)}
  <div class="result">
    <span class="made">
      <Icon name="check" size={14} />
      {outputs.length === 1 ? outputs[0].name : tn(outputs.length, '{n} archivo', '{n} archivos')}
      <span class="hint">{files.formatSize(total(outputs))}</span>
    </span>
    <button class="btn small quiet" onclick={() => download(outputs, name)}>
      <Icon name="download" size={14} />
      {outputs.length === 1 ? t('Descargar') : t('Descargar ZIP')}
    </button>
    {#if target && !silenced}
      <button class="btn small quiet" disabled={sending !== null} onclick={() => send(id, outputs, name)}>
        {#if sending === id}<span class="spinner"></span>{:else}<Icon name="send" size={14} />{/if}
        {t('Enviar al chat')}
      </button>
    {/if}
  </div>
{/snippet}

<section
  class="converter"
  aria-label={t('Conversor')}
  ondragenter={(e) => hasFiles(e) && over++}
  ondragleave={(e) => hasFiles(e) && (over = Math.max(0, over - 1))}
  ondragover={(e) => {
    if (hasFiles(e)) e.preventDefault();
  }}
  ondrop={(e) => {
    over = 0;
    if (!hasFiles(e)) return;
    e.preventDefault();
    e.stopPropagation();
    add(e.dataTransfer?.files);
  }}
>
  <div class="inner">
    <button class="drop" class:small={conv.jobs.length > 0} class:over={over > 0} onclick={() => picker?.click()}>
      <Icon name={conv.jobs.length > 0 ? 'plus' : 'convert'} size={conv.jobs.length > 0 ? 18 : 28} />
      <span class="drop-text">
        <strong>{over > 0 ? t('Suelta para añadirlos') : t('Elige, arrastra o pega archivos')}</strong>
        {#if conv.jobs.length === 0}
          <span>{t('Imágenes, PDF, Word (.docx) y Markdown')}</span>
        {/if}
      </span>
    </button>
    <input
      bind:this={picker}
      type="file"
      multiple
      hidden
      accept="image/*,.pdf,.docx,.md,.markdown"
      onchange={(e) => {
        add(e.currentTarget.files);
        e.currentTarget.value = '';
      }}
    />
    <p class="private">
      <Icon name="lock" size={14} />
      {t('Todo se convierte en tu navegador. Ningún archivo sale de tu computadora si no lo envías.')}
    </p>

    {#if conv.jobs.length > 0}
      {#if pdfImages > 0}
        <div class="group">
          {#if pdfImages > 1}
            <button
              class="join"
              role="switch"
              aria-checked={conv.join}
              disabled={conv.busy}
              onclick={() => {
                conv.touchGroup();
                conv.join = !conv.join;
              }}
            >
              <span class="switch" class:on={conv.join}></span>
              {t('Juntar las {n} imágenes en un PDF', { n: pdfImages })}
            </button>
          {/if}
          <label class="option">
            {t('Tamaño de página')}
            <select
              class="input"
              disabled={conv.busy}
              value={conv.paper}
              onchange={(e) => {
                conv.touchGroup();
                conv.paper = e.currentTarget.value as 'a4' | 'image';
              }}
            >
              <option value="a4">A4</option>
              <option value="image">{t('Como la imagen')}</option>
            </select>
          </label>
          {#if conv.joined}{@render result('joined', [conv.joined], bare(conv.joined.name))}{/if}
        </div>
      {/if}

      {#if wordToPdf}
        <p class="note">
          <Icon name="alert" size={14} />
          {t('De Word a PDF puede cambiar el aspecto si hay columnas, cuadros de texto, dibujos flotantes o notas al pie.')}
        </p>
      {/if}

      <ul class="list">
        {#each conv.jobs as job (job.id)}
          {@const place = conv.group.length > 1 ? conv.group.indexOf(job) : -1}
          <li
            class="job"
            data-job={job.id}
            class:bad={job.state === 'unusable' || job.state === 'failed'}
            class:lifted={dragged === job}
            draggable={place >= 0 && !job.busy}
            ondragstart={(e) => {
              if (place < 0) return;
              dragged = job;
              e.dataTransfer?.setData('text/plain', job.file.name);
            }}
            ondragover={(e) => dragged && place >= 0 && e.preventDefault()}
            ondrop={(e) => {
              if (!dragged || place < 0) return;
              e.preventDefault();
              conv.place(dragged, job);
            }}
            ondragend={() => (dragged = null)}
          >
            <span class="face">
              {#if job.thumb}<img src={job.thumb} alt="" draggable="false" />{:else}<Icon name="file" size={18} />{/if}
              {#if place >= 0}<span class="order">{place + 1}</span>{/if}
            </span>
            <div class="what">
              <span class="name" title={job.file.name}>{job.file.name}</span>
              {#if job.error}
                <span class="error" role="alert">{job.error}</span>
              {:else}
                <span class="hint">{job.state === 'checking' ? t('Mirando qué es…') : meta(job)}</span>
              {/if}
            </div>

            {#if job.source}
              <div class="options">
                {#if place >= 0}
                  <button
                    class="icon-btn"
                    disabled={job.busy}
                    title={t('Arrastra para ordenar, o usa las flechas arriba y abajo')}
                    aria-label={t('Cambiar de sitio «{name}»', { name: job.file.name })}
                    onkeydown={(e) => moveKeys(e, job)}
                    use:drags
                    onpointerdown={(e) => lift(e, job)}
                  >
                    <Icon name="grip" size={16} />
                  </button>
                {/if}
                {#if job.source === 'pdf'}
                  <input
                    class="input pages"
                    placeholder={t('Todas')}
                    title={t('Qué páginas: por ejemplo 1-3, 7')}
                    aria-label={t('Qué páginas: por ejemplo 1-3, 7')}
                    disabled={job.busy}
                    value={job.pages}
                    oninput={(e) => {
                      conv.touch(job);
                      job.pages = e.currentTarget.value;
                    }}
                    autocomplete="off"
                  />
                {/if}
                {#if (job.image && (job.to === 'jpg' || job.to === 'webp')) || (job.source === 'pdf' && job.to !== 'txt')}
                  <select
                    class="input"
                    title={t('Calidad')}
                    aria-label={t('Calidad')}
                    disabled={job.busy}
                    value={job.quality}
                    onchange={(e) => {
                      conv.touch(job);
                      job.quality = e.currentTarget.value as Quality;
                    }}
                  >
                    {#each QUALITIES as q (q.id)}<option value={q.id}>{q.label()}</option>{/each}
                  </select>
                {/if}
                <select
                  class="input to"
                  aria-label={t('Convertir «{name}» a', { name: job.file.name })}
                  disabled={job.busy}
                  value={job.to}
                  onchange={(e) => {
                    const to = e.currentTarget.value as Job['to'];
                    // El grupo cambia al entrar o salir una imagen de él.
                    if (job.image && (to === 'pdf' || job.to === 'pdf')) conv.touchGroup();
                    conv.touch(job);
                    job.to = to;
                  }}
                >
                  {#each targets(job.source) as to (to)}<option value={to}>{LABEL[to]}</option>{/each}
                </select>
              </div>
            {/if}

            <button
              class="icon-btn"
              title={t('Quitar')}
              aria-label={t('Quitar «{title}»', { title: job.file.name })}
              onclick={() => conv.remove(job)}
            >
              <Icon name="x" size={16} />
            </button>

            {#if job.busy}
              <div class="working">
                <progress max="1" value={job.state === 'queued' ? 0 : job.progress || undefined}></progress>
                <span class="hint">{job.state === 'queued'
                    ? t('En cola')
                    : job.downloading
                      ? t('Descargando las letras…')
                      : t('Convirtiendo…')}</span>
                <button class="btn small quiet" onclick={() => conv.cancel(job)}>{t('Cancelar')}</button>
              </div>
            {:else if job.state === 'done' && job.outputs.length > 0}
              {@render result(job.id, job.outputs, bare(job.file.name))}
            {/if}
            {#if job.state === 'done'}
              {#each job.outputs[0]?.notes ?? [] as note (note)}
                <p class="note"><Icon name="alert" size={14} />{note}</p>
              {/each}
            {/if}
          </li>
        {/each}
      </ul>

      <div class="foot">
        <button class="btn quiet" onclick={() => conv.clear()}>{t('Vaciar la lista')}</button>
        <span class="grow"></span>
        {#if conv.results.length > 1}
          <button class="btn quiet" onclick={() => download(conv.results, t('convertidos'))}>
            <Icon name="download" size={16} />
            {t('Descargar todo')}
          </button>
        {/if}
        <button class="btn primary" disabled={conv.pending.length === 0} onclick={() => conv.start()}>
          {#if conv.busy && conv.pending.length === 0}<span class="spinner"></span>{/if}
          {conv.pending.length > 1
            ? t('Convertir {n} archivos', { n: conv.pending.length })
            : t('Convertir')}
        </button>
      </div>
    {/if}
  </div>
</section>

<style>
  .converter {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    animation: fade-in var(--enter);
  }
  .inner {
    width: 100%;
    max-width: 920px;
    margin: 0 auto;
    padding: var(--s-4);
    display: flex;
    flex-direction: column;
    gap: var(--s-3);
  }
  .drop {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: var(--s-3);
    min-height: 220px;
    padding: var(--s-5);
    border: 1px dashed var(--line-strong);
    border-radius: var(--r-lg);
    background: var(--panel);
    color: var(--n-6);
    transition:
      background var(--fast),
      border-color var(--fast);
  }
  .drop.small {
    flex-direction: row;
    min-height: 56px;
    padding: var(--s-2) var(--s-4);
  }
  .drop:hover,
  .drop.over {
    border-color: var(--n-6);
    background: var(--n-2);
  }
  .drop-text {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--s-1);
    font-size: var(--t-sm);
  }
  .drop-text strong {
    color: var(--n-8);
  }
  .private {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: var(--s-2);
    margin: 0;
    color: var(--n-6);
    font-size: var(--t-xs);
  }
  .group {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--s-3) var(--s-5);
    padding: var(--s-3) var(--s-4);
    border: 1px solid var(--line);
    border-radius: var(--r-lg);
    background: var(--panel);
    font-size: var(--t-sm);
  }
  .join {
    display: inline-flex;
    align-items: center;
    gap: var(--s-3);
    border-radius: var(--r-sm);
    color: var(--n-8);
  }
  .option {
    display: inline-flex;
    align-items: center;
    gap: var(--s-2);
    color: var(--n-6);
  }
  select.input,
  .input.pages {
    width: auto;
    height: 32px;
    padding: 0 var(--s-2);
    font-size: var(--t-sm);
  }
  .input.pages {
    width: 92px;
  }
  .to {
    min-width: 84px;
    font-weight: var(--w-medium);
  }
  .list {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: var(--s-2);
  }
  .job {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--s-2) var(--s-3);
    padding: var(--s-2) var(--s-3);
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    background: var(--panel);
    transition:
      border-color var(--fast),
      opacity var(--fast);
  }
  .job[draggable='true'] {
    cursor: grab;
  }
  .job.lifted {
    opacity: 0.45;
  }
  .job.bad {
    border-color: color-mix(in srgb, var(--danger) 40%, var(--line));
  }
  .face {
    position: relative;
    flex: none;
    width: 40px;
    height: 40px;
    display: grid;
    place-items: center;
    border-radius: var(--r-sm);
    background: var(--n-3);
    color: var(--n-6);
  }
  .face img {
    width: 100%;
    height: 100%;
    border-radius: inherit;
    object-fit: cover;
  }
  .order {
    position: absolute;
    right: -6px;
    bottom: -6px;
    min-width: 18px;
    height: 18px;
    padding: 0 4px;
    display: grid;
    place-items: center;
    border-radius: var(--r-xs);
    background: var(--n-8);
    color: var(--n-0);
    font-size: var(--t-2xs);
    font-weight: var(--w-strong);
  }
  .what {
    flex: 1 1 180px;
    min-width: 0;
    display: flex;
    flex-direction: column;
    line-height: 1.4;
  }
  .name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--n-8);
    font-size: var(--t-sm);
    font-weight: var(--w-medium);
  }
  .options {
    margin-left: auto;
    display: flex;
    align-items: center;
    gap: var(--s-2);
  }
  .working,
  .job .result {
    flex: 1 0 100%;
    display: flex;
    align-items: center;
    gap: var(--s-3);
    padding-top: var(--s-2);
    border-top: 1px solid var(--line);
  }
  .note {
    flex: 1 0 100%;
    display: flex;
    gap: var(--s-2);
    margin: 0;
    color: var(--n-6);
    font-size: var(--t-xs);
    line-height: 1.5;
  }
  .note > :global(svg) {
    flex: none;
    margin-top: 2px;
  }
  .result {
    display: flex;
    align-items: center;
    gap: var(--s-2);
    min-width: 0;
  }
  .group .result {
    margin-left: auto;
  }
  .made {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: var(--s-2);
    overflow: hidden;
    color: var(--n-8);
    font-size: var(--t-sm);
    white-space: nowrap;
  }
  .made > :global(svg) {
    flex: none;
    color: var(--success);
  }
  progress {
    flex: 1;
    height: 6px;
    accent-color: var(--accent);
  }
  .foot {
    position: sticky;
    bottom: 0;
    display: flex;
    align-items: center;
    gap: var(--s-2);
    padding: var(--s-3) 0;
    background: var(--canvas);
  }
  .grow {
    flex: 1;
  }
  .btn .spinner {
    width: 14px;
    height: 14px;
  }
</style>
