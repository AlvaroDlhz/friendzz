//! ALTO A y BAJO 6 de la segunda revisión: las órdenes sin lista (de la
//! versión publicada) deciden por la hora firmada. De quien dejan fuera
//! cuenta lo firmado antes que ellas, y nada de lo de después. Cada prueba
//! falla con el código de `0539bef` y pasa con el arreglo.

use super::*;

/// Ana es la dueña; Beto y Carla, miembros.
fn tres() -> ([Peer; 3], Id32) {
    let mut peers = [peer(), peer(), peer()];
    let others = [peers[1].id, peers[2].id];
    let log = srv(&mut peers, &others);
    (peers, log)
}

/// `i` escribe o manda algo, al día con el servidor; nadie más se entera.
fn act(peers: &mut [Peer], i: usize, log: Id32, payload: Payload, ts: u64) -> Event {
    let p = &mut peers[i];
    p.store.mark_caught_up(&log).unwrap();
    p.store.append(&p.sk, &p.pq, log, payload, ts).unwrap().0
}

/// Una orden de la versión publicada, sin lista, firmada a la hora `ts`
/// desde el primer equipo de `p`, que la guarda.
fn old(p: &mut Peer, log: Id32, ts: u64, payload: Payload) -> Event {
    let author = AuthorId::first_of(&p.id);
    let seq = p.store.author_seq(&log, &author).unwrap() + 1;
    let ev = Event::create(&p.sk, &p.pq, None, EventBody { log, author, seq, ts, payload });
    let me = p.id;
    p.store.ingest(&ev, &me, ts).unwrap();
    ev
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

/// Lo que tiene `p` de ese servidor, sin lo que llega aparte.
fn base(p: &Peer, log: &Id32, late: &[Event]) -> Vec<Event> {
    p.store
        .events_after(log, &[])
        .unwrap()
        .into_iter()
        .map(|raw| Event::verify(raw).unwrap())
        .filter(|e| late.iter().all(|l| l.id != e.id))
        .collect()
}

/// Un equipo nuevo, invitado por Ana, que conoce esos certificados y
/// recibe primero `base` y luego `rest` en ese orden.
fn observer(peers: &[Peer], log: &Id32, claims: &[SignedClaim], base: &[Event], rest: &[Event], now: u64) -> Peer {
    let mut p = peer();
    for c in claims {
        let _ = p.learn(c);
    }
    p.store.add_pending_join(log, &[0; 16], &peers[0].id, true, &[]).unwrap();
    for key in keys(peers, log) {
        p.store.add_epoch(log, &key, now).unwrap();
    }
    deal(&mut p, base, now);
    deal(&mut p, rest, now);
    p.store.apply_pending(log, now).unwrap();
    p
}

fn say(text: &str) -> Payload {
    Payload::Message { channel: [1; 16], text: text.into() }
}

fn texts(p: &Peer, log: &Id32) -> Vec<String> {
    let mut out: Vec<String> =
        p.store.messages(log, &[1; 16], &p.id, None, 100).unwrap().into_iter().map(|m| m.text).collect();
    out.sort();
    out
}

/// Ana expulsa a Carla con la versión publicada a la hora 110. Lo que
/// Carla escribió antes cuenta; lo que escribe después, no. Da igual el
/// orden de llegada.
#[test]
fn lo_que_escribe_tras_una_expulsion_antigua_no_cuenta() {
    let (mut peers, log) = tres();
    let carla = peers[2].id;
    let uno = act(&mut peers, 2, log, say("uno"), 100);
    let fuera = old(&mut peers[0], log, 110, Payload::MemberRemove { member: carla });
    let dos = act(&mut peers, 2, log, say("dos"), 120);
    let late = [uno, fuera, dos];
    let before = base(&peers[0], &log, &late);
    for order in orders(&late) {
        let o = observer(&peers, &log, &[], &before, &order, 1_000);
        assert!(!o.store.is_member(&log, &carla).unwrap());
        assert_eq!(texts(&o, &log), ["uno"]);
    }
}

/// Carla, expulsada con la versión publicada a la hora 110, da de alta a
/// alguien antes (hora 105) y a otro después (hora 120), sin conocer la
/// expulsión. Solo entra el primero: el segundo no puede volver a entrar ni
/// leer el servidor.
#[test]
fn un_expulsado_antiguo_solo_invita_con_lo_de_antes() {
    let (mut peers, log) = tres();
    let carla = peers[2].id;
    let (antes, despues) = ([71u8; 32], [72u8; 32]);
    let a = act(&mut peers, 2, log, Payload::MemberAdd { member: antes }, 105);
    let fuera = old(&mut peers[0], log, 110, Payload::MemberRemove { member: carla });
    let d = act(&mut peers, 2, log, Payload::MemberAdd { member: despues }, 120);
    let late = [a, fuera, d];
    let before = base(&peers[0], &log, &late);
    for order in orders(&late) {
        let o = observer(&peers, &log, &[], &before, &order, 1_000);
        assert!(o.store.is_member(&log, &antes).unwrap(), "de antes de la expulsión");
        assert!(!o.store.is_member(&log, &despues).unwrap(), "de después de la expulsión");
    }
}

/// Beto es administrador. Crea un canal a la hora 105; Ana le expulsa con
/// la versión publicada, sin cesarle antes, a la hora 110, y luego le
/// vuelve a admitir. Vuelve sin cargo: el canal que crea después no vale,
/// y el de antes sigue.
#[test]
fn una_expulsion_antigua_quita_el_cargo_desde_su_hora() {
    let (mut peers, log) = tres();
    let beto = peers[1].id;
    let seq = peers[0].store.author_seq(&log, &AuthorId::first_of(&beto)).unwrap();
    share(0, &mut peers, log, Payload::MemberRole { member: beto, admin: true, seq }, 50);
    assert!(peers[1].store.is_admin(&log, &beto).unwrap());
    let x = act(&mut peers, 1, log, Payload::ChannelCreate { channel: [41; 16], name: "antes".into() }, 105);
    let fuera = old(&mut peers[0], log, 110, Payload::MemberRemove { member: beto });
    let vuelve = act(&mut peers, 0, log, Payload::MemberAdd { member: beto }, 130);
    let y = act(&mut peers, 1, log, Payload::ChannelCreate { channel: [42; 16], name: "despues".into() }, 140);
    let late = [x, fuera, vuelve, y];
    let before = base(&peers[0], &log, &late);
    for order in orders(&late) {
        let o = observer(&peers, &log, &[], &before, &order, 1_000);
        assert!(o.store.is_member(&log, &beto).unwrap());
        assert!(!o.store.is_admin(&log, &beto).unwrap(), "vuelve sin cargo");
        assert!(o.store.has_channel(&log, &[41; 16]).unwrap(), "lo de antes sigue");
        assert!(!o.store.has_channel(&log, &[42; 16]).unwrap(), "lo de después no vale");
    }
}

/// Ana recibe lo que Carla escribió tras la expulsión antigua y luego la
/// vuelve a firmar: la lista nueva solo conoce lo de antes, así que lo de
/// después sigue sin contar para quien lo reciba todo.
#[test]
fn volver_a_firmar_no_legitima_lo_de_despues() {
    let (mut peers, log) = tres();
    let carla = peers[2].id;
    let uno = act(&mut peers, 2, log, say("uno"), 100);
    for k in keys(&peers, &log) {
        peers[0].store.add_epoch(&log, &k, 100).unwrap();
    }
    deal(&mut peers[0], std::slice::from_ref(&uno), 100);
    old(&mut peers[0], log, 110, Payload::MemberRemove { member: carla });
    let dos = act(&mut peers, 2, log, say("dos"), 120);
    deal(&mut peers[0], std::slice::from_ref(&dos), 120);
    let a = &mut peers[0];
    assert_eq!(a.store.resign_stale(&a.sk, &a.pq, 130).unwrap(), 1);
    assert_eq!(texts(&peers[0], &log), ["uno"]);
    let todo = base(&peers[0], &log, &[]);
    let o = observer(&peers, &log, &[], &todo, &[], 1_000);
    assert_eq!(texts(&o, &log), ["uno"]);
}

/// BAJO 6. Beto tiene dos equipos. Escribe desde el segundo a la hora 100,
/// sale con la versión publicada desde el primero a la hora 110, y vuelve a
/// escribir desde el segundo a la hora 120. Lo de su segundo equipo de antes
/// de salir se conserva; lo de después, no.
#[test]
fn una_salida_antigua_conserva_lo_de_antes_de_todos_sus_equipos() {
    let mut peers = [peer(), peer(), peer()];
    let beto = peers[1].id;
    let claims = vec![
        SignedClaim::root(peers[1].signer(), &root(2)),
        SignedClaim::device(&beto, root(2).signer(), peers[2].signer(), 5),
    ];
    peers[2].id = beto;
    for p in peers.iter_mut() {
        for c in &claims {
            let _ = p.learn(c);
        }
    }
    peers[2].store.set_own_person(&beto);
    let log = srv(&mut peers[..2], &[beto]);
    // El segundo equipo de Beto se pone al día con lo de Ana.
    let ana = peers[0].id;
    peers[2].store.add_pending_join(&log, &[0; 16], &ana, true, &[]).unwrap();
    for k in keys(&peers, &log) {
        peers[2].store.add_epoch(&log, &k, 90).unwrap();
    }
    let todo = base(&peers[0], &log, &[]);
    deal(&mut peers[2], &todo, 90);
    let antes = act(&mut peers, 2, log, say("del portátil"), 100);
    let sale = old(&mut peers[1], log, 110, Payload::MemberLeave);
    let tarde = act(&mut peers, 2, log, say("tarde"), 120);
    let late = [antes, sale, tarde];
    let before = base(&peers[0], &log, &late);
    for order in orders(&late) {
        let o = observer(&peers, &log, &claims, &before, &order, 1_000);
        assert!(!o.store.is_member(&log, &beto).unwrap());
        assert_eq!(texts(&o, &log), ["del portátil"]);
    }
}

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v
}

