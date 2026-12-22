//! Lo que encontró la revisión de los bloques 1 y 2. Cada prueba falla con el
//! código de `e59e543` y pasa con el arreglo.

use super::*;

/// Ana es la dueña; los demás, `others` de `peers`, miembros.
fn server(n: usize, members: &[usize]) -> (Vec<Peer>, Id32) {
    let mut peers: Vec<Peer> = (0..n).map(|_| peer()).collect();
    let others: Vec<Id32> = members.iter().map(|i| peers[*i].id).collect();
    let log = srv(&mut peers, &others);
    (peers, log)
}

/// `i` lo hace con su equipo, al día con el servidor; nadie más se entera.
fn act(peers: &mut [Peer], i: usize, log: Id32, payload: Payload, ts: u64) -> Event {
    let p = &mut peers[i];
    p.store.mark_caught_up(&log).unwrap();
    p.store.append(&p.sk, &p.pq, log, payload, ts).unwrap().0
}

/// Las claves de todos, para poder leerlo todo.
fn keys_of(peers: &[Peer], log: &Id32) -> Vec<Key> {
    let mut out = Vec::new();
    for p in peers {
        let mut q = p.store.db.prepare("SELECT key FROM epochs WHERE log = ?1").unwrap();
        out.extend(q.query_map(params![log], |r| r.get::<_, Key>(0)).unwrap().map(|k| k.unwrap()));
    }
    out
}

/// `to` recibe esos eventos en ese orden; lo que no podía entrar se le
/// vuelve a dar. Devuelve lo que cambió con el último que se aplicó.
fn deal(to: &mut Peer, events: &[Event], now: u64) -> Option<Changes> {
    let mut queue: Vec<Event> = events.iter().map(|e| Event::verify(e.raw.clone()).unwrap()).collect();
    let mut last = None;
    loop {
        let before = queue.len();
        queue.retain(|ev| match to.store.ingest(ev, &to.id, now).unwrap() {
            Ingest::Applied(a) => {
                if let Some(c) = a.changes {
                    last = Some(*c);
                }
                false
            }
            other => matches!(other, Ingest::NotReady | Ingest::Rejected),
        });
        if queue.len() == before {
            break;
        }
    }
    last
}

/// Todo lo que tiene `p` de ese servidor.
fn all(p: &Peer, log: &Id32) -> Vec<Event> {
    p.store.events_after(log, &[]).unwrap().into_iter().map(|raw| Event::verify(raw).unwrap()).collect()
}

/// Un equipo nuevo, invitado por Ana, con todas las claves.
fn observer(peers: &[Peer], log: &Id32) -> Peer {
    let mut p = peer();
    p.store.add_pending_join(log, &[0; 16], &peers[0].id, true, &[]).unwrap();
    for key in keys_of(peers, log) {
        p.store.add_epoch(log, &key, 10).unwrap();
    }
    p
}

fn say(channel: ChannelId, text: &str) -> Payload {
    Payload::Message { channel, text: text.into() }
}

fn texts(p: &Peer, log: &Id32, channel: &ChannelId) -> Vec<String> {
    let mut out: Vec<String> =
        p.store.messages(log, channel, &p.id, None, 100).unwrap().into_iter().map(|m| m.text).collect();
    out.sort();
    out
}

fn gone(p: &Peer, log: &Id32) -> bool {
    p.store.db.query_row("SELECT gone FROM logs WHERE id = ?1", params![log], |r| r.get::<_, i64>(0)).unwrap() != 0
}

