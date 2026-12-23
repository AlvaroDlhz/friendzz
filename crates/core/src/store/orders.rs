//! Quién manda, quién está y qué vale en un servidor, a partir de sus
//! órdenes (apartados 3 y 4 del paso 1). Es una función pura: con las mismas
//! órdenes da siempre lo mismo, hayan llegado en el orden que hayan llegado.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::account::{Act, ServerAct, root_in};
use crate::event::{
    AuthorId, ChannelId, DeviceId, Id32, MAX_CHANNELS, Payload, valid_description, valid_handle,
    valid_name,
};
use crate::files::FILE_LIMITS;

/// Una orden guardada, con lo que conocía quien la firmó.
pub(super) struct Order {
    pub n: i64,
    pub id: Id32,
    pub author: AuthorId,
    pub person: Id32,
    pub device: DeviceId,
    pub seq: u64,
    /// La hora firmada, sin recortar.
    pub ts: u64,
    /// La mayor hora de las órdenes de su autor hasta esta: no baja nunca.
    pub mts: u64,
    pub payload: Payload,
    /// Si lleva detrás lo que conocía (`Known`).
    pub list: bool,
    /// Hasta qué número de cada autor conocía, ya comprobado.
    pub knows: HashMap<AuthorId, u64>,
}

impl Order {
    /// Si al firmarla ya conocía el número `seq` de `author`.
    pub(super) fn knows_event(&self, author: &AuthorId, seq: u64) -> bool {
        if &self.author == author {
            return self.seq > seq;
        }
        self.knows.get(author).is_some_and(|n| *n >= seq)
    }
}

#[cfg(test)]
thread_local! {
    /// Cuántas veces se ha comparado si una orden es posterior a otra, para
    /// medir en las pruebas cuánto cuesta un cálculo.
    pub(super) static AFTERS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Si `e` es posterior a `f` (apartado 3).
pub(super) fn after(e: &Order, f: &Order) -> bool {
    #[cfg(test)]
    AFTERS.with(|n| n.set(n.get() + 1));
    if e.author == f.author {
        return e.seq > f.seq;
    }
    match (e.list, f.list) {
        (true, true) => e.knows_event(&f.author, f.seq) && !f.knows_event(&e.author, e.seq),
        // Ninguna dice qué conocía: la de hora mayor, sin dejar que baje en
        // un mismo autor, para que no haya corros.
        (false, false) => e.mts > f.mts,
        // La hora no puede ganar a una lista.
        (true, false) => e.knows_event(&f.author, f.seq),
        (false, true) => false,
    }
}

/// Si el alta `add` es de después de la salida `leave`, aunque la firmara la
/// versión anterior, que no dice qué conocía. Entre las dos decide la hora,
/// como en esa versión: si no, quien sale con la nueva no podría volver con
/// una invitación de quien aún no se actualizó. Solo con las salidas, que son
/// de quien sale: a una expulsión o un veto con lista no les gana la hora.
fn back_in(add: &Order, leave: &Order) -> bool {
    matches!(add.payload, Payload::MemberAdd { .. })
        && matches!(leave.payload, Payload::MemberLeave)
        && !add.list
        && leave.list
        && !leave.knows_event(&add.author, add.seq)
        && add.mts > leave.mts
}

/// Una de las órdenes válidas sobre una misma cosa.
struct Choice<'a, T> {
    order: &'a Order,
    /// Dueño 3, administrador 2, miembro 1. Salir, 4: gana a cualquier alta;
    /// pero si, sin contar las salidas, gana una expulsión o un veto, las
    /// salidas de esa persona no cuentan (`seat`), tampoco como cese.
    rank: u8,
    /// Si quita: cesar, expulsar, salir, vetar, cerrar.
    removes: bool,
    value: T,
}

/// La que queda de varias órdenes sobre lo mismo: se descartan las que
/// tienen otra posterior y, entre las que quedan, manda el rango, luego la
/// que quita, luego la hora y por último el autor menor. Si no queda
/// ninguna, por un corro de mentiras, se elige entre todas igual.
fn pick<'a, 'b, T>(choices: &'b [Choice<'a, T>]) -> Option<&'b Choice<'a, T>> {
    pick_by(choices, |d, c| after(d.order, c.order))
}

/// `pick`, con otra forma de decidir si una tapa a otra (`seat`).
fn pick_by<'a, 'b, T>(
    choices: &'b [Choice<'a, T>],
    covers: impl Fn(&Choice<'a, T>, &Choice<'a, T>) -> bool,
) -> Option<&'b Choice<'a, T>> {
    let alive: Vec<&Choice<T>> = choices
        .iter()
        .filter(|c| !choices.iter().any(|d| covers(d, c)))
        .collect();
    let pool = if alive.is_empty() { choices.iter().collect() } else { alive };
    pool.into_iter().max_by_key(|c| {
        (c.rank, c.removes, c.order.ts, Reverse(c.order.author), c.order.seq)
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Channel {
    pub name: String,
    pub created: u64,
    pub kind: i64,
    pub video: bool,
    pub pos: Option<i64>,
    pub deleted: bool,
}

/// Altas, salidas y vetos de alguien, como se guardan en `member_times`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Times {
    pub added: u64,
    pub gone: u64,
    pub ban: u64,
    pub unban: u64,
    pub kick: Option<Id32>,
}

/// Hasta dónde cuenta lo de quien está fuera por una orden sin lista (de
/// antes de este paso): la que decide. Como no dice qué conocía, se mira la
/// hora firmada.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Keep {
    /// La hora firmada de la orden que decide: lo suyo de antes cuenta.
    pub ts: u64,
    pub author: AuthorId,
    pub seq: u64,
}

impl Keep {
    /// Si cuenta esta orden de quien está fuera: firmada antes que la que
    /// le dejó fuera y, si lleva lista, sin conocerla.
    fn allows(&self, o: &Order) -> bool {
        o.ts < self.ts && !(o.list && o.knows_event(&self.author, self.seq))
    }
}

/// Un dueño del servidor, del creador a quien lo tenga ahora (apartado 6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Turn {
    pub owner: Id32,
    /// Su principal: con ella se comprueba lo que decide con sus palabras.
    root: Option<(Id32, Vec<u8>)>,
    /// El equipo con la pluma: solo en su numeración vale lo que decide.
    pub pen: AuthorId,
    /// Huella de la cesión que le hizo dueño; ceros en el turno 0.
    pub prev: Id32,
    /// Desde qué número de cada autor suyo manda. `None` en el turno 0:
    /// desde el principio en todos.
    pub start: Option<BTreeMap<AuthorId, u64>>,
    /// Hasta qué número de cada autor suyo, si ya lo cedió.
    pub end: Option<BTreeMap<AuthorId, u64>>,
    /// La orden con que lo cedió.
    left: Option<usize>,
}

impl Turn {
    fn covers(&self, author: &AuthorId, seq: u64) -> bool {
        self.start.as_ref().is_none_or(|s| s.get(author).is_some_and(|from| seq >= *from))
            && self.end.as_ref().is_none_or(|e| e.get(author).is_some_and(|upto| seq <= *upto))
    }
}

/// Lo que dicen las órdenes de un servidor.
#[derive(Default)]
pub(super) struct State {
    /// El dueño de ahora.
    pub owner: Id32,
    /// Todos los que lo han sido, en orden.
    pub turns: Vec<Turn>,
    /// Escondido por un borrado sin palabras, a esa hora: vuelve si deja
    /// de valer.
    pub hidden: Option<u64>,
    pub admins: BTreeSet<Id32>,
    pub members: BTreeSet<Id32>,
    /// De quien no está dentro: hasta qué número de cada autor suyo cuenta
    /// lo que firmó. Quien no está aquí ni dentro no tiene nada que cuente.
    pub cuts: HashMap<Id32, HashMap<AuthorId, u64>>,
    /// Quien está fuera por una expulsión, un veto o una salida sin lista
    /// (de antes de este paso): decide que no está dentro y, como no dice
    /// qué conocía, de lo suyo solo cuenta lo firmado antes que ella. Las
    /// expulsiones y vetos, hasta que el dueño los vuelva a firmar con lista.
    pub keeps: BTreeMap<Id32, Keep>,
    /// De esas expulsiones y vetos, cuál decide: para volver a firmarla igual.
    pub stale: BTreeMap<Id32, Payload>,
    /// Administradores expulsados con una orden sin lista y que ya vuelven a
    /// estar dentro, sin otra decisión de cargo desde entonces: la hora de
    /// esa expulsión. El dueño les firma un cese que solo conoce lo de antes
    /// (`resign_stale`): así lo que firmaron después de la expulsión deja
    /// de valer como de administrador, sin volver a echarlos.
    pub stale_roles: BTreeMap<Id32, u64>,
    /// Quienes tienen salidas que la capa 3 no cuenta (`Seat::quiet`): la
    /// capa 2 tampoco las cuenta como cese.
    pub(super) quiet: BTreeSet<Id32>,
    pub times: BTreeMap<Id32, Times>,
    /// Las órdenes que valen, por su `n`.
    pub valid: HashSet<i64>,
    pub channels: BTreeMap<ChannelId, Channel>,
    pub name: Option<String>,
    pub icon: Option<Id32>,
    pub description: String,
    pub invites_closed: bool,
    pub invites_ts: u64,
    pub host: Option<DeviceId>,
    pub file_limits: BTreeMap<u64, u64>,
    pub file_policies: BTreeMap<u64, bool>,
    /// (miembro, desde) → hasta.
    pub mutes: BTreeMap<(Id32, u64), u64>,
    pub handles: BTreeMap<Id32, (String, u64)>,
    /// Mensajes quitados por un moderador, y si fue el dueño.
    pub removed: BTreeMap<Id32, bool>,
    pub deleted: bool,
    /// Nombramientos, ceses, expulsiones, vetos y salidas de cada persona,
    /// para saber si era administrador en cada evento suyo.
    roles: HashMap<Id32, Vec<(usize, bool)>>,
    /// Expulsiones y vetos del dueño sin lista, por persona: cuentan como
    /// cese para lo que esa persona firmó a esa hora o después.
    stale_out: HashMap<Id32, Vec<usize>>,
    /// Lo que da `admin_spans`, calculado una sola vez al acabar la capa 2.
    spans: BTreeSet<(Id32, AuthorId, u64, bool)>,
    orders: Vec<Order>,
}

