//! Los mismos eventos, en órdenes al azar, en cinco equipos: todos tienen que
//! acabar igual. No depende de cómo se escriban los eventos: los crean nodos
//! de verdad que se ponen al día a ratos, y se compara lo que queda guardado.

use super::*;
use std::collections::{BTreeMap, BTreeSet};
use crate::files::FILE_LIMITS;

/// Azar repetible: con la misma semilla sale siempre lo mismo.
pub(super) struct Azar(pub(super) u64);

impl Azar {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    pub(super) fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn of<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }
    fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            items.swap(i, self.below(i + 1));
        }
    }
}

/// De qué se llena el servidor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Tema {
    /// Canales y ajustes del servidor, con nombramientos y ceses.
    Ordenes,
    /// Altas, salidas, expulsiones, vetos y silencios, con mensajes.
    Gente,
    /// Mensajes, ediciones, borrados, reacciones y votos.
    Mensajes,
    /// Tareas, calendario, wiki y tablero.
    Listas,
    /// Beto crea canales, invita y escribe; la dueña, recién puesta al día
    /// con él, le cesa o le expulsa. A quien observa el cese le puede llegar
    /// antes que lo que cita.
    Cortes,
}

pub(super) const TEMAS: [Tema; 5] = [Tema::Ordenes, Tema::Gente, Tema::Mensajes, Tema::Listas, Tema::Cortes];

/// Ana (la dueña) y Beto con dos equipos; Carla y Dani con uno.
pub(super) struct Mundo {
    pub(super) log: Id32,
    pub(super) peers: Vec<Peer>,
    claims: Vec<SignedClaim>,
    keys: BTreeSet<Key>,
    channels: Vec<ChannelId>,
    /// Mensajes, tareas y artículos, para actuar sobre ellos.
    targets: Vec<Id32>,
    now: u64,
    /// Lo que adelanta o atrasa el reloj de cada uno.
    skew: Vec<i64>,
}

const ANA: usize = 0;
pub(super) const BETO: usize = 2;
const CARLA: usize = 4;
const DANI: usize = 5;

impl Mundo {
    pub(super) fn new(azar: &mut Azar, relojes: bool) -> Mundo {
        let mut peers: Vec<Peer> = (0..6).map(|_| peer()).collect();
        let mut claims = Vec::new();
        for (first, n) in [(ANA, 1), (BETO, 2)] {
            let person = peers[first].id;
            claims.push(SignedClaim::root(peers[first].signer(), &root(n)));
            claims.push(SignedClaim::device(&person, root(n).signer(), peers[first + 1].signer(), 5));
            peers[first + 1].id = person;
        }
        let nonce = [8u8; 16];
        let ana = peers[ANA].id;
        let log = server_log_id(&ana, &nonce);
        for (i, p) in peers.iter_mut().enumerate() {
            for claim in &claims {
                p.learn(claim);
            }
            if i == ANA + 1 || i == BETO + 1 {
                p.store.set_own_person(&p.id);
            }
            if i != ANA {
                p.store.add_pending_join(&log, &[0; 16], &ana, true, &[]).unwrap();
            }
        }
        let skew = (0..6).map(|_| if relojes { azar.below(20_000) as i64 - 10_000 } else { 0 }).collect();
        let mut w = Mundo {
            log,
            peers,
            claims,
            keys: BTreeSet::new(),
            channels: vec![[1; 16], [2; 16]],
            targets: Vec::new(),
            now: 1_000_000,
            skew,
        };
        w.act(ANA, Payload::ServerCreate { name: "S".into(), nonce });
        for i in [BETO, CARLA, DANI] {
            let member = w.peers[i].id;
            w.act(ANA, Payload::MemberAdd { member });
        }
        for (channel, name) in [([1; 16], "uno"), ([2; 16], "dos")] {
            w.act(ANA, Payload::ChannelCreate { channel, name: name.into() });
        }
        let beto = w.peers[BETO].id;
        w.role(ANA, beto, true);
        w.sync_all();
        w
    }

    fn clock(&self, i: usize) -> u64 {
        (self.now as i64 + self.skew[i]) as u64
    }

