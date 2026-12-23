//! Arreglo F (límite a): la capa 3 solo vuelve a mirar a quien dio de alta
//! alguien que acaba de cambiar, y da lo mismo que mirar a todos en cada
//! vuelta (`compute_all`, la versión de antes).

use std::collections::{BTreeSet, HashMap};

use crate::event::{AuthorId, DeviceId, Id32, Payload};
use crate::store::orders::{Order, SEATS, State, compute, compute_all};

/// Una persona de prueba; la 0 es la dueña.
pub(super) fn person(k: u32) -> Id32 {
    let mut id = [7u8; 32];
    id[..4].copy_from_slice(&k.to_be_bytes());
    id
}

/// Órdenes de un servidor inventado, sin firmas: `compute` no las mira.
pub(super) struct Script {
    pub(super) orders: Vec<Order>,
    seqs: HashMap<AuthorId, u64>,
    mts: HashMap<AuthorId, u64>,
}

impl Script {
    /// Un servidor de la persona 0, recién creado.
    pub(super) fn new() -> Script {
        let mut s = Script { orders: Vec::new(), seqs: HashMap::new(), mts: HashMap::new() };
        s.push(person(0), Payload::ServerCreate { name: "prueba".into(), nonce: [0; 16] }, 1, true, None);
        s
    }

    /// Lo que conoce quien firma ahora: todo lo anterior.
    pub(super) fn everything(&self) -> HashMap<AuthorId, u64> {
        self.seqs.clone()
    }

    /// Añade una orden. Sin `knows`, conoce todo lo anterior.
    pub(super) fn push(&mut self, who: Id32, payload: Payload, ts: u64, list: bool, knows: Option<HashMap<AuthorId, u64>>) {
        self.push_from(who, AuthorId::first_of(&who), payload, ts, list, knows);
    }

    /// `push` desde otro equipo de esa persona. Devuelve el id de la orden.
    pub(super) fn push_from(
        &mut self,
        who: Id32,
        author: AuthorId,
        payload: Payload,
        ts: u64,
        list: bool,
        knows: Option<HashMap<AuthorId, u64>>,
    ) -> Id32 {
        let mut knows = knows.unwrap_or_else(|| self.everything());
        knows.remove(&author);
        let seq = self.seqs.get(&author).copied().unwrap_or(0) + 1;
        self.seqs.insert(author, seq);
        let mts = self.mts.get(&author).copied().unwrap_or(0).max(ts);
        self.mts.insert(author, mts);
        let n = self.orders.len() as i64 + 1;
        let mut id = [0u8; 32];
        id[..8].copy_from_slice(&n.to_be_bytes());
        self.orders.push(Order {
            n,
            id,
            author,
            person: who,
            device: DeviceId(author.0),
            seq,
            ts,
            mts,
            payload,
            list,
            knows,
        });
        id
    }

    pub(super) fn copy(&self) -> Vec<Order> {
        self.orders
            .iter()
            .map(|o| Order {
                n: o.n,
                id: o.id,
                author: o.author,
                person: o.person,
                device: o.device,
                seq: o.seq,
                ts: o.ts,
                mts: o.mts,
                payload: o.payload.clone(),
                list: o.list,
                knows: o.knows.clone(),
            })
            .collect()
    }
}

pub(super) const LOG: Id32 = [3; 32];

/// Si los dos cálculos dicen lo mismo en todo lo que sale de las capas 2 a 4.
fn same(a: &State, b: &State) -> bool {
    a.owner == b.owner
        && a.members == b.members
        && a.admins == b.admins
        && a.cuts == b.cuts
        && a.keeps == b.keeps
        && a.stale == b.stale
        && a.times == b.times
        && a.valid == b.valid
        && a.quiet == b.quiet
        && a.admin_spans() == b.admin_spans()
        && a.stale_roles == b.stale_roles
}

/// Calcula con las dos versiones, comprueba que coinciden y devuelve la
/// nueva y cuántas veces miró a alguien.
pub(super) fn both(s: &Script) -> (State, usize) {
    SEATS.with(|n| n.set(0));
    let new = compute(&LOG, s.copy());
    let looked = SEATS.with(|n| n.get());
    let old = compute_all(&LOG, s.copy());
    assert!(same(&new, &old), "la lista de trabajo no da lo mismo que el punto fijo de antes");
    (new, looked)
}

/// La dueña da de alta a la 1, la 1 a la 2, y así hasta `len`. Se guardan al
/// revés, para que el orden de las órdenes no ayude.
pub(super) fn chain(len: u32) -> Script {
    let mut s = Script::new();
    for k in (0..len).rev() {
        s.push(person(k), Payload::MemberAdd { member: person(k + 1) }, 10 + k as u64, true, None);
    }
    s
}

#[test]
fn una_cadena_de_300_altas_da_lo_mismo_y_cuesta_poco() {
    let s = chain(300);
    let (st, looked) = both(&s);
    let expected: BTreeSet<Id32> = (0..=300).map(person).collect();
    assert_eq!(st.members, expected);
    // Antes eran unas 300 × 300 miradas; ahora, una vuelta entera y una por
    // eslabón.
    assert!(looked <= 2 * 300, "miró {looked} veces");
}