/// ALTO 1 y MEDIO 3. Beto invita a Zoe y escribe; Ana le expulsa conociendo
/// todo. A Zoe le llega la expulsión antes que lo que cita: queda fuera un
/// momento, y vuelve al llegar lo que faltaba. Lo que la deja fuera y la
/// devuelve se dice como cambio, no por el evento que llega.
#[test]
fn quedar_fuera_un_momento_se_deshace() {
    let (mut peers, log) = server(3, &[1]);
    let (beto, zoe) = (peers[1].id, peers[2].id);
    let invita = act(&mut peers, 1, log, Payload::MemberAdd { member: zoe }, 20);
    deal(&mut peers[2], std::slice::from_ref(&invita), 20);
    assert!(peers[2].store.is_member(&log, &zoe).unwrap());
    let mut escrito = vec![invita];
    for i in 0..3 {
        escrito.push(act(&mut peers, 1, log, say([1; 16], &format!("m{i}")), 21 + i));
    }
    deal(&mut peers[0], &escrito, 30);
    let echa = act(&mut peers, 0, log, Payload::MemberRemove { member: beto }, 31);
    let cambio = deal(&mut peers[2], std::slice::from_ref(&echa), 32).expect("cambia algo");
    assert_eq!(cambio.me, Some(false), "fuera, de momento");
    assert!(!cambio.expelled, "no la expulsan a ella");
    assert!(gone(&peers[2], &log));
    // Llega lo que citaba la expulsión: el alta de Zoe vale.
    let cambio = deal(&mut peers[2], &escrito[1..], 33).expect("cambia algo");
    assert_eq!(cambio.me, Some(true));
    assert!(peers[2].store.is_member(&log, &zoe).unwrap());
    assert!(!gone(&peers[2], &log), "el servidor vuelve");
}

/// ALTO 1 y MEDIO 5. Beto, administrador, crea un canal y escribe en él;
/// Carla también. Ana le cesa conociendo el canal. Llegue como llegue, el
/// canal vale y lo de Carla sigue ahí, también si el cese llega antes que
/// lo que cita.
#[test]
fn un_cese_que_conoce_el_canal_no_lo_quita() {
    let (mut peers, log) = server(3, &[1, 2]);
    let beto = peers[1].id;
    let seq = peers[0].store.author_seq(&log, &AuthorId::first_of(&beto)).unwrap();
    let nombra = act(&mut peers, 0, log, Payload::MemberRole { member: beto, admin: true, seq }, 20);
    deal(&mut peers[1], std::slice::from_ref(&nombra), 20);
    let c = [9u8; 16];
    let canal = act(&mut peers, 1, log, Payload::ChannelCreate { channel: c, name: "c".into() }, 21);
    let b1 = act(&mut peers, 1, log, say(c, "beto 1"), 22);
    let b2 = act(&mut peers, 1, log, say(c, "beto 2"), 23);
    deal(&mut peers[2], std::slice::from_ref(&canal), 24);
    let carla = act(&mut peers, 2, log, say(c, "carla"), 25);
    deal(&mut peers[0], &[canal.clone(), b1.clone(), b2.clone(), carla.clone()], 26);
    let seq = peers[0].store.author_seq(&log, &AuthorId::first_of(&beto)).unwrap();
    let cese = act(&mut peers, 0, log, Payload::MemberRole { member: beto, admin: false, seq }, 27);
    let base: Vec<Event> = all(&peers[0], &log)
        .into_iter()
        .filter(|e| ![canal.id, b1.id, b2.id, carla.id, cese.id].contains(&e.id))
        .collect();
    let ordenes = [
        vec![canal.clone(), b1.clone(), b2.clone(), carla.clone(), cese.clone()],
        vec![canal.clone(), carla.clone(), cese.clone(), b1.clone(), b2.clone()],
        vec![cese.clone(), canal.clone(), carla.clone(), b1.clone(), b2.clone()],
    ];
    for (i, orden) in ordenes.iter().enumerate() {
        let mut o = observer(&peers, &log);
        deal(&mut o, &base, 30);
        // El cese llega antes que lo que cita: el canal deja de valer un
        // momento, pero lo de Carla vuelve con él.
        deal(&mut o, &orden[..3], 30);
        deal(&mut o, &orden[3..], 30);
        o.store.apply_pending(&log, 30).unwrap();
        assert!(o.store.has_channel(&log, &c).unwrap(), "orden {i}");
        assert_eq!(texts(&o, &log, &c), ["beto 1", "beto 2", "carla"], "orden {i}");
        assert!(!o.store.can_manage(&log, &beto).unwrap(), "orden {i}");
    }
}

