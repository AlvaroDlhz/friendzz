//! Borrar y ceder un servidor con las 12 palabras (apartado 6 del paso 1).

use super::*;
use crate::account::{Act, ServerAct};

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

/// Ana (0) es la dueña, con su `OwnerRoot`; Beto (1) y Carla (2), miembros.
fn server_with_root() -> (Vec<Peer>, Id32) {
    let mut peers: Vec<Peer> = (0..3).map(|_| peer()).collect();
    let others = [peers[1].id, peers[2].id];
    let log = srv(&mut peers, &others);
    let claim = claim_of(&peers[0], 1);
    share(0, &mut peers, log, Payload::OwnerRoot { claim }, 30);
    (peers, log)
}

/// Ana propone, Beto acepta con su principal: `(propuesta, respuesta)`.
fn offer_and_answer(peers: &mut [Peer], log: Id32) -> (Id32, Id32) {
    let beto = peers[1].id;
    let (offer, _) = share(0, peers, log, Payload::OwnerOffer { to: Some(beto) }, 31);
    let claim = claim_of(&peers[1], 2);
    let (answer, _) = share(1, peers, log, Payload::OwnerAnswer { offer, claim: Some(claim) }, 32);
    (offer, answer)
}

fn owner(p: &Peer, log: &Id32) -> Option<Id32> {
    p.store.log_info(log).unwrap().unwrap().owner
}

/// Todo lo del servidor, a un equipo nuevo, en el orden que se diga.
fn observe(peers: &[Peer], log: &Id32, order: &[usize]) -> Peer {
    let raws = peers[0].store.events_after(log, &[]).unwrap();
    let mut events: Vec<Event> = raws.into_iter().map(|r| Event::verify(r).unwrap()).collect();
    let picked: Vec<Event> = order.iter().filter_map(|i| events.get(*i).cloned()).collect();
    let rest: Vec<Event> = events.drain(..).enumerate().filter(|(i, _)| !order.contains(i)).map(|(_, e)| e).collect();
    let mut o = peer();
    o.store.add_pending_join(log, &[0; 16], &peers[0].id, true, &[]).unwrap();
    let me = o.id;
    let mut queue: Vec<Event> = picked.into_iter().chain(rest).collect();
    loop {
        let before = queue.len();
        queue.retain(|ev| !matches!(o.store.ingest(ev, &me, 99).unwrap(), Ingest::Applied(_) | Ingest::Duplicate));
        if queue.len() == before {
            break;
        }
    }
    o
}

#[test]
fn ceder_cambia_el_dueno_y_quien_cede_queda_de_administrador() {
    let (mut peers, log) = server_with_root();
    let (ana, beto) = (peers[0].id, peers[1].id);
    let (_, answer) = offer_and_answer(&mut peers, log);
    let last = peers[0].store.last_of(&log, &ana).unwrap();
    let pass = act_of(&peers, log, 1, 0, [0; 32], Act::Pass { to: beto, answer, last });
    share(0, &mut peers, log, pass, 33);
    for p in &peers {
        assert_eq!(owner(p, &log), Some(beto));
        assert!(p.store.is_member(&log, &ana).unwrap());
        assert!(p.store.is_admin(&log, &ana).unwrap(), "quien cede queda de administrador");
    }
    // Lo de dueño que haga Ana desde ahora no vale; lo de Beto sí.
    let (_, ok) = share(0, &mut peers, log, Payload::ServerRename { name: "de Ana".into() }, 34);
    assert!(!ok);
    let (_, ok) = share(1, &mut peers, log, Payload::ServerRename { name: "de Beto".into() }, 35);
    assert!(ok);
    let seq = peers[1].store.author_seq(&log, &AuthorId::first_of(&ana)).unwrap();
    let (_, ok) = share(1, &mut peers, log, Payload::MemberRole { member: ana, admin: false, seq }, 36);
    assert!(ok, "el dueño nuevo cesa al anterior");
    assert!(!peers[2].store.is_admin(&log, &ana).unwrap());
    assert_eq!(peers[2].store.server_name(&log).unwrap().as_deref(), Some("de Beto"));
}

