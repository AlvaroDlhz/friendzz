//! El contenido como resultado de lo que cuenta.
//!
//! Cada contenido cambia una o varias cosas: un mensaje, una tarea, un
//! artículo, un elemento del tablero, el @ de alguien. Al guardarlo se apunta
//! en `targets` cuáles, porque el cuerpo va cifrado. Así, cuando cambia lo
//! que cuenta (alguien sale, vuelve, lo silencian, un canal vuelve a valer)
//! o llega algo sobre una cosa que ya tenía otros cambios, esa cosa se
//! rehace con todos los suyos que cuentan, en un orden que no depende de
//! cuándo llegó cada uno.

use super::*;

/// Una cosa que cambia un contenido. El primer byte dice de qué tipo es.
pub(super) type Key = Vec<u8>;

/// Un mensaje, tarea, artículo o evento del calendario: comparten espacio
/// de identificadores porque cada uno es el identificador de su evento.
const ITEM: u8 = 0;
const BOARD: u8 = 1;
const HANDLE: u8 = 2;
const ARTIFACT: u8 = 3;

/// Lo más que puede ir por delante del reloj la hora de un cambio al
/// firmarlo, para ganar a lo que cambia.
const SIGN_AHEAD_MS: u64 = 24 * 60 * 60 * 1000;
/// Margen para equipos con el reloj un poco adelantado.
const CLOCK_SLACK_MS: u64 = 10 * 60 * 1000;
/// Un cambio con más adelanto que esto espera a su hora. Es lo más que
/// puede firmar cualquiera, más el margen de los relojes: quien firme con
/// más adelanto no gana a los demás, porque lo suyo no cuenta hasta que los
/// demás también pueden firmar esa hora.
pub(super) const WAIT_AHEAD_MS: u64 = SIGN_AHEAD_MS + CLOCK_SLACK_MS;

/// Cuántos valores van en cada consulta por tandas.
const CHUNK: usize = 200;

/// Si algo firmado a la hora `ts` tiene que esperar a su hora (ver
/// `WAIT_AHEAD_MS`), desde cuándo deja de esperar. Es justo cuando `touch`
/// deja de devolver `TooBig` por la hora.
pub(super) fn due_at(ts: u64, now: u64) -> Option<u64> {
    if ts > now.saturating_add(WAIT_AHEAD_MS) {
        Some(ts - WAIT_AHEAD_MS)
    } else {
        None
    }
}

/// Lleva un archivo: depende del tope y de quién puede enviarlos.
pub(super) const KIND_FILE: i64 = 1;
/// Depende de si su autor es administrador.
pub(super) const KIND_ADMIN: i64 = 2;

fn item(id: &Id32) -> Key {
    let mut k = vec![ITEM];
    k.extend_from_slice(id);
    k
}

pub(super) struct Target {
    pub key: Key,
    /// Es una conversación colgada de `key`.
    pub child: bool,
    /// El canal, si el contenido crea algo en él.
    pub channel: Option<ChannelId>,
    pub kind: i64,
}

/// Qué cambia un contenido ya en claro. `id` es el de su evento.
pub(super) fn targets_of(payload: &Payload, id: &Id32, person: &Id32) -> Vec<Target> {
    let t = |key: Key, channel: Option<ChannelId>, kind: i64| Target { key, child: false, channel, kind };
    match payload {
        Payload::Thread { root, inner } => {
            let mut out = targets_of(inner, id, person);
            out.push(Target { key: item(root), child: true, channel: None, kind: 0 });
            out
        }
        Payload::Message { channel, .. } | Payload::Reply { channel, .. } | Payload::Poll { channel, .. } => {
            vec![t(item(id), Some(*channel), 0)]
        }
        Payload::File { channel, .. } | Payload::Sticker { channel, .. } => {
            vec![t(item(id), Some(*channel), KIND_FILE)]
        }
        Payload::TaskAdd { channel, .. } | Payload::WikiAdd { channel, .. } => {
            vec![t(item(id), Some(*channel), 0)]
        }
        Payload::CalendarPut { channel, id: target, .. } => vec![t(item(target), Some(*channel), 0)],
        Payload::Mentions { target, .. } => vec![t(item(target), None, KIND_ADMIN)],
        Payload::WikiDelete { target } => vec![t(item(target), None, KIND_ADMIN)],
        Payload::Edit { target, .. }
        | Payload::Delete { target }
        | Payload::React { target, .. }
        | Payload::Links { target, .. }
        | Payload::PollVote { target, .. }
        | Payload::PollClose { target }
        | Payload::TaskEdit { target, .. }
        | Payload::TaskAssign { target, .. }
        | Payload::TaskDone { target, .. }
        | Payload::TaskDelete { target }
        | Payload::WikiEdit { target, .. }
        | Payload::WikiVote { target, .. }
        | Payload::WikiSkill { target, .. }
        | Payload::CalendarDelete { id: target } => vec![t(item(target), None, 0)],
        Payload::BoardPut { channel, items } => items
            .iter()
            .map(|(i, _)| t([&[BOARD][..], channel, i].concat(), Some(*channel), 0))
            .collect(),
        Payload::BoardDel { channel, ids } => ids
            .iter()
            .map(|i| t([&[BOARD][..], channel, i].concat(), Some(*channel), 0))
            .collect(),
        Payload::Handle { .. } => vec![t([&[HANDLE][..], person].concat(), None, 0)],
        Payload::ArtifactAdd { channel, kind } => {
            vec![t([&[ARTIFACT][..], channel, kind.as_bytes()].concat(), Some(*channel), 0)]
        }
        // Lo reservado a unas personas lleva su destino dentro, con una clave
        // que quizá no tengo: lo da `private_targets` cuando la tengo.
        _ => Vec::new(),
    }
}

/// Qué cambia un contenido reservado (`Private`), si tengo su clave: lo
/// mismo que lo que lleva dentro. Sin la clave, nada: se apunta al llegar
/// la clave.
pub(super) fn private_targets(
    db: &Connection,
    log: &Id32,
    person: &Id32,
    secret: &EpochId,
    data: &[u8],
) -> Result<Vec<Target>> {
    let key: Option<crypto::Key> = db
        .prepare_cached("SELECT key FROM secrets WHERE log = ?1 AND id = ?2")?
        .query_row(params![log, secret], |r| r.get(0))
        .optional()?;
    let Some(key) = key else {
        return Ok(Vec::new());
    };
    Ok(match open_private(&key, log, person, data) {
        // Lo único que va reservado son los eventos del calendario.
        Some(Payload::CalendarPut { channel, id, .. }) => {
            vec![Target { key: item(&id), child: false, channel: Some(channel), kind: 0 }]
        }
        _ => Vec::new(),
    })
}