/// Lo que ordena las decisiones sobre el cargo que quedan en `pick`: rango,
/// si quita, hora, autor menor y número.
type RoleKey = (u8, bool, u64, Reverse<AuthorId>, u64);

/// Las decisiones de una persona que no conocen un evento, para elegir
/// entre ellas como `pick` sin volver a compararlas todas con todas. Se van
/// añadiendo y se lleva la cuenta de cuántas posteriores tiene cada una.
struct Room {
    inside: Vec<bool>,
    /// Cuántas de las que están dentro son posteriores a esta.
    beaten: Vec<u32>,
}

impl Room {
    fn new(len: usize) -> Room {
        Room { inside: vec![false; len], beaten: vec![0; len] }
    }

    /// Añade la decisión `j`. `later[d * len + c]` dice si `d` es posterior
    /// a `c`.
    fn add(&mut self, j: usize, later: &[bool]) {
        let len = self.inside.len();
        let mut beaten = 0;
        for c in 0..len {
            if self.inside[c] {
                if later[c * len + j] {
                    beaten += 1;
                }
                if later[j * len + c] {
                    self.beaten[c] += 1;
                }
            }
        }
        self.beaten[j] = beaten;
        self.inside[j] = true;
    }

    /// Lo mismo que `pick(..).is_some_and(|c| c.value)` con las que están
    /// dentro, en el orden de `roles`: de las que no tienen otra posterior
    /// (o de todas, si no queda ninguna), la de clave mayor y, a igualdad,
    /// la última, como `max_by_key`.
    fn admin(&self, keys: &[RoleKey], admin: &[bool]) -> bool {
        let len = self.inside.len();
        let alive = (0..len).any(|j| self.inside[j] && self.beaten[j] == 0);
        let mut won: Option<usize> = None;
        for j in 0..len {
            if !self.inside[j] || (alive && self.beaten[j] != 0) {
                continue;
            }
            if won.is_none_or(|w| keys[j] >= keys[w]) {
                won = Some(j);
            }
        }
        won.is_some_and(|j| admin[j])
    }
}

/// Desde qué número de `author` deja de conocerlo `o`: lo conoce justo en
/// los de antes (`knows_event` es cierto de ahí para abajo). `None` si los
/// conoce todos.
fn first_unknown(o: &Order, author: &AuthorId) -> Option<u64> {
    if &o.author == author {
        return Some(o.seq);
    }
    match o.knows.get(author) {
        Some(n) => n.checked_add(1),
        None => Some(0),
    }
}

impl State {
    /// Si la persona era administradora al firmar su número `seq` desde
    /// `author`: cuenta lo que decidió el dueño sin conocer ese evento. Lo
    /// que se guarda sale de `admin_spans`; esto queda para comprobarlo.
    #[cfg(test)]
    pub fn admin_at(&self, person: &Id32, author: &AuthorId, seq: u64) -> bool {
        self.admin_when(person, author, seq, None)
    }

    /// Como `admin_at` y, si se sabe la hora firmada `ts` del evento, una
    /// expulsión o un veto sin lista firmados a esa hora o antes cuentan
    /// como cese. Sin la hora (lo que se guarda para el contenido), no.
    fn admin_when(&self, person: &Id32, author: &AuthorId, seq: u64, ts: Option<u64>) -> bool {
        let mut choices: Vec<Choice<bool>> = self
            .roles
            .get(person)
            .into_iter()
            .flatten()
            .map(|(i, admin)| (&self.orders[*i], *admin))
            .filter(|(o, _)| !o.knows_event(author, seq))
            .map(|(order, admin)| Choice { order, rank: rank_of_role(order), removes: !admin, value: admin })
            .collect();
        if let Some(ts) = ts {
            for i in self.stale_out.get(person).into_iter().flatten() {
                let order = &self.orders[*i];
                if order.ts <= ts {
                    choices.push(Choice { order, rank: rank_of_role(order), removes: true, value: false });
                }
            }
        }
        pick(&choices).is_some_and(|c| c.value)
    }

    /// Si cada persona era administradora en cada evento suyo, para guardarlo:
    /// `(persona, autor, desde, sí o no)`. Con `author` a ceros, lo que vale
    /// en lo que ninguna decisión conoce; con un autor, desde qué número
    /// cambia en los suyos que alguna conoce. Se calcula una vez, en
    /// `compute`.
    pub fn admin_spans(&self) -> &BTreeSet<(Id32, AuthorId, u64, bool)> {
        &self.spans
    }

    /// Calcula `admin_spans`. Da exactamente lo mismo que mirar `admin_at`
    /// en cada número que cambia (`admin_spans_slow`), pero compara cada
    /// par de decisiones de una persona una sola vez y, para cada autor,
    /// recorre los números de menor a mayor añadiendo las decisiones que
    /// dejan de conocerlos: con R decisiones cuesta del orden de R² por
    /// autor en vez de R³.
    pub(super) fn admin_spans_now(&self) -> BTreeSet<(Id32, AuthorId, u64, bool)> {
        let none = AuthorId([0; 32]);
        let mut out = BTreeSet::new();
        for (person, roles) in &self.roles {
            let list: Vec<&Order> = roles.iter().map(|(i, _)| &self.orders[*i]).collect();
            let len = list.len();
            let admin: Vec<bool> = roles.iter().map(|(_, a)| *a).collect();
            let keys: Vec<RoleKey> = list
                .iter()
                .zip(&admin)
                .map(|(o, a)| (rank_of_role(o), !*a, o.ts, Reverse(o.author), o.seq))
                .collect();
            // Qué decisión es posterior a cuál, una sola vez.
            let mut later = vec![false; len * len];
            for d in 0..len {
                for c in 0..len {
                    later[d * len + c] = after(list[d], list[c]);
                }
            }
            // Lo que ninguna decisión conoce.
            let mut room = Room::new(len);
            for (j, o) in list.iter().enumerate() {
                if !o.knows_event(&none, u64::MAX) {
                    room.add(j, &later);
                }
            }
            out.insert((*person, none, 0, room.admin(&keys, &admin)));
            // Los números donde puede cambiar, por autor, como antes.
            let mut marks: BTreeMap<AuthorId, BTreeSet<u64>> = BTreeMap::new();
            for o in &list {
                marks.entry(o.author).or_default().insert(o.seq);
                for (author, upto) in &o.knows {
                    marks.entry(*author).or_default().insert(upto.saturating_add(1));
                }
            }
            for (author, mut from) in marks {
                from.insert(1);
                // Cada decisión cuenta desde el primer número que no conoce
                // y ya para todos los de después.
                let mut join: Vec<(u64, usize)> = list
                    .iter()
                    .enumerate()
                    .filter_map(|(j, o)| first_unknown(o, &author).map(|s| (s, j)))
                    .collect();
                join.sort_unstable();
                let mut room = Room::new(len);
                let mut next = 0;
                for seq in from {
                    while next < join.len() && join[next].0 <= seq {
                        room.add(join[next].1, &later);
                        next += 1;
                    }
                    out.insert((*person, author, seq, room.admin(&keys, &admin)));
                }
            }
        }
        out
    }

    /// `admin_spans` como se calculaba antes, mirando `admin_at` en cada
    /// número: para comprobar en las pruebas que da lo mismo.
    #[cfg(test)]
    pub(super) fn admin_spans_slow(&self) -> BTreeSet<(Id32, AuthorId, u64, bool)> {
        let mut out = BTreeSet::new();
        for (person, roles) in &self.roles {
            let none = AuthorId([0; 32]);
            out.insert((*person, none, 0, self.admin_at(person, &none, u64::MAX)));
            let mut marks: BTreeMap<AuthorId, BTreeSet<u64>> = BTreeMap::new();
            for (i, _) in roles {
                let o = &self.orders[*i];
                // Conoce los números hasta `upto` de ese autor.
                marks.entry(o.author).or_default().insert(o.seq);
                for (author, upto) in &o.knows {
                    marks.entry(*author).or_default().insert(upto.saturating_add(1));
                }
            }
            for (author, from) in marks {
                for seq in from.into_iter().chain([1]) {
                    out.insert((*person, author, seq, self.admin_at(person, &author, seq)));
                }
            }
        }
        out
    }

    /// Si `person` era dueña al firmar su número `seq` desde `author`.
    pub fn owner_at(&self, person: &Id32, author: &AuthorId, seq: u64) -> bool {
        self.turns.iter().any(|t| &t.owner == person && t.covers(author, seq))
    }

    /// Si alguna salida de `person` cuenta ahora como cese.
    fn roles_of_leaves(&self, person: &Id32) -> bool {
        self.roles
            .get(person)
            .is_some_and(|r| r.iter().any(|(i, _)| matches!(self.orders[*i].payload, Payload::MemberLeave)))
    }