/// ALTO 3. Con la versión publicada: Ana nombra a Beto, Beto crea un canal e
/// invita a Zoe, Carla escribe en el canal y Ana expulsa a Beto, sin listas.
/// La expulsión saca a Beto, pero no retira nada de lo que hizo.
#[test]
fn una_expulsion_antigua_no_retira_canales_ni_altas() {
    let (ana, beto, carla, zoe) = (peer(), peer(), peer(), peer());
    let nonce = [8u8; 16];
    let log = server_log_id(&ana.id, &nonce);
    let c = [9u8; 16];
    let eventos = [
        own(&ana, log, None, 1, Payload::ServerCreate { name: "S".into(), nonce }),
        own(&ana, log, None, 2, Payload::MemberAdd { member: beto.id }),
        own(&ana, log, None, 3, Payload::MemberAdd { member: carla.id }),
        own(&ana, log, None, 4, Payload::MemberRole { member: beto.id, admin: true, seq: 0 }),
        own(&beto, log, None, 1, Payload::ChannelCreate { channel: c, name: "c".into() }),
        own(&beto, log, None, 2, Payload::MemberAdd { member: zoe.id }),
        own(&carla, log, None, 1, say(c, "carla")),
        own(&ana, log, None, 5, Payload::MemberRemove { member: beto.id }),
    ];
    let mut p = peer();
    p.store.add_pending_join(&log, &[0; 16], &ana.id, true, &[]).unwrap();
    deal(&mut p, &eventos, 99);
    assert!(!p.store.is_member(&log, &beto.id).unwrap());
    assert!(p.store.is_member(&log, &zoe.id).unwrap(), "su invitación sigue");
    assert!(p.store.has_channel(&log, &c).unwrap(), "su canal sigue");
    assert_eq!(texts(&p, &log, &c), ["carla"]);
}

/// ALTO 4. Lo que una orden dice conocer de autores que no existen se guarda
/// con tope.
#[test]
fn los_autores_inventados_se_guardan_con_tope() {
    let (mut peers, log) = server(2, &[1]);
    let beto = peers[1].id;
    let author = AuthorId::first_of(&beto);
    let seq = peers[1].store.author_seq(&log, &author).unwrap() + 1;
    let known = Known { authors: (0..MAX_KNOWN as u32).map(|i| (AuthorId(crypto::derive("x", &i.to_le_bytes())), 5, [0; 32])).collect() };
    let body = EventBody { log, author, seq, ts: 50, payload: Payload::ChannelRename { channel: [1; 16], name: "x".into() } };
    let ev = Event::create_with(&peers[1].sk, &peers[1].pq, None, body, Some(&known));
    let me = peers[0].id;
    assert!(matches!(peers[0].store.ingest(&ev, &me, 60).unwrap(), Ingest::Applied(_)));
    let rows: i64 = peers[0]
        .store
        .db
        .query_row("SELECT COUNT(*) FROM known WHERE signer = ?1", params![author.0], |r| r.get(0))
        .unwrap();
    assert_eq!(rows, MAX_KNOWN_KEPT as i64);
}

