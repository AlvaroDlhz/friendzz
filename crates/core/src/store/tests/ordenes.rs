//! Las órdenes de un servidor dan lo mismo en cualquier orden de llegada:
//! ceses, salidas, expulsiones y altas a la vez.

use super::*;

/// Ana es la dueña; Beto, Carla y Dani, miembros.
fn cuatro() -> ([Peer; 4], Id32) {
    let mut peers = [peer(), peer(), peer(), peer()];
    let others = [peers[1].id, peers[2].id, peers[3].id];
    let log = srv(&mut peers, &others);
    (peers, log)
}

/// `i` hace algo; nadie más se entera todavía.
fn act(peers: &mut [Peer], i: usize, log: Id32, payload: Payload, ts: u64) -> Event {
    let p = &mut peers[i];
    p.store.mark_caught_up(&log).unwrap();
    p.store.append(&p.sk, &p.pq, log, payload, ts).unwrap().0
}

/// `to` recibe esos eventos, en ese orden, y lo que no podía entrar se le
/// vuelve a dar, como en cada conexión.
fn deal(to: &mut Peer, events: &[Event]) {
    let mut queue: Vec<Event> = events.iter().map(|e| Event::verify(e.raw.clone()).unwrap()).collect();
    loop {
        let before = queue.len();
        queue.retain(|ev| matches!(to.store.ingest(ev, &to.id, 1_000).unwrap(), Ingest::NotReady));
        if queue.len() == before {
            break;
        }
    }
}

/// Todo lo de ese servidor que tiene `p`.
fn all(p: &Peer, log: &Id32) -> Vec<Event> {
    p.store
        .events_after(log, &[])
        .unwrap()
        .into_iter()
        .map(|raw| Event::verify(raw).unwrap())
        .collect()
}

/// Un equipo nuevo, invitado por Ana, que lo recibe todo en ese orden.
fn observer(owner: &Id32, log: &Id32, events: &[Event]) -> Peer {
    let mut p = peer();
    p.store.add_pending_join(log, &[0; 16], owner, true, &[]).unwrap();
    deal(&mut p, events);
    p
}

/// Canales que valen, administradores y miembros.
fn foto(p: &Peer, log: &Id32) -> (Vec<String>, Vec<String>, Vec<String>) {
    let mut channels: Vec<String> = p.store.channels(log).unwrap().into_iter().map(|c| c.name).collect();
    channels.sort();
    let members = p.store.members(log, &p.id, 0, |_| false).unwrap();
    let mut admins: Vec<String> = members.iter().filter(|m| m.is_admin).map(|m| m.id.clone()).collect();
    admins.sort();
    let mut ids: Vec<String> = members.iter().map(|m| m.id.clone()).collect();
    ids.sort();
    (channels, admins, ids)
}

/// Todas las formas de ordenar `items`.
fn permutations<T: Clone>(items: &[T]) -> Vec<Vec<T>> {
    if items.len() <= 1 {
        return vec![items.to_vec()];
    }
    let mut out = Vec::new();
    for i in 0..items.len() {
        let mut rest = items.to_vec();
        let first = rest.remove(i);
        for mut tail in permutations(&rest) {
            tail.insert(0, first.clone());
            out.push(tail);
        }
    }
    out
}

/// Lo mismo para todos los órdenes posibles de `late`, después de `base`.
fn same_for_all(owner: &Id32, log: &Id32, base: &[Event], late: &[Event]) -> (Vec<String>, Vec<String>, Vec<String>) {
    let mut seen = None;
    for order in permutations(late) {
        let p = observer(owner, log, &[base, &order].concat());
        let got = foto(&p, log);
        match &seen {
            None => seen = Some(got),
            Some(s) => assert_eq!(s, &got, "depende del orden de llegada"),
        }
    }
    seen.unwrap()
}

fn role(peers: &[Peer], log: &Id32, member: &Id32, admin: bool) -> Payload {
    let seq = peers[0].store.author_seq(log, &AuthorId::first_of(member)).unwrap();
    Payload::MemberRole { member: *member, admin, seq }
}

fn canal(n: u8, name: &str) -> Payload {
    Payload::ChannelCreate { channel: [n; 16], name: name.into() }
}

