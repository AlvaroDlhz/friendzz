//! Arreglo G de la revisión: una cesión solo vale si cita en su lista la
//! respuesta de quien recibe el servidor, para que esa respuesta se guarde
//! en todos los equipos aunque esa persona esté fuera (si no, unos equipos
//! la guardan y otros no, y cada uno ve a un dueño distinto). También
//! BAJO 9 (lo de un expulsado, con dos equipos que lo reciben en órdenes
//! distintos) y el caso de la salida, pendiente de decidir.

use super::*;
use crate::account::{Act, ServerAct};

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

/// La declaración `Root` de alguien, como va dentro de un evento.
fn claim_of(p: &Peer, n: u8) -> Vec<u8> {
    postcard::to_stdvec(&SignedClaim::root(p.signer(), &root(n))).unwrap()
}

/// Lo que decide Ana (equipo 0) con su principal `n`.
fn act_of(peers: &[Peer], log: Id32, n: u8, turn: u32, prev: Id32, act: Act) -> Payload {
    let ana = peers[0].id;
    let body = ServerAct { server: log, owner: ana, turn, pen: AuthorId::first_of(&ana), prev, act };
    let signed = body.sign(&root(n));
    Payload::ServerAct { body: signed.body, sig: signed.sig, pq_sig: signed.pq_sig }
}

fn owner(p: &Peer, log: &Id32) -> Option<Id32> {
    p.store.log_info(log).unwrap().unwrap().owner
}

/// Lo que se ve de un servidor: los mensajes del canal general (autor y
/// texto), los miembros (con su cargo) y hasta dónde cuenta lo de quien
/// está fuera (los cortes).
type Foto = (Vec<(String, String)>, Vec<(String, bool, bool)>, Vec<(Vec<u8>, i64)>);

fn foto(o: &Peer, log: &Id32) -> Foto {
    // Ordenados: la hora que se enseña es la firmada o la de llegada si es
    // anterior, así que el orden en pantalla puede variar entre equipos;
    // lo que tiene que coincidir es qué se ve.
    let mut mensajes: Vec<(String, String)> = o
        .store
        .messages(log, &[1u8; 16], &o.id, None, 1000)
        .unwrap()
        .into_iter()
        .map(|m| (m.author, m.text))
        .collect();
    mensajes.sort();
    let mut miembros: Vec<(String, bool, bool)> = o
        .store
        .members(log, &o.id, 0, |_: &Id32| false)
        .unwrap()
        .into_iter()
        .map(|m| (m.id, m.is_owner, m.is_admin))
        .collect();
    miembros.sort();
    let mut cortes: Vec<(Vec<u8>, i64)> = Vec::new();
    {
        let mut q = o.store.db.prepare("SELECT author, upto FROM reach WHERE log = ?1 ORDER BY author").unwrap();
        let rows = q.query_map(params![log], |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, i64>(1)?))).unwrap();
        cortes.extend(rows.map(|x| x.unwrap()));
    }
    (mensajes, miembros, cortes)
}