/// ALTO 4 y MEDIO 3. En una tanda las órdenes se recalculan una vez, al
/// acabarla, y dicen qué cambió y qué vale.
#[test]
fn una_tanda_recalcula_una_vez() {
    let (mut peers, log) = server(3, &[1]);
    let zoe = peers[2].id;
    let alta = act(&mut peers, 0, log, Payload::MemberAdd { member: zoe }, 20);
    let canal = act(&mut peers, 0, log, Payload::ChannelCreate { channel: [5; 16], name: "c".into() }, 21);
    let p = &mut peers[1];
    p.store.begin_batch();
    for ev in [&alta, &canal] {
        let ev = Event::verify(ev.raw.clone()).unwrap();
        match p.store.ingest(&ev, &p.id, 30).unwrap() {
            Ingest::Applied(a) => assert!(a.deferred && !a.effective && a.changes.is_none()),
            other => panic!("{other:?}"),
        }
    }
    assert!(!p.store.is_member(&log, &zoe).unwrap(), "aún no");
    let me = p.id;
    let done = p.store.end_batch(&me);
    assert_eq!(done.len(), 1);
    assert_eq!(done[0].valid.len(), 2, "las dos valen");
    let changes = done[0].changes.as_ref().unwrap();
    assert_eq!(changes.joined, [zoe]);
    assert!(changes.channels_new);
    assert!(p.store.is_member(&log, &zoe).unwrap());
    assert!(p.store.has_channel(&log, &[5; 16]).unwrap());
}

/// MEDIO 1. Beto escribe desde su segundo equipo y sale desde el primero:
/// lo que escribió sigue contando, también si la salida llega antes.
#[test]
fn salir_desde_un_equipo_no_retira_lo_de_los_demas() {
    let (mut peers, log) = server(3, &[1]);
    let beto = peers[1].id;
    let segundo = &peers[2];
    let by = By::new(&beto, DeviceId(segundo.id), segundo.pq.public()).unwrap();
    let dice = own(segundo, log, Some(by), 1, say([1; 16], "desde el otro"));
    deal(&mut peers[1], std::slice::from_ref(&dice), 20);
    let sale = act(&mut peers, 1, log, Payload::MemberLeave, 21);
    for orden in [[dice.clone(), sale.clone()], [sale.clone(), dice.clone()]] {
        let mut o = observer(&peers, &log);
        deal(&mut o, &all(&peers[0], &log), 30);
        deal(&mut o, &orden, 30);
        assert!(!o.store.is_member(&log, &beto).unwrap());
        assert_eq!(texts(&o, &log, &[1; 16]), ["desde el otro"], "lo de su otro equipo sigue");
    }
}

/// MEDIO 2. Dos silencios de Ana a la misma persona con la misma hora: gana
/// el de número mayor, lleguen como lleguen.
#[test]
fn dos_silencios_a_la_misma_hora() {
    let (peers, log) = server(2, &[1]);
    let (ana, beto) = (&peers[0], peers[1].id);
    let author = AuthorId::first_of(&ana.id);
    let seq = ana.store.author_seq(&log, &author).unwrap();
    let mute = |seq, until| {
        let body = EventBody { log, author, seq, ts: 500, payload: Payload::MemberMute { member: beto, until } };
        Event::create_with(&ana.sk, &ana.pq, None, body, Some(&Known::default()))
    };
    let (uno, dos) = (mute(seq + 1, 9_000), mute(seq + 2, 7_000));
    for orden in [[uno.clone(), dos.clone()], [dos.clone(), uno.clone()]] {
        let mut o = observer(&peers, &log);
        deal(&mut o, &all(ana, &log), 30);
        deal(&mut o, &orden, 30);
        let until: i64 = o.store.db.query_row("SELECT until FROM mutes WHERE at = 500", [], |r| r.get(0)).unwrap();
        assert_eq!(until, 7_000);
    }
}

/// MEDIO 3. Al alta se le sigue diciendo si tuvo efecto.
#[test]
fn un_alta_dice_que_tuvo_efecto() {
    let (mut peers, log) = server(3, &[1]);
    let zoe = peers[2].id;
    let alta = act(&mut peers, 0, log, Payload::MemberAdd { member: zoe }, 20);
    let ev = Event::verify(alta.raw.clone()).unwrap();
    let p = &mut peers[1];
    match p.store.ingest(&ev, &p.id, 30).unwrap() {
        Ingest::Applied(a) => {
            assert!(a.effective);
            assert_eq!(a.changes.unwrap().joined, [zoe]);
        }
        other => panic!("{other:?}"),
    }
}