/// Todos reciben las claves de todos.
fn share_keys(peers: &mut [Peer], log: &Id32, now: u64) {
    let all = keys(peers, log);
    for p in peers.iter_mut() {
        for k in &all {
            p.store.add_epoch(log, k, now).unwrap();
        }
    }
}

/// Revisión de 68ea3d7, MEDIO 2. Carla sale con la versión publicada (sin
/// lista), Ana lo recibe, y Beto, también con la publicada, la readmite
/// antes de que Ana lo vea. Ana abre la nueva y fija la salida: el sello no
/// saca a nadie, así que Carla sigue dentro y lo que escribe al volver
/// cuenta para todos. Con lo de antes, Ana firmaba una expulsión que ganaba
/// al alta.
#[test]
fn fijar_una_salida_antigua_no_echa_a_quien_readmitieron() {
    let (mut peers, log) = tres();
    let carla = peers[2].id;
    let uno = act(&mut peers, 2, log, say("uno"), 100);
    let leave = old(&mut peers[2], log, 110, Payload::MemberLeave);
    share_keys(&mut peers, &log, 110);
    deal(&mut peers[0], &[uno.clone(), leave.clone()], 110);
    deal(&mut peers[1], &[uno, leave], 110);
    let back = old(
        &mut peers[1],
        log,
        120,
        Payload::MemberAdd { member: carla },
    );
    let a = &mut peers[0];
    assert_eq!(
        a.store.resign_stale(&a.sk, &a.pq, 130).unwrap(),
        1,
        "fija la salida"
    );
    assert_eq!(
        a.store.resign_stale(&a.sk, &a.pq, 131).unwrap(),
        0,
        "una vez"
    );
    let mine = base(&peers[0], &log, &[]);
    assert!(
        mine.iter()
            .any(|e| matches!(e.body.payload, Payload::MemberSeal { .. })),
        "es un sello"
    );
    assert!(
        !mine
            .iter()
            .any(|e| e.body.payload == Payload::MemberRemove { member: carla }),
        "no expulsa"
    );
    deal(&mut peers[2], std::slice::from_ref(&back), 125);
    let dos = act(&mut peers, 2, log, say("dos"), 140);
    share_keys(&mut peers, &log, 140);
    deal(&mut peers[0], &[back, dos.clone()], 150);
    assert!(peers[0].store.is_member(&log, &carla).unwrap());
    assert_eq!(sorted(texts(&peers[0], &log)), ["dos", "uno"]);
    let todo = base(&peers[0], &log, &[]);
    let o = observer(&peers, &log, &[], &todo, &[], 1_000);
    assert!(o.store.is_member(&log, &carla).unwrap());
    assert_eq!(sorted(texts(&o, &log)), ["dos", "uno"]);
}