    fn by_owner(&self, o: &Order) -> bool {
        self.owner_at(&o.person, &o.author, o.seq)
    }

    /// Si cuenta lo que firmó `person` con su número `seq` desde `author`,
    /// sin mirar a quien está fuera por una orden sin lista: para eso hace
    /// falta la hora (`counts_order`).
    pub fn counts(&self, person: &Id32, author: &AuthorId, seq: u64) -> bool {
        *person == self.owner
            || self.owner_at(person, author, seq)
            || self.members.contains(person)
            || self.cuts.get(person).and_then(|c| c.get(author)).is_some_and(|n| *n >= seq)
    }

    /// Si cuenta esta orden. De quien está fuera por una orden sin lista,
    /// solo lo firmado antes que ella, salvo en el equipo con que salió,
    /// donde se sabe hasta qué número.
    fn counts_order(&self, o: &Order) -> bool {
        if self.counts(&o.person, &o.author, o.seq) {
            return true;
        }
        if self.cuts.get(&o.person).is_some_and(|c| c.contains_key(&o.author)) {
            return false;
        }
        self.keeps.get(&o.person).is_some_and(|k| k.allows(o))
    }

    /// Dueño 3, administrador 2, miembro 1, en ese evento.
    fn rank(&self, o: &Order) -> u8 {
        if self.by_owner(o) {
            3
        } else if self.admin_when(&o.person, &o.author, o.seq, Some(o.ts)) {
            2
        } else {
            1
        }
    }
}

/// Las decisiones sobre el cargo las toma el dueño; salir es de quien sale,
/// y gana a un nombramiento a la vez: quien vuelve tras salir vuelve sin
/// cargo, como tras una expulsión.
fn rank_of_role(o: &Order) -> u8 {
    match o.payload {
        Payload::MemberLeave => 4,
        // El cese que firma solo el equipo del dueño (`stale_roles`) pierde
        // ante un nombramiento suyo a la vez desde otro equipo: una decisión
        // a mano manda sobre una automática.
        Payload::MemberRole { admin: false, seq: AUTO_CEASE, .. } => 2,
        _ => 3,
    }
}

/// En el `seq` de un cese, que lo firmó el programa y no el dueño a mano
/// (`stale_roles`). Con lista ese número no se usa para nada más.
///
/// La versión publicada lo recorta y lo guarda como un cese más: para lo ya
/// firmado no quita nada (vale desde después del último), pero su permiso de
/// ahora (`is_admin`, que no mira ese número) da a la persona por cesada.
/// Es lo mismo que ya dice esta versión, que no le da el cargo desde la
/// expulsión sin lista (`stale_out`): con el cese, las dos coinciden.
pub(super) const AUTO_CEASE: u64 = u64::MAX;

/// Capa 0: quién ha sido dueño y hasta dónde, y si el dueño lo borró con
/// sus palabras (la orden que lo borra).
fn owner_turns(log: &Id32, orders: &[Order], create: &Order) -> (Vec<Turn>, Option<usize>) {
    let creator = create.person;
    // La principal del creador: la de su primer `OwnerRoot` que se pueda
    // comprobar, antes los de la pluma. Primero se descartan los que no se
    // pueden comprobar: uno defectuoso no tapa a los buenos.
    let root = orders
        .iter()
        .filter(|o| o.person == creator)
        .filter_map(|o| match &o.payload {
            Payload::OwnerRoot { claim } => root_in(claim, &creator).map(|root| (o, root)),
            _ => None,
        })
        .min_by_key(|(o, _)| (o.author != create.author, o.seq, o.author))
        .map(|(_, root)| root);
    let mut turns = vec![Turn {
        owner: creator,
        root,
        pen: create.author,
        prev: [0; 32],
        start: None,
        end: None,
        left: None,
    }];
    let mut acts: Vec<usize> = (0..orders.len())
        .filter(|i| matches!(orders[*i].payload, Payload::ServerAct { .. }))
        .collect();
    acts.sort_by_key(|i| (orders[*i].author, orders[*i].seq));
    loop {
        let k = turns.len() - 1;
        let t = &turns[k];
        let Some((root, root_pq)) = &t.root else { break };
        let mut next = None;
        for i in &acts {
            let o = &orders[*i];
            let Payload::ServerAct { body, sig, pq_sig } = &o.payload else { continue };
            if o.author != t.pen || o.person != t.owner || !t.covers(&o.author, o.seq) {
                continue;
            }
            let Some(act) = ServerAct::open(body, sig, pq_sig, root, root_pq) else { continue };
            if &act.server != log
                || act.owner != t.owner
                || act.turn as usize != k
                || act.pen != t.pen
                || act.prev != t.prev
            {
                continue;
            }
            match act.act {
                Act::Delete => return (turns, Some(*i)),
                Act::Pass { to, answer, last } => {
                    if let Some(turn) = passed(orders, o, &t.owner, to, answer, &last, body) {
                        next = Some((*i, last, turn));
                        break;
                    }
                }
            }
        }
        let Some((i, last, turn)) = next else { break };
        let o = &orders[i];
        let mut end: BTreeMap<AuthorId, u64> = BTreeMap::new();
        for (author, upto, _) in last {
            let e = end.entry(author).or_default();
            *e = (*e).max(upto);
        }
        // La cesión misma es suya como dueño.
        let e = end.entry(o.author).or_default();
        *e = (*e).max(o.seq);
        turns[k].end = Some(end);
        turns[k].left = Some(i);
        turns.push(turn);
    }
    (turns, None)
}

/// El turno que empieza con una cesión, si vale: su respuesta acepta una
/// propuesta del dueño a `to`, la cesión la cita en su lista, y quien la
/// aceptó no se había retirado antes de que el dueño la confirmara.
fn passed(
    orders: &[Order],
    pass: &Order,
    owner: &Id32,
    to: Id32,
    answer: Id32,
    last: &[(AuthorId, u64, Id32)],
    body: &[u8],
) -> Option<Turn> {
    if &to == owner || last.len() > 64 {
        return None;
    }
    let a = orders.iter().find(|o| o.id == answer && o.person == to)?;
    // La cesión tiene que citar la respuesta en su lista: así quien la tenga
    // la guarda aunque `to` esté fuera, y todos los equipos acaban igual.
    if !pass.knows_event(&a.author, a.seq) {
        return None;
    }
    let Payload::OwnerAnswer { offer, claim: Some(claim) } = &a.payload else { return None };
    let f = orders.iter().find(|o| &o.id == offer && &o.person == owner)?;
    if !matches!(f.payload, Payload::OwnerOffer { to: Some(t) } if t == to) {
        return None;
    }
    let retired = orders.iter().any(|o| {
        o.person == to
            && matches!(&o.payload, Payload::OwnerAnswer { offer: x, claim: None } if x == offer)
            && pass.knows_event(&o.author, o.seq)
    });
    if retired {
        return None;
    }
    let root = root_in(claim, &to)?;
    // Manda desde su respuesta en ese equipo y, en los demás, desde su
    // primera orden con lista que conozca la cesión.
    let mut start = BTreeMap::from([(a.author, a.seq + 1)]);
    for o in orders {
        if o.person == to && o.list && o.knows_event(&pass.author, pass.seq) {
            let e = start.entry(o.author).or_insert(o.seq);
            *e = (*e).min(o.seq);
        }
    }
    Some(Turn {
        owner: to,
        root: Some(root),
        pen: a.author,
        prev: ServerAct::digest(body),
        start: Some(start),
        end: None,
        left: None,
    })
}

/// Qué pasa con alguien en una orden de la capa 3.
#[derive(Clone, Copy)]
enum Change {
    Add,
    Leave,
    Out,
}

/// Las altas, salidas, expulsiones y vetos de cada persona (capa 3), por su
/// posición en las órdenes.
struct Moves {
    changes: HashMap<Id32, Vec<(usize, Change)>>,
    bans: HashMap<Id32, Vec<(usize, bool)>>,
    /// De quien está vetado, el veto que decide.
    banned: HashMap<Id32, usize>,
    /// Los sellos del dueño (`Payload::MemberSeal`) de cada persona.
    seals: HashMap<Id32, Vec<usize>>,
}

/// Reúne las órdenes de la capa 3. No depende de quién está dentro.
fn moves(st: &State, passes: &[(usize, Id32)]) -> Moves {
    let owner = st.owner;
    let orders = &st.orders;
    let mut changes: HashMap<Id32, Vec<(usize, Change)>> = HashMap::new();
    let mut bans: HashMap<Id32, Vec<(usize, bool)>> = HashMap::new();
    let mut seals: HashMap<Id32, Vec<usize>> = HashMap::new();
    for (i, o) in orders.iter().enumerate() {
        match &o.payload {
            Payload::MemberSeal { member, .. } if st.by_owner(o) && *member != owner && o.list => {
                seals.entry(*member).or_default().push(i);
            }
            Payload::MemberAdd { member } if *member != owner => {
                changes.entry(*member).or_default().push((i, Change::Add));
            }
            Payload::MemberLeave if !st.by_owner(o) => {
                changes.entry(o.person).or_default().push((i, Change::Leave));
            }
            Payload::MemberRemove { member } if st.by_owner(o) && *member != owner => {
                changes.entry(*member).or_default().push((i, Change::Out));
            }
            Payload::MemberBan { member, on } if st.by_owner(o) && *member != owner => {
                if *on {
                    changes.entry(*member).or_default().push((i, Change::Out));
                }
                bans.entry(*member).or_default().push((i, *on));
            }
            _ => {}
        }
    }
    for (i, person) in passes {
        changes.entry(*person).or_default().push((*i, Change::Add));
    }
    let banned: HashMap<Id32, usize> = bans
        .iter()
        .filter_map(|(member, list)| {
            let choices: Vec<Choice<usize>> = list
                .iter()
                .map(|(i, on)| Choice { order: &orders[*i], rank: 3, removes: *on, value: *i })
                .collect();
            pick(&choices)
                .filter(|c| matches!(c.order.payload, Payload::MemberBan { on: true, .. }))
                .map(|c| (*member, c.value))
        })
        .collect();
    Moves { changes, bans, banned, seals }
}

