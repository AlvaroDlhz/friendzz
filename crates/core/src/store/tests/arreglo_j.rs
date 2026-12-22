//! Decisión de Alvaro (21-12-2026): un administrador al que el dueño
//! expulsó con una orden antigua, sin lista, y luego volvió a dar de alta,
//! deja de tener permiso de administrador en lo que firmó después de esa
//! expulsión cuando el dueño vuelve a firmar (`resign_stale`). Se hace con
//! un cese que solo conoce lo de antes: no se le vuelve a echar.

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

fn say(text: &str) -> Payload {
    Payload::Message { channel: [1; 16], text: text.into() }
}

/// Ana nombra a Carla (si `nombra`), Carla escribe «antes», Ana la expulsa
/// con una orden sin lista (como la versión publicada) y la vuelve a dar de
/// alta; Carla, sin enterarse, escribe «después». Devuelve esos dos eventos.
fn montaje_con(peers: &mut [Peer; 3], log: Id32, nombra: bool) -> (Event, Event) {
    let carla = peers[2].id;
    if nombra {
        let n = act(peers, 0, log, Payload::MemberRole { member: carla, admin: true, seq: 0 }, 100);
        deal(&mut peers[2], std::slice::from_ref(&n), 100);
    }
    let antes = act(peers, 2, log, say("antes"), 105);
    deal(&mut peers[0], std::slice::from_ref(&antes), 105);
    let author = AuthorId(peers[0].id);
    let seq = peers[0].store.author_seq(&log, &author).unwrap() + 1;
    let body = EventBody { log, author, seq, ts: 110, payload: Payload::MemberRemove { member: carla } };
    let old = Event::create(&peers[0].sk, &peers[0].pq, None, body);
    let me = peers[0].id;
    assert!(matches!(peers[0].store.ingest(&old, &me, 110).unwrap(), Ingest::Applied(_)));
    assert!(!peers[0].store.is_member(&log, &carla).unwrap());
    act(peers, 0, log, Payload::MemberAdd { member: carla }, 115);
    assert!(peers[0].store.is_member(&log, &carla).unwrap());
    let despues = act(peers, 2, log, say("después"), 120);
    deal(&mut peers[0], std::slice::from_ref(&despues), 120);
    (antes, despues)
}

fn montaje(peers: &mut [Peer; 3], log: Id32) -> (Event, Event) {
    montaje_con(peers, log, true)
}

/// Lo que el nodo volvería a firmar al ponerse al día (`stale_to_resign`).
fn pendiente(p: &Peer) -> Vec<(Id32, Payload)> {
    p.store.stale_to_resign(&p.id).unwrap()
}

fn admin_en(p: &Peer, log: &Id32, ev: &Event) -> bool {
    let carla = person_of(&p.store.db, &ev.body.author).unwrap();
    admin_at(&p.store.db, log, &carla, &ev.body.author, ev.body.seq).unwrap()
}

#[test]
fn un_administrador_readmitido_pierde_el_cargo_en_lo_firmado_tras_la_expulsion_antigua() {
    let (mut peers, log) = tres();
    let carla = peers[2].id;
    let (antes, despues) = montaje(&mut peers, log);
    assert!(admin_en(&peers[0], &log, &antes));
    // El hueco: por número, lo de después aún vale como de administrador.
    assert!(admin_en(&peers[0], &log, &despues));
    // El nodo, al ponerse al día, firmaría un cese automático.
    let p = pendiente(&peers[0]);
    assert_eq!(p.len(), 1);
    assert!(matches!(
        p[0].1,
        Payload::MemberRole { member, admin: false, seq: crate::store::orders::AUTO_CEASE } if member == carla
    ));
    let a = &mut peers[0];
    assert_eq!(a.store.resign_stale(&a.sk, &a.pq, 130).unwrap(), 1, "firma el cese");
    assert_eq!(a.store.resign_stale(&a.sk, &a.pq, 131).unwrap(), 0, "una sola vez");
    assert!(a.store.is_member(&log, &carla).unwrap(), "sigue dentro");
    assert!(pendiente(&peers[0]).is_empty(), "ya no queda nada que firmar");
    assert!(admin_en(&peers[0], &log, &antes), "lo de antes de la expulsión sigue valiendo");
    assert!(!admin_en(&peers[0], &log, &despues), "lo de después ya no");
    // Otro equipo que lo recibe todo ve lo mismo.
    let todo: Vec<Event> = peers[0]
        .store
        .events_after(&log, &[])
        .unwrap()
        .into_iter()
        .map(|raw| Event::verify(raw).unwrap())
        .collect();
    let mut o = peer();
    o.store.add_pending_join(&log, &[0; 16], &peers[0].id, true, &[]).unwrap();
    deal(&mut o, &todo, 140);
    o.store.apply_pending(&log, 140).unwrap();
    assert!(o.store.is_member(&log, &carla).unwrap());
    assert!(admin_en(&o, &log, &antes));
    assert!(!admin_en(&o, &log, &despues));
}

/// Si el dueño volvió a decidir su cargo después de la expulsión, esa
/// decisión manda y no se firma ningún cese.
#[test]
fn si_el_dueno_ya_decidio_otra_vez_no_se_cesa() {
    let (mut peers, log) = tres();
    let carla = peers[2].id;
    montaje(&mut peers, log);
    assert_eq!(pendiente(&peers[0]).len(), 1, "sin decidir otra vez, habría cese");
    act(&mut peers, 0, log, Payload::MemberRole { member: carla, admin: true, seq: 0 }, 125);
    assert!(pendiente(&peers[0]).is_empty());
    let a = &mut peers[0];
    assert_eq!(a.store.resign_stale(&a.sk, &a.pq, 130).unwrap(), 0);
    assert!(a.store.is_admin(&log, &carla).unwrap());
}

/// A quien nunca fue administrador no se le firma ningún cese.
#[test]
fn a_quien_nunca_fue_administrador_no_se_le_cesa() {
    let (mut peers, log) = tres();
    montaje_con(&mut peers, log, false);
    assert!(pendiente(&peers[0]).is_empty());
    let a = &mut peers[0];
    assert_eq!(a.store.resign_stale(&a.sk, &a.pq, 130).unwrap(), 0);
}