    /// `i` hace algo. Si no puede, no pasa nada.
    pub(super) fn act(&mut self, i: usize, payload: Payload) -> Option<Id32> {
        self.now += 1000;
        let (log, now) = (self.log, self.clock(i));
        let p = &mut self.peers[i];
        let (event, applied) = p.store.append(&p.sk, &p.pq, log, payload, now).ok()?;
        self.keys.extend(applied.new_epoch);
        applied.effective.then_some(event.id)
    }

    /// Nombrar o cesar, como hoy.
    fn role(&mut self, i: usize, member: Id32, admin: bool) {
        let seq = self.peers[i].store.author_seq(&self.log, &AuthorId::first_of(&member)).unwrap();
        self.act(i, Payload::MemberRole { member, admin, seq });
    }

    /// `to` recibe lo que le falta de `from`.
    pub(super) fn sync(&mut self, from: usize, to: usize) {
        let theirs = self.peers[to].store.clock(&self.log).unwrap().clock;
        let events = self.peers[from].store.events_after(&self.log, &theirs).unwrap();
        let (log, now) = (self.log, self.clock(to));
        let p = &mut self.peers[to];
        for key in &self.keys {
            p.store.add_epoch(&log, key, now).unwrap();
        }
        for raw in events {
            p.store.ingest(&Event::verify(raw).unwrap(), &p.id, now).unwrap();
        }
        p.store.apply_pending(&log, now).unwrap();
        // Ya tiene todo lo que tenía el otro.
        let theirs = self.peers[from].store.clock(&log).unwrap().clock;
        let p = &mut self.peers[to];
        if !p.store.is_behind(&log, &theirs).unwrap() {
            p.store.mark_caught_up(&log).unwrap();
        }
    }

    fn sync_all(&mut self) {
        for _ in 0..3 {
            for from in 0..self.peers.len() {
                for to in 0..self.peers.len() {
                    if from != to {
                        self.sync(from, to);
                    }
                }
            }
        }
    }