/// Todo lo que cambia un contenido ya en claro, incluido lo reservado.
fn all_targets(db: &Connection, log: &Id32, payload: &Payload, id: &Id32, person: &Id32) -> Result<Vec<Target>> {
    let mut out = targets_of(payload, id, person);
    if let Payload::Private { secret, data } = payload {
        out.extend(private_targets(db, log, person, secret, data)?);
    }
    Ok(out)
}

/// En qué orden se rehace una cosa: primero lo que crea, luego lo que
/// cuelga, luego los cambios y al final los borrados, que ganan siempre.
fn priority(payload: &Payload) -> u8 {
    match payload {
        Payload::Thread { .. } => 1,
        Payload::Message { .. }
        | Payload::Reply { .. }
        | Payload::Poll { .. }
        | Payload::File { .. }
        | Payload::Sticker { .. }
        | Payload::TaskAdd { .. }
        | Payload::WikiAdd { .. }
        | Payload::ArtifactAdd { .. } => 0,
        Payload::Delete { .. }
        | Payload::TaskDelete { .. }
        | Payload::WikiDelete { .. }
        | Payload::CalendarDelete { .. } => 3,
        _ => 2,
    }
}

/// Lo que crea o borra no se puede poner simplemente al final: puede hacer
/// aparecer o desaparecer una conversación entera.
const PLAIN_CHANGE: u8 = 2;

/// El puesto de un cambio al rehacer una cosa, en bytes que se comparan en
/// el mismo orden que `(prioridad, hora, cierre, autor al revés, número)`.
/// Queda el cambio de hora mayor. A igual hora gana el autor menor y,
/// dentro de un autor, el número mayor: se aplica antes lo que pierde. Un
/// cierre de encuesta va antes que los votos de su misma hora, que ya no
/// cuentan.
fn order_key(payload: &Payload, ts: u64, author: &AuthorId, seq: u64) -> Vec<u8> {
    let mut k = Vec::with_capacity(1 + 8 + 1 + 32 + 8);
    k.push(priority(payload));
    k.extend_from_slice(&ts.to_be_bytes());
    k.push(u8::from(!matches!(payload, Payload::PollClose { .. })));
    k.extend(author.0.iter().map(|b| !b));
    k.extend_from_slice(&seq.to_be_bytes());
    k
}

/// Si cuenta lo que firmó `person` con su número `seq` desde `author`:
/// está dentro, o salió y es anterior a lo que conocía quien lo sacó. Si lo
/// sacó una orden sin lista (de antes de este paso), que no dice qué
/// conocía, cuenta lo firmado antes que ella: se mira la hora del evento,
/// que ya está guardado.
pub(super) fn counts(db: &Connection, log: &Id32, person: &Id32, author: &AuthorId, seq: u64) -> Result<bool> {
    if is_member(db, log, person)? {
        return Ok(true);
    }
    let upto: Option<i64> = db
        .prepare_cached("SELECT upto FROM reach WHERE log = ?1 AND author = ?2")?
        .query_row(params![log, author.0], |r| r.get(0))
        .optional()?;
    // En el equipo con que salió se sabe hasta qué número.
    if let Some(u) = upto {
        return Ok(u as u64 >= seq);
    }
    let before: Option<i64> = db
        .prepare_cached("SELECT before_ts FROM kept WHERE log = ?1 AND person = ?2")?
        .query_row(params![log, person], |r| r.get(0))
        .optional()?;
    let Some(before) = before else {
        return Ok(false);
    };
    let body: Option<Vec<u8>> = db
        .prepare_cached("SELECT body FROM events WHERE log = ?1 AND author = ?2 AND seq = ?3")?
        .query_row(params![log, author.0, seq.min(i64::MAX as u64) as i64], |r| r.get(0))
        .optional()?;
    Ok(body.as_deref().and_then(decode_body).is_some_and(|b| b.ts < before.max(0) as u64))
}

/// Si a quien está silenciado en ese momento se le deja esto: solo borrar
/// lo suyo y decir su @.
fn allowed(db: &Connection, log: &Id32, person: &Id32, ts: u64, payload: &Payload) -> Result<bool> {
    Ok(matches!(payload, Payload::Delete { .. } | Payload::Handle { .. })
        || silenced_until(db, log, person, ts)?.is_none())
}

/// Lo que se sabe de un evento guardado para aplicar su contenido.
pub(super) struct Stored<'a> {
    pub n: i64,
    pub id: &'a Id32,
    pub log: &'a Id32,
    pub author: &'a AuthorId,
    pub person: &'a Id32,
    pub seq: u64,
    /// La hora firmada.
    pub ts: u64,
    /// La que se enseña: la firmada, o la de llegada si es anterior.
    pub shown: u64,
    pub now: u64,
}

/// La hora con que firmo un cambio: la del reloj o, si es mayor, la de lo
/// último que hay sobre lo que cambio más uno, para ganarle. Nunca más de
/// 24 horas por delante del reloj.
pub(super) fn sign_ts(db: &Connection, log: &Id32, payload: &Payload, person: &Id32, now: u64) -> Result<u64> {
    let mut ts = now;
    for t in all_targets(db, log, payload, &[0; 32], person)? {
        let mut q = db.prepare_cached(
            "SELECT e.body FROM targets t JOIN events e ON e.n = t.n WHERE t.log = ?1 AND t.target = ?2",
        )?;
        for body in q.query_map(params![log, t.key], |r| r.get::<_, Vec<u8>>(0))? {
            if let Some(b) = decode_body(&body?) {
                ts = ts.max(b.ts.saturating_add(1));
            }
        }
    }
    Ok(ts.min(now.saturating_add(SIGN_AHEAD_MS)))
}

// ── Lo último de cada cosa ──────────────────────────────────────────────
//
// Para saber sin descifrar nada si un cambio nuevo va detrás de todo lo que
// ya hay sobre una cosa, se guarda el puesto (`order_key`) del último que
// hay. `rows` es cuántas filas tenía la cosa en `targets` al apuntarlo: si
// ya no coincide, alguien añadió filas sin pasar por aquí y no se fía.
// La tabla se crea aquí la primera vez que hace falta: no hay que rellenarla
// al actualizar, porque lo que falta se rehace y se apunta entonces.