/// Lo mismo con una expulsión antigua de Ana y un alta sin lista posterior
/// de Beto que Ana aún no ha visto al fijarla.
#[test]
fn fijar_una_expulsion_antigua_no_gana_a_un_alta_posterior() {
    let (mut peers, log) = tres();
    let carla = peers[2].id;
    let uno = act(&mut peers, 2, log, say("uno"), 100);
    share_keys(&mut peers, &log, 100);
    deal(&mut peers[0], std::slice::from_ref(&uno), 100);
    let out = old(
        &mut peers[0],
        log,
        110,
        Payload::MemberRemove { member: carla },
    );
    deal(&mut peers[1], &[uno.clone(), out.clone()], 110);
    deal(&mut peers[2], std::slice::from_ref(&out), 110);
    let back = old(
        &mut peers[1],
        log,
        120,
        Payload::MemberAdd { member: carla },
    );
    let a = &mut peers[0];
    assert_eq!(a.store.resign_stale(&a.sk, &a.pq, 130).unwrap(), 1);
    deal(&mut peers[2], std::slice::from_ref(&back), 125);
    let dos = act(&mut peers, 2, log, say("dos"), 140);
    share_keys(&mut peers, &log, 140);
    deal(&mut peers[0], &[back, dos], 150);
    assert!(peers[0].store.is_member(&log, &carla).unwrap());
    assert_eq!(sorted(texts(&peers[0], &log)), ["dos", "uno"]);
    let todo = base(&peers[0], &log, &[]);
    let o = observer(&peers, &log, &[], &todo, &[], 1_000);
    assert_eq!(sorted(texts(&o, &log)), ["dos", "uno"]);
}

