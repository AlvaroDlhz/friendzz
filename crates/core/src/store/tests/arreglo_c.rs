//! Arreglo C: el atajo de cola y rehacer por tandas dan lo mismo que
//! rehacer cosa a cosa; lo reservado se rehace como lo demás; una respuesta
//! no vuelve si quitan su raíz; y quien firma con mucho adelanto espera.

use super::*;

const H: u64 = 60 * 60 * 1000;

/// Ana es la dueña; Beto y Carla, miembros.
fn tres() -> ([Peer; 3], Id32) {
    let mut peers = [peer(), peer(), peer()];
    let others = [peers[1].id, peers[2].id];
    let log = srv(&mut peers, &others);
    (peers, log)
}

/// `i` escribe o manda algo; nadie más se entera todavía.
fn act(peers: &mut [Peer], i: usize, log: Id32, payload: Payload, now: u64) -> Event {
    let p = &mut peers[i];
    p.store.mark_caught_up(&log).unwrap();
    p.store.append(&p.sk, &p.pq, log, payload, now).unwrap().0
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

/// Lo de Ana hasta ahora: el servidor y sus órdenes.
fn base(peers: &[Peer], log: &Id32) -> Vec<Event> {
    peers[0].store.events_after(log, &[]).unwrap().into_iter().map(|raw| Event::verify(raw).unwrap()).collect()
}

/// Un equipo nuevo, con todas las claves (también las reservadas `secret`),
/// que recibe primero `base` y luego `rest` en ese orden.
fn observer(peers: &[Peer], log: &Id32, secret: Option<&Key>, base: &[Event], rest: &[Event], now: u64) -> Peer {
    let mut p = peer();
    p.store.add_pending_join(log, &[0; 16], &peers[0].id, true, &[]).unwrap();
    for key in keys(peers, log) {
        p.store.add_epoch(log, &key, now).unwrap();
    }
    deal(&mut p, base, now);
    // La clave reservada solo se guarda si ya conoce el servidor.
    if let Some(s) = secret {
        p.store.add_secret(log, s, now).unwrap();
    }
    deal(&mut p, rest, now);
    p.store.apply_pending(log, now).unwrap();
    p
}

/// Todo el contenido guardado, sin lo que depende del orden de llegada (el
/// número de una reacción).
fn dump(p: &Peer) -> Vec<String> {
    let mut out = Vec::new();
    for (table, what) in [
        ("messages", "*"),
        ("reactions", "log, message, author, emoji"),
        ("links", "*"),
        ("poll_votes", "*"),
        ("mentions", "*"),
        ("tasks", "*"),
        ("task_marks", "*"),
        ("wiki", "*"),
        ("wiki_votes", "*"),
        ("calendar", "*"),
        ("board", "*"),
        ("handles", "*"),
        ("artifacts", "*"),
    ] {
        let mut q = p.store.db.prepare(&format!("SELECT {what} FROM {table}")).unwrap();
        let width = q.column_count();
        let mut rows = q.query([]).unwrap();
        while let Some(r) = rows.next().unwrap() {
            let cells: Vec<rusqlite::types::Value> = (0..width).map(|i| r.get(i).unwrap()).collect();
            out.push(format!("{table}{cells:?}"));
        }
    }
    out.sort();
    out
}

fn say(text: &str) -> Payload {
    Payload::Message { channel: [1; 16], text: text.into() }
}

/// Números al azar, siempre los mismos para la misma semilla.
struct Azar(u64);
impl Azar {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            items.swap(i, self.below(i + 1));
        }
    }
}