/// La dueña expulsa a la 150, a mitad de la cadena.
fn chain_with_kick(knows_kicked: bool) -> Script {
    let mut s = chain(300);
    let kicked = AuthorId::first_of(&person(150));
    let mut knows = s.everything();
    if !knows_kicked {
        // No conoce el alta que firmó la 150: esa ya no cuenta.
        knows.remove(&kicked);
    }
    s.push(person(0), Payload::MemberRemove { member: person(150) }, 1_000, true, Some(knows));
    s
}

#[test]
fn una_expulsion_a_mitad_de_la_cadena_corta_lo_que_no_conocia() {
    let s = chain_with_kick(false);
    let (st, _) = both(&s);
    let expected: BTreeSet<Id32> = (0..150).map(person).collect();
    assert_eq!(st.members, expected);
    // Lo que conocía la expulsión: nada de la 150.
    let cut = &st.cuts[&person(150)];
    assert!(cut.get(&AuthorId::first_of(&person(150))).is_none());
    assert!(st.times[&person(150)].kick.is_some());
    // De la 151 en adelante nadie cuenta: ni dentro ni con algo que cuente.
    for k in 151..=300 {
        assert!(!st.cuts.contains_key(&person(k)) && !st.keeps.contains_key(&person(k)));
    }
}

#[test]
fn una_expulsion_que_conoce_el_alta_deja_entrar_al_resto() {
    let s = chain_with_kick(true);
    let (st, _) = both(&s);
    let expected: BTreeSet<Id32> = (0..=300).filter(|k| *k != 150).map(person).collect();
    assert_eq!(st.members, expected);
}

#[test]
fn una_expulsion_sin_lista_a_mitad_de_la_cadena() {
    let mut s = chain(300);
    let owner = AuthorId::first_of(&person(0));
    // Un alta de la 150 firmada antes que la expulsión (a las 500).
    s.push(person(150), Payload::MemberAdd { member: person(401) }, 500, true, None);
    s.push(person(0), Payload::MemberRemove { member: person(150) }, 1_000, false, None);
    // Y otra firmada después (a las 2.000), sin conocer la expulsión: solo
    // la hora la deja fuera.
    let mut knows = s.everything();
    knows.remove(&owner);
    s.push(person(150), Payload::MemberAdd { member: person(402) }, 2_000, true, Some(knows));
    let (st, _) = both(&s);
    // Una expulsión sin lista no dice qué conocía: la 150 queda fuera y de
    // lo suyo solo cuenta lo firmado antes que ella, por la hora (`Keep`).
    assert!(st.keeps.contains_key(&person(150)) && !st.members.contains(&person(150)));
    assert_eq!(st.keeps[&person(150)].ts, 1_000);
    // Sus altas de antes cuentan: la cadena sigue y la 401 entra.
    assert!(st.members.contains(&person(300)));
    assert!(st.members.contains(&person(401)), "el alta de antes de la expulsión cuenta");
    // La de después, no.
    assert!(!st.members.contains(&person(402)), "el alta de después de la expulsión no cuenta");
}

/// Números al azar sin depender de nada de fuera, siempre los mismos.
pub(super) struct Dice(pub(super) u64);

impl Dice {
    pub(super) fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    pub(super) fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// Un servidor al azar: altas de cualquiera, salidas, expulsiones, vetos y
/// nombramientos, con y sin lista, y con listas que a veces mienten.
pub(super) fn random(d: &mut Dice) -> Script {
    let mut s = Script::new();
    let people = 2 + d.below(10) as u32;
    let count = 3 + d.below(40);
    for _ in 0..count {
        let who = person(d.below(people as u64 + 1) as u32);
        let other = person(1 + d.below(people as u64) as u32);
        let payload = match d.below(7) {
            0..=2 => Payload::MemberAdd { member: other },
            3 => Payload::MemberLeave,
            4 => Payload::MemberRemove { member: other },
            5 => Payload::MemberBan { member: other, on: d.below(3) != 0 },
            _ => Payload::MemberRole { member: other, admin: d.below(2) == 0, seq: d.below(4) },
        };
        // Casi siempre firma la dueña lo que solo vale si lo firma ella.
        let who = match payload {
            Payload::MemberRemove { .. } | Payload::MemberBan { .. } | Payload::MemberRole { .. }
                if d.below(4) != 0 =>
            {
                person(0)
            }
            _ => who,
        };
        let list = d.below(4) != 0;
        let knows = match d.below(3) {
            // Todo lo anterior.
            0 => None,
            // Una parte, o de más.
            _ => {
                let mut part = HashMap::new();
                for (a, n) in s.everything() {
                    if d.below(2) == 0 {
                        part.insert(a, n.saturating_sub(d.below(3)) + d.below(2));
                    }
                }
                Some(part)
            }
        };
        let ts = 2 + d.below(20);
        s.push(who, payload, ts, list, knows);
    }
    s
}

#[test]
fn da_lo_mismo_que_antes_en_servidores_al_azar() {
    let mut d = Dice(0x9e37_79b9_7f4a_7c15);
    for _ in 0..2_000 {
        let s = random(&mut d);
        both(&s);
    }
}
