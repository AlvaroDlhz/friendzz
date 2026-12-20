<script lang="ts">
  import { t, tError } from '../lib/i18n.svelte';
  // Botón de Ajustes que comprueba qué puede hacer este equipo con vídeo y
  // deja el resultado listo para copiar.
  import { copy } from '../lib/format';
  import { app } from '../lib/state.svelte';
  import { probeVideo } from '../lib/videoProbe';

  let running = $state(false);
  let doing = $state('');
  let report = $state('');

  async function run() {
    if (running) return;
    running = true;
    report = '';
    doing = t('Empezando…');
    try {
      report = await probeVideo((s) => (doing = s));
    } catch (e) {
      report = t('La prueba se interrumpió: {reason}', {
        reason: tError(e instanceof Error ? e.message : String(e)),
      });
    } finally {
      running = false;
    }
  }

  async function copyReport() {
    if (await copy(report)) app.notify(t('Informe copiado'));
    else app.notify(t('No se pudo copiar'), 'error');
  }
</script>

<div class="field">
  <span class="label">{t('Prueba de vídeo')}</span>
  <p class="hint">
    {t(
      'Comprueba si este equipo puede con videollamadas a 1080p y 60 fps: abre la cámara un momento y mide la compresión. Tarda alrededor de un minuto y no envía nada a nadie.',
    )}
  </p>
  <div class="actions">
    <button class="btn quiet" onclick={run} disabled={running}>
      {running ? t('Probando…') : report ? t('Repetir la prueba') : t('Probar vídeo')}
    </button>
    {#if report && !running}
      <button class="btn quiet" onclick={copyReport}>{t('Copiar informe')}</button>
    {/if}
    {#if running}<span class="doing" aria-live="polite">{doing}</span>{/if}
  </div>
  {#if report}
    <pre class="report">{report}</pre>
  {/if}
</div>

<style>
  .actions {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: var(--s-2);
  }
  .doing {
    color: var(--n-6);
    font-size: var(--t-xs);
  }
  .report {
    margin: var(--s-2) 0 0;
    max-height: 260px;
    overflow: auto;
    padding: var(--s-3);
    background: var(--n-0);
    border: 1px solid var(--line);
    border-radius: var(--r-sm);
    color: var(--n-7);
    font: 12px / 1.5 var(--mono);
    white-space: pre-wrap;
    user-select: text;
    -webkit-user-select: text;
  }
</style>
