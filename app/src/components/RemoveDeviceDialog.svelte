<script lang="ts">
  // Quitar un dispositivo de la cuenta. Antes de confirmar enseña todo lo
  // que se pierde (decisiones 7, 9 y 11, y el apartado 8 del formato):
  // mensajes, invitaciones, archivos, códigos de contacto y el perfil con el
  // que se queda la cuenta. No se puede deshacer.
  import { dateFormat, t, tn } from '../lib/i18n.svelte';
  import { account, ago, type RevokePreview } from '../lib/account.svelte';
  import { formatSize } from '../lib/files.svelte';
  import { app, message as errorText } from '../lib/state.svelte';
  import Avatar from './Avatar.svelte';
  import Icon from './Icon.svelte';
  import Modal from './Modal.svelte';
  import WordsInput from './WordsInput.svelte';

  let { id, onclose }: { id: string; onclose: () => void } = $props();

  const device = $derived(account.devices.find((d) => d.id === id));
  const here = $derived(!!device?.thisOne);

  type Step = 'words' | 'cut' | 'review' | 'confirm' | 'done';
  let step = $state<Step>('words');
  const steps = $derived<{ id: Step; label: string }[]>([
    { id: 'words', label: t('Tus palabras') },
    ...(here ? [] : [{ id: 'cut' as const, label: t('Desde cuándo') }]),
    { id: 'review', label: t('Qué pasa') },
    { id: 'confirm', label: t('Confirmar') },
  ]);
  const at = $derived(steps.findIndex((s) => s.id === step));

  let words = $state<string[]>(Array(12).fill(''));
  let wrong = $state<number[]>([]);
  let busy = $state(false);
  let error = $state('');

  /** El corte: null es «lo último que sé de él». */
  let early = $state(false);
  let cutText = $state('');
  const cut = $derived(early && cutText ? new Date(cutText).getTime() : null);

  let preview = $state<RevokePreview | null>(null);
  let profileOk = $state(false);

  const day = dateFormat({ day: 'numeric', month: 'long', hour: '2-digit', minute: '2-digit' });
  /** Para el campo de fecha: hora local sin zona. */
  const local = (ts: number) => {
    const d = new Date(ts - new Date().getTimezoneOffset() * 60_000);
    return d.toISOString().slice(0, 16);
  };

  async function load() {
    busy = true;
    error = '';
    preview = null;
    try {
      const result = await account.revokePreview(id, words, here ? null : cut);
      if (Array.isArray(result)) {
        wrong = result;
        step = 'words';
        return;
      }
      preview = result;
      profileOk = !result.profile.doubtful;
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }

  function next(e?: SubmitEvent) {
    e?.preventDefault();
    if (busy) return;
    if (step === 'words') {
      if (!words.every((w) => w.trim())) return;
      wrong = [];
      if (here) {
        step = 'review';
        void load();
      } else step = 'cut';
    } else if (step === 'cut') {
      step = 'review';
      void load();
    } else if (step === 'review' && preview && profileOk) step = 'confirm';
  }

  function back() {
    const i = steps.findIndex((s) => s.id === step);
    if (i > 0) step = steps[i - 1].id;
  }

  async function remove() {
    busy = true;
    error = '';
    try {
      await account.revoke(id);
      words = Array(12).fill('');
      step = 'done';
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }

  /** Cambiar el perfil cierra esta ventana: luego se vuelve a empezar. */
  function editProfile() {
    onclose();
    app.settingsSection = 'profile';
    app.dialog = 'settings';
  }

  function finish(close: () => void) {
    if (!here) return close();
    // Este navegador ya no es de la cuenta: fuera ventanas y a la pantalla final.
    account.dialog = null;
    app.dialog = null;
    account.endHere(true);
  }

  const lost = $derived(preview?.lostMessages.reduce((n, l) => n + l.count, 0) ?? 0);
  const lostMine = $derived(preview?.lostMessages.reduce((n, l) => n + l.mine, 0) ?? 0);
  const othersInvites = $derived(preview?.invites.byServer.reduce((n, s) => n + s.count, 0) ?? 0);
  const joined = $derived(preview?.invites.byServer.flatMap((s) => s.joined.map((p) => ({ who: p, server: s.name }))) ?? []);
</script>

<Modal
  title={here ? t('Quitar este dispositivo') : t('Quitar {name}', { name: device?.name ?? '' })}
  {onclose}
  wide
  unsaved={step !== 'done' && words.some((w) => w.trim())}
>
  {#snippet children(close)}
    {#if step !== 'done'}
      <ol class="stepper" aria-label={t('Pasos')}>
        {#each steps as s, i (s.id)}
          <li class:now={i === at} class:past={i < at} aria-current={i === at ? 'step' : undefined}>
            <span class="dot">{#if i < at}<Icon name="check" size={12} />{:else}{i + 1}{/if}</span>
            {s.label}
          </li>
        {/each}
      </ol>
    {/if}

    {#if here && step !== 'done'}
      <div class="warn strong" role="note">
        <Icon name="alert" size={18} />
        <p>
          <strong>{t('Vas a quitar el dispositivo en el que estás.')}</strong>
          {t('Al terminar, friendzz se cerrará aquí y este navegador ya no podrá entrar en tu cuenta. Sigues teniéndola en tus otros dispositivos.')}
        </p>
      </div>
    {/if}

    {#if step === 'words'}
      <form class="form" onsubmit={next}>
        <p>{t('Escribe tus 12 palabras para quitarlo.')}</p>
        <WordsInput bind:words {wrong} disabled={busy} autofocus />
        {#if wrong.length}
          <p class="error" role="alert">
            {t('Las palabras no coinciden con las de tu cuenta. Revisa lo que apuntaste.')}
          </p>
        {/if}
        <div class="actions">
          <button type="button" class="btn quiet" onclick={close}>{t('Cancelar')}</button>
          <button class="btn primary" disabled={!words.every((w) => w.trim()) || busy}>{t('Continuar')}</button>
        </div>
      </form>
    {:else if step === 'cut' && device}
      <form class="form" onsubmit={next}>
        <p>{t('Lo que ese dispositivo escribió después de este momento desaparecerá para todos.')}</p>
        <div class="choices" role="radiogroup" aria-label={t('Desde cuándo')}>
          <label class="choice" class:on={!early}>
            <input type="radio" name="cut" checked={!early} onchange={() => (early = false)} />
            <span>
              <strong>{t('Desde lo último que llegó de él')}</strong>
              <span class="hint">{t('Fue {when}.', { when: ago(device.lastSeen) })}</span>
            </span>
          </label>
          <label class="choice" class:on={early}>
            <input
              type="radio"
              name="cut"
              checked={early}
              onchange={() => {
                early = true;
                cutText ||= local(device.lastSeen);
              }}
            />
            <span>
              <strong>{t('Me lo robaron o lo perdí antes')}</strong>
              <span class="hint">{t('Elige desde cuándo no lo tienes. Se perderá también lo que escribiste en él desde entonces.')}</span>
              {#if early}
                <input
                  class="input when"
                  type="datetime-local"
                  bind:value={cutText}
                  min={local(device.added)}
                  max={local(Date.now())}
                  aria-label={t('Desde cuándo no lo tienes')}
                />
              {/if}
            </span>
          </label>
        </div>
        <div class="actions">
          <button type="button" class="btn quiet back" onclick={back}>{t('Atrás')}</button>
          <button class="btn primary" disabled={early && !cutText}>{t('Ver qué pasa')}</button>
        </div>
      </form>
    {:else if step === 'review'}
      {#if !preview}
        {#if error}
          <div class="failed" role="alert">
            <span>{t('No se pudo comprobar: {reason}', { reason: error })}</span>
            <button class="btn quiet" onclick={load}>{t('Reintentar')}</button>
          </div>
        {:else}
          <p class="loading" role="status"><span class="spinner"></span> {t('Comprobando qué se pierde…')}</p>
        {/if}
      {:else}
        <div class="review">
          <section>
            <h3><Icon name="message" size={16} /> {t('Mensajes que desaparecen para todos')}</h3>
            {#if lost === 0}
              <p class="hint">{t('Ninguno: no escribió nada después del corte.')}</p>
            {:else}
              <p>
                {tn(lost, '{n} mensaje escrito desde ese dispositivo después del corte.', '{n} mensajes escritos desde ese dispositivo después del corte.')}
                {#if lostMine > 0}
                  <strong class="mine">
                    {tn(lostMine, 'Incluye {n} tuyo que tus otros dispositivos no recibieron.', 'Incluye {n} tuyos que tus otros dispositivos no recibieron.')}
                  </strong>
                {/if}
              </p>
              <details>
                <summary>{t('Ver dónde')}</summary>
                <ul>
                  {#each preview.lostMessages as l (l.log)}
                    <li>
                      <Icon name={l.kind === 'server' ? 'users' : 'message'} size={14} />
                      <span class="grow">{l.name}</span>
                      <span>{tn(l.count, '{n} mensaje', '{n} mensajes')}</span>
                    </li>
                  {/each}
                </ul>
              </details>
            {/if}
          </section>

          <section>
            <h3><Icon name="link" size={16} /> {t('Invitaciones que se anulan')}</h3>
            <p>
              {tn(preview.invites.mine, 'La {n} invitación que has creado, desde cualquiera de tus dispositivos.', 'Las {n} invitaciones que has creado, desde cualquiera de tus dispositivos.')}
              {#if othersInvites > 0}
                {tn(othersInvites, 'Y {n} de otros miembros en los servidores que alojaba.', 'Y {n} de otros miembros en los servidores que alojaba.')}
              {/if}
              {t('Quien ya entró se queda.')}
            </p>
            {#if joined.length}
              <p class="hint">
                {t('Entraron con ellas: {list}. Si no los conoces, expúlsalos a mano.', {
                  list: joined.map((j) => `${j.who} (${j.server})`).join(', '),
                })}
              </p>
            {/if}
          </section>

          {#if preview.onlyFiles.count > 0}
            <section>
              <h3><Icon name="file" size={16} /> {t('Archivos que solo están allí')}</h3>
              <p>
                {tn(preview.onlyFiles.count, '{n} archivo ({size}) que no tiene nadie más. No se podrá abrir.', '{n} archivos ({size}) que no tiene nadie más. No se podrán abrir.', { size: formatSize(preview.onlyFiles.bytes) })}
              </p>
              <details>
                <summary>{t('Ver cuáles')}</summary>
                <ul>
                  {#each preview.onlyFiles.list as name (name)}<li><Icon name="file" size={14} /><span class="grow">{name}</span></li>{/each}
                </ul>
              </details>
            </section>
          {/if}

          {#if preview.hostedServers.length > 0}
            <section>
              <h3><Icon name="host" size={16} /> {t('Servidores que alojaba')}</h3>
              <p>
                {t('{list}. Los miembros los conservan, pero para que entre gente nueva otro equipo tendrá que alojarlos.', {
                  list: preview.hostedServers.map((s) => s.name).join(', '),
                })}
              </p>
            </section>
          {/if}

          <section>
            <h3><Icon name="userPlus" size={16} /> {t('Códigos de contacto')}</h3>
            <p>{t('Los que diste desde ese dispositivo dejan de valer. Tu código nuevo está en Perfil: compártelo con quien quieras que te añada.')}</p>
          </section>

          <section class:ask={preview.profile.doubtful && !profileOk}>
            <h3><Icon name="users" size={16} /> {t('Tu perfil se queda así')}</h3>
            <div class="profile">
              <Avatar id={app.me?.id ?? ''} name={preview.profile.name} size={40} />
              <span class="who">
                <strong>{preview.profile.name}</strong>
                <span class="hint">{preview.profile.status || t('Sin frase de estado')}</span>
              </span>
              {#if preview.profile.doubtful && !profileOk}
                <button class="btn quiet small" onclick={editProfile}>{t('Cambiarlo')}</button>
                <button class="btn primary small" onclick={() => (profileOk = true)}>{t('Es correcto')}</button>
              {:else if preview.profile.doubtful}
                <span class="ok"><Icon name="check" size={14} /> {t('Confirmado')}</span>
              {/if}
            </div>
            {#if preview.profile.doubtful && !profileOk}
              <p class="hint">
                {t('El último cambio de tu perfil se hizo en el dispositivo que quitas, y quizá no llegó aquí. Confirma que es este o cámbialo.')}
              </p>
            {/if}
          </section>
        </div>
        <div class="actions">
          <button class="btn quiet back" onclick={back}>{t('Atrás')}</button>
          {#if !profileOk}<span class="pending">{t('Falta confirmar tu perfil.')}</span>{/if}
          <button class="btn primary" onclick={() => next()} disabled={!profileOk}>{t('Continuar')}</button>
        </div>
      {/if}
    {:else if step === 'confirm' && preview && device}
      <div class="summary">
        <p>
          {#if here}
            {t('Este navegador dejará de ser parte de tu cuenta.')}
          {:else}
            {t('{name} dejará de ser parte de tu cuenta. Si vuelve a conectarse, borrará lo que tiene; pero si alguien te lo quitó, puede quedarse con lo que ya había en él.', { name: device.name })}
          {/if}
        </p>
        <ul>
          {#if lost > 0}<li>{tn(lost, '{n} mensaje desaparece para todos', '{n} mensajes desaparecen para todos')}</li>{/if}
          <li>{tn(preview.invites.mine + othersInvites, '{n} invitación se anula', '{n} invitaciones se anulan')}</li>
          {#if preview.onlyFiles.count > 0}<li>{tn(preview.onlyFiles.count, '{n} archivo deja de poder abrirse', '{n} archivos dejan de poder abrirse')}</li>{/if}
          <li>{t('Tus códigos de contacto anteriores dejan de valer')}</li>
          {#if !here && cut}<li>{t('Corte: {date}', { date: day.format(cut) })}</li>{/if}
        </ul>
        <p class="hint">{t('No se puede deshacer. Tus contactos y servidores se enterarán cuando se conecten.')}</p>
      </div>
      {#if error}<p class="error" role="alert">{error}</p>{/if}
      <div class="actions">
        <button class="btn quiet back" onclick={back} disabled={busy}>{t('Atrás')}</button>
        <button class="btn danger" onclick={remove} disabled={busy}>
          {#if busy}
            {t('Quitando…')}
          {:else if here}
            {t('Quitar este dispositivo')}
          {:else}
            {t('Quitar {name}', { name: device.name })}
          {/if}
        </button>
      </div>
    {:else if step === 'done'}
      <div class="lead">
        <span class="badge"><Icon name="check" size={20} /></span>
        <p>
          <strong>
            {here ? t('Este dispositivo ya no es parte de tu cuenta.') : t('{name} ya no es parte de tu cuenta.', { name: device?.name ?? '' })}
          </strong>
          {t('Queda por hacer:')}
        </p>
      </div>
      <ul class="todo">
        {#each joined as j (j.who + j.server)}
          <li>{t('Revisa si conoces a {who}, que entró en {server} con una invitación anulada.', { who: j.who, server: j.server })}</li>
        {/each}
        <li>{t('Comparte tu código de contacto nuevo con quien quieras que te añada.')}</li>
      </ul>
      <div class="actions">
        <!-- svelte-ignore a11y_autofocus -->
        <button class="btn primary" onclick={() => finish(close)} autofocus>{t('Hecho')}</button>
      </div>
    {/if}
  {/snippet}
</Modal>

<style>
  p {
    margin: 0;
  }
  .stepper {
    display: flex;
    gap: var(--s-4);
    margin: 0;
    padding: 0 0 var(--s-3);
    border-bottom: 1px solid var(--line);
    list-style: none;
    color: var(--n-5);
    font-size: var(--t-xs);
    font-weight: var(--w-medium);
  }
  .stepper li {
    display: flex;
    align-items: center;
    gap: var(--s-2);
  }
  .stepper .dot {
    display: grid;
    place-items: center;
    width: 20px;
    height: 20px;
    border: 1px solid var(--line-strong);
    border-radius: var(--r-full);
    font-variant-numeric: tabular-nums;
  }
  .stepper .now {
    color: var(--n-8);
  }
  .stepper .now .dot {
    border-color: var(--n-8);
    background: var(--n-8);
    color: var(--on-primary);
  }
  .stepper .past {
    color: var(--n-6);
  }
  .stepper .past .dot {
    border-color: var(--success);
    color: var(--success);
  }
  .warn {
    display: flex;
    gap: var(--s-3);
    padding: var(--s-3);
    border-radius: var(--r-sm);
    background: var(--danger-soft);
    color: var(--danger);
    font-size: var(--t-sm);
  }
  .warn p {
    color: var(--n-8);
  }
  .warn :global(svg) {
    flex: none;
    margin-top: 1px;
  }
  .form {
    display: flex;
    flex-direction: column;
    gap: var(--s-4);
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: var(--s-2);
  }
  .pending {
    align-self: center;
    color: var(--warning);
    font-size: var(--t-xs);
  }
  .actions .back {
    margin-right: auto;
  }
  .choices {
    display: flex;
    flex-direction: column;
    gap: var(--s-2);
  }
  .choice {
    display: flex;
    gap: var(--s-3);
    padding: var(--s-3);
    border: 1px solid var(--line);
    border-radius: var(--r-sm);
    background: var(--n-0);
    cursor: pointer;
  }
  .choice.on {
    border-color: var(--line-focus);
  }
  .choice input[type='radio'] {
    flex: none;
    margin-top: 3px;
    accent-color: var(--n-8);
  }
  .choice > span {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .choice .hint {
    font-size: var(--t-xs);
  }
  .when {
    width: max-content;
    margin-top: var(--s-2);
    color-scheme: dark;
  }
  .loading {
    display: flex;
    align-items: center;
    gap: var(--s-2);
    padding: var(--s-6) 0;
    justify-content: center;
    color: var(--n-7);
  }
  .failed {
    display: flex;
    align-items: center;
    gap: var(--s-3);
    padding: var(--s-2) var(--s-3);
    border-radius: var(--r-sm);
    background: var(--danger-soft);
  }
  .failed span {
    flex: 1;
  }
  .review {
    display: flex;
    flex-direction: column;
    gap: var(--s-2);
    max-height: min(52vh, 460px);
    overflow-y: auto;
    padding-right: var(--s-1);
  }
  section {
    display: flex;
    flex-direction: column;
    gap: var(--s-1);
    padding: var(--s-3);
    border: 1px solid var(--line);
    border-radius: var(--r-sm);
    background: var(--n-0);
    font-size: var(--t-sm);
  }
  section.ask {
    border-color: color-mix(in srgb, var(--warning) 50%, transparent);
  }
  h3 {
    display: flex;
    align-items: center;
    gap: var(--s-2);
    font-size: var(--t-sm);
    font-weight: var(--w-strong);
  }
  h3 :global(svg) {
    color: var(--n-6);
  }
  .mine {
    color: var(--warning);
    font-weight: var(--w-medium);
  }
  section .hint {
    font-size: var(--t-xs);
  }
  details summary {
    width: max-content;
    color: var(--n-6);
    font-size: var(--t-xs);
    cursor: pointer;
  }
  details summary:hover {
    color: var(--n-8);
  }
  details ul,
  .todo {
    display: flex;
    flex-direction: column;
    gap: var(--s-1);
    margin: var(--s-1) 0 0;
    padding: 0;
    list-style: none;
    font-size: var(--t-xs);
    color: var(--n-7);
  }
  details li {
    display: flex;
    align-items: center;
    gap: var(--s-2);
  }
  .grow {
    flex: 1;
    min-width: 0;
  }
  .profile {
    display: flex;
    align-items: center;
    gap: var(--s-3);
    margin-top: var(--s-1);
  }
  .who {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }
  .ok {
    display: flex;
    align-items: center;
    gap: var(--s-1);
    color: var(--success);
    font-size: var(--t-xs);
  }
  .summary {
    display: flex;
    flex-direction: column;
    gap: var(--s-3);
  }
  .summary ul {
    display: flex;
    flex-direction: column;
    gap: var(--s-1);
    margin: 0;
    padding-left: var(--s-5);
    color: var(--n-7);
  }
  .lead {
    display: flex;
    gap: var(--s-3);
    align-items: flex-start;
  }
  .badge {
    flex: none;
    display: grid;
    place-items: center;
    width: 40px;
    height: 40px;
    border-radius: var(--r-md);
    background: color-mix(in srgb, var(--success) 14%, transparent);
    color: var(--success);
  }
  .todo {
    padding-left: calc(40px + var(--s-3));
    font-size: var(--t-sm);
    list-style: disc inside;
  }
</style>
