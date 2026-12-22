//! Al actualizar desde la versión publicada, el contenido se rehace con la
//! regla nueva y queda igual que en un equipo nuevo; la preparación va por
//! tandas y se puede retomar si se corta.

use super::*;

/// Ana es la dueña; Beto y Carla, miembros.
fn tres() -> ([Peer; 3], Id32) {
    let mut peers = [peer(), peer(), peer()];
    let others = [peers[1].id, peers[2].id];
    let log = srv(&mut peers, &others);
    (peers, log)
}

/// `i` escribe o manda algo; nadie más se entera todavía.
fn act(peers: &mut [Peer], i: usize, log: Id32, payload: Payload, ts: u64) -> Event {
    let p = &mut peers[i];
    p.store.mark_caught_up(&log).unwrap();
    p.store.append(&p.sk, &p.pq, log, payload, ts).unwrap().0
}

/// `to` recibe esos eventos en ese orden; lo que no podía entrar se le
/// vuelve a dar.
fn deal(to: &mut Peer, events: &[Event], now: u64) {
    let mut queue: Vec<Event> = events.iter().map(|e| Event::verify(e.raw.clone()).unwrap()).collect();
    loop {
        let before = queue.len();
        queue.retain(|ev| matches!(to.store.ingest(ev, &to.id, now).unwrap(), Ingest::NotReady));
        if queue.len() == before {
            break;
        }
    }
}

/// Las claves de todos, para que un equipo nuevo pueda leerlo todo.
fn keys(peers: &[Peer], log: &Id32) -> Vec<Key> {
    let mut out = Vec::new();
    for p in peers {
        let mut q = p.store.db.prepare("SELECT key FROM epochs WHERE log = ?1").unwrap();
        out.extend(q.query_map(params![log], |r| r.get::<_, Key>(0)).unwrap().map(|k| k.unwrap()));
    }
    out
}

/// Lo de Ana hasta ahora: el servidor y sus órdenes.
fn base(peers: &[Peer], log: &Id32) -> Vec<Event> {
    peers[0].store.events_after(log, &[]).unwrap().into_iter().map(|raw| Event::verify(raw).unwrap()).collect()
}

/// Un equipo nuevo que recibe primero `base` y luego `rest` en ese orden.
fn observer(peers: &[Peer], log: &Id32, base: &[Event], rest: &[Event], now: u64) -> Peer {
    let mut p = peer();
    p.store.add_pending_join(log, &[0; 16], &peers[0].id, true, &[]).unwrap();
    for key in keys(peers, log) {
        p.store.add_epoch(log, &key, now).unwrap();
    }
    deal(&mut p, base, now);
    deal(&mut p, rest, now);
    p.store.apply_pending(log, now).unwrap();
    p
}

fn texts(p: &Peer, log: &Id32) -> Vec<String> {
    let mut out: Vec<String> =
        p.store.messages(log, &[1; 16], &p.id, None, 100).unwrap().into_iter().map(|m| m.text).collect();
    out.sort();
    out
}

fn count(p: &Peer, sql: &str) -> i64 {
    p.store.db.query_row(sql, [], |r| r.get(0)).unwrap()
}

fn say(text: &str) -> Payload {
    Payload::Message { channel: [1; 16], text: text.into() }
}

/// Deja la base de `p` como la de la versión publicada: sin lo que añade
/// este paso (destinos, órdenes, lo que conocía cada orden, sus marcas),
/// sin hora de llegada en lo que no es un mensaje y con el texto que dejó
/// allí la regla vieja.
fn como_antes(p: &Peer, viejo: &str) {
    p.store
        .db
        .execute_batch(
            "DELETE FROM targets; DELETE FROM orders; DELETE FROM known;
             DELETE FROM meta WHERE key IN ('targets_filled', 'orders_filled', 'targets_cursor')
                 OR key LIKE 'orders:%' OR key LIKE 'orders_filled:%' OR key LIKE 'content_redo:%';
             UPDATE arrivals SET llegada = NULL
                 WHERE n IN (SELECT n FROM events WHERE id NOT IN (SELECT id FROM messages));",
        )
        .unwrap();
    p.store.db.execute("UPDATE messages SET text = ?1", params![viejo]).unwrap();
}

