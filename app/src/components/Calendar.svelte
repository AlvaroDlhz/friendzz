<script lang="ts">
  // El calendario de un canal: un mes a la vista y, al lado, los eventos del
  // día elegido. Lo lleva el dueño del servidor, que decide de cada evento si
  // lo ven todos o solo unas personas.
  import { swipes } from '../lib/tablet.svelte';
  import type { CalendarEvent } from '../lib/api';
  import { formatTime } from '../lib/format';
  import { compare, dateFormat, i18n, t, tn } from '../lib/i18n.svelte';
  import { arrives } from '../lib/motion';
  import { spell } from '../lib/spell.svelte';
  import { app, message as errorText } from '../lib/state.svelte';
  import { stepper } from '../lib/wheel';
  import Avatar from './Avatar.svelte';
  import Icon from './Icon.svelte';
  import Modal from './Modal.svelte';

  /** Colores entre los que se elige el de un evento; el núcleo admite ocho. */
  const COLORS = [
    '#8fd3a0',
    '#7fb2f0',
    '#b79cf2',
    '#f29cc8',
    '#f07178',
    '#f2a65a',
    '#e3c55f',
    '#9aa5ad',
  ];
  const DAY = 24 * 3600 * 1000;

  const owner = $derived(app.server?.isOwner ?? false);

  // ── Fechas ────────────────────────────────────────────────────────────

  /** Un día del calendario, en la hora de este equipo. */
  interface Day {
    y: number;
    m: number;
    d: number;
  }
  const dayOf = (date: Date): Day => ({ y: date.getFullYear(), m: date.getMonth(), d: date.getDate() });
  const sameDay = (a: Day, b: Day) => a.y === b.y && a.m === b.m && a.d === b.d;
  const keyOf = (day: Day) => `${day.y}-${day.m}-${day.d}`;
  const dateOf = (day: Day) => new Date(day.y, day.m, day.d);

  const opened = dayOf(new Date());
  let today = $state(opened);
  /** El mes que se ve. */
  let month = $state({ y: opened.y, m: opened.m });
  /** El día cuyos eventos se enseñan al lado. */
  let selected = $state<Day>(opened);

  // A medianoche cambia cuál es hoy.
  $effect(() => {
    const timer = setInterval(() => {
      const now = dayOf(new Date());
      if (!sameDay(now, today)) today = now;
    }, 60_000);
    return () => clearInterval(timer);
  });

  /** En qué día empieza la semana aquí: 0 es domingo, 1 lunes. */
  const weekStart = $derived.by(() => {
    try {
      const locale = new Intl.Locale(i18n.locale) as Intl.Locale & {
        getWeekInfo?: () => { firstDay: number };
        weekInfo?: { firstDay: number };
      };
      const first = (locale.getWeekInfo?.() ?? locale.weekInfo)?.firstDay;
      if (first) return first % 7;
    } catch {
      // Sin ese dato, en lunes.
    }
    return 1;
  });

  /** Las seis semanas que se ven, con los días de los meses vecinos. */
  const weeks = $derived.by(() => {
    const first = new Date(month.y, month.m, 1);
    const lead = (first.getDay() - weekStart + 7) % 7;
    return Array.from({ length: 6 }, (_, w) =>
      Array.from({ length: 7 }, (_, i) => dayOf(new Date(month.y, month.m, 1 - lead + w * 7 + i))),
    );
  });
  const weekdays = $derived.by(() => {
    const short = dateFormat({ weekday: 'short' });
    return weeks[0].map((day) => short.format(dateOf(day)));
  });
  const monthTitle = $derived(
    dateFormat({ month: 'long', year: 'numeric' }).format(new Date(month.y, month.m, 1)),
  );
  const fullDay = (day: Day) =>
    dateFormat({ weekday: 'long', day: 'numeric', month: 'long' }).format(dateOf(day));

  let root = $state<HTMLElement>();
  let sheet = $state<HTMLElement>();

  /** Cambia el mes a la vista; llega del lado hacia el que se va. */
  function show(y: number, m: number) {
    const ahead = y * 12 + m - (month.y * 12 + month.m);
    if (ahead === 0) return;
    month = { y, m };
    if (sheet) arrives(sheet, ahead > 0 ? 1 : -1);
  }

  function shift(by: number) {
    const next = new Date(month.y, month.m + by, 1);
    show(next.getFullYear(), next.getMonth());
  }

  // La rueda también pasa los meses: abajo, el siguiente; arriba, el anterior.
  const onWheel = stepper(shift, () => root);

  function goToday() {
    show(today.y, today.m);
    selected = today;
  }

  function pick(day: Day) {
    selected = day;
    show(day.y, day.m);
  }

  // ── Eventos ───────────────────────────────────────────────────────────

  /**
   * Si un evento cae en un día. Los de todo el día van por fecha, la misma
   * en cualquier parte del mundo; los demás, por la hora de este equipo.
   */
  function onDay(event: CalendarEvent, day: Day): boolean {
    if (event.allDay) {
      const at = Date.UTC(day.y, day.m, day.d);
      return event.start <= at && at <= event.end;
    }
    const from = dateOf(day).getTime();
    const to = new Date(day.y, day.m, day.d + 1).getTime();
    return event.start < to && event.end >= from;
  }

  /** Los eventos de cada día a la vista: primero los de todo el día. */
  const byDay = $derived.by(() => {
    const map: Record<string, CalendarEvent[]> = {};
    for (const day of weeks.flat()) {
      const list = app.calendar.filter((event) => onDay(event, day));
      if (list.length === 0) continue;
      list.sort((a, b) => Number(b.allDay) - Number(a.allDay) || a.start - b.start);
      map[keyOf(day)] = list;
    }
    return map;
  });
  const dayEvents = $derived(
    app.calendar
      .filter((event) => onDay(event, selected))
      .sort((a, b) => Number(b.allDay) - Number(a.allDay) || a.start - b.start),
  );

  function when(event: CalendarEvent): string {
    if (event.allDay) return t('Todo el día');
    return `${formatTime(event.start)} – ${formatTime(event.end)}`;
  }

  // ── Crear y cambiar ───────────────────────────────────────────────────

  /** El evento que se está creando (`'new'`) o cambiando. */
  let editing = $state<CalendarEvent | 'new' | null>(null);
  let title = $state('');
  let note = $state('');
  let date = $state('');
  let allDay = $state(false);
  let from = $state('10:00');
  let until = $state('11:00');
  let color = $state(0);
  let reserved = $state(false);
  let chosen = $state<Record<string, boolean>>({});
  let busy = $state(false);
  let error = $state('');
  let deleting = $state<CalendarEvent | null>(null);

  const people = $derived(
    app.members.filter((p) => !p.isMe).sort((a, b) => compare(a.name, b.name)),
  );
  const chosenIds = $derived(people.filter((p) => chosen[p.id]).map((p) => p.id));
  const ready = $derived(
    title.trim() !== '' && date !== '' && (allDay || (from !== '' && until !== '')) &&
      (!reserved || chosenIds.length > 0),
  );

  /** Todo lo del formulario, para saber si ha cambiado desde que se abrió. */
  const form = () =>
    JSON.stringify([title, note, date, allDay, from, until, color, reserved, chosenIds]);
  let opening = $state('');
  const unsaved = $derived(
    editing === 'new' ? (title + note).trim() !== '' : !!editing && form() !== opening,
  );

  const two = (n: number) => String(n).padStart(2, '0');
  const dateText = (day: Day) => `${day.y}-${two(day.m + 1)}-${two(day.d)}`;
  const timeText = (ts: number) => {
    const at = new Date(ts);
    return `${two(at.getHours())}:${two(at.getMinutes())}`;
  };

  function startNew() {
    title = '';
    note = '';
    date = dateText(selected);
    allDay = false;
    from = '10:00';
    until = '11:00';
    color = 0;
    reserved = false;
    chosen = {};
    error = '';
    editing = 'new';
  }

  function startEdit(event: CalendarEvent) {
    title = event.title;
    note = event.note;
    allDay = event.allDay;
    if (event.allDay) {
      const at = new Date(event.start);
      date = dateText({ y: at.getUTCFullYear(), m: at.getUTCMonth(), d: at.getUTCDate() });
      from = '10:00';
      until = '11:00';
    } else {
      date = dateText(dayOf(new Date(event.start)));
      from = timeText(event.start);
      until = timeText(event.end);
    }
    color = event.color;
    reserved = event.private;
    chosen = Object.fromEntries(event.audience.map((p) => [p.id, true]));
    error = '';
    opening = form();
    editing = event;
  }

  async function submit(e: SubmitEvent) {
    e.preventDefault();
    if (!ready || busy || !editing) return;
    const [y, m, d] = date.split('-').map(Number);
    let start: number;
    let end: number;
    if (allDay) {
      start = end = Date.UTC(y, m - 1, d);
    } else {
      const [fh, fm] = from.split(':').map(Number);
      const [uh, um] = until.split(':').map(Number);
      start = new Date(y, m - 1, d, fh, fm).getTime();
      end = new Date(y, m - 1, d, uh, um).getTime();
      if (end <= start) {
        error = t('La hora de fin tiene que ser posterior a la de inicio.');
        return;
      }
    }
    busy = true;
    error = '';
    try {
      await app.putCalendarEvent({
        id: editing === 'new' ? undefined : editing.id,
        title: title.trim(),
        note: note.trim(),
        start,
        end,
        allDay,
        color,
        members: reserved ? chosenIds : [],
      });
      pick({ y, m: m - 1, d });
      editing = null;
    } catch (err) {
      error = errorText(err);
    } finally {
      busy = false;
    }
  }

  async function remove() {
    if (!deleting || busy) return;
    busy = true;
    try {
      await app.deleteCalendarEvent(deleting.id);
      deleting = null;
    } catch (e) {
      app.notify(errorText(e), 'error');
    } finally {
      busy = false;
    }
  }

  let width = $state(0);