/// Capa 2: administradores. Solo los nombra y cesa el dueño; expulsar,
/// vetar y salir también quitan el cargo, valgan o no para quién está.
/// Una expulsión de la versión publicada, sin lista, no dice desde dónde:
/// quita el cargo en lo que el expulsado firmó a su hora o después, y en lo
/// de antes no quita nada (`stale_out`). Las salidas de `quiet` no cuentan.
///
/// Las salidas solo se guardan de quien tiene alguna decisión de cargo o
/// ha cedido el servidor: a los demás nunca les da el cargo nada, así que
/// con ellas o sin ellas no lo tienen en ningún evento, y cientos de
/// salidas de gente sin cargo no hacen más lento el cálculo.
fn layer2(st: &mut State, passes: &[(usize, Id32)], quiet: &BTreeSet<Id32>) {
    let owner = st.owner;
    st.roles.clear();
    st.stale_out.clear();
    let decided: HashSet<Id32> = st
        .orders
        .iter()
        .filter_map(|o| match &o.payload {
            Payload::MemberRole { member, .. } if st.by_owner(o) && *member != owner => Some(*member),
            _ => None,
        })
        .chain(passes.iter().map(|(_, p)| *p))
        .collect();
    let mut roles: HashMap<Id32, Vec<(usize, bool)>> = HashMap::new();
    let mut stale_out: HashMap<Id32, Vec<usize>> = HashMap::new();
    for (i, o) in st.orders.iter().enumerate() {
        if let Payload::MemberRemove { member } | Payload::MemberBan { member, on: true } = &o.payload
            && st.by_owner(o)
            && *member != owner
            && !o.list
        {
            stale_out.entry(*member).or_default().push(i);
        }
        let decision = match &o.payload {
            Payload::MemberRole { member, admin, .. } if st.by_owner(o) && *member != owner => {
                Some((*member, *admin))
            }
            Payload::MemberRemove { member } | Payload::MemberBan { member, on: true }
                if st.by_owner(o) && *member != owner && o.list =>
            {
                Some((*member, false))
            }
            Payload::MemberLeave if !st.by_owner(o) && decided.contains(&o.person) && !quiet.contains(&o.person) => {
                Some((o.person, false))
            }
            _ => None,
        };
        if let Some((member, admin)) = decision {
            roles.entry(member).or_default().push((i, admin));
        }
    }
    for (i, person) in passes {
        roles.entry(*person).or_default().push((*i, true));
    }
    st.roles = roles;
    st.stale_out = stale_out;
    // Quién lo es ahora: todas las decisiones cuentan, también las
    // expulsiones sin lista.
    let none = AuthorId([0; 32]);
    let admins: BTreeSet<Id32> =
        st.roles.keys().filter(|m| st.admin_when(m, &none, u64::MAX, Some(u64::MAX))).copied().collect();
    st.admins = admins;
    // Desde qué número era cada uno administrador, una sola vez por vuelta:
    // solo depende de las decisiones de cargo.
    st.spans = st.admin_spans_now();
}

/// `State::stale_roles`: quien fue administrador, tiene una expulsión sin
/// lista del dueño, está dentro otra vez y ninguna decisión de cargo
/// posterior a esa expulsión. Si hay varias, la más antigua.
fn stale_roles(st: &State) -> BTreeMap<Id32, u64> {
    let mut out = BTreeMap::new();
    for (person, outs) in &st.stale_out {
        if !st.members.contains(person) || st.stale.contains_key(person) {
            continue;
        }
        let Some(roles) = st.roles.get(person) else { continue };
        let decided_after = |k: &Order| {
            roles.iter().any(|(i, _)| {
                let r = &st.orders[*i];
                matches!(r.payload, Payload::MemberRole { .. }) && after(r, k)
            })
        };
        // Si era administrador cuando le expulsaron: la expulsión no tiene
        // lista, así que lo anterior a ella se mira por la hora, entre las
        // decisiones del dueño (que firma las dos).
        let admin_then = |k: &Order| {
            let choices: Vec<Choice<bool>> = roles
                .iter()
                .map(|(i, admin)| (&st.orders[*i], *admin))
                .filter(|(r, _)| r.ts <= k.ts)
                .map(|(order, admin)| Choice { order, rank: rank_of_role(order), removes: !admin, value: admin })
                .collect();
            pick(&choices).is_some_and(|c| c.value)
        };
        let ts = outs
            .iter()
            .map(|i| &st.orders[*i])
            .filter(|k| !decided_after(k) && admin_then(k))
            .map(|k| k.ts)
            .min();
        if let Some(ts) = ts {
            out.insert(*person, ts);
        }
    }
    out
}

/// Lo que dice la capa 3 de una persona en una vuelta.
#[derive(Clone, Default, PartialEq)]
struct Seat {
    /// Está dentro.
    member: bool,
    /// Está fuera: hasta qué número de cada autor suyo cuenta lo que firmó.
    cut: Option<HashMap<AuthorId, u64>>,
    /// Está fuera por una orden sin lista: lo suyo cuenta por la hora
    /// firmada (`Keep`).
    keep: Option<Keep>,
    /// Lo que el dueño tiene que firmar porque deja a alguien fuera por la
    /// hora: un sello (`Payload::MemberSeal`) de la orden sin lista que
    /// decide.
    stale: Option<Payload>,
    /// Tiene salidas y no cuentan: gana una expulsión que no las conocía.
    quiet: bool,
    times: Times,
}