/// Revisión de 68ea3d7, punto 3. Carla sale con la versión publicada y
/// Beto, con la nueva, la vuelve a invitar: el alta conoce la salida, así
/// que Carla vuelve sin esperar a que Ana fije nada.
#[test]
fn tras_una_salida_antigua_se_vuelve_a_invitar_sin_el_dueno() {
    let (mut peers, log) = tres();
    let carla = peers[2].id;
    let uno = act(&mut peers, 2, log, say("uno"), 100);
    let leave = old(&mut peers[2], log, 110, Payload::MemberLeave);
    share_keys(&mut peers, &log, 110);
    deal(&mut peers[0], &[uno.clone(), leave.clone()], 110);
    deal(&mut peers[1], &[uno, leave], 110);
    let back = act(
        &mut peers,
        1,
        log,
        Payload::MemberAdd { member: carla },
        120,
    );
    deal(&mut peers[0], std::slice::from_ref(&back), 120);
    assert!(
        peers[0].store.is_member(&log, &carla).unwrap(),
        "vuelve sin que Ana firme"
    );
    deal(&mut peers[2], std::slice::from_ref(&back), 125);
    let dos = act(&mut peers, 2, log, say("dos"), 140);
    share_keys(&mut peers, &log, 140);
    deal(&mut peers[0], std::slice::from_ref(&dos), 150);
    assert_eq!(sorted(texts(&peers[0], &log)), ["dos", "uno"]);
}