    /// Algo al azar de ese tema, de quien lo haría.
    pub(super) fn step(&mut self, azar: &mut Azar, tema: Tema) {
        let anyone = azar.below(6);
        let owner = ANA + azar.below(2);
        let boss = azar.below(4);
        let people = [BETO, CARLA, DANI].map(|i| self.peers[i].id);
        let member = *azar.of(&people);
        let channel = *azar.of(&self.channels);
        let n = azar.next();
        let name = format!("n{}", n % 1000);
        match tema {
            Tema::Ordenes => {
                let i = boss;
                match azar.below(10) {
                    0 => {
                        let channel = [n as u8; 16];
                        let voz = n & 256 != 0;
                        let made = if voz {
                            Payload::VoiceChannelCreate { channel, name }
                        } else {
                            Payload::ChannelCreate { channel, name }
                        };
                        if self.act(i, made).is_some() {
                            self.channels.push(channel);
                        }
                    }
                    1 => drop(self.act(i, Payload::ChannelDelete { channel })),
                    2 => drop(self.act(i, Payload::ChannelRename { channel, name })),
                    3 => {
                        let mut channels = self.channels.clone();
                        azar.shuffle(&mut channels);
                        self.act(i, Payload::ChannelOrder { channels });
                    }
                    4 => drop(self.act(i, Payload::InvitePolicy { open: n & 1 == 0 })),
                    5 => drop(self.act(owner, Payload::ServerRename { name })),
                    6 => drop(self.act(owner, Payload::ServerDescribe { text: name })),
                    7 => {
                        let bytes = *azar.of(&FILE_LIMITS);
                        self.act(owner, Payload::ServerFileLimit { bytes });
                    }
                    8 => drop(self.act(owner, Payload::ServerFilePolicy { open: n & 1 == 0 })),
                    _ => self.role(owner, *azar.of(&people[..2]), n & 1 == 0),
                }
            }
            Tema::Gente => match azar.below(9) {
                0 => drop(self.act(anyone, Payload::MemberAdd { member })),
                1 => drop(self.act(owner, Payload::MemberRemove { member })),
                2 => drop(self.act(BETO + azar.below(4), Payload::MemberLeave)),
                3 => drop(self.act(owner, Payload::MemberBan { member, on: n & 1 == 0 })),
                4 => {
                    let until = if n & 1 == 0 { 0 } else { self.now + 8000 };
                    self.act(boss, Payload::MemberMute { member, until });
                }
                _ => self.say(azar, anyone, channel, name),
            },
            Tema::Mensajes => {
                // Sobre todo, dos equipos de la misma persona.
                let i = BETO + azar.below(3);
                let target = if self.targets.is_empty() { [0; 32] } else { *azar.of(&self.targets) };
                match azar.below(9) {
                    0 | 1 | 2 => self.say(azar, i, channel, name),
                    3 | 4 => drop(self.act(i, Payload::Edit { target, text: name })),
                    5 => drop(self.act(i, Payload::Delete { target })),
                    6 => {
                        let on = n & 1 == 0;
                        self.act(i, Payload::React { target, emoji: "👍".into(), on });
                    }
                    7 => {
                        let options = vec!["a".into(), "b".into()];
                        let poll = Payload::Poll { channel, question: name, options, multiple: false };
                        let made = self.act(i, poll);
                        self.targets.extend(made);
                    }
                    _ if n & 3 == 0 => drop(self.act(i, Payload::PollClose { target })),
                    _ => drop(self.act(i, Payload::PollVote { target, options: vec![n as u8 & 1] })),
                }
            }
            Tema::Listas => {
                let target = if self.targets.is_empty() { [0; 32] } else { *azar.of(&self.targets) };
                let (title, note) = (name.clone(), String::new());
                match azar.below(13) {
                    0 | 1 => {
                        let made = self.act(owner, Payload::TaskAdd { channel, title, note, assignee: member });
                        self.targets.extend(made);
                    }
                    2 => drop(self.act(owner, Payload::TaskEdit { target, title, note })),
                    3 => drop(self.act(owner, Payload::TaskAssign { target, assignee: member })),
                    4 => drop(self.act(anyone, Payload::TaskDone { target, done: n & 1 == 0 })),
                    5 if n & 1 == 0 => drop(self.act(owner, Payload::TaskDelete { target })),
                    5 => drop(self.act(anyone, Payload::WikiDelete { target })),
                    6 | 7 => {
                        let made = self.act(anyone, Payload::WikiAdd { channel, title, body: name });
                        self.targets.extend(made);
                    }
                    8 => drop(self.act(anyone, Payload::WikiEdit { target, title, body: name })),
                    9 => {
                        let put = Payload::CalendarPut {
                            channel,
                            id: [n as u8 & 3; 32],
                            title,
                            note,
                            start: 1000,
                            end: 2000,
                            all_day: false,
                            color: 0,
                            audience: Vec::new(),
                        };
                        self.act(owner, put);
                    }
                    10 => drop(self.act(owner, Payload::CalendarDelete { id: [n as u8 & 3; 32] })),
                    11 => {
                        let items = vec![([n as u8 & 3; 16], "{}".into())];
                        self.act(anyone, Payload::BoardPut { channel, items });
                    }
                    _ => drop(self.act(anyone, Payload::BoardDel { channel, ids: vec![[n as u8 & 3; 16]] })),
                }
            }
            Tema::Cortes => {
                let beto = self.peers[BETO].id;
                let i = BETO + azar.below(2);
                match azar.below(9) {
                    0 => {
                        let channel = [n as u8; 16];
                        if self.act(i, Payload::ChannelCreate { channel, name }).is_some() {
                            self.channels.push(channel);
                        }
                    }
                    1 => drop(self.act(i, Payload::MemberAdd { member: *azar.of(&people[1..]) })),
                    2 | 3 => self.say(azar, i, channel, name),
                    4 => {
                        let who = CARLA + azar.below(2);
                        self.say(azar, who, channel, name);
                    }
                    5 => {
                        self.sync(i, owner);
                        self.role(owner, beto, false);
                    }
                    6 => {
                        self.sync(i, owner);
                        self.act(owner, Payload::MemberRemove { member: beto });
                    }
                    7 => drop(self.act(owner, Payload::MemberAdd { member: beto })),
                    _ => self.role(owner, beto, true),
                }
            }
        }
    }