/// La lista de una cesión pone la primera la respuesta de quien recibe el
/// servidor, por delante de un administrador que escribió después (antes
/// iba detrás de él, y con muchos autores podía quedarse fuera del tope).
#[test]
fn la_cesion_cita_la_respuesta_la_primera() {
    let mut peers: Vec<Peer> = (0..3).map(|_| peer()).collect();
    let (ana, beto, carla) = (peers[0].id, peers[1].id, peers[2].id);
    let log = srv(&mut peers, &[beto, carla]);
    let claim = claim_of(&peers[0], 1);
    share(0, &mut peers, log, Payload::OwnerRoot { claim }, 30);
    let seq = peers[0].store.author_seq(&log, &AuthorId::first_of(&carla)).unwrap();
    share(0, &mut peers, log, Payload::MemberRole { member: carla, admin: true, seq }, 31);
    let (offer, _) = share(0, &mut peers, log, Payload::OwnerOffer { to: Some(beto) }, 32);
    let claim = claim_of(&peers[1], 2);
    let (answer, _) = share(1, &mut peers, log, Payload::OwnerAnswer { offer, claim: Some(claim) }, 33);
    // Carla, administradora, da una orden después de la respuesta.
    share(2, &mut peers, log, Payload::ChannelRename { channel: [1; 16], name: "charla".into() }, 34);
    let beto_a = AuthorId::first_of(&beto);
    let answer_seq: i64 = peers[0]
        .store
        .db
        .query_row("SELECT seq FROM events WHERE log = ?1 AND id = ?2", params![log, answer], |r| r.get(0))
        .unwrap();
    let last = peers[0].store.last_of(&log, &ana).unwrap();
    let pass = act_of(&peers, log, 1, 0, [0; 32], Act::Pass { to: beto, answer, last });
    let ana_a = AuthorId::first_of(&ana);
    let known = build_known(&peers[0].store.db, &log, &ana_a, &pass).unwrap();
    assert_eq!(known.authors.first().map(|x| (x.0, x.1)), Some((beto_a, answer_seq as u64)));
    let (pass_id, _) = share(0, &mut peers, log, pass, 35);
    let pass_seq: i64 = peers[2]
        .store
        .db
        .query_row("SELECT seq FROM events WHERE log = ?1 AND id = ?2", params![log, pass_id], |r| r.get(0))
        .unwrap();
    for p in &peers {
        assert_eq!(owner(p, &log), Some(beto));
        let upto: i64 = p
            .store
            .db
            .query_row(
                "SELECT upto FROM known WHERE log = ?1 AND signer = ?2 AND seq = ?3 AND author = ?4",
                params![log, ana_a.0, pass_seq, beto_a.0],
                |r| r.get(0),
            )
            .unwrap();
        assert!(upto >= answer_seq, "la cesión cita la respuesta");
    }
}