/// Tres personas hacen 80 cosas al azar sobre mensajes, conversaciones,
/// reacciones, ediciones, borrados, encuestas y el tablero. A veces se
/// enteran de lo de los demás y a veces no, y firman con horas que no van
/// en orden. Devuelve todo lo que firmaron, en el orden en que lo hicieron.
fn al_azar(peers: &mut [Peer; 3], log: Id32, seed: u64) -> Vec<Event> {
    let mut az = Azar(seed);
    let mut all = Vec::new();
    // De cada mensaje: quién lo escribió y su identificador.
    let mut msgs: Vec<(usize, Id32)> = Vec::new();
    let mut polls: Vec<(usize, Id32)> = Vec::new();
    let board: [[u8; 16]; 3] = [[1; 16], [2; 16], [3; 16]];
    for step in 0..80u64 {
        let now = 1_000 + step * 10 + az.below(500) as u64;
        let i = az.below(3);
        let r = az.below(100);
        let pick = |az: &mut Azar, list: &[(usize, Id32)]| list[az.below(list.len())];
        let (who, payload, keep) = match r {
            _ if msgs.is_empty() || r < 20 => (i, say(&format!("mensaje {step}")), Some(false)),
            20..30 => {
                let (_, root) = pick(&mut az, &msgs);
                let inner = Box::new(say(&format!("respuesta {step}")));
                (i, Payload::Thread { root, inner }, Some(false))
            }
            30..50 => {
                let (_, target) = pick(&mut az, &msgs);
                let emoji = if az.below(2) == 0 { "👍" } else { "🎉" };
                (i, Payload::React { target, emoji: emoji.into(), on: az.below(3) != 0 }, None)
            }
            50..62 => {
                let (a, target) = pick(&mut az, &msgs);
                (a, Payload::Edit { target, text: format!("editado {step}") }, None)
            }
            62..68 => {
                let (a, target) = pick(&mut az, &msgs);
                (a, Payload::Delete { target }, None)
            }
            68..78 => {
                let id = board[az.below(3)];
                (i, Payload::BoardPut { channel: [1; 16], items: vec![(id, format!("dato {step}"))] }, None)
            }
            78..84 => (i, Payload::BoardDel { channel: [1; 16], ids: vec![board[az.below(3)]] }, None),
            84..88 => {
                let p = Payload::Poll {
                    channel: [1; 16],
                    question: format!("¿pregunta {step}?"),
                    options: vec!["sí".into(), "no".into()],
                    multiple: false,
                };
                (i, p, Some(true))
            }
            88..95 if !polls.is_empty() => {
                let (_, target) = pick(&mut az, &polls);
                (i, Payload::PollVote { target, options: vec![az.below(2) as u8] }, None)
            }
            _ if !polls.is_empty() => {
                let (a, target) = pick(&mut az, &polls);
                (a, Payload::PollClose { target }, None)
            }
            _ => (i, say(&format!("mensaje {step}")), Some(false)),
        };
        let ev = act(peers, who, log, payload, now);
        match keep {
            Some(false) => msgs.push((who, ev.id)),
            Some(true) => polls.push((who, ev.id)),
            None => {}
        }
        // Dos de cada tres veces, los demás se enteran ya.
        if az.below(3) != 0 {
            for j in (0..3).filter(|j| *j != who) {
                deal(&mut peers[j], std::slice::from_ref(&ev), now);
            }
        }
        all.push(ev);
    }
    all
}

/// Lo que se ve al recibirlo todo en cualquier orden es lo mismo: unas
/// veces por el atajo (lo nuevo va al final), otras rehaciendo. Y es lo
/// mismo que rehacer todo de una vez, por tandas, o cosa a cosa.
#[test]
fn el_atajo_y_rehacer_dan_lo_mismo_en_cualquier_orden() {
    for seed in [1u64, 2, 3] {
        let (mut peers, log) = tres();
        let before = base(&peers, &log);
        let all = al_azar(&mut peers, log, seed);
        let now = 10 * H;
        // En orden, al revés y barajado.
        let mut turns: Vec<Vec<Event>> = vec![all.clone(), all.iter().rev().cloned().collect()];
        let mut az = Azar(seed * 1_000);
        for _ in 0..4 {
            let mut o = all.clone();
            az.shuffle(&mut o);
            turns.push(o);
        }
        let mut seen: Option<Vec<String>> = None;
        for (k, order) in turns.iter().enumerate() {
            let mut o = observer(&peers, &log, None, &before, order, now);
            let got = dump(&o);
            assert!(got.iter().any(|r| r.starts_with("messages")), "semilla {seed}: no hay mensajes");
            match &seen {
                None => seen = Some(got.clone()),
                Some(s) => assert_eq!(&got, s, "semilla {seed}, orden {k}"),
            }
            // Rehacerlo todo de una vez no cambia nada.
            let everything = content::keys_of_log(&o.store.db, &log).unwrap();
            let tx = o.store.db.transaction().unwrap();
            content::rederive_many(&tx, &log, &everything).unwrap();
            tx.commit().unwrap();
            assert_eq!(dump(&o), got, "semilla {seed}, orden {k}: rehacer todo");
            // Ni rehacerlo cosa a cosa.
            let tx = o.store.db.transaction().unwrap();
            for key in &everything {
                content::rederive(&tx, &log, BTreeSet::from([key.clone()]), None).unwrap();
            }
            tx.commit().unwrap();
            assert_eq!(dump(&o), got, "semilla {seed}, orden {k}: cosa a cosa");
        }
    }
}

/// Después de rehacer por tandas, lo que llega sigue dando lo mismo: lo
/// apuntado como último de cada cosa queda bien.
#[test]
fn tras_rehacer_por_tandas_lo_nuevo_sigue_igual() {
    let (mut peers, log) = tres();
    let before = base(&peers, &log);
    let all = al_azar(&mut peers, log, 7);
    let (first, rest) = all.split_at(all.len() / 2);
    let now = 10 * H;
    let whole = observer(&peers, &log, None, &before, &all, now);
    let mut o = observer(&peers, &log, None, &before, first, now);
    let everything = content::keys_of_log(&o.store.db, &log).unwrap();
    let tx = o.store.db.transaction().unwrap();
    content::rederive_many(&tx, &log, &everything).unwrap();
    tx.commit().unwrap();
    deal(&mut o, rest, now);
    o.store.apply_pending(&log, now).unwrap();
    assert_eq!(dump(&o), dump(&whole));
}