    fn say(&mut self, azar: &mut Azar, i: usize, channel: ChannelId, text: String) {
        let reply = (!self.targets.is_empty() && azar.below(3) == 0).then(|| *azar.of(&self.targets));
        let payload = match reply {
            Some(reply_to) => Payload::Reply { channel, text, reply_to },
            None => Payload::Message { channel, text },
        };
        let made = self.act(i, payload);
        self.targets.extend(made);
    }

    /// Todo lo que se ha escrito, lo tenga quien lo tenga.
    pub(super) fn events(&self) -> Vec<SignedEvent> {
        let mut out = BTreeMap::new();
        for p in &self.peers {
            for raw in p.store.events_after(&self.log, &[]).unwrap() {
                out.insert(*blake3::hash(&raw.body).as_bytes(), raw);
            }
        }
        out.into_values().collect()
    }

    /// Un equipo que no estaba lo recibe todo en un orden al azar. Lo que aún
    /// no puede entrar se le vuelve a dar, como en cada conexión.
    pub(super) fn observer(&self, azar: &mut Azar, events: &[SignedEvent]) -> Peer {
        let mut p = peer();
        for claim in &self.claims {
            p.learn(claim);
        }
        p.store.add_pending_join(&self.log, &[0; 16], &self.peers[ANA].id, true, &[]).unwrap();
        self.deal(&mut p, azar, events);
        p
    }

    /// `p` recibe esos eventos, en un orden al azar, y todas las claves.
    pub(super) fn deal(&self, p: &mut Peer, azar: &mut Azar, events: &[SignedEvent]) {
        let now = self.now + 60_000;
        let mut queue: Vec<Event> = events.iter().map(|raw| Event::verify(raw.clone()).unwrap()).collect();
        let mut keys: Vec<Key> = self.keys.iter().copied().collect();
        azar.shuffle(&mut keys);
        loop {
            azar.shuffle(&mut queue);
            let before = queue.len() + keys.len();
            // A veces en tanda, como recibe el nodo: tiene que dar lo mismo.
            let batch = azar.below(2) == 0;
            if batch {
                p.store.begin_batch();
            }
            queue.retain(|ev| {
                let out = p.store.ingest(ev, &p.id, now).unwrap();
                if azar.below(8) == 0
                    && let Some(key) = keys.pop()
                {
                    p.store.add_epoch(&self.log, &key, now).unwrap();
                    p.store.apply_pending(&self.log, now).unwrap();
                }
                // Lo rechazado también vuelve: llega antes que el servidor
                // y se pide otra vez al ponerse al día.
                matches!(out, Ingest::NotReady | Ingest::Held { .. } | Ingest::Rejected)
            });
            if batch {
                let me = p.id;
                p.store.end_batch(&me);
                p.store.apply_pending(&self.log, now).unwrap();
            }
            // Tras una tanda se vuelve a intentar: lo que esperaba a sus
            // órdenes ya puede entrar.
            if queue.len() + keys.len() == before && !batch {
                break;
            }
        }
        for key in keys {
            p.store.add_epoch(&self.log, &key, now).unwrap();
        }
        p.store.apply_pending(&self.log, now).unwrap();
    }
}