/// Beto escribe y edita dos veces su mensaje. A Carla las ediciones le
/// llegaron al revés y, con la versión publicada (gana lo último que llega),
/// se quedó con la primera. Con la regla nueva gana la de hora mayor: la
/// segunda. Al actualizar, Carla tiene que ver lo mismo que un equipo nuevo.
#[test]
fn al_actualizar_el_contenido_queda_como_en_un_equipo_nuevo() {
    let (mut peers, log) = tres();
    let m = act(&mut peers, 1, log, say("hola"), 100);
    let e1 = act(&mut peers, 1, log, Payload::Edit { target: m.id, text: "primera".into() }, 101);
    let e2 = act(&mut peers, 1, log, Payload::Edit { target: m.id, text: "segunda".into() }, 102);
    for k in &keys(&peers, &log) {
        peers[2].store.add_epoch(&log, k, 100).unwrap();
    }
    deal(&mut peers[2], &[m.clone(), e2.clone(), e1.clone()], 103);

    // La base que dejó la versión publicada en el equipo de Carla.
    como_antes(&peers[2], "primera");
    assert_eq!(texts(&peers[2], &log), ["primera"]);
    assert!(count(&peers[2], "SELECT COUNT(*) FROM arrivals WHERE llegada IS NULL") > 0);

    // Un equipo nuevo con los mismos eventos aplica la regla nueva.
    let nuevo = observer(&peers, &log, &base(&peers, &log), &[m.clone(), e1.clone(), e2.clone()], 1_000);
    assert_eq!(texts(&nuevo, &log), ["segunda"]);

    // Carla actualiza.
    let me = peers[2].id;
    peers[2].store.retry_unknown(&me, 1_000).unwrap();
    content::redo_old(&peers[2].store.db).unwrap();
    assert_eq!(texts(&peers[2], &log), texts(&nuevo, &log));
    // Lo que no era un mensaje tiene ya la hora de actualizar.
    assert_eq!(count(&peers[2], "SELECT COUNT(*) FROM arrivals WHERE llegada IS NULL"), 0);
    let llegada: i64 = peers[2]
        .store
        .db
        .query_row("SELECT llegada FROM arrivals JOIN events USING(n) WHERE id = ?1", params![e1.id], |r| r.get(0))
        .unwrap();
    assert_eq!(llegada, 1_000);
    // Los destinos son los mismos que en el equipo nuevo, y no queda nada
    // por hacer.
    assert_eq!(
        count(&peers[2], "SELECT COUNT(*) FROM targets"),
        count(&nuevo, "SELECT COUNT(*) FROM targets")
    );
    assert_eq!(count(&peers[2], "SELECT COUNT(*) FROM meta WHERE key = 'targets_filled' AND value = X'31'"), 1);
    assert_eq!(
        count(&peers[2], "SELECT COUNT(*) FROM meta WHERE key = 'targets_cursor' OR key LIKE 'content_redo:%'"),
        0
    );

    // Volver a abrir no cambia nada.
    peers[2].store.retry_unknown(&me, 2_000).unwrap();
    content::redo_old(&peers[2].store.db).unwrap();
    assert_eq!(texts(&peers[2], &log), ["segunda"]);
}