/// Dani, administrador, expulsa a Beto sin conocer nada suyo. Beto, sin
/// enterarse, escribe más que el margen y acepta la propuesta de Ana. A Ana
/// le llega todo eso antes que la expulsión, así que lo guarda, y cede el
/// servidor con una lista que no cita la respuesta (como si no hubiera
/// cabido). Un equipo que recibe lo de Beto antes que la expulsión guarda
/// la respuesta; otro que recibe antes la expulsión, no. Antes, el primero
/// veía a Beto de dueño y el segundo a Ana; ahora la cesión no vale en
/// ninguno, porque no cita la respuesta.
#[test]
fn una_cesion_que_no_cita_la_respuesta_no_vale_en_ningun_equipo() {
    let (mut peers, log) = server(3, &[1, 2]);
    let (ana, beto, dani) = (peers[0].id, peers[1].id, peers[2].id);
    let c = [1u8; 16];
    let claim = claim_of(&peers[0], 1);
    act(&mut peers, 0, log, Payload::OwnerRoot { claim }, 30);
    let seq = peers[0].store.author_seq(&log, &AuthorId::first_of(&dani)).unwrap();
    act(&mut peers, 0, log, Payload::MemberRole { member: dani, admin: true, seq }, 31);
    let offer = act(&mut peers, 0, log, Payload::OwnerOffer { to: Some(beto) }, 32);
    let de_ana = all(&peers[0], &log);
    deal(&mut peers[1], &de_ana, 33);
    deal(&mut peers[2], &de_ana, 33);
    let echa = act(&mut peers, 2, log, Payload::MemberRemove { member: beto }, 34);
    let escrito: Vec<Event> =
        (0..BEYOND + 6).map(|i| act(&mut peers, 1, log, say(c, &format!("m{i}")), 40 + i)).collect();
    let claim = claim_of(&peers[1], 2);
    let respuesta = act(&mut peers, 1, log, Payload::OwnerAnswer { offer: offer.id, claim: Some(claim) }, 200);
    // A Ana le llega lo de Beto antes que la expulsión.
    deal(&mut peers[0], &escrito, 201);
    deal(&mut peers[0], std::slice::from_ref(&respuesta), 201);
    deal(&mut peers[0], std::slice::from_ref(&echa), 202);
    let beto_a = AuthorId::first_of(&beto);
    assert_eq!(peers[0].store.author_seq(&log, &beto_a).unwrap(), BEYOND + 7, "Ana lo tiene todo");
    assert_eq!(peers[0].store.owner_answer(&log, &offer.id, &beto).unwrap(), Some(respuesta.id));
    // La cesión, con una lista que solo cita la expulsión de Dani.
    let ana_a = AuthorId::first_of(&ana);
    let seq = peers[0].store.author_seq(&log, &ana_a).unwrap() + 1;
    let last = peers[0].store.last_of(&log, &ana).unwrap();
    let payload = act_of(&peers, log, 1, 0, [0; 32], Act::Pass { to: beto, answer: respuesta.id, last });
    let dani_a = AuthorId::first_of(&dani);
    let dseq = peers[0].store.author_seq(&log, &dani_a).unwrap();
    let chain = chain_at(&peers[0].store.db, &log, &dani_a, dseq).unwrap().unwrap();
    let known = Known { authors: vec![(dani_a, dseq, chain)] };
    let body = EventBody { log, author: ana_a, seq, ts: 210, payload };
    let cede = Event::create_with(&peers[0].sk, &peers[0].pq, None, body, Some(&known));

    let ids: Vec<Id32> = escrito.iter().map(|e| e.id).chain([respuesta.id, echa.id]).collect();
    let base: Vec<Event> = all(&peers[0], &log).into_iter().filter(|e| !ids.contains(&e.id)).collect();
    let lo_de_beto: Vec<Event> = escrito.iter().cloned().chain([respuesta.clone()]).collect();
    let ordenes = [
        // Equipo X: lo de Beto antes que la expulsión.
        lo_de_beto.iter().cloned().chain([echa.clone(), cede.clone()]).collect::<Vec<Event>>(),
        // Equipo Y: la expulsión antes que lo de Beto.
        [echa.clone()].into_iter().chain(lo_de_beto.iter().cloned()).chain([cede.clone()]).collect(),
    ];
    let mut duenos = Vec::new();
    for orden in &ordenes {
        let mut o = observer(&peers, &log);
        deal(&mut o, &base, 220);
        for ev in orden {
            deal(&mut o, std::slice::from_ref(ev), 221);
        }
        o.store.apply_pending(&log, 222).unwrap();
        duenos.push(owner(&o, &log));
    }
    assert_eq!(duenos[0], duenos[1], "los dos equipos ven al mismo dueño");
    assert_eq!(duenos[0], Some(ana), "la cesión no cita la respuesta: no vale");
}

/// BAJO 9. Como `lo_de_un_expulsado_se_guarda_con_tope` (arreglo B), pero
/// con dos equipos que lo reciben en órdenes distintos: uno la expulsión
/// antes que lo que Beto escribió después, y el otro al revés. Los dos
/// acaban viendo lo mismo; y si Ana le vuelve a dar de alta, los dos
/// guardan lo que faltaba.
#[test]
fn lo_de_un_expulsado_acaba_igual_llegue_como_llegue() {
    let (mut peers, log) = server(2, &[1]);
    let beto = peers[1].id;
    let autor = AuthorId::first_of(&beto);
    let c = [1u8; 16];
    let antes = act(&mut peers, 1, log, say(c, "antes"), 20);
    deal(&mut peers[0], std::slice::from_ref(&antes), 20);
    let echa = act(&mut peers, 0, log, Payload::MemberRemove { member: beto }, 21);
    assert!(!peers[0].store.is_member(&log, &beto).unwrap());
    let corte = peers[0].store.author_seq(&log, &autor).unwrap();
    assert_eq!(corte, 1);
    let despues: Vec<Event> =
        (0..BEYOND + 6).map(|i| act(&mut peers, 1, log, say(c, &format!("d{i}")), 22 + i)).collect();
    let base: Vec<Event> = all(&peers[0], &log).into_iter().filter(|e| e.id != echa.id).collect();
    let ordenes = [
        // Equipo M: la expulsión antes que lo de después.
        [echa.clone()].into_iter().chain(despues.iter().cloned()).collect::<Vec<Event>>(),
        // Equipo N: lo de después antes que la expulsión.
        despues.iter().cloned().chain([echa.clone()]).collect(),
    ];
    let mut equipos = Vec::new();
    for orden in &ordenes {
        let mut o = observer(&peers, &log);
        deal(&mut o, &base, 30);
        for ev in orden {
            deal(&mut o, std::slice::from_ref(ev), 40);
        }
        o.store.apply_pending(&log, 41).unwrap();
        assert!(!o.store.is_member(&log, &beto).unwrap());
        equipos.push(o);
    }
    let (m, n) = (foto(&equipos[0], &log), foto(&equipos[1], &log));
    assert!(m.0.iter().any(|(_, t)| t == "antes"), "lo de antes de la expulsión se ve");
    assert_eq!(m, n, "los dos equipos ven lo mismo");

    // Vuelve a contar: los dos guardan lo que faltaba y acaban igual.
    let alta = act(&mut peers, 0, log, Payload::MemberAdd { member: beto }, 200);
    for o in &mut equipos {
        deal(o, std::slice::from_ref(&alta), 201);
        deal(o, &despues, 201);
        o.store.apply_pending(&log, 202).unwrap();
        assert!(o.store.is_member(&log, &beto).unwrap());
        assert_eq!(o.store.author_seq(&log, &autor).unwrap(), corte + BEYOND + 6);
    }
    assert_eq!(foto(&equipos[0], &log), foto(&equipos[1], &log), "tras el alta, también");
}