/// Revisión de 45b6304, MEDIO 1. Carla escribe con el reloj adelantado, lo
/// corrige, sigue escribiendo e invita a Dora, y sale con la versión
/// publicada antes de alcanzar aquella hora. Fijarlo no esconde nada: ni
/// para Ana ni para un equipo nuevo, y Dora sigue dentro.
#[test]
fn fijar_una_salida_con_el_reloj_adelantado_no_esconde_nada() {
    let (mut peers, log) = tres();
    let (carla, dora) = (peers[2].id, peer().id);
    let evs = [
        act(&mut peers, 2, log, say("adelantado"), 500),
        act(&mut peers, 2, log, say("corregido"), 100),
        act(&mut peers, 2, log, Payload::MemberAdd { member: dora }, 105),
        old(&mut peers[2], log, 110, Payload::MemberLeave),
    ];
    share_keys(&mut peers, &log, 110);
    deal(&mut peers[0], &evs, 600);
    let a = &mut peers[0];
    assert_eq!(a.store.resign_stale(&a.sk, &a.pq, 700).unwrap(), 1);
    assert_eq!(sorted(texts(&peers[0], &log)), ["adelantado", "corregido"]);
    assert!(peers[0].store.is_member(&log, &dora).unwrap());
    let todo = base(&peers[0], &log, &[]);
    let o = observer(&peers, &log, &[], &todo, &[], 1_000);
    assert_eq!(sorted(texts(&o, &log)), ["adelantado", "corregido"]);
    assert!(o.store.is_member(&log, &dora).unwrap());
    assert!(!o.store.is_member(&log, &carla).unwrap());
}

/// Lo mismo con una expulsión y con un veto antiguos de Ana: cuenta lo que
/// Ana ya tenía al firmarlos, y nada de lo que Carla escribe después.
#[test]
fn fijar_una_expulsion_con_el_reloj_adelantado_no_esconde_nada() {
    for ban in [false, true] {
        let (mut peers, log) = tres();
        let carla = peers[2].id;
        let evs = [
            act(&mut peers, 2, log, say("adelantado"), 500),
            act(&mut peers, 2, log, say("corregido"), 100),
        ];
        share_keys(&mut peers, &log, 110);
        deal(&mut peers[0], &evs, 105);
        let out = if ban {
            Payload::MemberBan { member: carla, on: true }
        } else {
            Payload::MemberRemove { member: carla }
        };
        old(&mut peers[0], log, 110, out);
        let tarde = act(&mut peers, 2, log, say("tarde"), 120);
        deal(&mut peers[0], &[tarde], 600);
        let a = &mut peers[0];
        assert_eq!(a.store.resign_stale(&a.sk, &a.pq, 700).unwrap(), 1);
        assert_eq!(a.store.resign_stale(&a.sk, &a.pq, 701).unwrap(), 0);
        assert_eq!(sorted(texts(&peers[0], &log)), ["adelantado", "corregido"], "veto: {ban}");
        let todo = base(&peers[0], &log, &[]);
        let o = observer(&peers, &log, &[], &todo, &[], 1_000);
        assert_eq!(sorted(texts(&o, &log)), ["adelantado", "corregido"], "veto: {ban}");
        assert!(!o.store.is_member(&log, &carla).unwrap());
    }
}

/// Lo que se pierde al fijar una expulsión antigua (regla 7 de `seat`): lo
/// que Carla escribió antes y no le ha llegado a Ana al sellar. Y este caso:
/// lo que le llegó entre la expulsión y el sello, si va detrás de un mensaje
/// con el reloj adelantado.
#[test]
fn de_una_expulsion_antigua_no_cuenta_lo_que_ana_no_tenia_tras_un_adelantado() {
    let (mut peers, log) = tres();
    let carla = peers[2].id;
    let evs = [
        act(&mut peers, 2, log, say("adelantado"), 500),
        act(&mut peers, 2, log, say("corregido"), 100),
    ];
    share_keys(&mut peers, &log, 110);
    old(&mut peers[0], log, 110, Payload::MemberRemove { member: carla });
    deal(&mut peers[0], &evs, 600);
    assert_eq!(texts(&peers[0], &log), ["corregido"]);
    let a = &mut peers[0];
    assert_eq!(a.store.resign_stale(&a.sk, &a.pq, 700).unwrap(), 1);
    assert!(texts(&peers[0], &log).is_empty());
}

