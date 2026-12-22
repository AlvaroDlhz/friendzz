//! El contenido da lo mismo llegue como llegue: lo de quien sale y vuelve,
//! lo que llega antes que su mensaje, empates, lo muy adelantado y las
//! expulsiones de antes de las listas.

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

fn reactions(p: &Peer) -> i64 {
    p.store.db.query_row("SELECT COUNT(*) FROM reactions", [], |r| r.get(0)).unwrap()
}

/// Lo de Ana hasta ahora: el servidor y sus órdenes.
fn base(peers: &[Peer], log: &Id32) -> Vec<Event> {
    peers[0].store.events_after(log, &[]).unwrap().into_iter().map(|raw| Event::verify(raw).unwrap()).collect()
}

fn say(text: &str) -> Payload {
    Payload::Message { channel: [1; 16], text: text.into() }
}

/// Carla escribe dos mensajes; a Ana solo le ha llegado el primero cuando
/// la expulsa. El segundo no cuenta para nadie, le llegue como le llegue.
/// Si la readmiten, cuenta todo.
#[test]
fn lo_de_un_expulsado_vuelve_si_lo_readmiten() {
    let (mut peers, log) = tres();
    let carla = peers[2].id;
    let m1 = act(&mut peers, 2, log, say("uno"), 100);
    let m2 = act(&mut peers, 2, log, say("dos"), 101);
    let key = keys(&peers, &log);
    for k in &key {
        peers[0].store.add_epoch(&log, k, 100).unwrap();
    }
    deal(&mut peers[0], std::slice::from_ref(&m1), 100);
    let fuera = act(&mut peers, 0, log, Payload::MemberRemove { member: carla }, 102);
    let before = base(&peers, &log);
    let before: Vec<Event> = before.into_iter().filter(|e| e.id != fuera.id && e.id != m1.id).collect();
    for order in orders(&[m1.clone(), m2.clone(), fuera.clone()]) {
        let o = observer(&peers, &log, &before, &order, 1_000);
        assert_eq!(texts(&o, &log), ["uno"]);
    }
    deal(&mut peers[0], std::slice::from_ref(&m2), 103);
    let vuelve = act(&mut peers, 0, log, Payload::MemberAdd { member: carla }, 104);
    for order in orders(&[m1.clone(), m2.clone(), fuera.clone(), vuelve.clone()]) {
        let o = observer(&peers, &log, &before, &order, 1_000);
        assert_eq!(texts(&o, &log), ["dos", "uno"]);
    }
}

/// Una edición, una reacción o un borrado que llegan antes que su mensaje
/// se aplican al llegar este, en cualquier orden.
#[test]
fn lo_que_llega_antes_que_su_mensaje_se_aplica_con_el() {
    let (mut peers, log) = tres();
    let m = act(&mut peers, 1, log, say("hola"), 100);
    let key = keys(&peers, &log);
    for k in &key {
        peers[2].store.add_epoch(&log, k, 100).unwrap();
    }
    deal(&mut peers[2], std::slice::from_ref(&m), 100);
    let edit = act(&mut peers, 1, log, Payload::Edit { target: m.id, text: "hola, editado".into() }, 101);
    let react = act(&mut peers, 2, log, Payload::React { target: m.id, emoji: "👍".into(), on: true }, 102);
    let before = base(&peers, &log);
    for order in orders(&[m.clone(), edit.clone(), react.clone()]) {
        let o = observer(&peers, &log, &before, &order, 1_000);
        assert_eq!(texts(&o, &log), ["hola, editado"]);
        assert_eq!(reactions(&o), 1);
    }
    let gone = act(&mut peers, 1, log, Payload::Delete { target: m.id }, 103);
    for order in orders(&[m.clone(), edit.clone(), react.clone(), gone.clone()]) {
        let o = observer(&peers, &log, &before, &order, 1_000);
        assert!(texts(&o, &log).is_empty());
        assert_eq!(reactions(&o), 0);
    }
}

/// Dos cambios del mismo elemento del tablero a la misma hora: gana el de
/// autor menor, para todos.
#[test]
fn a_igual_hora_gana_el_autor_menor() {
    let (mut peers, log) = tres();
    let put = |data: &str| Payload::BoardPut { channel: [1; 16], items: vec![([7; 16], data.into())] };
    let b = act(&mut peers, 1, log, put("de Beto"), 200);
    let c = act(&mut peers, 2, log, put("de Carla"), 200);
    let winner = if peers[1].id < peers[2].id { "de Beto" } else { "de Carla" };
    let before = base(&peers, &log);
    for order in orders(&[b.clone(), c.clone()]) {
        let o = observer(&peers, &log, &before, &order, 1_000);
        let data: String = o.store.db.query_row("SELECT data FROM board", [], |r| r.get(0)).unwrap();
        assert_eq!(data, winner);
    }
}