/// La salida de un expulsado. Ana expulsa a Beto conociendo lo suyo hasta
/// el 10. Beto, sin enterarse, escribe 100 mensajes más y sale con el 111.
/// Un equipo recibe primero lo de Beto (guarda la salida) y otro primero la
/// expulsión (la salida queda más allá del tope y no se guarda). Deberían
/// acabar igual. Pendiente de la regla que elija Alvaro: no se toca aquí.
#[test]
fn la_salida_de_un_expulsado_acaba_igual_llegue_como_llegue() {
    let (mut peers, log) = server(2, &[1]);
    let beto = peers[1].id;
    let autor = AuthorId::first_of(&beto);
    let c = [1u8; 16];
    let conocido: Vec<Event> =
        (0..10).map(|i| act(&mut peers, 1, log, say(c, &format!("a{i}")), 20 + i)).collect();
    deal(&mut peers[0], &conocido, 30);
    let echa = act(&mut peers, 0, log, Payload::MemberRemove { member: beto }, 31);
    assert_eq!(peers[0].store.author_seq(&log, &autor).unwrap(), 10);
    let mut despues: Vec<Event> =
        (0..100).map(|i| act(&mut peers, 1, log, say(c, &format!("d{i}")), 40 + i)).collect();
    let sale = act(&mut peers, 1, log, Payload::MemberLeave, 200);
    assert_eq!(sale.body.seq, 111);
    despues.push(sale);
    let base: Vec<Event> = all(&peers[0], &log).into_iter().filter(|e| e.id != echa.id).collect();
    let ordenes = [
        // Equipo P: lo de Beto antes que la expulsión.
        despues.iter().cloned().chain([echa.clone()]).collect::<Vec<Event>>(),
        // Equipo Q: la expulsión antes que lo de Beto.
        [echa.clone()].into_iter().chain(despues.iter().cloned()).collect(),
    ];
    let mut fotos = Vec::new();
    for orden in &ordenes {
        let mut o = observer(&peers, &log);
        deal(&mut o, &base, 210);
        for ev in orden {
            deal(&mut o, std::slice::from_ref(ev), 211);
        }
        o.store.apply_pending(&log, 212).unwrap();
        assert!(!o.store.is_member(&log, &beto).unwrap());
        fotos.push(foto(&o, &log));
    }
    assert_eq!(fotos[0], fotos[1], "mensajes visibles, miembros y cortes, iguales");
    // Gana la expulsión: cuenta lo que conocía, nada de lo escrito después.
    let textos: Vec<&str> = fotos[0].0.iter().map(|(_, t)| t.as_str()).collect();
    assert_eq!(textos.iter().filter(|t| t.starts_with('a')).count(), 10, "{textos:?}");
    assert!(!textos.iter().any(|t| t.starts_with('d')), "{textos:?}");
}