/// Lo que queda en un equipo, sin lo que es solo suyo (orden de llegada,
/// lecturas, cuándo entró).
pub(super) fn foto(p: &Peer) -> BTreeMap<&'static str, Vec<String>> {
    const TABLAS: [(&str, &str, &str); 21] = [
        ("guardados", "events", "id"),
        ("servidor", "logs", "name, owner, icon, description, invites_closed, host, deleted"),
        ("miembros", "members", "member"),
        ("canales", "channels", "id, name, kind, video, pos, deleted"),
        ("mensajes", "messages", "id, channel, author, reply_to, thread, file_id"),
        ("textos", "messages", "id, text, edited"),
        ("encuestas cerradas", "messages", "id, poll_closed"),
        ("reacciones", "reactions", "message, author, emoji"),
        ("votos", "poll_votes", "message, author, options"),
        ("menciones", "mentions", "message, start, len, who"),
        ("artefactos", "artifacts", "channel, kind"),
        ("tablero", "board", "channel, id, data, deleted"),
        ("calendario", "calendar", "id, channel, author, title, note"),
        ("tareas", "tasks", "id, channel, author, assignee, title, note"),
        ("marcas de tareas", "task_marks", "task, author, done"),
        ("wiki", "wiki", "id, channel, author, title, body"),
        ("votos de la wiki", "wiki_votes", "article, author, rev, vote"),
        ("nombres @", "handles", "member, handle"),
        ("silencios", "mutes", "member, at, until"),
        ("tope de archivos", "file_limits", "at, bytes"),
        ("quién envía archivos", "file_policies", "at, open"),
    ];
    let mut out = BTreeMap::new();
    for (name, table, columns) in TABLAS {
        let fields = columns.split(", ").map(|c| format!("quote({c})")).collect::<Vec<_>>().join(" || ' ' || ");
        let mut q = p.store.db.prepare(&format!("SELECT {fields} FROM {table} ORDER BY 1")).unwrap();
        let rows = q.query_map([], |r| r.get(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap();
        out.insert(name, rows);
    }
    let log: Id32 = p.store.db.query_row("SELECT id FROM logs WHERE kind = 1", [], |r| r.get(0)).unwrap();
    let bosses = p.store.members(&log, &p.id, 0, |_| false).unwrap();
    let bosses = bosses.into_iter().filter(|m| m.is_admin).map(|m| m.id).collect::<BTreeSet<_>>();
    out.insert("administradores", bosses.into_iter().collect());
    out
}

/// En cuántas semillas no coinciden los cinco, por tema y por lo que difiere.
fn reparte(tema: Tema, semillas: u64, relojes: bool) -> BTreeMap<&'static str, (u64, u64)> {
    let mut mal: BTreeMap<&'static str, (u64, u64)> = BTreeMap::new();
    for semilla in 0..semillas {
        let mut azar = Azar(semilla * 7919 + tema as u64);
        let mut w = Mundo::new(&mut azar, relojes);
        for _ in 0..40 {
            w.step(&mut azar, tema);
            if azar.below(3) == 0 {
                let (from, to) = (azar.below(6), azar.below(6));
                if from != to {
                    w.sync(from, to);
                }
            }
        }
        let events = w.events();
        assert!(events.len() > 15, "{tema:?} {semilla}: casi no ha pasado nada");
        let fotos: Vec<_> = (0..5).map(|_| foto(&w.observer(&mut azar, &events))).collect();
        for name in fotos[0].keys() {
            if fotos.iter().any(|f| f[name] != fotos[0][name]) {
                let entry = mal.entry(name).or_insert((0, semilla));
                entry.0 += 1;
            }
        }
    }
    mal
}

/// Control: con los mismos eventos en el mismo orden, la prueba no ve
/// diferencias. Si las viera, estaría midiendo otra cosa.
#[test]
fn en_el_mismo_orden_todo_coincide() {
    for tema in TEMAS {
        let mut azar = Azar(3);
        let mut w = Mundo::new(&mut azar, true);
        for _ in 0..40 {
            w.step(&mut azar, tema);
        }
        let events = w.events();
        let uno = foto(&w.observer(&mut Azar(1), &events));
        assert_eq!(uno, foto(&w.observer(&mut Azar(1), &events)), "{tema:?}");
    }
}

/// Cinco equipos que reciben lo mismo en distinto orden acaban viendo lo
/// mismo. Si no, dice en qué difieren y con qué semilla.
fn acaban_igual(n: u64) {
    let mut total = 0;
    for relojes in [false, true] {
        for tema in TEMAS {
            for (que, (veces, semilla)) in reparte(tema, n, relojes) {
                println!("relojes distintos={relojes} {tema:?}: {que} difiere en {veces} de {n} (semilla {semilla})");
                total += veces;
            }
        }
    }
    assert_eq!(total, 0, "hay equipos que no acaban igual");
}

/// Con pocas semillas, para que corra siempre.
#[test]
fn cinco_equipos_acaban_igual_en_corto() {
    acaban_igual(3);
}

/// Con muchas (`SEMILLAS`): la pasan las pruebas largas de GitHub.
#[test]
#[ignore = "tarda minutos"]
fn cinco_equipos_acaban_igual() {
    acaban_igual(std::env::var("SEMILLAS").ok().and_then(|n| n.parse().ok()).unwrap_or(40));
}