/// Si la preparación se corta a medias, al volver a abrir sigue desde donde
/// iba y el resultado es el mismo que de una vez.
#[test]
fn la_preparacion_cortada_se_retoma() {
    let (mut peers, log) = tres();
    let m = act(&mut peers, 1, log, say("hola"), 100);
    let e1 = act(&mut peers, 1, log, Payload::Edit { target: m.id, text: "primera".into() }, 101);
    let e2 = act(&mut peers, 1, log, Payload::Edit { target: m.id, text: "segunda".into() }, 102);
    for k in &keys(&peers, &log) {
        peers[2].store.add_epoch(&log, k, 100).unwrap();
    }
    deal(&mut peers[2], &[m.clone(), e2.clone(), e1.clone()], 103);
    como_antes(&peers[2], "primera");
    let me = peers[2].id;
    peers[2].store.retry_unknown(&me, 1_000).unwrap();
    content::redo_old(&peers[2].store.db).unwrap();
    let total = count(&peers[2], "SELECT COUNT(*) FROM targets");
    assert!(total >= 3);

    // Se cortó justo después de apuntar el mensaje: lo de después aún no
    // tiene destino, falta rehacer y la marca dice por dónde iba.
    let mid: i64 = peers[2]
        .store
        .db
        .query_row("SELECT n FROM events WHERE id = ?1", params![m.id], |r| r.get(0))
        .unwrap();
    let db = &peers[2].store.db;
    db.execute("DELETE FROM targets WHERE n > ?1", params![mid]).unwrap();
    db.execute("DELETE FROM meta WHERE key = 'targets_filled'", []).unwrap();
    db.execute("INSERT INTO meta(key, value) VALUES('targets_cursor', ?1)", params![mid]).unwrap();
    db.execute("UPDATE messages SET text = 'primera'", []).unwrap();
    assert!(count(&peers[2], "SELECT COUNT(*) FROM targets") < total);

    content::fill_targets(&peers[2].store.db, 2_000).unwrap();
    content::redo_old(&peers[2].store.db).unwrap();
    assert_eq!(count(&peers[2], "SELECT COUNT(*) FROM targets"), total);
    assert_eq!(texts(&peers[2], &log), ["segunda"]);
    assert_eq!(
        count(&peers[2], "SELECT COUNT(*) FROM meta WHERE key = 'targets_cursor' OR key LIKE 'content_redo:%'"),
        0
    );
}

/// Rehecho de una en una con la app abierta, y cerrando a medias, queda igual
/// que de una vez; lo que llega entre tanda y tanda también cuenta.
#[test]
fn rehacer_a_trozos_y_cortando_da_lo_mismo() {
    let (mut peers, log) = tres();
    let mut all = Vec::new();
    let mut late = Vec::new();
    for i in 0..5u64 {
        let m = act(&mut peers, 1, log, say("hola"), 100 + i * 10);
        let e1 = act(&mut peers, 1, log, Payload::Edit { target: m.id, text: format!("primera {i}") }, 101 + i * 10);
        let e2 = act(&mut peers, 1, log, Payload::Edit { target: m.id, text: format!("segunda {i}") }, 102 + i * 10);
        all.extend([m.clone(), e2, e1]);
        late.push(m);
    }
    let last = act(&mut peers, 1, log, Payload::Edit { target: late[4].id, text: "tercera".into() }, 200);
    for k in &keys(&peers, &log) {
        peers[2].store.add_epoch(&log, k, 100).unwrap();
    }
    deal(&mut peers[2], &all, 300);
    como_antes(&peers[2], "vieja");
    let me = peers[2].id;
    peers[2].store.retry_unknown(&me, 1_000).unwrap();
    // Al abrir se ve lo de antes: aún no se ha rehecho nada.
    assert_eq!(texts(&peers[2], &log), ["vieja"; 5]);

    let mut steps = 0;
    // Cada vez con una lista nueva, como si se hubiera vuelto a abrir.
    while content::redo_step(&peers[2].store.db, &mut HashSet::new(), 1).unwrap() {
        steps += 1;
        if steps == 2 {
            deal(&mut peers[2], std::slice::from_ref(&last), 1_001);
        }
        assert!(steps < 50);
    }
    assert!(steps >= 5, "{steps}");
    assert_eq!(texts(&peers[2], &log), ["segunda 0", "segunda 1", "segunda 2", "segunda 3", "tercera"]);
    assert_eq!(count(&peers[2], "SELECT COUNT(*) FROM meta WHERE key LIKE 'content_redo%'"), 0);
}