#[test]
fn ceder_acaba_igual_llegue_como_llegue() {
    let (mut peers, log) = server_with_root();
    let (ana, beto) = (peers[0].id, peers[1].id);
    let (_, answer) = offer_and_answer(&mut peers, log);
    let last = peers[0].store.last_of(&log, &ana).unwrap();
    let pass = act_of(&peers, log, 1, 0, [0; 32], Act::Pass { to: beto, answer, last });
    share(0, &mut peers, log, pass, 33);
    share(1, &mut peers, log, Payload::ServerRename { name: "de Beto".into() }, 35);
    let n = peers[0].store.events_after(&log, &[]).unwrap().len();
    let mut azar = 7u64;
    for _ in 0..6 {
        let mut order: Vec<usize> = (0..n).collect();
        for i in (1..n).rev() {
            azar = azar.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            order.swap(i, (azar >> 33) as usize % (i + 1));
        }
        let o = observe(&peers, &log, &order);
        assert_eq!(owner(&o, &log), Some(beto));
        assert_eq!(o.store.server_name(&log).unwrap().as_deref(), Some("de Beto"));
        assert!(o.store.is_admin(&log, &ana).unwrap());
    }
}

#[test]
fn sin_la_principal_del_dueno_no_se_cede() {
    let (mut peers, log) = server_with_root();
    let (ana, beto) = (peers[0].id, peers[1].id);
    let (_, answer) = offer_and_answer(&mut peers, log);
    let last = peers[0].store.last_of(&log, &ana).unwrap();
    // Otra principal, otro turno, otra huella anterior u otro servidor.
    for (n, turn, prev, server) in [(9, 0, [0; 32], log), (1, 1, [0; 32], log), (1, 0, [5; 32], log), (1, 0, [0; 32], [3; 32])] {
        let body = ServerAct {
            server,
            owner: ana,
            turn,
            pen: AuthorId::first_of(&ana),
            prev,
            act: Act::Pass { to: beto, answer, last: last.clone() },
        };
        let signed = body.sign(&root(n));
        share(0, &mut peers, log, Payload::ServerAct { body: signed.body, sig: signed.sig, pq_sig: signed.pq_sig }, 40);
        assert_eq!(owner(&peers[2], &log), Some(ana));
    }
}

#[test]
fn quien_se_retira_antes_no_recibe_el_servidor() {
    let (mut peers, log) = server_with_root();
    let (ana, beto) = (peers[0].id, peers[1].id);
    let (offer, answer) = offer_and_answer(&mut peers, log);
    // Beto se retira y Ana ya lo sabe al ceder: no vale.
    share(1, &mut peers, log, Payload::OwnerAnswer { offer, claim: None }, 33);
    let last = peers[0].store.last_of(&log, &ana).unwrap();
    let pass = act_of(&peers, log, 1, 0, [0; 32], Act::Pass { to: beto, answer, last });
    share(0, &mut peers, log, pass, 34);
    assert_eq!(owner(&peers[2], &log), Some(ana));
}

#[test]
fn retirarse_a_la_vez_que_se_confirma_no_lo_impide() {
    let (mut peers, log) = server_with_root();
    let (ana, beto) = (peers[0].id, peers[1].id);
    let (offer, answer) = offer_and_answer(&mut peers, log);
    let last = peers[0].store.last_of(&log, &ana).unwrap();
    let pass = act_of(&peers, log, 1, 0, [0; 32], Act::Pass { to: beto, answer, last });
    // Cada uno lo firma sin conocer lo del otro.
    let p = &mut peers[0];
    p.store.mark_caught_up(&log).unwrap();
    let (pass, _) = p.store.append(&p.sk, &p.pq, log, pass, 34).unwrap();
    let p = &mut peers[1];
    p.store.mark_caught_up(&log).unwrap();
    let (retire, _) = p.store.append(&p.sk, &p.pq, log, Payload::OwnerAnswer { offer, claim: None }, 34).unwrap();
    let c = &mut peers[2];
    let me = c.id;
    for ev in [&retire, &pass] {
        let ev = Event::verify(ev.raw.clone()).unwrap();
        assert!(matches!(c.store.ingest(&ev, &me, 50).unwrap(), Ingest::Applied(_)));
    }
    assert_eq!(owner(c, &log), Some(beto));
}