#[cfg(test)]
thread_local! {
    /// Cuántas veces se ha mirado a alguien en la capa 3, para las pruebas.
    pub(super) static SEATS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Si `person` está dentro, mirando solo quién contaba en la vuelta
/// anterior (`st.members`, `st.cuts`, `st.keeps`). Solo depende de esa
/// persona y de quienes firmaron sus altas: por eso basta con volver a
/// mirarla cuando cambia alguno de ellos.
///
/// La regla entera (decisión de Alvaro, 21-12-2026):
///
/// 1. Si tiene un veto en vigor (`Moves::banned`), está fuera. Si no tenía
///    lista, se fija con un sello (punto 7).
/// 2. Si no, gana una de sus altas, salidas y expulsiones (`decide`): la
///    posterior y, a la vez, salir antes que expulsar y expulsar antes que
///    dar de alta. Si sin contar las salidas gana una expulsión, sus salidas
///    no cuentan (`quiet`). Una salida firmada por quien ya había salido (sin
///    un alta posterior a esa salida que conociera) no cuenta: no todos los
///    equipos la guardan (tope), `repeated`. «Posterior» sigue cadenas de
///    órdenes de esa persona (`chain`): con y sin lista no encadena solo.
///    Las cadenas no pasan por lo que firma ella misma. Entre un alta sin
///    lista y una salida con lista que no la conocía decide la hora
///    (`back_in`).
/// 3. Un veto con lista ya levantado entra ahí de otra manera: sigue
///    anulando las altas y los vetos que conocía, no tapa expulsiones ni
///    salidas, y pierde ante cualquier otra que quede (rango 0). Si no
///    queda ninguna que le gane, decide él, y las salidas que no conocía no
///    cuentan, como con una expulsión. Así vuelve quien tenga un alta que no
///    lo conocía, y nadie sin ella; una expulsión o una salida aparte siguen
///    contando. Un veto levantado sin lista no dice qué altas conocía:
///    cuenta como una expulsión.
/// 4. Dentro si gana un alta.
/// 5. Fuera por una salida: con el corte de esa salida.
/// 6. Fuera por una expulsión o un veto, en vigor o levantado: con el corte
///    más bajo, en cada autor, de los de todas las expulsiones y vetos que
///    siguen en pie (`standing`). Quitar a alguien dos veces, también desde
///    dos equipos del dueño, no hace contar más que quitarlo una; y si
///    volvió entre medias, lo de antes ya no limita lo que escribió al
///    volver. Una salida que conocía alguna de ellas, sin alta posterior,
///    limita también. La hora de salida es la del veto que estaba en vigor
///    antes de levantarlo (`in_force_before_lift`), si seguro que no volvió.
/// 7. Lo que deja a alguien fuera por la hora (sin lista) se fija con un
///    sello del dueño (`Payload::MemberSeal`), para que cuente por número y
///    con tope: da el corte (quien lo firma no conoce lo de después,
///    `sealed_upto`) y no decide nada, así que un alta o un levantamiento
///    que no conocía siguen contando. De una salida, el corte en el equipo
///    con que salió es siempre el de la salida. Nunca se repone un veto.
///    De una expulsión o un veto manda lo que sabía el dueño (decisión de
///    Alvaro, 21-12-2026): lo que tenía al firmarlos y lo firmado antes por
///    la hora que le haya llegado al sellar. Lo que esa persona escribió
///    antes y solo le llegó a otros deja de contar para todos al sellar, y
///    a quien invitó así hay que volver a invitarlo. Mientras a alguna de
///    las que siguen en pie le falte el sello, limitan las que tienen lista;
///    si no la tiene ninguna, la de hora menor.
/// 8. Sin ningún alta que cuente, el corte queda vacío.
///
/// `exhaustiva` (en las pruebas) comprueba la regla con todas las historias
/// cortas, en tres órdenes de llegada más el suyo, y guardando como un
/// equipo que las recibe de una en una.
fn seat(st: &State, moves: &Moves, person: &Id32) -> Seat {
    #[cfg(test)]
    SEATS.with(|n| n.set(n.get() + 1));
    let orders = &st.orders;
    let ban: Option<&Order> = moves.banned.get(person).map(|i| &orders[*i]);
    // Los vetos con lista ya levantados (regla en `Seat`).
    let lifted: Vec<&Order> = match ban {
        Some(_) => Vec::new(),
        None => moves.changes[person]
            .iter()
            .map(|(i, _)| &orders[*i])
            .filter(|o| o.list && matches!(o.payload, Payload::MemberBan { on: true, .. }))
            .collect(),
    };
    let is_lifted = |o: &Order| lifted.iter().any(|b| std::ptr::eq(*b, o));
    // El sello de una orden sin lista: si hay más de uno (dos equipos del
    // dueño), el primero por hora, autor y número.
    let seal_of = |o: &Order| -> Option<&Order> {
        moves
            .seals
            .get(person)?
            .iter()
            .map(|i| &orders[*i])
            .filter(|s| matches!(s.payload, Payload::MemberSeal { order, .. } if order == o.id))
            .min_by_key(|s| (s.ts, s.author, s.seq))
    };
    let choices: Vec<Choice<Change>> = moves.changes[person]
        .iter()
        .filter_map(|(i, change)| {
            let order = &orders[*i];
            let (rank, removes) = match change {
                Change::Add => {
                    if !st.counts_order(order) {
                        return None;
                    }
                    (st.rank(order), false)
                }
                Change::Leave => (4, true),
                Change::Out if is_lifted(order) => (0, true),
                Change::Out => (3, true),
            };
            Some(Choice { order, rank, removes, value: *change })
        })
        .collect();
    // Una salida firmada por quien ya había salido no cuenta (`repeated`).
    let adds: Vec<&Order> =
        choices.iter().filter(|c| matches!(c.value, Change::Add)).map(|c| c.order).collect();
    let leaves: Vec<&Order> =
        choices.iter().filter(|c| matches!(c.value, Change::Leave)).map(|c| c.order).collect();
    // Las órdenes de esta persona por las que pasan las cadenas: las que
    // deciden (un alta que no cuenta no ordena nada) y sus vetos.
    let mut mine: Vec<&Order> = Vec::new();
    let mut taken: HashSet<usize> = HashSet::new();
    for (i, change) in &moves.changes[person] {
        if matches!(change, Change::Add) && !st.counts_order(&orders[*i]) {
            continue;
        }
        if taken.insert(*i) {
            mine.push(&orders[*i]);
        }
    }
    for (i, _) in moves.bans.get(person).into_iter().flatten() {
        if taken.insert(*i) {
            mine.push(&orders[*i]);
        }
    }
    let at: HashMap<*const Order, usize> =
        mine.iter().enumerate().map(|(k, o)| (*o as *const Order, k)).collect();
    let ix = |o: &Order| at[&(o as *const Order)];
    let later = Reach::new(&mine, person, &|d, c| after(d, c) || back_in(d, c));
    let again = repeated(&leaves, &adds, &later, &at);
    let choices: Vec<Choice<Change>> = choices
        .iter()
        .filter(|c| !leaves.iter().zip(&again).any(|(l, r)| *r && std::ptr::eq(*l, c.order)))
        .map(|c| Choice { order: c.order, rank: c.rank, removes: c.removes, value: c.value })
        .collect();
    // Un veto levantado solo tapa altas y otros vetos: no expulsiones ni
    // salidas. Posterior también por una cadena (`Reach`).
    let edge = |d: &Order, c: &Order| {
        if is_lifted(d) && !matches!(c.payload, Payload::MemberAdd { .. }) && !is_ban(c) {
            return false;
        }
        after(d, c) || back_in(d, c)
    };
    let dom = Reach::new(&mine, person, &edge);
    let covers = |d: &Choice<Change>, c: &Choice<Change>| {
        dom.has(at[&(d.order as *const Order)], at[&(c.order as *const Order)])
    };
    let (won, quiet) = decide(&choices, &covers);
    let mut seat = Seat { quiet, ..Seat::default() };
    if let Some(b) = moves.bans.get(person) {
        let choices: Vec<Choice<bool>> = b
            .iter()
            .map(|(i, on)| Choice { order: &orders[*i], rank: 3, removes: *on, value: *on })
            .collect();
        if let Some(c) = pick(&choices) {
            if c.value {
                seat.times.ban = c.order.ts.max(1);
            } else {
                seat.times.unban = c.order.ts.max(1);
            }
        }
    }
    let out: &Order = match (won, ban) {
        (Some((_, Change::Add)), None) => {
            let (o, _) = won.expect("hay alta");
            seat.member = true;
            seat.times.added = o.ts.max(1);
            return seat;
        }
        (_, Some(b)) => b,
        (None, None) => return seat,
        (Some((w, change)), None) => {
            // Sin haber vuelto con un alta nueva, salió con el veto que
            // estaba en vigor: levantarlo no cambia cuándo.
            let before = (!matches!(change, Change::Leave)).then(|| in_force_before_lift(orders, moves, person)).flatten();
            match before {
                Some(b) if b.list => {
                    let mut fresh =
                        adds.iter().filter(|a| !lifted.iter().any(|l| after(l, a)));
                    if fresh.any(|a| possibly_after(w, a)) { w } else { b }
                }
                _ => w,
            }
        }
    };
    let leave = matches!(out.payload, Payload::MemberLeave);
    if adds.is_empty() {
        // Punto 8.
        seat.cut = Some(HashMap::new());
    } else if leave {
        // De una salida se sabe el número exacto en el equipo con que salió:
        // su sello no puede quitar nada de antes.
        let sealed = if out.list { None } else { seal_of(out) };
        let mut cut = cut_by(sealed.unwrap_or(out));
        cut.insert(out.author, out.seq.saturating_sub(1));
        seat.cut = Some(cut);
        if !out.list && sealed.is_none() {
            // En sus demás equipos, por la hora, hasta que se fije.
            seat.keep = Some(Keep { ts: out.ts, author: out.author, seq: out.seq });
            seat.stale = Some(Payload::MemberSeal { member: *person, order: out.id });
        }
    } else {
        // La que le deja fuera: el veto en vigor o la que gana.
        let decides = ban.or(won.map(|(o, _)| o)).expect("está fuera");
        let outs: Vec<&Order> = moves.changes[person]
            .iter()
            .filter(|(_, change)| matches!(change, Change::Out))
            .map(|(i, _)| &orders[*i])
            .collect();
        let lifts: Vec<&Order> =
            moves.bans.get(person).into_iter().flatten().filter(|(_, on)| !on).map(|(i, _)| &orders[*i]).collect();
        // Con la misma idea de «posterior» con la que se decide si vuelve
        // (`dom`), también con el veto aún en vigor: levantarlo no la cambia.
        let whole = (ban.is_some() && outs.len() > 1).then(|| {
            Reach::new(&mine, person, &|d, c| {
                let lifts_only = d.list && is_ban(d);
                (!lifts_only || matches!(c.payload, Payload::MemberAdd { .. }) || is_ban(c))
                    && (after(d, c) || back_in(d, c))
            })
        });
        let up = standing(decides, &outs, &lifts, &adds, whole.as_ref().unwrap_or(&dom), &at);
        // Con lista, o con la de su sello, en lugar de la orden.
        let mut lists: Vec<&Order> = Vec::new();
        let mut bare: Vec<&Order> = Vec::new();
        for o in up {
            match if o.list { Some(o) } else { seal_of(o) } {
                Some(by) => lists.push(by),
                None => bare.push(o),
            }
        }
        let first = bare.into_iter().min_by_key(|o| (o.ts, o.author, o.seq));
        if let Some((one, rest)) = lists.split_first() {
            let mut cut = cut_by(one);
            for by in rest {
                let other = cut_by(by);
                // Quien no cita a un autor no conocía nada suyo.
                cut.retain(|author, upto| match other.get(author) {
                    Some(n) => {
                        *upto = (*upto).min(*n);
                        true
                    }
                    None => false,
                });
            }
            // Una salida que alguna conocía y tras la que no volvió: solo en
            // el equipo con que salió. Lo que su lista cita de los demás no
            // todos lo guardan (tope), y cada uno acabaría con un corte.
            for (l, _) in leaves.iter().zip(&again).filter(|(_, r)| !**r) {
                if lists.iter().any(|by| by.knows_event(&l.author, l.seq))
                    && !adds.iter().any(|a| later.has(ix(a), ix(l)))
                {
                    if let Some(upto) = cut.get_mut(&l.author) {
                        *upto = (*upto).min(l.seq.saturating_sub(1));
                    }
                }
            }
            seat.cut = Some(cut);
        } else if let Some(o) = first {
            // Ninguna dice qué conocía: de lo suyo cuenta lo firmado antes
            // de la primera.
            seat.keep = Some(Keep { ts: o.ts, author: o.author, seq: o.seq });
        }
        // Se fija con un sello (punto 7), también el veto en vigor: firmarlo
        // otra vez lo repondría si otro equipo del dueño ya lo levantó. De
        // una en una: al fijar esta sale la siguiente.
        seat.stale = first.map(|o| Payload::MemberSeal { member: *person, order: o.id });
    }
    seat.times.gone = out.ts.max(1);
    if !leave {
        seat.times.kick = Some(out.id);
    }
    seat
}

/// Hasta dónde conocía `o` cada autor, y en el suyo, lo de antes de ella.
fn cut_by(o: &Order) -> HashMap<AuthorId, u64> {
    let mut cut = o.knows.clone();
    cut.insert(o.author, o.seq.saturating_sub(1));
    cut
}

/// De las expulsiones y vetos de alguien que está fuera, los que siguen en
/// pie: los que no dejó atrás volviendo a entrar. Nunca sale vacía: si no
/// quedara ninguna, vale `decides`.
///
/// - Una expulsión, si no hay un alta posterior que cuente. Que otra
///   expulsión tapara después ese alta da igual: volvió.
/// - Un veto sin levantar, siempre: un alta no lo levanta.
/// - Un veto levantado, si no volvió al levantarlo. Vuelve con un alta que
///   ese veto no conocía (sin lista no se sabe: que sea posterior), salvo
///   que al levantarlo ya la hubiera tapado otra expulsión u otro veto. Uno
///   sin lista cae también con el que lo repitió con ella.
/// - `decides`, siempre, salvo que sea un veto levantado: entre varios
///   levantados gana uno por la hora, y puede que de ese ya volviera.
///
/// Que cuenten más altas solo puede dejar menos en pie. Con tablas de bits,
/// como `Reach`: expulsiones × altas × órdenes / 64.
fn standing<'a>(
    decides: &'a Order,
    outs: &[&'a Order],
    lifts: &[&Order],
    adds: &[&Order],
    later: &Reach,
    at: &HashMap<*const Order, usize>,
) -> Vec<&'a Order> {
    // Casi siempre solo hay una.
    if outs.len() < 2 {
        return vec![decides];
    }
    let ix = |o: &Order| at[&(o as *const Order)];
    let bits = |list: &[&Order], f: &dyn Fn(usize) -> bool| {
        let mut v = vec![0u64; later.words];
        for k in list.iter().map(|o| ix(o)).filter(|k| f(*k)) {
            v[k / 64] |= 1 << (k % 64);
        }
        v
    };
    let meet = |x: &[u64], y: &[u64]| x.iter().zip(y).any(|(x, y)| x & y != 0);
    // De cada alta, los levantamientos con los que habría vuelto.
    let opens: Vec<Vec<u64>> = adds
        .iter()
        .map(|a| {
            let over = bits(outs, &|r| later.has(r, ix(a)));
            bits(lifts, &|u| !meet(later.row(u), &over))
        })
        .collect();
    // Si volvió al levantar ese veto.
    let left = |o: &Order| {
        let k = ix(o);
        let lifted = bits(lifts, &|u| later.has(u, k));
        adds.iter().zip(&opens).any(|(a, open)| {
            let new = if o.list { !later.has(k, ix(a)) } else { later.has(ix(a), k) };
            new && meet(&lifted, open)
        })
    };
    let bans: Vec<(&Order, bool)> = outs.iter().filter(|o| is_ban(o)).map(|o| (*o, left(o))).collect();
    let stands = |o: &Order| {
        let k = ix(o);
        if !is_ban(o) {
            return !adds.iter().any(|a| later.has(ix(a), k));
        }
        !bans.iter().any(|(b, left)| {
            *left && (std::ptr::eq(*b, o) || (!o.list && b.list && later.has(ix(b), k)))
        })
    };
    let sure = !is_ban(decides) || !lifts.iter().any(|u| later.has(ix(u), ix(decides)));
    let up: Vec<&Order> =
        outs.iter().filter(|o| (sure && std::ptr::eq(**o, decides)) || stands(o)).copied().collect();
    if up.is_empty() { vec![decides] } else { up }
}

