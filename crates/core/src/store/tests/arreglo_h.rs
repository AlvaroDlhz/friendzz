//! Arreglo H: lo que espera a su hora solo tiene tope por autor (MEDIO 3),
//! no se ve antes de su hora aunque expulsen a su autor (BAJO 6), y si las
//! órdenes de antes no se pueden preparar el contenido se rehace en el
//! siguiente arranque (BAJO 8).

use super::*;

const H: u64 = 60 * 60 * 1000;
/// Hora de «ahora» en estas pruebas.
const T0: u64 = 1_000_000;
/// Adelanto con el que algo espera: vence una hora después de «ahora».
const AHEAD: u64 = content::WAIT_AHEAD_MS + H;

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

/// Las claves de todos a `to`, para que pueda leerlo todo.
fn give_keys(peers: &mut [Peer], to: usize, log: &Id32) {
    let mut keys = Vec::new();
    for p in peers.iter() {
        let mut q = p.store.db.prepare("SELECT key FROM epochs WHERE log = ?1").unwrap();
        keys.extend(q.query_map(params![log], |r| r.get::<_, Key>(0)).unwrap().map(|k| k.unwrap()));
    }
    for k in &keys {
        peers[to].store.add_epoch(log, k, T0).unwrap();
    }
}

fn ingest(p: &mut Peer, ev: &Event, now: u64) -> Ingest {
    let ev = Event::verify(ev.raw.clone()).unwrap();
    let me = p.id;
    p.store.ingest(&ev, &me, now).unwrap()
}

fn say(text: &str) -> Payload {
    Payload::Message { channel: [1; 16], text: text.into() }
}

fn count(p: &Peer, sql: &str) -> i64 {
    p.store.db.query_row(sql, [], |r| r.get(0)).unwrap()
}

fn texts(p: &Peer, log: &Id32) -> Vec<String> {
    let mut out: Vec<String> =
        p.store.messages(log, &[1; 16], &p.id, None, 1000).unwrap().into_iter().map(|m| m.text).collect();
    out.sort();
    out
}

/// Diez miembros con la hora adelantada a propósito llenan cada uno su
/// tope. Aun así, a otro miembro con el reloj adelantado no se le rechaza:
/// lo de los demás no le quita sitio.
#[test]
fn lo_adelantado_de_muchos_no_quita_sitio_a_otro() {
    const MALOS: usize = 10;
    let mut peers: Vec<Peer> = (0..MALOS + 2).map(|_| peer()).collect();
    let others: Vec<Id32> = peers[1..].iter().map(|p| p.id).collect();
    let log = srv(&mut peers, &others);
    let cap = MAX_EARLY_AUTHOR as u64;
    let mut floods = Vec::new();
    for i in 1..=MALOS {
        for j in 0..cap {
            floods.push(act(&mut peers, i, log, say(&format!("m{i}-{j}")), T0 + AHEAD + j));
        }
    }
    let honest = act(&mut peers, MALOS + 1, log, say("honrado"), T0 + AHEAD);
    give_keys(&mut peers, 0, &log);
    let ana = &mut peers[0];
    for ev in &floods {
        assert!(matches!(ingest(ana, ev, T0), Ingest::Applied(_)));
    }
    assert_eq!(
        count(ana, "SELECT COUNT(*) FROM pending WHERE due IS NOT NULL"),
        MAX_EARLY_AUTHOR * MALOS as i64
    );
    // El honrado aún cabe: solo cuenta lo suyo.
    assert!(matches!(ingest(ana, &honest, T0), Ingest::Applied(_)));
    assert!(!ana.store.take_refused(&log));
    // A su hora entra todo.
    let later = T0 + H + cap;
    assert_eq!(ana.store.apply_pending(&log, later).unwrap().len(), MALOS * cap as usize + 1);
    assert!(texts(ana, &log).contains(&"honrado".to_string()));
    assert_eq!(count(ana, "SELECT COUNT(*) FROM pending"), 0);
}

