//! Arreglo E: lo que llega con la hora muy adelantada espera con tope y se
//! despierta a su hora (MEDIO 2), y los adjuntos de lo que deja de verse se
//! quedan en el disco (BAJO 2).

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

/// Lo que llega con más de `WAIT_AHEAD_MS` de adelanto espera con su hora
/// apuntada. Antes de esa hora no se vuelve a mirar; a esa hora, el nodo sabe
/// qué servidor despertar.
#[test]
fn lo_adelantado_apunta_cuando_vence() {
    let (mut peers, log) = tres();
    let m = act(&mut peers, 1, log, say("del futuro"), T0 + AHEAD);
    give_keys(&mut peers, 0, &log);
    let ana = &mut peers[0];
    assert!(matches!(ingest(ana, &m, T0), Ingest::Applied(_)));
    // Vence cuando ya cabe en el adelanto: una hora después de ahora.
    let due: Option<i64> = ana.store.db.query_row("SELECT due FROM pending", [], |r| r.get(0)).unwrap();
    assert_eq!(due, Some((T0 + H) as i64));
    assert_eq!(ana.store.next_due(T0).unwrap(), Some(T0 + H));
    assert!(ana.store.due_logs(T0 + H - 1).unwrap().is_empty());
    // Antes de su hora no se aplica ni deja de esperar.
    assert!(ana.store.apply_pending(&log, T0 + H - 1).unwrap().is_empty());
    assert!(texts(ana, &log).is_empty());
    assert_eq!(count(ana, "SELECT COUNT(*) FROM pending"), 1);
    // A su hora, el nodo sabe qué servidor despertar, y se aplica.
    assert_eq!(ana.store.due_logs(T0 + H).unwrap(), [log]);
    assert_eq!(ana.store.apply_pending(&log, T0 + H).unwrap().len(), 1);
    assert_eq!(texts(ana, &log), ["del futuro"]);
    assert_eq!(count(ana, "SELECT COUNT(*) FROM pending"), 0);
    assert_eq!(ana.store.next_due(T0).unwrap(), None);
}

/// Un autor no puede llenar la espera con cosas fechadas en el futuro: lo
/// que pasa del tope no se guarda y se vuelve a pedir. Los demás autores
/// siguen teniendo sitio. Cuando vence lo que espera, lo rechazado entra.
#[test]
fn lo_adelantado_tiene_tope_por_autor() {
    let (mut peers, log) = tres();
    let cap = MAX_EARLY_AUTHOR as u64;
    let from_beto: Vec<Event> = (0..=cap)
        .map(|i| act(&mut peers, 1, log, say(&format!("b{i:03}")), T0 + AHEAD + i))
        .collect();
    let from_carla = act(&mut peers, 2, log, say("carla"), T0 + AHEAD);
    give_keys(&mut peers, 0, &log);
    let ana = &mut peers[0];
    for ev in &from_beto[..cap as usize] {
        assert!(matches!(ingest(ana, ev, T0), Ingest::Applied(_)));
    }
    assert!(!ana.store.take_refused(&log));
    // El que pasa del tope no se guarda: se volverá a pedir.
    let last = &from_beto[cap as usize];
    assert!(matches!(ingest(ana, last, T0), Ingest::NotReady));
    assert!(ana.store.take_refused(&log));
    assert_eq!(count(ana, "SELECT COUNT(*) FROM pending WHERE due IS NOT NULL"), MAX_EARLY_AUTHOR);
    let stored: i64 = ana
        .store
        .db
        .query_row("SELECT COUNT(*) FROM events WHERE id = ?1", params![last.id], |r| r.get(0))
        .unwrap();
    assert_eq!(stored, 0);
    // Carla aún cabe.
    assert!(matches!(ingest(ana, &from_carla, T0), Ingest::Applied(_)));
    // A su hora entra todo lo que esperaba, y lo rechazado ya entra.
    let later = T0 + H + 2 * cap;
    assert_eq!(ana.store.due_logs(later).unwrap(), [log]);
    assert_eq!(ana.store.apply_pending(&log, later).unwrap().len(), cap as usize + 1);
    assert!(matches!(ingest(ana, last, later), Ingest::Applied(_)));
    assert_eq!(texts(ana, &log).len(), cap as usize + 2);
    assert_eq!(count(ana, "SELECT COUNT(*) FROM pending"), 0);
}

