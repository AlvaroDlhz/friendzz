//! Lo que conocía quien firma una orden: viaja detrás del evento, se hereda
//! y solo cuenta lo comprobado.

use super::*;

/// Ana es la dueña; Beto y Carla, miembros. Devuelve el servidor.
fn tres() -> ([Peer; 3], Id32) {
    let mut peers = [peer(), peer(), peer()];
    let others = [peers[1].id, peers[2].id];
    let log = srv(&mut peers, &others);
    (peers, log)
}

/// `to` recibe `ev` y lo guarda.
fn give(to: &mut Peer, ev: &Event) {
    let ev = Event::verify(ev.raw.clone()).unwrap();
    assert!(matches!(to.store.ingest(&ev, &to.id, 100).unwrap(), Ingest::Applied(_)));
}

/// Hasta qué número de `of` conocía la orden de `signer` con número `seq`
/// (o la última suya antes de él).
fn knows(p: &Peer, log: &Id32, signer: &Id32, seq: u64, of: &Id32) -> u64 {
    let signer = AuthorId::first_of(signer);
    if AuthorId::first_of(of) == signer {
        return seq.saturating_sub(1);
    }
    let orders = load_orders(&p.store.db, log).unwrap();
    let last = orders.iter().filter(|o| o.author == signer && o.seq <= seq).max_by_key(|o| o.seq);
    last.and_then(|o| o.knows.get(&AuthorId::first_of(of)).copied()).unwrap_or(0)
}

/// Una orden firmada a mano, con la lista que se quiera.
fn order(p: &Peer, log: Id32, payload: Payload, known: &Known) -> Event {
    let author = AuthorId::first_of(&p.id);
    let seq = max_seq(&p.store.db, &log, &author).unwrap() + 1;
    let body = EventBody { log, author, seq, ts: 50 + seq, payload };
    Event::create_with(&p.sk, &p.pq, None, body, Some(known))
}

#[test]
fn una_orden_lleva_lo_que_conocia_y_solo_lo_cambiado() {
    let (mut peers, log) = tres();
    let beto = peers[1].id;
    for i in 0..2 {
        share(1, &mut peers, log, message(&format!("hola {i}")), 20 + i);
    }
    let mute = Payload::MemberMute { member: beto, until: 0 };
    let (id, _) = share(0, &mut peers, log, mute.clone(), 30);
    let raw = |p: &Peer, id: &Id32| -> Vec<u8> {
        p.store.db.query_row("SELECT body FROM events WHERE id = ?1", params![id], |r| r.get(0)).unwrap()
    };
    let first = known_of(&raw(&peers[0], &id)).unwrap();
    let chain = chain_at(&peers[0].store.db, &log, &AuthorId::first_of(&beto), 2).unwrap().unwrap();
    assert_eq!(first.authors, vec![(AuthorId::first_of(&beto), 2, chain)]);
    // La versión publicada lo lee igual: lo de detrás no le estorba.
    assert_eq!(decode_body(&raw(&peers[0], &id)).unwrap().payload, mute);
    // La siguiente no repite lo que ya dijo, pero sigue llevando lista.
    let (id, _) = share(0, &mut peers, log, mute, 31);
    assert_eq!(known_of(&raw(&peers[0], &id)), Some(Known::default()));
    // Y lo que conocía se hereda.
    let ana = peers[0].id;
    for p in &peers {
        let seq = max_seq(&p.store.db, &log, &AuthorId::first_of(&ana)).unwrap();
        assert_eq!(knows(p, &log, &ana, seq, &beto), 2);
    }
    // Un mensaje no lleva lista.
    let (id, _) = share(0, &mut peers, log, message("y yo"), 32);
    assert_eq!(known_of(&raw(&peers[0], &id)), None);
}

#[test]
fn lo_que_no_se_puede_comprobar_no_cuenta_hasta_que_llega() {
    let (mut peers, log) = tres();
    let beto = peers[1].id;
    share(1, &mut peers, log, message("uno"), 20);
    // Carla no recibe el segundo mensaje de Beto.
    let b = &mut peers[1];
    let (late, _) = b.store.append(&b.sk, &b.pq, log, message("dos"), 21).unwrap();
    give(&mut peers[0], &late);
    let a = &mut peers[0];
    let (mute, _) = a.store.append(&a.sk, &a.pq, log, Payload::MemberMute { member: beto, until: 0 }, 30).unwrap();
    give(&mut peers[2], &mute);
    let ana = peers[0].id;
    let seq = mute.body.seq;
    assert_eq!(knows(&peers[0], &log, &ana, seq, &beto), 2);
    // Para Carla, mientras no lo tenga, cuenta lo último comprobado.
    assert_eq!(knows(&peers[2], &log, &ana, seq, &beto), 0);
    give(&mut peers[2], &late);
    assert_eq!(knows(&peers[2], &log, &ana, seq, &beto), 2);
}

#[test]
fn lo_que_no_existe_o_no_coincide_no_cuenta_nunca() {
    let (mut peers, log) = tres();
    let (ana, beto) = (peers[0].id, peers[1].id);
    share(1, &mut peers, log, message("uno"), 20);
    let b = AuthorId::first_of(&beto);
    let mentira = Known { authors: vec![(b, 1_000_000_000, [7; 32])] };
    let ev = order(&peers[0], log, Payload::MemberMute { member: beto, until: 0 }, &mentira);
    give(&mut peers[0], &ev);
    give(&mut peers[2], &ev);
    assert_eq!(knows(&peers[2], &log, &ana, ev.body.seq, &beto), 0);
    // Una huella que no es la que tengo: no cuenta y queda apuntado.
    let otra = Known { authors: vec![(b, 1, [7; 32])] };
    let ev = order(&peers[0], log, Payload::MemberMute { member: beto, until: 0 }, &otra);
    give(&mut peers[2], &ev);
    assert_eq!(knows(&peers[2], &log, &ana, ev.body.seq, &beto), 0);
    let forks: i64 = peers[2]
        .store
        .db
        .query_row("SELECT COUNT(*) FROM forks WHERE author = ?1", params![b.0], |r| r.get(0))
        .unwrap();
    assert_eq!(forks, 1);
}

#[test]
fn las_huellas_de_una_base_anterior_se_calculan_al_abrir() {
    let (mut peers, log) = tres();
    share(1, &mut peers, log, message("uno"), 20);
    share(1, &mut peers, log, message("dos"), 21);
    let p = &mut peers[2];
    let before: Vec<(i64, Option<[u8; 32]>)> = {
        let mut q = p.store.db.prepare("SELECT n, chain FROM arrivals ORDER BY n").unwrap();
        q.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(|r| r.unwrap()).collect()
    };
    p.store.db.execute("DELETE FROM arrivals WHERE n > 2", []).unwrap();
    fill_arrivals(&p.store.db).unwrap();
    let after: Vec<(i64, Option<[u8; 32]>)> = {
        let mut q = p.store.db.prepare("SELECT n, chain FROM arrivals ORDER BY n").unwrap();
        q.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(|r| r.unwrap()).collect()
    };
    assert!(before.len() > 3 && before.iter().all(|(_, c)| c.is_some()));
    assert_eq!(before, after);
}