/// Beto manda algo con la hora muy adelantada y luego lo expulsan. Lo suyo
/// sigue esperando a su hora: no se ve antes aunque se rehaga el contenido,
/// como en un equipo al que la expulsión le llega más tarde.
#[test]
fn lo_adelantado_de_un_expulsado_no_se_ve_antes_de_su_hora() {
    let (mut peers, log) = tres();
    let beto = peers[1].id;
    let m = act(&mut peers, 1, log, say("del futuro"), T0 + AHEAD);
    give_keys(&mut peers, 0, &log);
    assert!(matches!(ingest(&mut peers[0], &m, T0), Ingest::Applied(_)));
    assert_eq!(count(&peers[0], "SELECT COUNT(*) FROM pending WHERE due IS NOT NULL"), 1);

    act(&mut peers, 0, log, Payload::MemberRemove { member: beto }, T0 + 1);
    let ana = &mut peers[0];
    assert!(!ana.store.is_member(&log, &beto).unwrap());
    // Sigue esperando a su hora.
    assert_eq!(count(ana, "SELECT COUNT(*) FROM pending WHERE due IS NOT NULL"), 1);
    assert_eq!(ana.store.next_due(T0 + 1).unwrap(), Some(T0 + H));

    // Aunque se rehaga todo el contenido del servidor, no se ve antes de
    // su hora.
    let keys = content::keys_of_log(&ana.store.db, &log).unwrap();
    let tx = ana.store.db.transaction().unwrap();
    content::rederive_many(&tx, &log, &keys).unwrap();
    tx.commit().unwrap();
    assert!(texts(ana, &log).is_empty());

    // A su hora se mira como todo lo demás y deja de esperar.
    assert_eq!(ana.store.due_logs(T0 + H).unwrap(), [log]);
    ana.store.apply_pending(&log, T0 + H).unwrap();
    assert_eq!(count(ana, "SELECT COUNT(*) FROM pending"), 0);
    assert_eq!(ana.store.next_due(T0 + H).unwrap(), None);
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

/// Deja la base de `p` como la de la versión publicada (ver arreglo D).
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

/// Al actualizar, si no se pueden preparar las órdenes de antes, el
/// contenido no se rehace con lo que cuenta a medias y las marcas de
/// rehacer se quedan: al volver a abrir se hace todo y queda bien.
#[test]
fn si_fallan_las_ordenes_el_contenido_se_rehace_al_volver_a_abrir() {
    let (mut peers, log) = tres();
    let m = act(&mut peers, 1, log, say("hola"), 100);
    let e1 = act(&mut peers, 1, log, Payload::Edit { target: m.id, text: "primera".into() }, 101);
    let e2 = act(&mut peers, 1, log, Payload::Edit { target: m.id, text: "segunda".into() }, 102);
    give_keys(&mut peers, 2, &log);
    deal(&mut peers[2], &[m, e2, e1], 103);
    como_antes(&peers[2], "primera");

    // Las órdenes de antes no se pueden guardar: falla al prepararlas.
    peers[2]
        .store
        .db
        .execute_batch(
            "CREATE TEMP TRIGGER falla BEFORE INSERT ON main.orders
             BEGIN SELECT RAISE(ABORT, 'falla a propósito'); END;",
        )
        .unwrap();
    let me = peers[2].id;
    peers[2].store.retry_unknown(&me, 1_000).unwrap();
    content::redo_old(&peers[2].store.db).unwrap();
    // No se ha rehecho nada y las marcas siguen ahí.
    assert!(count(&peers[2], "SELECT COUNT(*) FROM meta WHERE key LIKE 'content_redo:%'") > 0);
    assert_eq!(count(&peers[2], "SELECT COUNT(*) FROM meta WHERE key = 'orders_filled'"), 0);
    assert_eq!(texts(&peers[2], &log), ["primera"]);

    // Al volver a abrir ya se puede: se prepara todo y se rehace.
    peers[2].store.db.execute_batch("DROP TRIGGER temp.falla;").unwrap();
    peers[2].store.retry_unknown(&me, 2_000).unwrap();
    content::redo_old(&peers[2].store.db).unwrap();
    assert_eq!(texts(&peers[2], &log), ["segunda"]);
    assert_eq!(count(&peers[2], "SELECT COUNT(*) FROM meta WHERE key LIKE 'content_redo:%'"), 0);
    assert_eq!(count(&peers[2], "SELECT COUNT(*) FROM meta WHERE key = 'orders_filled'"), 1);
}