/// A propósito: Beto ya sabe que le han echado (le llega la expulsión),
/// escribe 100 mensajes más y sale, para que su salida dé por buenos esos
/// mensajes. Tampoco cuenta: gana la expulsión, que no conocía nada de eso,
/// y los dos equipos acaban igual llegue como llegue.
#[test]
fn la_salida_a_proposito_tras_la_expulsion_no_cuenta() {
    let (mut peers, log) = server(2, &[1]);
    let beto = peers[1].id;
    let c = [1u8; 16];
    let conocido: Vec<Event> =
        (0..10).map(|i| act(&mut peers, 1, log, say(c, &format!("a{i}")), 20 + i)).collect();
    deal(&mut peers[0], &conocido, 30);
    let echa = act(&mut peers, 0, log, Payload::MemberRemove { member: beto }, 31);
    // Escribe todo antes de enterarse (desde dentro la app no deja escribir
    // a quien ya sabe que está fuera), y sale ya sabiendo de la expulsión.
    let mut despues: Vec<Event> =
        (0..100).map(|i| act(&mut peers, 1, log, say(c, &format!("d{i}")), 40 + i)).collect();
    deal(&mut peers[1], std::slice::from_ref(&echa), 150);
    // La app no deja a quien está fuera firmar órdenes: un programa a
    // propósito sí. La salida cita la expulsión.
    let beto_a = AuthorId::first_of(&beto);
    let ana_a = echa.body.author;
    let chain = chain_at(&peers[1].store.db, &log, &ana_a, echa.body.seq).unwrap().unwrap();
    let known = Known { authors: vec![(ana_a, echa.body.seq, chain)] };
    let seq = peers[1].store.author_seq(&log, &beto_a).unwrap() + 1;
    let body = EventBody { log, author: beto_a, seq, ts: 200, payload: Payload::MemberLeave };
    let sale = Event::create_with(&peers[1].sk, &peers[1].pq, None, body, Some(&known));
    despues.push(sale);
    let base: Vec<Event> = all(&peers[0], &log).into_iter().filter(|e| e.id != echa.id).collect();
    let ordenes = [
        despues.iter().cloned().chain([echa.clone()]).collect::<Vec<Event>>(),
        [echa.clone()].into_iter().chain(despues.iter().cloned()).collect(),
    ];
    let mut fotos = Vec::new();
    for orden in &ordenes {
        let mut o = observer(&peers, &log);
        deal(&mut o, &base, 210);
        for ev in orden {
            deal(&mut o, std::slice::from_ref(ev), 211);
        }
        o.store.apply_pending(&log, 212).unwrap();
        assert!(!o.store.is_member(&log, &beto).unwrap());
        fotos.push(foto(&o, &log));
    }
    assert_eq!(fotos[0], fotos[1], "los dos equipos ven lo mismo");
    let textos: Vec<&str> = fotos[0].0.iter().map(|(_, t)| t.as_str()).collect();
    assert_eq!(textos.iter().filter(|t| t.starts_with('a')).count(), 10, "{textos:?}");
    assert!(!textos.iter().any(|t| t.starts_with('d')), "{textos:?}");
}