fn ensure_tails(db: &Connection) -> Result<()> {
    db.prepare_cached(
        "CREATE TABLE IF NOT EXISTS content_tails(
             log BLOB NOT NULL,
             target BLOB NOT NULL,
             tail BLOB NOT NULL,
             rows INTEGER NOT NULL,
             PRIMARY KEY(log, target)
         ) WITHOUT ROWID",
    )?
    .execute([])?;
    Ok(())
}

fn tail_of(db: &Connection, log: &Id32, key: &[u8]) -> Result<Option<(Vec<u8>, i64)>> {
    Ok(db
        .prepare_cached("SELECT tail, rows FROM content_tails WHERE log = ?1 AND target = ?2")?
        .query_row(params![log, key], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?)
}

fn set_tail(db: &Connection, log: &Id32, key: &[u8], tail: &[u8], rows: i64) -> Result<()> {
    db.prepare_cached("INSERT OR REPLACE INTO content_tails(log, target, tail, rows) VALUES(?1, ?2, ?3, ?4)")?
        .execute(params![log, key, tail, rows])?;
    Ok(())
}

fn rows_on(db: &Connection, log: &Id32, key: &[u8]) -> Result<i64> {
    Ok(db
        .prepare_cached("SELECT COUNT(*) FROM targets WHERE log = ?1 AND target = ?2")?
        .query_row(params![log, key], |r| r.get(0))?)
}

/// Si la raíz de una conversación está y es un mensaje que no cuelga de
/// otra: entonces una respuesta nueva se aplica igual llegue cuando llegue
/// lo demás de la raíz.
fn plain_root(db: &Connection, log: &Id32, key: &[u8]) -> Result<bool> {
    let Some((&ITEM, id)) = key.split_first() else {
        return Ok(false);
    };
    Ok(db
        .prepare_cached("SELECT thread IS NULL FROM messages WHERE id = ?1 AND log = ?2")?
        .query_row(params![id, log], |r| r.get::<_, bool>(0))
        .optional()?
        .unwrap_or(false))
}

/// Apunta qué cambia un contenido ya en claro y lo aplica. Directamente si
/// es lo primero que llega sobre esas cosas, o si es un cambio que va detrás
/// de todo lo que ya hay sobre ellas (lo normal: llega en orden). Si no,
/// rehaciéndolas. Las dos vías dan lo mismo: aplicar al final lo que va
/// al final es justo lo que hace rehacer.
pub(super) fn touch(tx: &Transaction, ev: &Stored, payload: &Payload, is_server: bool) -> Result<Outcome> {
    ensure_tails(tx)?;
    let targets = all_targets(tx, ev.log, payload, ev.id, ev.person)?;
    let order = order_key(payload, ev.ts, ev.author, ev.seq);
    // Con mucho adelanto espera a su hora: si no, ganaría a todo lo de los
    // demás hasta entonces. Mientras espera no está entre lo aplicado.
    let early = ev.ts > ev.now.saturating_add(WAIT_AHEAD_MS);
    // Nadie más ha cambiado estas cosas.
    let mut first = true;
    // Va detrás de todo lo que hay sobre ellas.
    let mut last = priority(payload) == PLAIN_CHANGE;
    // La raíz de la conversación en que va, y si ya tenía algo.
    let mut root: Option<(&Key, bool)> = None;
    for t in &targets {
        let other = tx
            .prepare_cached("SELECT 1 FROM targets WHERE log = ?1 AND target = ?2 AND n != ?3")?
            .exists(params![ev.log, t.key, ev.n])?;
        let fresh = tx
            .prepare_cached(
                "INSERT OR IGNORE INTO targets(n, log, target, child, channel, kind)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
            )?
            .execute(params![ev.n, ev.log, t.key, t.child, t.channel, t.kind])?
            > 0;
        let rows = rows_on(tx, ev.log, &t.key)?;
        let tail = tail_of(tx, ev.log, &t.key)?.filter(|(_, r)| *r + i64::from(fresh) == rows);
        if t.child {
            // Una respuesta no cambia su raíz: solo tiene una fila más.
            if let Some((k, _)) = tail {
                set_tail(tx, ev.log, &t.key, &k, rows)?;
            }
            root = Some((&t.key, other));
            continue;
        }
        first &= !other;
        if early {
            // Lo que espera no cuenta como aplicado: lo último sigue igual,
            // o nada si no hay más.
            match tail {
                _ if !other => set_tail(tx, ev.log, &t.key, &[], rows)?,
                Some((k, _)) => set_tail(tx, ev.log, &t.key, &k, rows)?,
                None => {}
            }
            continue;
        }
        match tail {
            _ if !other => set_tail(tx, ev.log, &t.key, &order, rows)?,
            Some((k, _)) if order >= k => set_tail(tx, ev.log, &t.key, &order, rows)?,
            Some((k, _)) => {
                last = false;
                set_tail(tx, ev.log, &t.key, &k, rows)?;
            }
            None => last = false,
        }
    }
    if is_server
        && (!counts(tx, ev.log, ev.person, ev.author, ev.seq)?
            || !allowed(tx, ev.log, ev.person, ev.ts, payload)?)
    {
        return Ok(Outcome::Ignored);
    }
    if early {
        return Ok(Outcome::TooBig);
    }
    // Una respuesta solo depende de si su raíz se ve. Si la raíz no tiene
    // nada, o está y es un mensaje suelto, da igual lo demás que tenga.
    let root_ok = match root {
        None | Some((_, false)) => true,
        Some((key, true)) => plain_root(tx, ev.log, key)?,
    };
    if root_ok && (first || last) {
        return apply_content(tx, ev.log, ev.person, ev.id, payload, is_server, ev.ts, ev.shown, (ev.author, ev.seq));
    }
    // La raíz la añade `rederive`, sin el resto de su conversación.
    let keys: BTreeSet<Key> = targets.iter().filter(|t| !t.child).map(|t| t.key.clone()).collect();
    Ok(rederive(tx, ev.log, keys, Some(ev.n))?.unwrap_or(Outcome::Ignored))
}

/// Vuelve a pasar por `touch` un evento ya guardado. Es para lo reservado
/// cuya clave acaba de llegar (`add_secret`): así queda apuntado qué
/// cambia, cuenta con su hora firmada y se rehace como lo demás. `None` si
/// el evento no está o no se puede leer.
#[allow(dead_code)]
pub(super) fn retouch(tx: &Transaction, id: &Id32, is_server: bool, now: u64) -> Result<Option<Outcome>> {
    let row: Option<(i64, Vec<u8>, Option<i64>)> = tx
        .prepare_cached(
            "SELECT e.n, e.body, a.llegada FROM events e LEFT JOIN arrivals a ON a.n = e.n WHERE e.id = ?1",
        )?
        .query_row(params![id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .optional()?;
    let Some((n, body, llegada)) = row else {
        return Ok(None);
    };
    let Some(b) = decode_body(&body) else {
        return Ok(None);
    };
    let payload = match &b.payload {
        Payload::Sealed { epoch, data } => match epoch_key(tx, &b.log, epoch)? {
            Some(key) => open_payload(&key, &b.log, &b.author, b.seq, data),
            None => None,
        },
        p if p.is_content() => Some(p.clone()),
        _ => None,
    };
    let Some(payload) = payload.filter(|p| *p != Payload::Unknown) else {
        return Ok(None);
    };
    let person = person_of(tx, &b.author)?;
    let ev = Stored {
        n,
        id,
        log: &b.log,
        author: &b.author,
        person: &person,
        seq: b.seq,
        ts: b.ts,
        shown: b.ts.min(llegada.map_or(now, |l| l as u64)),
        now,
    };
    Ok(Some(touch(tx, &ev, &payload, is_server)?))
}

/// Las tablas de un mensaje, tarea, artículo o evento del calendario, y la
/// columna con su identificador.
const ITEM_ROWS: [(&str, &str); 10] = [
    ("messages", "id"),
    ("reactions", "message"),
    ("links", "message"),
    ("poll_votes", "message"),
    ("mentions", "message"),
    ("tasks", "id"),
    ("task_marks", "task"),
    ("wiki", "id"),
    ("wiki_votes", "article"),
    ("calendar", "id"),
];

/// Las filas que dan una cosa: `(tabla, condición, valores)`.
fn rows_of(key: &[u8]) -> Vec<(&'static str, String, Vec<Vec<u8>>)> {
    match key.split_first() {
        Some((&ITEM, id)) => ITEM_ROWS
            .into_iter()
            .map(|(table, column)| (table, format!("{column} = ?2"), vec![id.to_vec()]))
            .collect(),
        Some((&BOARD, rest)) if rest.len() == 32 => {
            vec![("board", "channel = ?2 AND id = ?3".into(), vec![rest[..16].to_vec(), rest[16..].to_vec()])]
        }
        Some((&HANDLE, person)) => vec![("handles", "member = ?2".into(), vec![person.to_vec()])],
        Some((&ARTIFACT, rest)) if rest.len() > 16 => {
            vec![(
                "artifacts",
                "channel = ?2 AND kind = CAST(?3 AS TEXT)".into(),
                vec![rest[..16].to_vec(), rest[16..].to_vec()],
            )]
        }
        _ => Vec::new(),
    }
}

/// Cómo está una cosa ahora, para saber si rehacerla la cambió.
fn snapshot(tx: &Transaction, log: &Id32, key: &[u8]) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for (table, cond, values) in rows_of(key) {
        // El número de una reacción cambia al rehacerla, sin que cambie nada.
        let what = if table == "reactions" { "author, emoji" } else { "*" };
        let mut q = tx.prepare_cached(&format!("SELECT {what} FROM {table} WHERE log = ?1 AND {cond}"))?;
        let width = q.column_count();
        let mut params: Vec<&dyn rusqlite::ToSql> = vec![log];
        params.extend(values.iter().map(|v| v as &dyn rusqlite::ToSql));
        let mut rows = q.query(params.as_slice())?;
        while let Some(r) = rows.next()? {
            let cells: Vec<rusqlite::types::Value> =
                (0..width).map(|i| r.get(i)).collect::<rusqlite::Result<_>>()?;
            out.push(format!("{table}{cells:?}"));
        }
    }
    out.sort();
    Ok(out)
}

/// Quita lo que había de una cosa, para rehacerla.
fn clear(tx: &Transaction, log: &Id32, key: &[u8]) -> Result<()> {
    for (table, cond, values) in rows_of(key) {
        let mut params: Vec<&dyn rusqlite::ToSql> = vec![log];
        params.extend(values.iter().map(|v| v as &dyn rusqlite::ToSql));
        tx.prepare_cached(&format!("DELETE FROM {table} WHERE log = ?1 AND {cond}"))?
            .execute(params.as_slice())?;
    }
    Ok(())
}

// ── Consultas por tandas ────────────────────────────────────────────────

/// La consulta con `{in}` cambiado por `?2, ?3, …`, tantos como `CHUNK`.
fn chunk_sql(sql: &str) -> String {
    let marks: Vec<String> = (2..CHUNK + 2).map(|i| format!("?{i}")).collect();
    sql.replace("{in}", &marks.join(", "))
}

/// Los valores de una tanda, detrás del servidor (`?1`). La última se
/// rellena repitiendo su último valor, para que la consulta sea siempre la
/// misma y se prepare una sola vez.
fn chunk_params<'a, V: ToSql>(log: &'a Id32, chunk: &'a [V]) -> Vec<&'a dyn ToSql> {
    let mut params: Vec<&'a dyn ToSql> = Vec::with_capacity(CHUNK + 1);
    params.push(log);
    for i in 0..CHUNK {
        params.push(&chunk[i.min(chunk.len() - 1)]);
    }
    params
}

/// Hace una consulta por tandas de valores y pasa cada fila a `each`.
fn by_chunks<V: ToSql>(
    db: &Connection,
    sql: &str,
    log: &Id32,
    values: &[V],
    mut each: impl FnMut(&rusqlite::Row) -> Result<()>,
) -> Result<()> {
    if values.is_empty() {
        return Ok(());
    }
    let mut q = db.prepare_cached(&chunk_sql(sql))?;
    for chunk in values.chunks(CHUNK) {
        let params = chunk_params(log, chunk);
        let mut rows = q.query(params.as_slice())?;
        while let Some(r) = rows.next()? {
            each(r)?;
        }
    }
    Ok(())
}

/// Ejecuta un cambio por tandas de valores.
fn exec_chunks<V: ToSql>(db: &Connection, sql: &str, log: &Id32, values: &[V]) -> Result<()> {
    if values.is_empty() {
        return Ok(());
    }
    let mut q = db.prepare_cached(&chunk_sql(sql))?;
    for chunk in values.chunks(CHUNK) {
        let params = chunk_params(log, chunk);
        q.execute(params.as_slice())?;
    }
    Ok(())
}

/// Quita lo que había de esas cosas, para rehacerlas: los mensajes, tareas
/// y demás, de una vez por tabla.
fn clear_all(tx: &Transaction, log: &Id32, keys: &[&Key]) -> Result<()> {
    let items: Vec<&[u8]> = keys
        .iter()
        .filter_map(|k| match k.split_first() {
            Some((&ITEM, id)) => Some(id),
            _ => None,
        })
        .collect();
    for (table, column) in ITEM_ROWS {
        // `+log`: que no use un índice que empiece por el servidor, porque
        // recorrería todo lo suyo; el de la columna va directo.
        exec_chunks(tx, &format!("DELETE FROM {table} WHERE +log = ?1 AND {column} IN ({{in}})"), log, &items)?;
    }
    for key in keys.iter().filter(|k| k.first() != Some(&ITEM)) {
        clear(tx, log, key)?;
    }
    Ok(())
}

/// Solo los mensajes, tareas y demás: lo único que puede estar en una
/// conversación o tenerla.
fn item_keys(keys: &BTreeSet<Key>) -> Vec<&[u8]> {
    keys.iter().filter(|k| k.first() == Some(&ITEM)).map(|k| k.as_slice()).collect()
}

/// Las raíces de las conversaciones en que están esas cosas.
fn roots_of(db: &Connection, log: &Id32, keys: &BTreeSet<Key>) -> Result<BTreeSet<Key>> {
    let mut out = BTreeSet::new();
    by_chunks(
        db,
        "SELECT DISTINCT r.target FROM targets t JOIN targets r ON r.n = t.n AND r.child = 1
         WHERE t.log = ?1 AND t.child = 0 AND t.target IN ({in})",
        log,
        &item_keys(keys),
        |r| {
            out.insert(r.get::<_, Vec<u8>>(0)?);
            Ok(())
        },
    )?;
    Ok(out)
}

/// Esas cosas, con las raíces de sus conversaciones, y las raíces de esas
/// raíces: de todas depende si se ven.
fn with_roots(db: &Connection, log: &Id32, mut keys: BTreeSet<Key>) -> Result<BTreeSet<Key>> {
    let mut look = keys.clone();
    while !look.is_empty() {
        look = roots_of(db, log, &look)?.into_iter().filter(|k| !keys.contains(k)).collect();
        keys.extend(look.iter().cloned());
    }
    Ok(keys)
}

/// De esas cosas, las que tienen una conversación colgada.
fn with_children(db: &Connection, log: &Id32, keys: &BTreeSet<Key>) -> Result<Vec<Key>> {
    let mut out = Vec::new();
    by_chunks(
        db,
        "SELECT DISTINCT target FROM targets WHERE log = ?1 AND child = 1 AND target IN ({in})",
        log,
        &item_keys(keys),
        |r| {
            out.push(r.get::<_, Vec<u8>>(0)?);
            Ok(())
        },
    )?;
    Ok(out)
}

/// Las respuestas de las conversaciones que cuelgan de esas cosas.
fn children_of(db: &Connection, log: &Id32, keys: &[Key]) -> Result<BTreeSet<Key>> {
    let mut out = BTreeSet::new();
    let keys: Vec<&[u8]> = keys.iter().map(|k| k.as_slice()).collect();
    by_chunks(
        db,
        "SELECT DISTINCT k.target FROM targets t JOIN targets k ON k.n = t.n AND k.child = 0
         WHERE t.log = ?1 AND t.child = 1 AND t.target IN ({in})",
        log,
        &keys,
        |r| {
            out.insert(r.get::<_, Vec<u8>>(0)?);
            Ok(())
        },
    )?;
    Ok(out)
}

/// De lo que depende una conversación colgada de una cosa: si la cosa se
/// ve (mensaje, tarea o artículo) y si es ella misma una respuesta.
fn status(db: &Connection, log: &Id32, key: &[u8]) -> Result<(Option<bool>, bool, bool)> {
    let Some((&ITEM, id)) = key.split_first() else {
        return Ok((None, false, false));
    };
    Ok(db
        .prepare_cached(
            "SELECT (SELECT thread IS NOT NULL FROM messages WHERE id = ?1 AND log = ?2),
                    EXISTS(SELECT 1 FROM tasks WHERE id = ?1 AND log = ?2),
                    EXISTS(SELECT 1 FROM wiki WHERE id = ?1 AND log = ?2)",
        )?
        .query_row(params![id, log], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?)
}

/// Lo que se repite al rehacer: las claves de cada época y la persona de
/// cada autor.
#[derive(Default)]
struct Cache {
    epochs: HashMap<EpochId, Option<crypto::Key>>,
    people: HashMap<AuthorId, Id32>,
}

/// Rehace muchas cosas de una vez, como cuando cambia lo que cuenta.
pub(super) fn rederive_many(tx: &Transaction, log: &Id32, keys: &[Key]) -> Result<()> {
    rederive(tx, log, keys.iter().cloned().collect(), None)?;
    Ok(())
}

/// Rehace esas cosas con todo lo suyo que cuenta. Devuelve qué pasó con el
/// evento `focus`, si estaba entre ellos.
///
/// Una respuesta depende de su raíz (si la quitan, se va con ella), así que
/// con una respuesta se rehace también su raíz, pero no el resto de la
/// conversación. La conversación entera solo se rehace si su raíz pasa a
/// verse o deja de verse.
pub(super) fn rederive(
    tx: &Transaction,
    log: &Id32,
    keys: BTreeSet<Key>,
    focus: Option<i64>,
) -> Result<Option<Outcome>> {
    let Some(info) = log_info(tx, log)? else {
        return Ok(None);
    };
    ensure_tails(tx)?;
    let keys = with_roots(tx, log, keys)?;
    let watched: Vec<Key> = match focus {
        Some(_) => keys.iter().cloned().collect(),
        None => Vec::new(),
    };
    let before = watched.iter().map(|k| snapshot(tx, log, k)).collect::<Result<Vec<_>>>()?;
    let mut cache = Cache::default();
    let mut done = keys.clone();
    let mut batch = keys;
    let mut out = None;
    loop {
        let parents = with_children(tx, log, &batch)?;
        let seen = parents.iter().map(|k| status(tx, log, k)).collect::<Result<Vec<_>>>()?;
        let got = pass(tx, log, &info, &batch, focus, &mut cache)?;
        out = out.or(got);
        let mut changed = Vec::new();
        for (k, s) in parents.into_iter().zip(seen) {
            if status(tx, log, &k)? != s {
                changed.push(k);
            }
        }
        // Lo que cuelga de lo que cambió y aún no se ha rehecho, con sus
        // raíces. Como `done` solo crece, esto acaba.
        let next: BTreeSet<Key> =
            children_of(tx, log, &changed)?.into_iter().filter(|k| !done.contains(k)).collect();
        if next.is_empty() {
            break;
        }
        done.extend(next.iter().cloned());
        batch = with_roots(tx, log, next)?;
    }
    // Lo que llega y no cambia nada no tiene efecto.
    if matches!(out, Some(Outcome::Applied)) {
        let after = watched.iter().map(|k| snapshot(tx, log, k)).collect::<Result<Vec<_>>>()?;
        if after == before {
            out = Some(Outcome::Ignored);
        }
    }
    Ok(out)
}

/// Una pasada: vacía esas cosas, carga de una vez todos sus eventos, los
/// ordena y los vuelve a aplicar. Apunta además lo último de cada cosa.
fn pass(
    tx: &Transaction,
    log: &Id32,
    info: &LogInfo,
    keys: &BTreeSet<Key>,
    focus: Option<i64>,
    cache: &mut Cache,
) -> Result<Option<Outcome>> {
    let list: Vec<&Key> = keys.iter().collect();
    clear_all(tx, log, &list)?;
    let wanted: Vec<&[u8]> = list.iter().map(|k| k.as_slice()).collect();
    let index: HashMap<&[u8], usize> = wanted.iter().enumerate().map(|(i, k)| (*k, i)).collect();
    // Qué cosas toca cada evento. Lo que cuelga de una raíz (`child`) no se
    // carga con ella: se rehace con su propia cosa.
    let mut of: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
    by_chunks(
        tx,
        "SELECT n, target FROM targets WHERE log = ?1 AND child = 0 AND target IN ({in})",
        log,
        &wanted,
        |r| {
            let n: i64 = r.get(0)?;
            let target: Vec<u8> = r.get(1)?;
            if let Some(&i) = index.get(target.as_slice()) {
                of.entry(n).or_default().push(i);
            }
            Ok(())
        },
    )?;
    let ns: Vec<i64> = of.keys().copied().collect();
    let mut events: BTreeMap<i64, (Id32, Vec<u8>, Option<i64>)> = BTreeMap::new();
    by_chunks(
        tx,
        // `+log`: por el número, no por el índice del servidor.
        "SELECT e.n, e.id, e.body, a.llegada FROM events e LEFT JOIN arrivals a ON a.n = e.n
         WHERE +e.log = ?1 AND e.n IN ({in})",
        log,
        &ns,
        |r| {
            events.insert(r.get(0)?, (r.get(1)?, r.get(2)?, r.get(3)?));
            Ok(())
        },
    )?;
    struct Row {
        n: i64,
        id: Id32,
        author: AuthorId,
        person: Id32,
        seq: u64,
        ts: u64,
        shown: u64,
        payload: Payload,
        ord: Vec<u8>,
    }
    let mut tails: Vec<Option<Vec<u8>>> = vec![None; list.len()];
    let mut rows = Vec::new();
    for (n, (id, body, llegada)) in events {
        let Some(b) = decode_body(&body) else { continue };
        let payload = match &b.payload {
            Payload::Sealed { epoch, data } => {
                let key = match cache.epochs.get(epoch) {
                    Some(k) => *k,
                    None => {
                        let k = epoch_key(tx, log, epoch)?;
                        cache.epochs.insert(*epoch, k);
                        k
                    }
                };
                key.and_then(|key| open_payload(&key, &b.log, &b.author, b.seq, data))
            }
            p if p.is_content() => Some(p.clone()),
            _ => None,
        };
        let Some(payload) = payload.filter(|p| *p != Payload::Unknown) else { continue };
        // Lo que espera a su hora entra cuando llegue: lo aplica quien la
        // vea pasar.
        let early = llegada.is_some_and(|l| b.ts > (l as u64).saturating_add(WAIT_AHEAD_MS));
        if early
            && Some(n) != focus
            && tx.prepare_cached("SELECT 1 FROM pending WHERE n = ?1")?.exists(params![n])?
        {
            continue;
        }
        let ord = order_key(&payload, b.ts, &b.author, b.seq);
        // Lo último de cada cosa cuenta también lo que ahora no cuenta.
        for &i in &of[&n] {
            if tails[i].as_ref().is_none_or(|t| *t < ord) {
                tails[i] = Some(ord.clone());
            }
        }
        let person = match cache.people.get(&b.author) {
            Some(p) => *p,
            None => {
                let p = person_of(tx, &b.author)?;
                cache.people.insert(b.author, p);
                p
            }
        };
        if info.is_server
            && (!counts(tx, log, &person, &b.author, b.seq)? || !allowed(tx, log, &person, b.ts, &payload)?)
        {
            continue;
        }
        let shown = llegada.map_or(b.ts, |l| b.ts.min(l as u64));
        rows.push(Row { n, id, author: b.author, person, seq: b.seq, ts: b.ts, shown, payload, ord });
    }
    // En el orden de `order_key`; lo que empata (un autor que firmó dos
    // veces el mismo número) va por orden de llegada.
    rows.sort_by(|a, b| a.ord.cmp(&b.ord));
    let mut out = None;
    for r in rows {
        let outcome =
            apply_content(tx, log, &r.person, &r.id, &r.payload, info.is_server, r.ts, r.shown, (&r.author, r.seq))?;
        if Some(r.n) == focus {
            out = Some(outcome);
        }
    }
    let mut total: HashMap<Vec<u8>, i64> = HashMap::new();
    by_chunks(
        tx,
        "SELECT target, COUNT(*) FROM targets WHERE log = ?1 AND target IN ({in}) GROUP BY target",
        log,
        &wanted,
        |r| {
            total.insert(r.get(0)?, r.get(1)?);
            Ok(())
        },
    )?;
    // Sin nada aplicado, lo último es nada: cualquier cambio va detrás.
    for (key, tail) in wanted.iter().zip(&tails) {
        let tail: &[u8] = tail.as_deref().unwrap_or(&[]);
        set_tail(tx, log, key, tail, total.get(*key).copied().unwrap_or(0))?;
    }
    Ok(out)
}

/// Las cosas que cambian los eventos de ese autor con número en `(from, to]`.
pub(super) fn keys_of_range(db: &Connection, log: &Id32, author: &AuthorId, from: u64, to: u64) -> Result<Vec<Key>> {
    let mut q = db.prepare_cached(
        "SELECT t.target FROM targets t JOIN events e ON e.n = t.n
         WHERE e.log = ?1 AND e.author = ?2 AND e.seq > ?3 AND e.seq <= ?4",
    )?;
    let rows = q.query_map(
        params![log, author.0, from.min(i64::MAX as u64) as i64, to.min(i64::MAX as u64) as i64],
        |r| r.get(0),
    )?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Las cosas que cambian los eventos de esa persona, de cualquier equipo,
/// de ese tipo si se dice.
pub(super) fn keys_of_person(db: &Connection, log: &Id32, person: &Id32, kind: Option<i64>) -> Result<Vec<Key>> {
    let mut q = db.prepare_cached(
        // Sus autores: los apuntados como suyos y, si no está apuntado como
        // autor de otro, él mismo. Así se usa el índice de los eventos por
        // autor en vez de leerlos todos.
        "SELECT t.target FROM events e JOIN targets t ON t.n = e.n
         WHERE e.log = ?1
           AND e.author IN (
               SELECT author FROM authors WHERE person = ?2
               UNION SELECT ?2 WHERE NOT EXISTS(SELECT 1 FROM authors WHERE author = ?2))
           AND (?3 IS NULL OR t.kind = ?3)",
    )?;
    let rows = q.query_map(params![log, person, kind], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Todo lo de un servidor.
pub(super) fn keys_of_log(db: &Connection, log: &Id32) -> Result<Vec<Key>> {
    let mut q = db.prepare_cached("SELECT DISTINCT target FROM targets WHERE log = ?1")?;
    let rows = q.query_map(params![log], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Lo que se creó en ese canal.
pub(super) fn keys_of_channel(db: &Connection, log: &Id32, channel: &ChannelId) -> Result<Vec<Key>> {
    let mut q = db.prepare_cached("SELECT DISTINCT target FROM targets WHERE log = ?1 AND channel = ?2")?;
    let rows = q.query_map(params![log, channel], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Lo que lleva archivo en ese registro.
pub(super) fn keys_of_kind(db: &Connection, log: &Id32, kind: i64) -> Result<Vec<Key>> {
    let mut q = db.prepare_cached("SELECT DISTINCT target FROM targets WHERE log = ?1 AND kind = ?2")?;
    let rows = q.query_map(params![log, kind], |r| r.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub(super) fn message_key(id: &Id32) -> Key {
    item(id)
}

/// Cuántos eventos se recorren en cada tanda al preparar una base anterior.
const FILL_BATCH: i64 = 2_000;
/// Cuántas cosas se rehacen en cada tanda al pasar una base anterior a la
/// regla nueva.
#[cfg(test)]
const REDO_BATCH: usize = 500;
/// Lo mismo con la app abierta: tandas cortas, para que responda entre una y
/// otra.
pub(super) const REDO_LIVE: usize = 100;

/// Apunta en `targets` qué cambia un evento ya guardado, si se puede leer.
pub(super) fn index_event(tx: &Transaction, n: i64, id: &Id32, log: &Id32, body: &[u8]) -> Result<()> {
    let Some(b) = decode_body(body) else { return Ok(()) };
    if is_order(&b.payload) {
        tx.prepare_cached("INSERT OR IGNORE INTO orders_found(n, log) VALUES(?1, ?2)")?
            .execute(params![n, log])?;
    }
    let payload = match &b.payload {
        Payload::Sealed { epoch, data } => match epoch_key(tx, log, epoch)? {
            Some(key) => open_payload(&key, &b.log, &b.author, b.seq, data),
            None => None,
        },
        p if p.is_content() => Some(p.clone()),
        _ => None,
    };
    let Some(payload) = payload else { return Ok(()) };
    let person = person_of(tx, &b.author)?;
    for t in targets_of(&payload, id, &person) {
        tx.prepare_cached(
            "INSERT OR IGNORE INTO targets(n, log, target, child, channel, kind)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
        )?
        .execute(params![n, log, t.key, t.child, t.channel, t.kind])?;
    }
    Ok(())
}

/// Marca de que `orders_found` tiene las órdenes de todo lo recorrido.
pub(super) const ORDERS_FOUND: &str = "orders_found";
const TARGETS_FILLED: &str = "targets_filled";
const TARGETS_CURSOR: &str = "targets_cursor";

/// Por qué evento va `fill_targets`, o `None` si ya acabó.
pub(super) fn index_from(db: &Connection) -> Result<Option<i64>> {
    let done: bool = db
        .query_row("SELECT value = X'31' FROM meta WHERE key = ?1", params![TARGETS_FILLED], |r| r.get(0))
        .optional()?
        .unwrap_or(false);
    if done {
        return Ok(None);
    }
    let from: Option<i64> = db
        .query_row("SELECT value FROM meta WHERE key = ?1", params![TARGETS_CURSOR], |r| r.get(0))
        .optional()?;
    Ok(Some(from.unwrap_or(0)))
}

/// Apunta que ya se ha recorrido hasta `n`. Va en la transacción de la tanda.
pub(super) fn set_index_from(tx: &Transaction, n: i64) -> Result<()> {
    // Quien empieza desde el principio apunta todas las órdenes; una base de
    // pruebas que se quedó a medias antes de `orders_found`, no.
    tx.execute(
        "INSERT OR IGNORE INTO meta(key, value)
         SELECT ?1, X'31' WHERE NOT EXISTS(SELECT 1 FROM meta WHERE key = ?2)",
        params![ORDERS_FOUND, TARGETS_CURSOR],
    )?;
    tx.execute("INSERT OR REPLACE INTO meta(key, value) VALUES(?1, ?2)", params![TARGETS_CURSOR, n])?;
    Ok(())
}

/// Llena `targets` con los eventos de una base anterior a este paso. Lo que
/// no se puede leer aún se apunta al leerlo.
///
/// Va por tandas, cada una en su transacción, sin cargar todos los cuerpos
/// en memoria. Tras cada tanda se apunta en `meta` por dónde va: si se corta
/// (se cierra la pestaña, falla algo), al volver a abrir sigue desde ahí.
/// Al acabar, a lo que no tenía hora de llegada (todo lo que no es un
/// mensaje) se le pone la de ahora, y cada registro queda apuntado para
/// rehacer su contenido con la regla nueva (`redo_old`), que se hace después
/// de recalcular las órdenes.
pub(super) fn fill_targets(db: &Connection, now: u64) -> Result<()> {
    let start = now_ms();
    while let Some(from) = index_from(db)? {
        let tx = db.unchecked_transaction()?;
        let mut last = None;
        {
            // Por número de evento: cada tanda empieza donde acabó la otra,
            // sin volver a mirar lo ya hecho.
            let mut q = tx.prepare("SELECT n, id, log, body FROM events WHERE n > ?1 ORDER BY n LIMIT ?2")?;
            let mut rows = q.query(params![from, FILL_BATCH])?;
            while let Some(r) = rows.next()? {
                let (n, id, log, body): (i64, Id32, Id32, Vec<u8>) = (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?);
                last = Some(n);
                index_event(&tx, n, &id, &log, &body)?;
            }
        }
        if let Some(last) = last {
            set_index_from(&tx, last)?;
            tx.commit()?;
            continue;
        }
        // Ya no queda nada. La versión anterior solo guardaba la hora de
        // llegada de los mensajes; a lo demás se le pone la de actualizar,
        // para que al rehacerlo no se enseñe una hora firmada por delante.
        tx.execute("UPDATE arrivals SET llegada = ?1 WHERE llegada IS NULL", params![now.min(i64::MAX as u64) as i64])?;
        tx.execute(
            "INSERT OR REPLACE INTO meta(key, value)
             SELECT 'content_redo:' || lower(hex(log)), log FROM (SELECT DISTINCT log FROM targets)",
            [],
        )?;
        tx.execute("DELETE FROM meta WHERE key = ?1", params![TARGETS_CURSOR])?;
        tx.execute("INSERT OR REPLACE INTO meta(key, value) VALUES(?1, X'31')", params![TARGETS_FILLED])?;
        tx.commit()?;
        tracing::info!("contenido de antes apuntado en {} ms", now_ms().saturating_sub(start));
        break;
    }
    Ok(())
}

/// Las cosas que conviene rehacer en la misma tanda: los elementos de un
/// mismo tablero, porque un solo cambio puede tocar varios.
fn group(key: &[u8]) -> &[u8] {
    match key.first() {
        Some(&BOARD) => &key[..key.len().min(17)],
        _ => key,
    }
}

/// Rehace con la regla nueva el contenido de los registros que venían de
/// una versión anterior: allí dos cambios sobre lo mismo se resolvían por
/// orden de llegada, y cada equipo pudo quedarse con un resultado distinto.
/// Así queda igual que en un equipo nuevo que recibe los mismos eventos.
/// Si un registro falla se apunta y se sigue; se reintenta al volver a abrir.
#[cfg(test)]
pub(super) fn redo_old(db: &Connection) -> Result<()> {
    let mut skip = HashSet::new();
    while redo_step(db, &mut skip, REDO_BATCH)? {}
    Ok(())
}

/// Una tanda de `redo_old`, de unas `batch` cosas y en su transacción.
/// Devuelve si queda más. Se hace con la app abierta: hasta entonces se ve lo
/// que dejó la versión anterior. Por dónde va queda apuntado, así que si se
/// corta sigue desde ahí; y rehacer dos veces lo mismo da lo mismo.
pub(super) fn redo_step(db: &Connection, skip: &mut HashSet<Id32>, batch: usize) -> Result<bool> {
    // Sin las órdenes preparadas no se sabe qué cuenta.
    let ready = db
        .prepare_cached("SELECT 1 FROM meta WHERE key = 'orders_filled' AND value = X'31'")?
        .exists([])?;
    if !ready {
        return Ok(false);
    }
    let logs: Vec<Id32> = {
        let mut q = db.prepare_cached("SELECT value FROM meta WHERE key LIKE 'content_redo:%' ORDER BY key")?;
        q.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?
    };
    let Some(log) = logs.into_iter().find(|log| !skip.contains(log)) else {
        return Ok(false);
    };
    // Si un registro falla se apunta y se sigue con los demás.
    if let Err(e) = redo_some(db, &log, batch) {
        warn!("no se pudo rehacer el contenido de {}: {e}", hex(&log));
        skip.insert(log);
    }
    Ok(true)
}

/// Rehace las siguientes cosas de un registro y apunta por dónde va. Al
/// acabar, quita sus marcas.
fn redo_some(db: &Connection, log: &Id32, batch: usize) -> Result<()> {
    let cursor = format!("content_redo_at:{}", hex(log));
    let tx = db.unchecked_transaction()?;
    let from: Vec<u8> = tx
        .prepare_cached("SELECT value FROM meta WHERE key = ?1")?
        .query_row(params![cursor], |r| r.get(0))
        .optional()?
        .unwrap_or_default();
    let mut chunk: BTreeSet<Key> = BTreeSet::new();
    let mut more = false;
    {
        let mut q =
            tx.prepare_cached("SELECT DISTINCT target FROM targets WHERE log = ?1 AND target > ?2 ORDER BY target")?;
        let mut rows = q.query(params![log, from])?;
        while let Some(r) = rows.next()? {
            let key: Key = r.get(0)?;
            // Los elementos de un tablero, juntos.
            if chunk.len() >= batch && chunk.last().map(|k| group(k)) != Some(group(&key)) {
                more = true;
                break;
            }
            chunk.insert(key);
        }
    }
    let last = chunk.last().cloned();
    if !chunk.is_empty() {
        rederive(&tx, log, chunk, None)?;
    }
    match last.filter(|_| more) {
        Some(last) => {
            tx.execute("INSERT OR REPLACE INTO meta(key, value) VALUES(?1, ?2)", params![cursor, last])?;
        }
        None => {
            tx.execute("DELETE FROM meta WHERE key LIKE 'content_redo:%' AND value = ?1", params![log])?;
            tx.execute("DELETE FROM meta WHERE key = ?1", params![cursor])?;
        }
    }
    tx.commit()?;
    Ok(())
}