/// Carla responde en la conversación de un mensaje de Beto y edita su
/// respuesta; Beto borra su mensaje. La respuesta se va con él, llegue lo
/// que llegue primero: la edición tardía no la hace volver.
#[test]
fn una_respuesta_no_vuelve_si_quitan_su_raiz() {
    let (mut peers, log) = tres();
    let root = act(&mut peers, 1, log, say("raíz"), 100);
    deal(&mut peers[2], std::slice::from_ref(&root), 100);
    let inner = Box::new(say("respuesta"));
    let reply = act(&mut peers, 2, log, Payload::Thread { root: root.id, inner }, 110);
    let edit = act(&mut peers, 2, log, Payload::Edit { target: reply.id, text: "respuesta, editada".into() }, 120);
    let gone = act(&mut peers, 1, log, Payload::Delete { target: root.id }, 130);
    let before = base(&peers, &log);
    for order in orders(&[root.clone(), reply.clone(), edit.clone(), gone.clone()]) {
        let o = observer(&peers, &log, None, &before, &order, 1_000);
        let left: i64 = o.store.db.query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0)).unwrap();
        assert_eq!(left, 0, "{:?}", order.iter().map(|e| e.id[0]).collect::<Vec<_>>());
    }
    // Sin el borrado, la respuesta se ve editada en cualquier orden.
    for order in orders(&[root.clone(), reply.clone(), edit.clone()]) {
        let o = observer(&peers, &log, None, &before, &order, 1_000);
        let text: String = o
            .store
            .db
            .query_row("SELECT text FROM messages WHERE id = ?1", params![reply.id], |r| r.get(0))
            .unwrap();
        assert_eq!(text, "respuesta, editada");
    }
}

/// Ana pone un evento del calendario reservado a Beto con hora 300 y antes
/// dos públicos con el mismo identificador (horas 100 y 200). Queda el
/// reservado en cualquier orden: al rehacer el evento del calendario, lo
/// reservado también cuenta.
#[test]
fn lo_reservado_se_rehace_como_lo_demas() {
    let (mut peers, log) = tres();
    let beto = peers[1].id;
    let ana = peers[0].id;
    let id = [42u8; 32];
    let put = |title: &str, audience: Vec<Id32>| Payload::CalendarPut {
        channel: [1; 16],
        id,
        title: title.into(),
        note: String::new(),
        start: 1,
        end: 2,
        all_day: false,
        color: 0,
        audience,
    };
    let q = act(&mut peers, 0, log, put("público A", vec![]), 100);
    let r = act(&mut peers, 0, log, put("público B", vec![]), 200);
    let secret = peers[0].store.new_secret(&log, &[beto]).unwrap();
    let private = crate::event::seal_private(&secret, &log, &ana, &put("reservado", vec![beto]));
    let p = act(&mut peers, 0, log, private, 300);
    let before = base(&peers, &log);
    let before: Vec<Event> = before.into_iter().filter(|e| ![q.id, r.id, p.id].contains(&e.id)).collect();
    for order in orders(&[q.clone(), r.clone(), p.clone()]) {
        let o = observer(&peers, &log, Some(&secret), &before, &order, 1_000);
        let title: String = o.store.db.query_row("SELECT title FROM calendar", [], |r| r.get(0)).unwrap();
        assert_eq!(title, "reservado");
    }
}

/// Beto fecha un elemento del tablero 30 horas por delante. No cuenta
/// hasta que los demás pueden firmar esa hora (24 horas, más 10 minutos de
/// margen): no gana a nadie mientras tanto.
#[test]
fn lo_firmado_con_mas_de_un_dia_de_adelanto_espera() {
    let (mut peers, log) = tres();
    let put = |data: &str| Payload::BoardPut { channel: [1; 16], items: vec![([7; 16], data.into())] };
    let trampa = act(&mut peers, 1, log, put("trampa"), 1_000 + 30 * H);
    let before = base(&peers, &log);
    let mut o = observer(&peers, &log, None, &before, std::slice::from_ref(&trampa), 1_000);
    let board = |o: &Peer| -> i64 { o.store.db.query_row("SELECT COUNT(*) FROM board", [], |r| r.get(0)).unwrap() };
    assert_eq!(board(&o), 0);
    o.store.apply_pending(&log, 1_000 + 5 * H).unwrap();
    assert_eq!(board(&o), 0);
    o.store.apply_pending(&log, 1_000 + 6 * H).unwrap();
    assert_eq!(board(&o), 1);
}