/// Una base de antes de la columna `due` la gana al abrirse, y lo que ya
/// esperaba a su hora sin tenerla apuntada la apunta al volver a mirarlo.
#[test]
fn la_hora_de_lo_que_espera_se_migra() {
    let (mut peers, log) = tres();
    let m = act(&mut peers, 1, log, say("del futuro"), T0 + AHEAD);
    give_keys(&mut peers, 0, &log);
    let ana = &mut peers[0];
    assert!(matches!(ingest(ana, &m, T0), Ingest::Applied(_)));
    // Como una base anterior: sin la columna ni su índice.
    ana.store
        .db
        .execute_batch("DROP INDEX pending_due; ALTER TABLE pending DROP COLUMN due;")
        .unwrap();
    ana.store = Store::open(&ana.dir.path().join("t.db"), None).unwrap();
    let due: Option<i64> = ana.store.db.query_row("SELECT due FROM pending", [], |r| r.get(0)).unwrap();
    assert_eq!(due, None);
    // Sin hora apuntada se mira como antes; al seguir siendo pronto, se apunta.
    assert!(ana.store.apply_pending(&log, T0).unwrap().is_empty());
    assert_eq!(ana.store.next_due(T0).unwrap(), Some(T0 + H));
    assert_eq!(ana.store.apply_pending(&log, T0 + H).unwrap().len(), 1);
    assert_eq!(texts(ana, &log), ["del futuro"]);
}

fn attach(text: &str) -> (Payload, Id32) {
    let id: Id32 = rand::random();
    let payload = Payload::File {
        channel: [1; 16],
        text: text.into(),
        reply_to: None,
        file: FileRef {
            id,
            key: rand::random(),
            name: "foto.jpg".into(),
            mime: "image/jpeg".into(),
            size: 10,
            thumb: Vec::new(),
            width: 0,
            height: 0,
        },
    };
    (payload, id)
}

/// El adjunto de un mensaje de un canal que deja de valer sigue en uso: el
/// canal puede volver. Si su autor lo borra, o el dueño elimina el
/// servidor, deja de estarlo.
#[test]
fn los_adjuntos_de_lo_escondido_se_quedan() {
    let (mut peers, log) = tres();
    // Otro canal de texto: si no, quitar el único lo revive.
    share(0, &mut peers, log, Payload::ChannelCreate { channel: [2; 16], name: "otro".into() }, 99);
    let (photo, kept) = attach("se queda");
    let (other, gone) = attach("se borra");
    share(0, &mut peers, log, photo, 100);
    let (target, _) = share(0, &mut peers, log, other, 101);
    for p in &peers {
        let ids = p.store.file_ids().unwrap();
        assert!(ids.contains(&kept) && ids.contains(&gone));
    }
    // Su autor borra el segundo: ese sí se va.
    share(0, &mut peers, log, Payload::Delete { target }, 102);
    // El canal deja de valer: el primero ya no se ve, pero su adjunto sigue.
    share(0, &mut peers, log, Payload::ChannelDelete { channel: [1; 16] }, 103);
    for p in &peers {
        assert_eq!(count(p, "SELECT COUNT(*) FROM messages"), 0);
        let ids = p.store.file_ids().unwrap();
        assert!(ids.contains(&kept));
        assert!(!ids.contains(&gone));
    }
    // El dueño lo elimina sin sus palabras: solo se esconde 30 días, así que
    // el adjunto sigue. Pasado ese tiempo se borra de verdad y se suelta.
    let ev = act(&mut peers, 0, log, Payload::ServerDelete, 104);
    let beto = &mut peers[1];
    let Ingest::Applied(applied) = ingest(beto, &ev, 104) else {
        panic!("Beto debía guardarlo");
    };
    let changes = applied.changes.expect("eliminar el servidor cambia algo");
    assert!(changes.deleted && !changes.erased);
    assert!(beto.store.file_ids().unwrap().contains(&kept));
    assert_eq!(beto.store.purge_hidden(104 + 31 * 24 * H).unwrap(), 1);
    assert!(!beto.store.file_ids().unwrap().contains(&kept));
}

/// Un canal que deja de valer no dice «eliminado de verdad»: el nodo no
/// borra adjuntos por eso.
#[test]
fn esconder_un_canal_no_es_eliminar() {
    let (mut peers, log) = tres();
    // Otro canal de texto: si no, quitar el único lo revive.
    share(0, &mut peers, log, Payload::ChannelCreate { channel: [2; 16], name: "otro".into() }, 99);
    let ev = act(&mut peers, 0, log, Payload::ChannelDelete { channel: [1; 16] }, 100);
    let beto = &mut peers[1];
    let Ingest::Applied(applied) = ingest(beto, &ev, 100) else {
        panic!("Beto debía guardarlo");
    };
    let changes = applied.changes.expect("quitar un canal cambia algo");
    assert_eq!(changes.channels_gone, [[1; 16]]);
    assert!(!changes.erased);
}