/// La base de la versión publicada, sin nada de lo nuevo, abierta de verdad:
/// de una pasada, o con la primera cortada a medias, queda igual que en quien
/// recibió todo con esta versión. Y se avisa de por dónde va.
#[test]
fn actualizar_en_una_pasada_da_lo_mismo_que_recibirlo_todo() {
    let (mut peers, log) = tres();
    let mut all = Vec::new();
    for i in 0..4u64 {
        let m = act(&mut peers, 1, log, say("hola"), 100 + i * 10);
        let e = act(&mut peers, 1, log, Payload::Edit { target: m.id, text: format!("cambio {i}") }, 101 + i * 10);
        all.extend([m, e]);
    }
    for k in &keys(&peers, &log) {
        peers[2].store.add_epoch(&log, k, 100).unwrap();
    }
    deal(&mut peers[2], &all, 300);
    let foto = |p: &Peer| {
        let rows = |sql: &str| -> Vec<String> {
            let mut q = p.store.db.prepare(sql).unwrap();
            q.query_map([], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect()
        };
        (
            rows("SELECT n || hex(chain) FROM arrivals ORDER BY n"),
            rows("SELECT n || hex(target) || child FROM targets ORDER BY n, target"),
            rows("SELECT n || hex(author) || seq || list FROM orders ORDER BY n"),
            rows("SELECT hex(member) FROM members ORDER BY member"),
        )
    };
    let me = peers[2].id;
    let antes = foto(&peers[2]);
    let total = antes.0.len() as i64;
    assert!(total > 8 && !antes.2.is_empty());
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let to = seen.clone();
    crate::progress::on_update(move |done, total| to.borrow_mut().push((done, total)));
    // `corte`: hasta dónde llegó, y con las marcas a la par o no.
    for (corte, marca) in [(0, 0), (total / 2, total / 2), (total / 2, 0), (total, total / 2)] {
        como_antes(&peers[2], "vieja");
        let db = &peers[2].store.db;
        db.execute_batch("DELETE FROM arrivals; DELETE FROM orders_found; DELETE FROM meta WHERE key = 'orders_found';")
            .unwrap();
        seen.borrow_mut().clear();
        fill_arrivals(db).unwrap();
        assert_eq!(seen.borrow().first(), Some(&(0, total as u64)));
        assert_eq!(seen.borrow().last(), Some(&(total as u64, total as u64)));
        assert!(content::index_from(db).unwrap() == Some(total), "va todo en la misma pasada");
        if corte > 0 {
            // Como si se hubiera cortado: solo lo guardado hasta ahí.
            db.execute("DELETE FROM arrivals WHERE n > ?1", params![corte]).unwrap();
            db.execute("DELETE FROM targets WHERE n > ?1", params![marca]).unwrap();
            db.execute("DELETE FROM orders_found WHERE n > ?1", params![marca]).unwrap();
            if marca == 0 {
                db.execute("DELETE FROM meta WHERE key IN ('targets_cursor', 'orders_found')", []).unwrap();
            } else {
                db.execute("UPDATE meta SET value = ?1 WHERE key = 'targets_cursor'", params![marca]).unwrap();
            }
            fill_arrivals(db).unwrap();
        }
        peers[2].store.retry_unknown(&me, 1_000).unwrap();
        content::redo_old(&peers[2].store.db).unwrap();
        assert_eq!(foto(&peers[2]), antes, "corte {corte}, marca {marca}");
        assert_eq!(texts(&peers[2], &log), ["cambio 0", "cambio 1", "cambio 2", "cambio 3"]);
        assert_eq!(count(&peers[2], "SELECT COUNT(*) FROM orders_found"), 0);
    }
}

/// Se avisa de que hay que poner al día la base solo si hace falta: ni en una
/// nueva ni al volver a abrir una que ya lo está.
#[test]
fn solo_se_avisa_si_hay_algo_que_poner_al_dia() {
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("a.db");
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let to = seen.clone();
    crate::progress::on_update(move |done, total| to.borrow_mut().push((done, total)));
    let mut store = Store::open(&path, None).unwrap();
    let (sk, pq) = (SecretKey::from_bytes(&[5; 32]), PqSigner::from_seed(&[5; 32]));
    let me = *sk.public().as_bytes();
    let log = store.ensure_dm(&me, &me, 1).unwrap();
    for i in 0..3 {
        store.append(&sk, &pq, log, say("hola"), 10 + i).unwrap();
    }
    store.retry_unknown(&me, 20).unwrap();
    drop(store);
    let store = Store::open(&path, None).unwrap();
    assert!(seen.borrow().is_empty(), "{:?}", seen.borrow());
    // Como la deja la versión publicada.
    store
        .db
        .execute_batch(
            "DROP TABLE arrivals; DROP TABLE targets;
             DELETE FROM meta WHERE key IN ('targets_filled', 'orders_filled');",
        )
        .unwrap();
    drop(store);
    let mut store = Store::open(&path, None).unwrap();
    assert_eq!(*seen.borrow(), [(0, 0), (0, 3), (3, 3)]);
    store.retry_unknown(&me, 30).unwrap();
    drop(store);
    seen.borrow_mut().clear();
    Store::open(&path, None).unwrap();
    assert!(seen.borrow().is_empty());
}