/// Quien vuelve a contar puede salir con normalidad: la expulsión vieja no
/// le ata. Ana echa a Beto, le vuelve a dar de alta, Beto escribe y sale;
/// su salida conoce el alta, así que gana y cuenta todo lo que escribió.
#[test]
fn tras_volver_a_entrar_la_salida_cuenta() {
    let (mut peers, log) = server(2, &[1]);
    let beto = peers[1].id;
    let c = [1u8; 16];
    act(&mut peers, 0, log, Payload::MemberRemove { member: beto }, 20);
    act(&mut peers, 0, log, Payload::MemberAdd { member: beto }, 21);
    let ana = all(&peers[0], &log);
    deal(&mut peers[1], &ana, 22);
    act(&mut peers, 1, log, say(c, "vuelvo"), 23);
    act(&mut peers, 1, log, Payload::MemberLeave, 24);
    let suyo = all(&peers[1], &log);
    deal(&mut peers[0], &suyo, 25);
    peers[0].store.apply_pending(&log, 26).unwrap();
    assert!(!peers[0].store.is_member(&log, &beto).unwrap(), "ha salido");
    // Un equipo con todas las claves, para poder leerlo.
    let mut o = observer(&peers, &log);
    let todo = all(&peers[0], &log);
    deal(&mut o, &todo, 27);
    o.store.apply_pending(&log, 28).unwrap();
    assert!(!o.store.is_member(&log, &beto).unwrap());
    let textos: Vec<String> = foto(&o, &log).0.into_iter().map(|(_, t)| t).collect();
    assert!(textos.iter().any(|t| t == "vuelvo"), "{textos:?}");
}

/// Revisión final de 014d19d, MEDIO 3. Con un programa a propósito, Beto
/// sale, firma 100 mensajes y vuelve a salir. Un equipo recibe la primera
/// salida aparte (y del resto guarda solo hasta el tope); otro lo recibe
/// todo en una tanda. Lo que firma quien ya está fuera por su propia
/// salida, sin un alta nueva, no cambia nada: los dos cortan en la primera.
#[test]
fn dos_salidas_seguidas_dan_lo_mismo_llegue_como_llegue() {
    let (mut peers, log) = server(2, &[1]);
    let beto = peers[1].id;
    let c = [1u8; 16];
    let antes: Vec<Event> = (0..5)
        .map(|i| act(&mut peers, 1, log, say(c, &format!("a{i}")), 20 + i))
        .collect();
    deal(&mut peers[0], &antes, 30);
    // Lo que firma después de salir, a mano: la app no le deja.
    let beto_a = AuthorId::first_of(&beto);
    let (key, _) = peers[1].store.current_epoch(&log, 40).unwrap();
    let first = peers[1].store.author_seq(&log, &beto_a).unwrap() + 1;
    let empty = Known { authors: vec![] };
    let p = &peers[1];
    let make = |seq: u64, payload: Payload, list: bool| {
        let body = EventBody {
            log,
            author: beto_a,
            seq,
            ts: 40 + seq,
            payload,
        };
        Event::create_with(&p.sk, &p.pq, None, body, list.then_some(&empty))
    };
    let sale = make(first, Payload::MemberLeave, true);
    let mut resto: Vec<Event> = (1..=100)
        .map(|i| {
            let seq = first + i;
            make(
                seq,
                seal_payload(&key, &log, &beto_a, seq, &say(c, &format!("d{i}"))),
                false,
            )
        })
        .collect();
    resto.push(make(first + 101, Payload::MemberLeave, true));
    let base = all(&peers[0], &log);
    // Uno recibe la primera salida aparte.
    let mut x = observer(&peers, &log);
    deal(&mut x, &base, 300);
    deal(&mut x, std::slice::from_ref(&sale), 301);
    deal(&mut x, &resto, 302);
    x.store.apply_pending(&log, 303).unwrap();
    // Otro, todo junto en una tanda.
    let mut y = observer(&peers, &log);
    deal(&mut y, &base, 300);
    y.store.begin_batch();
    let todo: Vec<Event> = [sale.clone()]
        .into_iter()
        .chain(resto.iter().cloned())
        .collect();
    deal(&mut y, &todo, 301);
    let yid = y.id;
    y.store.end_batch(&yid);
    y.store.apply_pending(&log, 303).unwrap();
    for o in [&x, &y] {
        assert!(!o.store.is_member(&log, &beto).unwrap());
    }
    let (fx, fy) = (foto(&x, &log), foto(&y, &log));
    assert_eq!(fx, fy, "los dos equipos ven lo mismo");
    let textos: Vec<&str> = fx.0.iter().map(|(_, t)| t.as_str()).collect();
    assert_eq!(
        textos.iter().filter(|t| t.starts_with('a')).count(),
        5,
        "{textos:?}"
    );
    assert!(!textos.iter().any(|t| t.starts_with('d')), "{textos:?}");
}