/// B5 con listas: lo que firmó el cesado antes de lo que conocía el cese
/// vale; lo de después, no, llegue cuando llegue.
#[test]
fn un_cese_alcanza_justo_a_lo_que_no_conocia() {
    let (mut peers, log) = cuatro();
    let (ana, beto) = (peers[0].id, peers[1].id);
    let base = all(&peers[0], &log);
    let r = role(&peers, &log, &beto, true);
    let nombra = act(&mut peers, 0, log, r, 20);
    deal(&mut peers[1], &[nombra.clone()]);
    let antes = act(&mut peers, 1, log, canal(5, "antes"), 21);
    deal(&mut peers[0], &[antes.clone()]);
    let r = role(&peers, &log, &beto, false);
    let cese = act(&mut peers, 0, log, r, 22);
    let despues = act(&mut peers, 1, log, canal(6, "despues"), 23);
    let (channels, admins, _) = same_for_all(&ana, &log, &base, &[nombra, antes, cese, despues]);
    assert_eq!(channels, ["antes", "general"]);
    assert!(admins.is_empty());
}

/// Salir por su cuenta quita el cargo: si vuelve, entra como miembro.
#[test]
fn quien_sale_pierde_el_cargo() {
    let (mut peers, log) = cuatro();
    let (ana, beto) = (peers[0].id, peers[1].id);
    let base = all(&peers[0], &log);
    let r = role(&peers, &log, &beto, true);
    let nombra = act(&mut peers, 0, log, r, 20);
    deal(&mut peers[1], &[nombra.clone()]);
    deal(&mut peers[2], &[nombra.clone()]);
    let sale = act(&mut peers, 1, log, Payload::MemberLeave, 21);
    deal(&mut peers[2], &[sale.clone()]);
    let vuelve = act(&mut peers, 2, log, Payload::MemberAdd { member: beto }, 22);
    deal(&mut peers[1], &[sale.clone(), vuelve.clone()]);
    let crea = act(&mut peers, 1, log, canal(5, "suyo"), 23);
    let (channels, admins, members) = same_for_all(&ana, &log, &base, &[nombra, sale, vuelve, crea]);
    assert_eq!(channels, ["general"]);
    assert!(admins.is_empty());
    assert!(members.contains(&hex(&beto)));
}

/// Un alta a la vez que una expulsión pierde, y la salida gana a cualquier
/// alta que no la conociera.
#[test]
fn quitar_gana_a_un_alta_a_la_vez() {
    let (mut peers, log) = cuatro();
    let (ana, dani) = (peers[0].id, peers[3].id);
    let base = all(&peers[0], &log);
    let echa = act(&mut peers, 0, log, Payload::MemberRemove { member: dani }, 20);
    let mete = act(&mut peers, 2, log, Payload::MemberAdd { member: dani }, 21);
    let (_, _, members) = same_for_all(&ana, &log, &base, &[echa, mete]);
    assert!(!members.contains(&hex(&dani)));

    let (mut peers, log) = cuatro();
    let (ana, dani) = (peers[0].id, peers[3].id);
    let base = all(&peers[0], &log);
    let sale = act(&mut peers, 3, log, Payload::MemberLeave, 20);
    let mete = act(&mut peers, 0, log, Payload::MemberAdd { member: dani }, 21);
    let (_, _, members) = same_for_all(&ana, &log, &base, &[sale, mete]);
    assert!(!members.contains(&hex(&dani)));
}

/// Lo que firmó alguien antes de que lo expulsaran vale aunque llegue
/// después de la expulsión; lo de después no vale aunque llegue antes.
#[test]
fn lo_anterior_a_la_expulsion_vale_aunque_llegue_tarde() {
    let (mut peers, log) = cuatro();
    let (ana, beto, dani) = (peers[0].id, peers[1].id, peers[3].id);
    let r = role(&peers, &log, &beto, true);
    let nombra = act(&mut peers, 0, log, r, 20);
    deal(&mut peers[1], &[nombra.clone()]);
    let base = all(&peers[0], &log);
    let antes = act(&mut peers, 1, log, canal(5, "antes"), 21);
    let invita = act(&mut peers, 1, log, Payload::MemberRemove { member: dani }, 22);
    deal(&mut peers[0], &[antes.clone(), invita.clone()]);
    let echa = act(&mut peers, 0, log, Payload::MemberRemove { member: beto }, 23);
    let despues = act(&mut peers, 1, log, canal(6, "despues"), 24);
    let (channels, admins, members) = same_for_all(&ana, &log, &base, &[antes, invita, echa, despues]);
    assert_eq!(channels, ["antes", "general"]);
    assert!(admins.is_empty());
    assert!(!members.contains(&hex(&beto)));
    // Expulsar solo lo hace la dueña: lo de Beto no echó a Dani.
    assert!(members.contains(&hex(&dani)));
}