/// BAJO 1. Un miembro firma su primer evento como si creara el servidor: no
/// pasa a ser el dueño.
#[test]
fn un_miembro_no_crea_el_servidor_de_otro() {
    let (peers, log) = server(2, &[1]);
    let beto = &peers[1];
    let falso = own(beto, log, None, 1, Payload::ServerCreate { name: "mío".into(), nonce: [3; 16] });
    let mut o = observer(&peers, &log);
    deal(&mut o, &all(&peers[0], &log), 30);
    deal(&mut o, std::slice::from_ref(&falso), 30);
    let orders = load_orders(&o.store.db, &log).unwrap();
    assert!(!orders.iter().any(|x| x.person == beto.id && matches!(x.payload, Payload::ServerCreate { .. })));
    assert_eq!(o.store.log_info(&log).unwrap().unwrap().owner, Some(peers[0].id));
}

/// BAJO 2. Beto sale a la vez que Ana le nombra; Ana le vuelve a admitir. No
/// vuelve con el cargo, lleguen como lleguen.
#[test]
fn salir_gana_a_un_nombramiento_a_la_vez() {
    let (mut peers, log) = server(2, &[1]);
    let beto = peers[1].id;
    let seq = peers[0].store.author_seq(&log, &AuthorId::first_of(&beto)).unwrap();
    let nombra = act(&mut peers, 0, log, Payload::MemberRole { member: beto, admin: true, seq }, 20);
    let sale = act(&mut peers, 1, log, Payload::MemberLeave, 20);
    deal(&mut peers[0], std::slice::from_ref(&sale), 21);
    let vuelve = act(&mut peers, 0, log, Payload::MemberAdd { member: beto }, 22);
    for orden in [
        [nombra.clone(), sale.clone(), vuelve.clone()],
        [sale.clone(), nombra.clone(), vuelve.clone()],
    ] {
        let mut o = observer(&peers, &log);
        let base: Vec<Event> =
            all(&peers[0], &log).into_iter().filter(|e| ![nombra.id, sale.id, vuelve.id].contains(&e.id)).collect();
        deal(&mut o, &base, 30);
        deal(&mut o, &orden, 30);
        assert!(o.store.is_member(&log, &beto).unwrap());
        assert!(!o.store.can_manage(&log, &beto).unwrap(), "vuelve sin cargo");
    }
}

/// BAJO 3. Sin listas y con el reloj de Ana hacia atrás: A1 (hora 100), A2
/// (hora 50) y B (hora 75) sobre lo mismo. Gana lo último de Ana, A2, sin
/// corros.
#[test]
fn un_reloj_hacia_atras_no_forma_corros() {
    let (ana, beto) = (peer(), peer());
    let nonce = [8u8; 16];
    let log = server_log_id(&ana.id, &nonce);
    let c = [9u8; 16];
    let at = |p: &Peer, seq, ts, payload| {
        let body = EventBody { log, author: AuthorId::first_of(&p.id), seq, ts, payload };
        Event::create(&p.sk, &p.pq, None, body)
    };
    let rename = |name: &str| Payload::ChannelRename { channel: c, name: name.into() };
    let eventos = [
        own(&ana, log, None, 1, Payload::ServerCreate { name: "S".into(), nonce }),
        own(&ana, log, None, 2, Payload::MemberAdd { member: beto.id }),
        own(&ana, log, None, 3, Payload::MemberRole { member: beto.id, admin: true, seq: 0 }),
        own(&ana, log, None, 4, Payload::ChannelCreate { channel: c, name: "c".into() }),
        at(&ana, 5, 100, rename("a1")),
        at(&ana, 6, 50, rename("a2")),
        at(&beto, 1, 75, rename("b")),
    ];
    let mut p = peer();
    p.store.add_pending_join(&log, &[0; 16], &ana.id, true, &[]).unwrap();
    deal(&mut p, &eventos, 99);
    let name: String =
        p.store.db.query_row("SELECT name FROM channels WHERE id = ?1", params![c], |r| r.get(0)).unwrap();
    assert_eq!(name, "a2");
}