/// Quien sale con la versión nueva vuelve con un alta de la publicada firmada
/// después, llegue en el orden que llegue, y puede volver a salir. Con una de
/// antes de salir, no.
#[test]
fn tras_salir_con_la_nueva_vale_un_alta_posterior_de_la_publicada() {
    let (mut peers, log) = tres();
    let carla = peers[2].id;
    // Beto la firma antes de que Carla salga, y a nadie le ha llegado aún.
    let early = old(&mut peers[1], log, 105, Payload::MemberAdd { member: carla });
    let leave = act(&mut peers, 2, log, Payload::MemberLeave, 110);
    deal(&mut peers[1], std::slice::from_ref(&leave), 110);
    deal(&mut peers[0], &[early.clone(), leave.clone()], 110);
    deal(&mut peers[2], std::slice::from_ref(&early), 110);
    for p in &peers {
        assert!(!p.store.is_member(&log, &carla).unwrap(), "con un alta de antes");
    }
    let back = old(&mut peers[1], log, 120, Payload::MemberAdd { member: carla });
    deal(&mut peers[0], std::slice::from_ref(&back), 120);
    deal(&mut peers[2], std::slice::from_ref(&back), 120);
    for p in &peers {
        assert!(p.store.is_member(&log, &carla).unwrap(), "con un alta posterior");
    }
    // Escribe, y a los demás les cuenta.
    let text = act(&mut peers, 2, log, say("de vuelta"), 125);
    share_keys(&mut peers, &log, 125);
    for i in [0, 1] {
        deal(&mut peers[i], std::slice::from_ref(&text), 125);
    }
    assert!(texts(&peers[0], &log).contains(&"de vuelta".to_string()));
    // Y puede volver a salir.
    let again = act(&mut peers, 2, log, Payload::MemberLeave, 130);
    for i in [0, 1] {
        deal(&mut peers[i], std::slice::from_ref(&again), 130);
    }
    for p in &peers {
        assert!(!p.store.is_member(&log, &carla).unwrap(), "sale otra vez");
    }
}

/// A una expulsión o un veto de la versión nueva no les gana la hora de un
/// alta de la publicada, tampoco si quien expulsaron firma después una salida.
#[test]
fn a_una_expulsion_de_la_nueva_no_le_gana_la_hora() {
    for (ban, leaves) in [(false, false), (false, true), (true, false), (true, true)] {
        let (mut peers, log) = tres();
        let carla = peers[2].id;
        let out = if ban {
            Payload::MemberBan { member: carla, on: true }
        } else {
            Payload::MemberRemove { member: carla }
        };
        let out = act(&mut peers, 0, log, out, 110);
        deal(&mut peers[1], std::slice::from_ref(&out), 110);
        let mut evs = Vec::new();
        if leaves {
            // Una salida hecha a mano, que conoce la expulsión.
            let author = AuthorId::first_of(&carla);
            let known = build_known(&peers[0].store.db, &log, &author, &Payload::MemberLeave).unwrap();
            assert!(known.authors.iter().any(|(a, n, _)| *a == out.body.author && *n >= out.body.seq));
            let p = &mut peers[2];
            let seq = p.store.author_seq(&log, &author).unwrap() + 1;
            let body = EventBody { log, author, seq, ts: 115, payload: Payload::MemberLeave };
            evs.push(Event::create_with(&p.sk, &p.pq, None, body, Some(&known)));
        }
        deal(&mut peers[1], &evs, 115);
        evs.push(old(&mut peers[1], log, 120, Payload::MemberAdd { member: carla }));
        deal(&mut peers[0], &evs, 120);
        assert!(!peers[0].store.is_member(&log, &carla).unwrap(), "veto {ban}, salida {leaves}");
    }
}