/// De cada salida, si la firmó quien ya había salido: es posterior a otra
/// salida suya que cuenta, y no conoce ningún alta posterior (por una
/// cadena, `later`) a esa salida. Lo que firma quien ya está fuera por su
/// propia salida no cambia nada, y no todos los equipos lo guardan (tope).
/// Sin lista no se sabe si conocía un alta con lista: entonces puede que
/// sí, y cuenta.
///
/// Con tablas de bits: de cada salida, qué altas son posteriores a ella y
/// cuáles pudo conocer. Cuesta salidas² × altas / 64.
fn repeated(leaves: &[&Order], adds: &[&Order], later: &Reach, at: &HashMap<*const Order, usize>) -> Vec<bool> {
    let ix = |o: &Order| at[&(o as *const Order)];
    let words = adds.len().div_ceil(64).max(1);
    let bits = |f: &dyn Fn(&Order) -> bool| {
        let mut v = vec![0u64; words];
        for (k, a) in adds.iter().enumerate() {
            if f(a) {
                v[k / 64] |= 1 << (k % 64);
            }
        }
        v
    };
    let after_leave: Vec<Vec<u64>> = leaves.iter().map(|l0| bits(&|a| later.has(ix(a), ix(l0)))).collect();
    let known: Vec<Vec<u64>> = leaves
        .iter()
        .map(|l| bits(&|a| later.has(ix(l), ix(a)) || (!l.list && a.list && !later.has(ix(a), ix(l)))))
        .collect();
    let readmitted = |i: usize, j: usize| {
        #[cfg(test)]
        AFTERS.with(|n| n.set(n.get() + words as u64));
        after_leave[j].iter().zip(&known[i]).any(|(x, y)| x & y != 0)
    };
    fn go(
        i: usize,
        leaves: &[&Order],
        readmitted: &dyn Fn(usize, usize) -> bool,
        memo: &mut Vec<Option<bool>>,
    ) -> bool {
        if let Some(r) = memo[i] {
            return r;
        }
        // Un corro de mentiras no se repite.
        memo[i] = Some(false);
        let l = leaves[i];
        let r = (0..leaves.len())
            .any(|j| j != i && after(l, leaves[j]) && !go(j, leaves, readmitted, memo) && !readmitted(i, j));
        memo[i] = Some(r);
        r
    }
    let mut memo = vec![None; leaves.len()];
    (0..leaves.len()).map(|i| go(i, leaves, &readmitted, &mut memo)).collect()
}

/// Qué orden de una persona es posterior a cuál por una cadena de `edge`
/// (`after` no encadena solo entre órdenes con y sin lista), calculado una
/// vez por persona con tablas de bits (Warshall): órdenes² llamadas a
/// `edge` y órdenes³ / 64 operaciones. La cadena no pasa por lo que firma
/// la propia persona: su hora no ordena lo de los demás, y lo suyo de
/// cuando ya no cuenta no todos los equipos lo guardan (tope).
struct Reach {
    words: usize,
    rows: Vec<u64>,
}

impl Reach {
    fn new(mine: &[&Order], person: &Id32, edge: &dyn Fn(&Order, &Order) -> bool) -> Reach {
        let n = mine.len();
        let words = n.div_ceil(64).max(1);
        let mut rows = vec![0u64; n * words];
        for x in 0..n {
            for y in 0..n {
                if x != y && edge(mine[x], mine[y]) {
                    rows[x * words + y / 64] |= 1 << (y % 64);
                }
            }
        }
        for k in 0..n {
            if mine[k].person == *person {
                continue;
            }
            let through: Vec<u64> = rows[k * words..(k + 1) * words].to_vec();
            for x in 0..n {
                if rows[x * words + k / 64] >> (k % 64) & 1 == 1 {
                    #[cfg(test)]
                    AFTERS.with(|c| c.set(c.get() + words as u64));
                    for (w, t) in through.iter().enumerate() {
                        rows[x * words + w] |= t;
                    }
                }
            }
        }
        Reach { words, rows }
    }

    /// A cuáles es posterior `x`, en bits.
    fn row(&self, x: usize) -> &[u64] {
        &self.rows[x * self.words..(x + 1) * self.words]
    }

    /// Si `x` es posterior a `y`. Nunca a sí misma, aunque haya un corro.
    fn has(&self, x: usize, y: usize) -> bool {
        x != y && self.rows[x * self.words + y / 64] >> (y % 64) & 1 == 1
    }
}

/// Si `w` es posterior a `a`, o puede serlo: entre una orden con lista y
/// otra sin ella no se sabe el orden, salvo que la de lista conozca a la
/// otra.
fn possibly_after(w: &Order, a: &Order) -> bool {
    after(w, a) || (w.list != a.list && !after(a, w))
}

fn is_ban(o: &Order) -> bool {
    matches!(o.payload, Payload::MemberBan { on: true, .. })
}

/// El veto que estaba en vigor antes de levantarlo: el que gana si se
/// quitan, uno a uno, los levantamientos que ganan.
fn in_force_before_lift<'a>(orders: &'a [Order], moves: &Moves, person: &Id32) -> Option<&'a Order> {
    // Como `pick` una y otra vez quitando cada levantamiento que gana, pero
    // contando una sola vez quién es posterior a quién: vetos².
    let bans: Vec<(&Order, bool)> = moves.bans.get(person)?.iter().map(|(i, on)| (&orders[*i], *on)).collect();
    let n = bans.len();
    let mut alive = vec![true; n];
    let mut over: Vec<usize> =
        (0..n).map(|k| (0..n).filter(|d| *d != k && after(bans[*d].0, bans[k].0)).count()).collect();
    loop {
        let free: Vec<usize> = (0..n).filter(|k| alive[*k] && over[*k] == 0).collect();
        let pool: Vec<usize> = if free.is_empty() { (0..n).filter(|k| alive[*k]).collect() } else { free };
        let c = pool.into_iter().max_by_key(|k| {
            let (o, on) = bans[*k];
            (on, o.ts, Reverse(o.author), o.seq)
        })?;
        if bans[c].1 {
            return Some(bans[c].0);
        }
        alive[c] = false;
        for k in 0..n {
            if alive[k] && after(bans[c].0, bans[k].0) {
                over[k] -= 1;
            }
        }
    }
}