</script>

<section class="calendar" class:narrow={width > 0 && width < 760} bind:clientWidth={width} bind:this={root}>
  <div class="main" onwheel={onWheel} use:swipes={{ left: () => shift(1), right: () => shift(-1) }}>
    <div class="bar">
      <button class="icon-btn" onclick={() => shift(-1)} title={t('Mes anterior')} aria-label={t('Mes anterior')}>
        <Icon name="chevronLeft" size={18} />
      </button>
      <button class="icon-btn" onclick={() => shift(1)} title={t('Mes siguiente')} aria-label={t('Mes siguiente')}>
        <Icon name="chevronRight" size={18} />
      </button>
      <h2 aria-live="polite">{monthTitle}</h2>
      <button class="btn quiet" onclick={goToday}>{t('Hoy')}</button>
      <span class="grow"></span>
      {#if owner}
        <button class="btn primary" onclick={startNew}>
          <Icon name="plus" size={16} />
          {t('Nuevo evento')}
        </button>
      {/if}
    </div>

    <div class="grid" role="grid" aria-label={monthTitle}>
      <div class="weekdays" role="row">
        {#each weekdays as name (name)}
          <span role="columnheader">{name}</span>
        {/each}
      </div>
      <div class="sheet" role="rowgroup" bind:this={sheet}>
        {#each weeks as week, w (w)}
          <div class="week" role="row">
            {#each week as day (keyOf(day))}
              {@const list = byDay[keyOf(day)] ?? []}
              <button
                class="day"
                class:other={day.m !== month.m}
                class:today={sameDay(day, today)}
                class:selected={sameDay(day, selected)}
                role="gridcell"
                aria-selected={sameDay(day, selected)}
                aria-label={list.length > 0
                  ? `${fullDay(day)}, ${tn(list.length, '{n} evento', '{n} eventos')}`
                  : fullDay(day)}
                onclick={() => pick(day)}
              >
                <span class="num">{day.d}</span>
                {#each list.slice(0, list.length > 3 ? 2 : 3) as event (event.id)}
                  <span class="chip" style:--c={COLORS[event.color] ?? COLORS[0]}>
                    {#if event.private}<Icon name="lock" size={10} />{/if}
                    {#if !event.allDay}<span class="at">{formatTime(event.start)}</span>{/if}
                    <span class="what">{event.title}</span>
                  </span>
                {/each}
                {#if list.length > 3}
                  <span class="more">{t('{n} más', { n: list.length - 2 })}</span>
                {/if}
                {#if list.length > 0}
                  <span class="dots" aria-hidden="true">
                    {#each list.slice(0, 4) as event (event.id)}
                      <span style:--c={COLORS[event.color] ?? COLORS[0]}></span>
                    {/each}
                  </span>
                {/if}
              </button>
            {/each}
          </div>
        {/each}
      </div>
    </div>
  </div>

  <aside class="agenda" aria-label={fullDay(selected)}>
    <header>
      <h3>{fullDay(selected)}</h3>
      {#if sameDay(selected, today)}<span class="tag">{t('Hoy')}</span>{/if}
    </header>
    {#if dayEvents.length === 0}
      <div class="empty">
        <Icon name="calendar" size={24} />
        <p>{t('No hay eventos este día.')}</p>
        {#if owner}
          <button class="btn quiet" onclick={startNew}>{t('Añadir un evento')}</button>
        {:else if app.calendar.length === 0}
          <p class="hint">{t('Los eventos los pone quien lleva el servidor.')}</p>
        {/if}
      </div>
    {:else}
      <ul>
        {#each dayEvents as event (event.id)}
          <li style:--c={COLORS[event.color] ?? COLORS[0]}>
            <div class="body">
              <p class="title">{event.title}</p>
              <p class="when">{when(event)}</p>
              {#if event.note}<p class="note">{event.note}</p>{/if}
              {#if event.private}
                <p class="who">
                  <Icon name="lock" size={12} />
                  {#if owner}
                    {t('Solo para {names}', { names: event.audience.map((p) => p.name).join(', ') })}
                  {:else}
                    {t('Solo lo ven algunas personas')}
                  {/if}
                </p>
              {/if}
            </div>
            {#if owner}
              <div class="tools">
                <button
                  class="icon-btn"
                  onclick={() => startEdit(event)}
                  title={t('Cambiar')}
                  aria-label={t('Cambiar «{title}»', { title: event.title })}
                >
                  <Icon name="pencil" size={16} />
                </button>
                <button
                  class="icon-btn"
                  onclick={() => (deleting = event)}
                  title={t('Quitar')}
                  aria-label={t('Quitar «{title}»', { title: event.title })}
                >
                  <Icon name="trash" size={16} />
                </button>
              </div>
            {/if}
          </li>
        {/each}
      </ul>
    {/if}
  </aside>
</section>

{#if editing}
  <Modal
    title={editing === 'new' ? t('Nuevo evento') : t('Cambiar evento')}
    {unsaved}
    onclose={() => (editing = null)}
  >
    <form onsubmit={submit}>
      <div class="field">
        <label for="event-title">{t('Título')}</label>
        <!-- svelte-ignore a11y_autofocus -->
        <input
          id="event-title"
          class="input"
          spellcheck={spell.on}
          bind:value={title}
          maxlength="120"
          autocomplete="off"
          autofocus
        />
      </div>
      <div class="row">
        <div class="field date">
          <label for="event-date">{t('Fecha')}</label>
          <input id="event-date" class="input" type="date" bind:value={date} required />
        </div>
        {#if !allDay}
          <div class="field">
            <label for="event-from">{t('Empieza')}</label>
            <input id="event-from" class="input" type="time" bind:value={from} required />
          </div>
          <div class="field">
            <label for="event-until">{t('Acaba')}</label>
            <input id="event-until" class="input" type="time" bind:value={until} required />
          </div>
        {/if}
      </div>
      <label class="tick">
        <input type="checkbox" bind:checked={allDay} />
        {t('Dura todo el día')}
      </label>
      <div class="field">
        <span class="label" id="event-color">{t('Color')}</span>
        <div class="colors" role="radiogroup" aria-labelledby="event-color">
          {#each COLORS as c, i (c)}
            <button
              type="button"
              class="swatch"
              class:on={color === i}
              style:--c={c}
              role="radio"
              aria-checked={color === i}
              aria-label={t('Color {color}', { color: i + 1 })}
              onclick={() => (color = i)}
            ></button>
          {/each}
        </div>
      </div>
      <div class="field">
        <label for="event-note">{t('Detalles (opcional)')}</label>
        <textarea
          id="event-note"
          class="input"
          rows="2"
          spellcheck={spell.on}
          bind:value={note}
          maxlength="2000"
        ></textarea>
      </div>
      <fieldset>
        <legend>{t('Quién lo ve')}</legend>
        <label class="tick">
          <input type="radio" name="event-who" checked={!reserved} onchange={() => (reserved = false)} />
          {t('Todos los de este canal')}
        </label>
        <label class="tick">
          <input type="radio" name="event-who" checked={reserved} onchange={() => (reserved = true)} />
          {t('Solo las personas que elija')}
        </label>
        {#if reserved}
          {#if people.length === 0}
            <p class="hint">{t('Aún no hay nadie más en el servidor.')}</p>
          {:else}
            <div class="people">
              {#each people as p (p.id)}
                <label class="person">
                  <input type="checkbox" bind:checked={chosen[p.id]} />
                  <Avatar id={p.id} name={p.name} size={22} />
                  <span>{p.name}</span>
                </label>
              {/each}
            </div>
          {/if}
          <p class="hint">
            {t(
              'Va cifrado solo para ellas: el resto de miembros no puede leerlo. Si luego cambias quién lo ve, quien deje de verlo lo pierde.',
            )}
          </p>
        {/if}
      </fieldset>
      {#if error}<p class="error" role="alert">{error}</p>{/if}
      <button class="btn primary send" type="submit" disabled={!ready || busy}>
        {editing === 'new' ? t('Crear evento') : t('Guardar cambios')}
      </button>
    </form>
  </Modal>
{/if}

{#if deleting}
  <Modal title={t('¿Quitar este evento?')} onclose={() => (deleting = null)}>
    <div class="confirm">
      <p>
        {t('Se quitará «{title}» del calendario para todos los que lo ven. No se puede deshacer.', {
          title: deleting.title,
        })}
      </p>
      <div class="actions">
        <button class="btn quiet" onclick={() => (deleting = null)}>{t('Cancelar')}</button>
        <button class="btn danger" onclick={remove} disabled={busy}>{t('Quitar evento')}</button>
      </div>
    </div>
  </Modal>
{/if}

<style>
  .calendar {
    flex: 1;
    min-height: 0;
    display: flex;
    background: var(--canvas);
    animation: fade-in var(--enter);
  }
  .main {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: var(--s-3);
    padding: var(--s-4);
  }
  .bar {
    display: flex;
    align-items: center;
    gap: var(--s-2);
  }
  .bar h2 {
    margin: 0 var(--s-2);
    font-size: var(--t-lg);
    font-weight: var(--w-strong);
    color: var(--n-8);
    /* En una línea: si no, la cuadrícula saltaría con los meses largos. */
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .bar h2::first-letter {
    text-transform: uppercase;
  }
  .grow {
    flex: 1;
  }
  .btn {
    flex: none;
    display: inline-flex;
    align-items: center;
    gap: var(--s-2);
  }

  .grid {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    border: 1px solid var(--line);
    border-radius: var(--r-md);
    overflow: hidden;
    background: var(--panel);
  }
  .weekdays,
  .week {
    display: grid;
    grid-template-columns: repeat(7, minmax(0, 1fr));
  }
  /* Las semanas: lo que se mueve al cambiar de mes. */
  .sheet {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }
  .weekdays span {
    padding: var(--s-2) var(--s-2);
    font-size: var(--t-xs);
    font-weight: var(--w-strong);
    letter-spacing: 0.06em;
    text-transform: uppercase;
    color: var(--n-6);
  }
  .week {
    flex: 1;
    min-height: 0;
    border-top: 1px solid var(--line);
  }
  .day {
    min-width: 0;
    min-height: 0;
    display: flex;
    flex-direction: column;
    align-items: stretch;
    gap: 2px;
    padding: var(--s-1);
    text-align: left;
    overflow: hidden;
    border-left: 1px solid var(--line);
    transition: background var(--fast);
  }
  .day:first-child {
    border-left: none;
  }
  .day:hover {
    background: var(--n-2);
  }
  /* La cuadrícula recorta lo que sale: el marco del foco va por dentro. */
  .day:focus-visible {
    outline-offset: -2px;
  }
  .day.selected {
    background: var(--n-3);
    box-shadow: inset 0 0 0 1px var(--line-focus);
  }
  .num {
    align-self: flex-start;
    min-width: 24px;
    height: 24px;
    padding: 0 var(--s-1);
    display: grid;
    place-items: center;
    border-radius: var(--r-full);
    font-size: var(--t-sm);
    font-weight: var(--w-strong);
    font-variant-numeric: tabular-nums;
    color: var(--n-8);
  }
  /* Los días de los meses vecinos, apagados: de un vistazo se ve cuál es el
     mes. Al señalarlos suben, porque se pueden pulsar. */
  .other .num {
    color: var(--n-5);
  }
  .other:hover .num,
  .other:focus-visible .num,
  .other.selected .num {
    color: var(--n-7);
  }
  .today .num {
    background: var(--primary);
    color: var(--on-primary);
  }
  .chip {
    display: flex;
    align-items: center;
    gap: var(--s-1);
    min-width: 0;
    padding: 1px var(--s-1);
    border-left: 2px solid var(--c);
    border-radius: var(--r-xs);
    background: color-mix(in srgb, var(--c) 16%, transparent);
    color: var(--n-8);
    font-size: var(--t-xs);
    line-height: 1.5;
  }
  .other .chip,
  .other .more,
  .other .dots {
    opacity: 0.45;
    transition: opacity var(--fast);
  }
  .other:is(:hover, :focus-visible, .selected) :is(.chip, .more, .dots) {
    opacity: 1;
  }
  .at {
    flex: none;
    color: var(--n-7);
    font-variant-numeric: tabular-nums;
  }
  .what {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-weight: var(--w-strong);
  }
  .more {
    padding: 0 var(--s-1);
    font-size: var(--t-xs);
    color: var(--n-6);
  }
  /* En estrecho no caben los títulos: un punto por evento. */
  .dots {
    display: none;
    gap: 3px;
    padding: 0 var(--s-1);
  }
  .dots span {
    width: 6px;
    height: 6px;
    border-radius: var(--r-full);
    background: var(--c);
  }

  .agenda {
    flex: none;
    width: 300px;
    display: flex;
    flex-direction: column;
    gap: var(--s-3);
    padding: var(--s-4);
    border-left: 1px solid var(--line);
    background: var(--panel);
    overflow-y: auto;
  }
  .agenda header {
    display: flex;
    align-items: center;
    gap: var(--s-2);
    min-height: var(--control);
  }
  .agenda h3 {
    margin: 0;
    font-size: var(--t-md);
    font-weight: var(--w-strong);
    color: var(--n-8);
  }
  .agenda h3::first-letter {
    text-transform: uppercase;
  }
  .tag {
    padding: 1px var(--s-2);
    border: 1px solid var(--line);
    border-radius: var(--r-xs);
    background: var(--n-3);
    color: var(--n-7);
    font-size: var(--t-xs);
    font-weight: var(--w-strong);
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
    gap: var(--s-2);
    padding: var(--s-3);
    border: 1px solid var(--line);
    border-left: 3px solid var(--c);
    border-radius: var(--r-md);
    background: var(--n-2);
  }
  .body {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: var(--s-1);
  }
  .body p {
    margin: 0;
  }
  .title {
    font-weight: var(--w-strong);
    color: var(--n-8);
    overflow-wrap: anywhere;
  }
  .when {
    font-size: var(--t-sm);
    color: var(--n-7);
    font-variant-numeric: tabular-nums;
  }
  .note {
    font-size: var(--t-sm);
    line-height: 1.5;
    color: var(--n-7);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
  .who {
    display: flex;
    align-items: baseline;
    gap: var(--s-1);
    font-size: var(--t-xs);
    color: var(--n-6);
    overflow-wrap: anywhere;
  }
  .tools {
    flex: none;
    display: flex;
    gap: 2px;
    margin: -4px -4px 0 0;
  }
  .empty {
    margin: var(--s-5) 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--s-2);
    text-align: center;
    color: var(--n-6);
  }
  .empty p {
    margin: 0;
  }

  .narrow {
    flex-direction: column;
    overflow-y: auto;
  }
  .narrow .bar h2 {
    margin: 0 var(--s-1);
    font-size: var(--t-md);
  }
  .narrow .main {
    flex: none;
    padding: var(--s-3);
  }
  .narrow .grid,
  .narrow .sheet {
    flex: none;
  }
  .narrow .week {
    flex: none;
    height: 52px;
  }
  .narrow .day {
    align-items: center;
  }
  .narrow .num {
    align-self: center;
  }
  .narrow .chip,
  .narrow .more {
    display: none;
  }
  .narrow .dots {
    display: flex;
    justify-content: center;
  }
  .narrow .agenda {
    width: auto;
    border-left: none;
    border-top: 1px solid var(--line);
    overflow: visible;
    padding: var(--s-3);
  }

  form,
  .confirm {
    display: flex;
    flex-direction: column;
    gap: var(--s-4);
  }
  .row {
    display: flex;
    flex-wrap: wrap;
    gap: var(--s-3);
  }
  .row .field {
    flex: 1;
    min-width: 110px;
  }
  /* La fecha, en su línea; las horas, debajo y a la par. */
  .row .date {
    flex-basis: 100%;
  }
  .tick {
    display: flex;
    align-items: center;
    gap: var(--s-2);
    font-size: var(--t-sm);
    color: var(--n-8);
    cursor: pointer;
  }
  .label,
  legend {
    font-size: var(--t-sm);
    font-weight: var(--w-strong);
    color: var(--n-7);
  }
  .colors {
    display: flex;
    gap: var(--s-2);
  }
  .swatch {
    width: 24px;
    height: 24px;
    border-radius: var(--r-full);
    background: var(--c);
    border: 2px solid var(--raised);
    box-shadow: 0 0 0 1px var(--line-strong);
    transition: box-shadow var(--fast);
  }
  .swatch:hover {
    box-shadow: 0 0 0 1px var(--n-6);
  }
  .swatch.on {
    box-shadow: 0 0 0 2px var(--n-8);
  }
  fieldset {
    margin: 0;
    padding: 0;
    border: none;
    display: flex;
    flex-direction: column;
    gap: var(--s-2);
  }
  legend {
    padding: 0;
    margin-bottom: var(--s-2);
  }
  .people {
    max-height: 168px;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    padding: var(--s-1);
    border: 1px solid var(--line-strong);
    border-radius: var(--r-sm);
  }
  .person {
    display: flex;
    align-items: center;
    gap: var(--s-2);
    padding: var(--s-1) var(--s-2);
    border-radius: var(--r-sm);
    cursor: pointer;
  }
  .person:hover {
    background: var(--n-3);
  }
  .person span {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  textarea {
    resize: vertical;
    min-height: 56px;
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
