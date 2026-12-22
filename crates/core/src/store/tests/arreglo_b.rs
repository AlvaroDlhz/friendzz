//! Arreglo B de la segunda revisión: ALTO B (la huella de las órdenes no
//! incluía desde cuándo era cada uno administrador), ALTO C (lo de quien
//! tuvo un alta se guardaba sin tope) y BAJO 5 (tope de la lista guardada
//! de cada orden). Las pruebas de ALTO B, ALTO C y BAJO 5 fallan con el
//! código anterior; `lo_citado_se_guarda_aunque_pase_del_margen` comprueba
//! que el tope no rompe lo que ya funcionaba.

use super::*;

/// Ana es la dueña; los de `members`, miembros.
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
/// vuelve a dar.
fn deal(to: &mut Peer, events: &[Event], now: u64) {
    let mut queue: Vec<Event> = events.iter().map(|e| Event::verify(e.raw.clone()).unwrap()).collect();
    loop {
        let before = queue.len();
        queue.retain(|ev| {
            let out = to.store.ingest(ev, &to.id, now).unwrap();
            matches!(out, Ingest::NotReady | Ingest::Rejected)
        });
        if queue.len() == before {
            break;
        }
    }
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

/// ALTO B. Ana nombra a Beto. Beto borra el artículo de Carla y luego
/// escribe un mensaje. Ana, conociéndolo todo, le cesa. Si el cese llega
/// antes que lo que cita, al llegar el mensaje solo cambia desde cuándo
/// deja Beto de ser administrador: tiene que volver a escribirse, y el
/// artículo acaba borrado igual que si todo llega en orden.
#[test]
fn un_cese_que_llega_antes_no_deja_viejo_quien_era_administrador() {
    let (mut peers, log) = server(3, &[1, 2]);
    let beto = peers[1].id;
    let c = [1u8; 16];
    let articulo = act(
        &mut peers,
        2,
        log,
        Payload::WikiAdd { channel: c, title: "Normas".into(), body: "Sé amable.".into() },
        20,
    );
    deal(&mut peers[1], std::slice::from_ref(&articulo), 20);
    let seq = peers[0].store.author_seq(&log, &AuthorId::first_of(&beto)).unwrap();
    let nombra = act(&mut peers, 0, log, Payload::MemberRole { member: beto, admin: true, seq }, 21);
    deal(&mut peers[1], std::slice::from_ref(&nombra), 21);
    let borra = act(&mut peers, 1, log, Payload::WikiDelete { target: articulo.id }, 22);
    let mensaje = act(&mut peers, 1, log, say(c, "hola"), 23);
    deal(&mut peers[0], &[articulo.clone(), borra.clone(), mensaje.clone()], 24);
    let seq = peers[0].store.author_seq(&log, &AuthorId::first_of(&beto)).unwrap();
    let cese = act(&mut peers, 0, log, Payload::MemberRole { member: beto, admin: false, seq }, 25);
    let base: Vec<Event> = all(&peers[0], &log)
        .into_iter()
        .filter(|e| ![borra.id, mensaje.id, cese.id].contains(&e.id))
        .collect();
    let ordenes = [
        // Equipo M: todo en orden.
        vec![borra.clone(), mensaje.clone(), cese.clone()],
        // Equipo N: el cese antes que lo que cita.
        vec![cese.clone(), borra.clone(), mensaje.clone()],
    ];
    for (i, orden) in ordenes.iter().enumerate() {
        let mut o = observer(&peers, &log);
        deal(&mut o, &base, 30);
        assert!(o.store.wiki_info(&log, &articulo.id).unwrap().is_some(), "orden {i}: el artículo llega");
        for ev in orden {
            deal(&mut o, std::slice::from_ref(ev), 31);
        }
        o.store.apply_pending(&log, 32).unwrap();
        assert!(
            o.store.wiki_info(&log, &articulo.id).unwrap().is_none(),
            "orden {i}: Beto lo borró siendo administrador"
        );
        assert!(!o.store.can_manage(&log, &beto).unwrap(), "orden {i}");
    }
}

/// ALTO C. Ana expulsa a Beto conociendo lo suyo. Beto, sin enterarse,
/// sigue escribiendo. De eso solo se guarda hasta su corte más el margen;
/// lo demás no entra. Si Ana le vuelve a dar de alta, entra lo que faltaba.
#[test]
fn lo_de_un_expulsado_se_guarda_con_tope() {
    let (mut peers, log) = server(2, &[1]);
    let beto = peers[1].id;
    let autor = AuthorId::first_of(&beto);
    let c = [1u8; 16];
    let antes = act(&mut peers, 1, log, say(c, "antes"), 20);
    deal(&mut peers[0], std::slice::from_ref(&antes), 20);
    act(&mut peers, 0, log, Payload::MemberRemove { member: beto }, 21);
    assert!(!peers[0].store.is_member(&log, &beto).unwrap());
    let corte = peers[0].store.author_seq(&log, &autor).unwrap();
    assert_eq!(corte, 1);
    let despues: Vec<Event> =
        (0..BEYOND + 6).map(|i| act(&mut peers, 1, log, say(c, &format!("d{i}")), 22 + i)).collect();
    let me = peers[0].id;
    let mut guardados = 0;
    for ev in &despues {
        let ev = Event::verify(ev.raw.clone()).unwrap();
        if matches!(peers[0].store.ingest(&ev, &me, 40).unwrap(), Ingest::Applied(_)) {
            guardados += 1;
        }
    }
    assert_eq!(guardados, BEYOND, "solo hasta el margen");
    assert_eq!(peers[0].store.author_seq(&log, &autor).unwrap(), corte + BEYOND);
    // Vuelve a contar: entra lo que faltaba.
    act(&mut peers, 0, log, Payload::MemberAdd { member: beto }, 200);
    assert!(peers[0].store.is_member(&log, &beto).unwrap());
    deal(&mut peers[0], &despues, 201);
    assert_eq!(peers[0].store.author_seq(&log, &autor).unwrap(), corte + BEYOND + 6);
}

/// ALTO C. Un alta firmada por un expulsado se guarda (está dentro de su
/// margen), pero no vale y nadie que cuente la cita: lo de quien da de alta
/// no se guarda.
#[test]
fn el_alta_de_un_expulsado_no_guarda_lo_del_invitado() {
    let (mut peers, log) = server(2, &[1]);
    let beto = peers[1].id;
    let zoe = peer();
    act(&mut peers, 0, log, Payload::MemberRemove { member: beto }, 20);
    let invita = act(&mut peers, 1, log, Payload::MemberAdd { member: zoe.id }, 21);
    let me = peers[0].id;
    let invita = Event::verify(invita.raw.clone()).unwrap();
    assert!(
        matches!(peers[0].store.ingest(&invita, &me, 30).unwrap(), Ingest::Applied(_)),
        "lo de Beto entra hasta su tope"
    );
    assert!(!peers[0].store.is_member(&log, &zoe.id).unwrap());
    let hola = own(&zoe, log, None, 1, say([1; 16], "hola"));
    assert!(matches!(peers[0].store.ingest(&hola, &me, 31).unwrap(), Ingest::NotReady));
    assert_eq!(peers[0].store.author_seq(&log, &AuthorId::first_of(&zoe.id)).unwrap(), 0);
}

/// ALTO 2 sigue arreglado. Beto escribe más que el margen y Ana le expulsa
/// conociéndolo todo. A un equipo nuevo le llega la expulsión antes que lo
/// que cita: lo citado se guarda entero, aunque pase del margen.
#[test]
fn lo_citado_se_guarda_aunque_pase_del_margen() {
    let (mut peers, log) = server(2, &[1]);
    let beto = peers[1].id;
    let c = [1u8; 16];
    let escrito: Vec<Event> =
        (0..BEYOND + 10).map(|i| act(&mut peers, 1, log, say(c, &format!("m{i}")), 20 + i)).collect();
    deal(&mut peers[0], &escrito, 200);
    let echa = act(&mut peers, 0, log, Payload::MemberRemove { member: beto }, 201);
    let ids: Vec<Id32> = escrito.iter().map(|e| e.id).chain([echa.id]).collect();
    let base: Vec<Event> = all(&peers[0], &log).into_iter().filter(|e| !ids.contains(&e.id)).collect();
    let mut o = observer(&peers, &log);
    deal(&mut o, &base, 210);
    deal(&mut o, std::slice::from_ref(&echa), 210);
    assert!(!o.store.is_member(&log, &beto).unwrap());
    deal(&mut o, &escrito, 211);
    assert_eq!(o.store.author_seq(&log, &AuthorId::first_of(&beto)).unwrap(), BEYOND + 10);
}

/// BAJO 5. De la lista de una orden solo se guardan los primeros
/// `MAX_KNOWN_KEPT` autores, por posición, aunque los de detrás existan.
#[test]
fn de_una_lista_solo_se_guardan_los_primeros() {
    let (mut peers, log) = server(2, &[1]);
    let beto = peers[1].id;
    let author = AuthorId::first_of(&beto);
    let ana = AuthorId::first_of(&peers[0].id);
    let seq = peers[1].store.author_seq(&log, &author).unwrap() + 1;
    let mut authors: Vec<(AuthorId, u64, [u8; 32])> = (0..MAX_KNOWN_KEPT as u32)
        .map(|i| (AuthorId(crypto::derive("x", &i.to_le_bytes())), 5, [0; 32]))
        .collect();
    // Detrás, un autor que sí existe: Ana, con su primer evento.
    let chain = chain_at(&peers[0].store.db, &log, &ana, 1).unwrap().unwrap();
    authors.push((ana, 1, chain));
    let known = Known { authors };
    let body = EventBody { log, author, seq, ts: 50, payload: Payload::ChannelRename { channel: [1; 16], name: "x".into() } };
    let ev = Event::create_with(&peers[1].sk, &peers[1].pq, None, body, Some(&known));
    let me = peers[0].id;
    assert!(matches!(peers[0].store.ingest(&ev, &me, 60).unwrap(), Ingest::Applied(_)));
    let count = |sql: &str| -> i64 {
        peers[0].store.db.query_row(sql, params![author.0, ana.0], |r| r.get(0)).unwrap()
    };
    assert_eq!(count("SELECT COUNT(*) FROM known WHERE signer = ?1 AND author = ?2"), 0, "Ana va detrás del tope");
    assert_eq!(
        count("SELECT COUNT(*) FROM known WHERE signer = ?1 AND author != ?2"),
        MAX_KNOWN_KEPT as i64
    );
}