/// Lo que viene con más de un día de adelanto espera a su hora.
#[test]
fn lo_muy_adelantado_espera_a_su_hora() {
    const H: u64 = 60 * 60 * 1000;
    let (mut peers, log) = tres();
    let m = act(&mut peers, 1, log, say("del futuro"), 1_000 + 49 * H);
    let before = base(&peers, &log);
    let mut o = observer(&peers, &log, &before, std::slice::from_ref(&m), 1_000);
    assert!(texts(&o, &log).is_empty());
    o.store.apply_pending(&log, H / 2).unwrap();
    assert!(texts(&o, &log).is_empty());
    o.store.apply_pending(&log, 1_000 + 2 * H).unwrap();
    assert!(texts(&o, &log).is_empty());
    // A 24 horas de su hora cualquiera podría firmar esa hora: entra.
    o.store.apply_pending(&log, 1_000 + 25 * H).unwrap();
    assert_eq!(texts(&o, &log), ["del futuro"]);
}

/// Una expulsión de la versión publicada, sin lista, deja fuera y no
/// retira lo firmado antes que ella; lo de después no cuenta. Al volver a
/// firmarla el dueño, la lista solo conoce lo de antes, y solo se firma una
/// vez.
#[test]
fn una_expulsion_antigua_no_retira_nada_hasta_firmarla_otra_vez() {
    let (mut peers, log) = tres();
    let carla = peers[2].id;
    let m1 = act(&mut peers, 2, log, say("uno"), 100);
    for k in keys(&peers, &log) {
        peers[0].store.add_epoch(&log, &k, 100).unwrap();
    }
    deal(&mut peers[0], std::slice::from_ref(&m1), 100);
    let author = AuthorId(peers[0].id);
    let seq = peers[0].store.author_seq(&log, &author).unwrap() + 1;
    let body = EventBody { log, author, seq, ts: 110, payload: Payload::MemberRemove { member: carla } };
    let old = Event::create(&peers[0].sk, &peers[0].pq, None, body);
    let me = peers[0].id;
    assert!(matches!(peers[0].store.ingest(&old, &me, 110).unwrap(), Ingest::Applied(_)));
    assert!(!peers[0].store.is_member(&log, &carla).unwrap());
    assert_eq!(texts(&peers[0], &log), ["uno"]);
    // Lo que escriba después no cuenta: la expulsión no dice hasta dónde,
    // pero sí a qué hora.
    let m2 = act(&mut peers, 2, log, say("dos"), 120);
    deal(&mut peers[0], std::slice::from_ref(&m2), 120);
    assert_eq!(texts(&peers[0], &log), ["uno"]);
    // Ana la vuelve a firmar, con lo que conoce de antes. Una vez.
    let a = &mut peers[0];
    assert_eq!(a.store.resign_stale(&a.sk, &a.pq, 130).unwrap(), 1);
    assert_eq!(a.store.resign_stale(&a.sk, &a.pq, 131).unwrap(), 0);
    assert_eq!(texts(&peers[0], &log), ["uno"]);
    // Lo que escriba desde ahí tampoco cuenta.
    let m3 = act(&mut peers, 2, log, say("tres"), 140);
    deal(&mut peers[0], std::slice::from_ref(&m3), 140);
    assert_eq!(texts(&peers[0], &log), ["uno"]);
}

/// Un equipo que aún no se ha puesto al día con un servidor no da órdenes
/// en él; salir sí puede.
#[test]
fn sin_ponerse_al_dia_no_se_dan_ordenes() {
    let (mut peers, log) = tres();
    let p = &mut peers[1];
    let rename = Payload::ChannelRename { channel: [1; 16], name: "otro".into() };
    assert!(matches!(
        p.store.append(&p.sk, &p.pq, log, rename.clone(), 50),
        Err(Error::Invalid(_))
    ));
    p.store.mark_caught_up(&log).unwrap();
    assert!(p.store.append(&p.sk, &p.pq, log, rename, 51).is_ok());
    let p = &mut peers[2];
    assert!(p.store.append(&p.sk, &p.pq, log, Payload::MemberLeave, 52).is_ok());
}