/// Qué gana entre las altas, salidas y expulsiones de una persona, y si
/// tiene salidas que no cuentan.
///
/// Primero sin las salidas: si gana una expulsión, una salida que esa
/// expulsión no conocía no cuenta. La firmó alguien que ya estaba fuera, y
/// no todos los equipos la guardan (lo de quien está fuera tiene tope), así
/// que si contara cada equipo podría acabar con un corte distinto. Cuenta lo
/// que conocía la expulsión (decisión de Alvaro, 21-12-2026).
fn decide<'a>(
    choices: &[Choice<'a, Change>],
    covers: &dyn Fn(&Choice<'a, Change>, &Choice<'a, Change>) -> bool,
) -> (Option<(&'a Order, Change)>, bool) {
    let others: Vec<Choice<Change>> = choices
        .iter()
        .filter(|c| !matches!(c.value, Change::Leave))
        .map(|c| Choice { order: c.order, rank: c.rank, removes: c.removes, value: c.value })
        .collect();
    let won = match pick_by(&others, covers) {
        Some(c) if matches!(c.value, Change::Out) => Some((c.order, c.value)),
        _ => pick_by(choices, covers).map(|c| (c.order, c.value)),
    };
    let quiet = others.len() < choices.len() && won.is_some_and(|(_, v)| matches!(v, Change::Out));
    (won, quiet)
}

/// Apunta en el estado lo que dice la capa 3 de una persona. Al dueño no se
/// le saca nunca de `members`.
fn place(st: &mut State, person: Id32, s: &Seat) {
    if s.member {
        st.members.insert(person);
    } else if person != st.owner {
        st.members.remove(&person);
    }
    match &s.cut {
        Some(cut) => {
            st.cuts.insert(person, cut.clone());
        }
        None => {
            st.cuts.remove(&person);
        }
    }
    match s.keep {
        Some(k) => {
            st.keeps.insert(person, k);
        }
        None => {
            st.keeps.remove(&person);
        }
    }
    match &s.stale {
        Some(payload) => {
            st.stale.insert(person, payload.clone());
        }
        None => {
            st.stale.remove(&person);
        }
    }
    if s.quiet {
        st.quiet.insert(person);
    } else {
        st.quiet.remove(&person);
    }
    st.times.insert(person, s.times.clone());
}

/// Tope de vueltas de la capa 3. Lo que sale de una persona solo cambia
/// cuando pasa a contar una de sus altas, y desde ahí sigue contando: basta
/// una vuelta por alta. Su corte puede subir varias veces, así que contar
/// solo personas se quedaría corto.
fn rounds(moves: &Moves) -> usize {
    let adds = moves.changes.values().flatten().filter(|(_, c)| matches!(c, Change::Add)).count();
    moves.changes.len() + adds + 2
}

/// Capa 3: quién está dentro. Se parte del dueño y se añade gente hasta que
/// no cambie nada, por vueltas: en cada vuelta cada persona se mira con lo
/// que dejó la anterior, como si se mirara a todas a la vez.
///
/// Solo se vuelve a mirar a quien tiene un alta firmada por alguien que
/// cambió en la vuelta anterior: a los demás les saldría lo mismo, porque
/// `seat` no mira nada más. Así el resultado es exactamente el de mirar a
/// todas en cada vuelta (`layer3_all`), con el mismo tope de vueltas, aunque
/// algún caso raro no se asiente, y una cadena de L altas cuesta del orden
/// de L y no de L por todas las personas.
fn layer3(st: &mut State, moves: &Moves) {
    let owner = st.owner;
    st.members.insert(owner);
    let rounds = rounds(moves);
    // A quién afecta cada persona: a quienes dio de alta ella.
    let mut follows: HashMap<Id32, BTreeSet<Id32>> = HashMap::new();
    for (person, list) in &moves.changes {
        for (i, change) in list {
            if matches!(change, Change::Add) {
                follows.entry(st.orders[*i].person).or_default().insert(*person);
            }
        }
    }
    // Lo último que salió de cada persona; quien no está aún, nada.
    let mut seats: HashMap<Id32, Seat> = HashMap::new();
    // En la primera vuelta se mira a todas.
    let mut dirty: BTreeSet<Id32> = moves.changes.keys().copied().collect();
    for _ in 0..rounds {
        if dirty.is_empty() {
            break;
        }
        // Primero se mira a todas las de esta vuelta y luego se apunta, para
        // que ninguna vea lo de esta misma vuelta.
        let view: &State = &*st;
        let fresh: Vec<(Id32, Seat)> = dirty.iter().map(|p| (*p, seat(view, moves, p))).collect();
        dirty.clear();
        for (person, new) in fresh {
            // Cualquier cambio, no solo dentro o fuera: si `counts` llega a
            // mirar algo más de la persona, sigue valiendo.
            let moved = seats.get(&person).map_or(new != Seat::default(), |old| *old != new);
            if moved && let Some(next) = follows.get(&person) {
                dirty.extend(next.iter().copied());
            }
            place(st, person, &new);
            seats.insert(person, new);
        }
    }
}

/// La capa 3 de antes: mira a todas las personas en cada vuelta. Solo para
/// comprobar en las pruebas que `layer3` da lo mismo.
#[cfg(test)]
fn layer3_all(st: &mut State, moves: &Moves) {
    let owner = st.owner;
    st.members.insert(owner);
    let mut people: Vec<&Id32> = moves.changes.keys().collect();
    people.sort();
    for _ in 0..rounds(moves) {
        let view: &State = &*st;
        let seats: Vec<(Id32, Seat)> = people.iter().map(|p| (**p, seat(view, moves, p))).collect();
        let mut members = BTreeSet::from([owner]);
        let mut cuts = HashMap::new();
        let mut keeps = BTreeMap::new();
        let mut stale = BTreeMap::new();
        let mut times = BTreeMap::new();
        let mut quiet = BTreeSet::new();
        for (person, s) in seats {
            if s.quiet {
                quiet.insert(person);
            }
            if s.member {
                members.insert(person);
            }
            if let Some(cut) = s.cut {
                cuts.insert(person, cut);
            }
            if let Some(k) = s.keep {
                keeps.insert(person, k);
            }
            if let Some(payload) = s.stale {
                stale.insert(person, payload);
            }
            times.insert(person, s.times);
        }
        let done = members == st.members && cuts == st.cuts && keeps == st.keeps;
        st.members = members;
        st.cuts = cuts;
        st.keeps = keeps;
        st.stale = stale;
        st.times = times;
        st.quiet = quiet;
        if done {
            break;
        }
    }
}

pub(super) fn compute(log: &Id32, orders: Vec<Order>) -> State {
    compute_with(log, orders, layer3)
}

/// `compute` con la capa 3 de antes, para las pruebas.
#[cfg(test)]
pub(super) fn compute_all(log: &Id32, orders: Vec<Order>) -> State {
    compute_with(log, orders, layer3_all)
}

fn compute_with(log: &Id32, orders: Vec<Order>, layer3: fn(&mut State, &Moves)) -> State {
    let mut st = State::default();
    let Some(create) = orders
        .iter()
        .find(|o| o.seq == 1 && matches!(o.payload, Payload::ServerCreate { .. }))
    else {
        st.orders = orders;
        return st;
    };
    let (turns, wiped) = owner_turns(log, &orders, create);
    let (owner, create_author, create) = (turns.last().expect("turno").owner, create.author, create.n);
    let creator = turns[0].owner;
    st.owner = owner;
    st.turns = turns;
    if let Some(i) = wiped {
        st.deleted = true;
        st.valid.insert(orders[i].n);
        st.orders = orders;
        return st;
    }
    // Quien cede sigue dentro, de administrador: la cesión cuenta como su
    // alta y su nombramiento, y el dueño nuevo lo puede cesar.
    let passes: Vec<(usize, Id32)> =
        st.turns.iter().filter_map(|t| t.left.map(|i| (i, t.owner))).filter(|(_, p)| *p != owner).collect();

    // Capas 2 (administradores, `layer2`) y 3 (quién está dentro).
    st.orders = orders;
    // Una salida que la capa 3 no cuenta (la firmó alguien ya expulsado y no
    // la conocía la expulsión) tampoco cuenta como cese: si no, un equipo
    // que la guardó y otro que no (de quien está fuera hay tope) verían
    // cargos distintos. Como la capa 3 depende de quién es administrador,
    // se repiten las dos hasta que no cambie quién tiene salidas sin contar;
    // casi siempre basta con una vuelta.
    //
    // Siempre acaba: `quiet` solo crece (se suma lo de cada vuelta) y no
    // puede pasar de la gente con alguna salida contada como cese, así que
    // hay como mucho una vuelta más que esas personas. Y solo depende de las
    // órdenes que hay, no de cómo llegaron: todos los equipos con las mismas
    // órdenes dan lo mismo.
    let mut quiet: BTreeSet<Id32> = BTreeSet::new();
    loop {
        layer2(&mut st, &passes, &quiet);
        st.members.clear();
        st.cuts.clear();
        st.keeps.clear();
        st.stale.clear();
        st.times.clear();
        st.quiet.clear();
        let moves = moves(&st, &passes);
        layer3(&mut st, &moves);
        let now: BTreeSet<Id32> = st.quiet.iter().filter(|p| st.roles_of_leaves(p)).copied().collect();
        let now: BTreeSet<Id32> = now.union(&quiet).copied().collect();
        if now == quiet {
            break;
        }
        quiet = now;
    }
    let stale_roles = stale_roles(&st);
    st.stale_roles = stale_roles;
    let orders = &st.orders;

    // Capa 4: las órdenes de cada uno, con el permiso que tenía al firmarla.
    let mut valid = HashSet::new();
    let mut existence: BTreeMap<ChannelId, Vec<Choice<Option<(i64, String)>>>> = BTreeMap::new();
    let mut names: BTreeMap<ChannelId, Vec<Choice<String>>> = BTreeMap::new();
    let mut video: BTreeSet<ChannelId> = BTreeSet::new();
    let mut order_choices: Vec<Choice<&Vec<ChannelId>>> = Vec::new();
    let mut server_names: Vec<Choice<String>> = Vec::new();
    let mut icons: Vec<Choice<Option<Id32>>> = Vec::new();
    let mut descriptions: Vec<Choice<String>> = Vec::new();
    let mut invites: Vec<Choice<bool>> = Vec::new();
    let mut hosts: Vec<Choice<Option<DeviceId>>> = Vec::new();
    let mut handles: BTreeMap<Id32, Vec<Choice<String>>> = BTreeMap::new();
    // A igual hora gana el autor menor y, del mismo autor, el número mayor:
    // `(autor, u64::MAX - número)` menor.
    let mut limits: BTreeMap<u64, ((AuthorId, u64), u64)> = BTreeMap::new();
    let mut policies: BTreeMap<u64, ((AuthorId, u64), bool)> = BTreeMap::new();
    let mut mutes: BTreeMap<(Id32, u64), ((AuthorId, u64), u64)> = BTreeMap::new();
    for o in orders.iter() {
        let membership = matches!(
            o.payload,
            Payload::MemberAdd { .. } | Payload::MemberLeave | Payload::MemberRemove { .. } | Payload::MemberBan { .. }
        );
        if !membership && !st.counts_order(o) {
            continue;
        }
        let rank = st.rank(o);
        let is_owner = rank == 3;
        let manager = rank >= 2;
        let ok = match &o.payload {
            Payload::ServerCreate { name, .. } if o.n == create => {
                server_names.push(Choice { order: o, rank, removes: false, value: name.clone() });
                true
            }
            Payload::MemberAdd { .. } => st.counts_order(o),
            Payload::MemberLeave => !is_owner,
            Payload::MemberRemove { member } | Payload::MemberBan { member, .. } => {
                is_owner && *member != owner
            }
            Payload::MemberRole { member, .. } => is_owner && *member != owner,
            Payload::MemberSeal { member, .. } => is_owner && *member != owner && o.list,
            Payload::ChannelCreate { channel, name } | Payload::VoiceChannelCreate { channel, name }
                if manager && valid_name(name) =>
            {
                let kind = if matches!(o.payload, Payload::VoiceChannelCreate { .. }) { 1 } else { 0 };
                existence.entry(*channel).or_default().push(Choice {
                    order: o,
                    rank,
                    removes: false,
                    value: Some((kind, name.clone())),
                });
                names.entry(*channel).or_default().push(Choice { order: o, rank, removes: false, value: name.clone() });
                true
            }
            Payload::ChannelDelete { channel } if manager => {
                existence.entry(*channel).or_default().push(Choice { order: o, rank, removes: true, value: None });
                true
            }
            Payload::ChannelRename { channel, name } if manager && valid_name(name) => {
                names.entry(*channel).or_default().push(Choice { order: o, rank, removes: false, value: name.clone() });
                true
            }
            Payload::ChannelVideo { channel } if manager => {
                video.insert(*channel);
                true
            }
            Payload::ChannelOrder { channels } if manager && channels.len() <= MAX_CHANNELS => {
                order_choices.push(Choice { order: o, rank, removes: false, value: channels });
                true
            }
            Payload::InvitePolicy { open } if manager => {
                invites.push(Choice { order: o, rank, removes: !open, value: !open });
                true
            }
            Payload::ServerRename { name } if is_owner && valid_name(name) => {
                server_names.push(Choice { order: o, rank, removes: false, value: name.clone() });
                true
            }
            Payload::ServerIcon { icon } if is_owner => {
                icons.push(Choice { order: o, rank, removes: icon.is_none(), value: *icon });
                true
            }
            Payload::ServerDescribe { text } if is_owner && valid_description(text) => {
                descriptions.push(Choice { order: o, rank, removes: false, value: text.clone() });
                true
            }
            Payload::ServerHost { host } if is_owner && host.is_none_or(|h| h == o.device) => {
                hosts.push(Choice { order: o, rank, removes: host.is_none(), value: *host });
                true
            }
            // Por franjas de hora; a igual hora, la de autor menor.
            Payload::ServerFileLimit { bytes } if is_owner && FILE_LIMITS.contains(bytes) => {
                let key = (o.author, u64::MAX - o.seq);
                let e = limits.entry(o.ts).or_insert((key, *bytes));
                if key < e.0 {
                    *e = (key, *bytes);
                }
                true
            }
            Payload::ServerFilePolicy { open } if is_owner => {
                let key = (o.author, u64::MAX - o.seq);
                let e = policies.entry(o.ts).or_insert((key, *open));
                if key < e.0 {
                    *e = (key, *open);
                }
                true
            }
            Payload::MemberMute { member, until } if manager && *member != owner => {
                let until = (*until).min(i64::MAX as u64);
                let key = (o.author, u64::MAX - o.seq);
                let e = mutes.entry((*member, o.ts)).or_insert((key, until));
                if key < e.0 {
                    *e = (key, until);
                }
                true
            }
            Payload::MemberHandle { member, handle } if is_owner && valid_handle(handle) => {
                handles.entry(*member).or_default().push(Choice { order: o, rank, removes: false, value: handle.clone() });
                true
            }
            Payload::MessageRemove { target } if manager => {
                let by_owner = st.removed.entry(*target).or_insert(false);
                *by_owner |= is_owner;
                true
            }
            // Sin palabras solo esconde, y solo desde el equipo que lo creó,
            // si es el primero del creador y aún no había escrito su
            // `OwnerRoot`. Con ellas se borra con `ServerAct`.
            Payload::ServerDelete
                if is_owner
                    && o.person == creator
                    && o.author == create_author
                    && create_author == AuthorId::first_of(&creator)
                    && !orders.iter().any(|x| {
                        x.author == o.author && x.seq < o.seq && matches!(x.payload, Payload::OwnerRoot { .. })
                    }) =>
            {
                st.hidden = Some(st.hidden.map_or(o.ts, |h| h.min(o.ts)).max(1));
                true
            }
            Payload::OwnerRoot { .. } | Payload::OwnerOffer { .. } => is_owner,
            Payload::OwnerAnswer { .. } => true,
            Payload::ServerAct { .. } => st.turns.iter().any(|t| t.left.is_some_and(|i| orders[i].n == o.n)),
            _ => false,
        };
        if ok {
            valid.insert(o.n);
        }
    }
    st.valid = valid;

    // Canales.
    for (id, list) in &existence {
        let Some(won) = pick(list) else { continue };
        let creates: Vec<&Choice<Option<(i64, String)>>> = list.iter().filter(|c| c.value.is_some()).collect();
        // De qué tipo es y cuándo se creó, de la creación que vale.
        let first = match &won.value {
            Some(_) => won,
            None => match creates.iter().min_by_key(|c| (c.order.ts, c.order.author, c.order.seq)) {
                Some(c) => c,
                None => continue,
            },
        };
        let (kind, name) = first.value.clone().expect("creación");
        let name = names.get(id).and_then(|n| pick(n)).map_or(name, |c| c.value.clone());
        st.channels.insert(
            *id,
            Channel {
                name,
                created: first.order.ts,
                kind,
                video: kind == 1 && video.contains(id),
                pos: None,
                deleted: won.value.is_none(),
            },
        );
    }
    // Si no queda ningún canal de texto, revive el más antiguo.
    if !st.channels.values().any(|c| c.kind == 0 && !c.deleted)
        && let Some((_, c)) = st
            .channels
            .iter_mut()
            .filter(|(_, c)| c.kind == 0)
            .min_by_key(|(id, c)| (c.created, **id))
    {
        c.deleted = false;
    }
    if let Some(won) = pick(&order_choices) {
        for (pos, id) in won.value.iter().enumerate() {
            if let Some(c) = st.channels.get_mut(id) {
                c.pos.get_or_insert(pos as i64);
            }
        }
    }

    st.name = pick(&server_names).map(|c| c.value.clone());
    st.icon = pick(&icons).and_then(|c| c.value);
    st.description = pick(&descriptions).map(|c| c.value.clone()).unwrap_or_default();
    if let Some(c) = pick(&invites) {
        st.invites_closed = c.value;
        st.invites_ts = c.order.ts;
    }
    st.host = pick(&hosts).and_then(|c| c.value);
    st.file_limits = limits.into_iter().map(|(at, (_, b))| (at, b)).collect();
    st.file_policies = policies.into_iter().map(|(at, (_, open))| (at, open)).collect();
    st.mutes = mutes.into_iter().map(|(k, (_, until))| (k, until)).collect();
    for (member, list) in &handles {
        if let Some(c) = pick(list) {
            st.handles.insert(*member, (c.value.clone(), c.order.ts));
        }
    }
    st
}