#[test]
fn borrar_sin_palabras_solo_esconde_y_con_ellas_borra() {
    // Sin `OwnerRoot`: el creador lo esconde.
    let mut peers: Vec<Peer> = (0..2).map(|_| peer()).collect();
    let others = [peers[1].id];
    let log = srv(&mut peers, &others);
    let (_, ok) = share(0, &mut peers, log, Payload::ServerDelete, 30);
    assert!(ok);
    let hidden: i64 = peers[1].store.db.query_row("SELECT hidden FROM logs WHERE id = ?1", params![log], |r| r.get(0)).unwrap();
    assert!(hidden > 0);
    let wiped = |p: &Peer| -> bool {
        p.store.db.query_row("SELECT deleted FROM logs WHERE id = ?1", params![log], |r| r.get(0)).unwrap()
    };
    assert!(!wiped(&peers[1]), "no se destruye");
    // Pasados 30 días se borra de verdad.
    assert_eq!(peers[1].store.purge_hidden(30 + 31 * 24 * 3600 * 1000).unwrap(), 1);
    assert!(wiped(&peers[1]));

    // Con `OwnerRoot`, el borrado sin palabras no vale.
    let (mut peers, log) = server_with_root();
    let (_, ok) = share(0, &mut peers, log, Payload::ServerDelete, 40);
    assert!(!ok);
    assert!(!peers[1].store.server_deleted(&log).unwrap());
    let hidden: i64 = peers[1].store.db.query_row("SELECT hidden FROM logs WHERE id = ?1", params![log], |r| r.get(0)).unwrap();
    assert_eq!(hidden, 0);
    // Con ellas sí.
    let delete = act_of(&peers, log, 1, 0, [0; 32], Act::Delete);
    share(0, &mut peers, log, delete, 41);
    assert!(peers[1].store.server_deleted(&log).unwrap());
}

#[test]
fn el_dueno_nuevo_puede_tocar_las_tareas_de_otros() {
    let (mut peers, log) = server_with_root();
    let (ana, beto) = (peers[0].id, peers[1].id);
    let (_, answer) = offer_and_answer(&mut peers, log);
    let task = Payload::TaskAdd { channel: [1; 16], title: "t".into(), note: String::new(), assignee: [0; 32] };
    let (task, _) = share(0, &mut peers, log, task, 33);
    let count = |p: &Peer| -> i64 {
        p.store.db.query_row("SELECT COUNT(*) FROM tasks WHERE id = ?1", params![task], |r| r.get(0)).unwrap()
    };
    assert_eq!(count(&peers[2]), 1, "la tarea existe");
    // Antes de la cesión, Beto no la puede borrar.
    share(1, &mut peers, log, Payload::TaskDelete { target: task }, 33);
    assert_eq!(count(&peers[2]), 1);
    let last = peers[0].store.last_of(&log, &ana).unwrap();
    let pass = act_of(&peers, log, 1, 0, [0; 32], Act::Pass { to: beto, answer, last });
    share(0, &mut peers, log, pass, 34);
    // Beto deja constancia de que conoce la cesión y borra la tarea de Ana.
    share(1, &mut peers, log, Payload::OwnerOffer { to: None }, 35);
    share(1, &mut peers, log, Payload::TaskDelete { target: task }, 36);
    assert_eq!(count(&peers[2]), 0);
}
