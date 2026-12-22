//! La regla de quién está dentro (`seat`), con todas las historias cortas
//! de una persona: altas, salidas, expulsiones, vetos y levantamientos, con
//! y sin lista, con todo lo que pudo conocer cada una. Cada historia se
//! compara con una versión de la regla escrita aparte (`expected`, la misma
//! que el modelo en Python de `.claude/paso-1/modelo`), y se comprueba:
//!
//! - P1: nadie vuelve sin un alta que ninguna expulsión, veto ni salida
//!   conocía.
//! - P2: un veto en vigor gana, con su corte.
//! - P3: levantar un veto con lista sin alta nueva no cambia nada: ni
//!   dentro, ni el corte, ni la hora, ni las salidas que no cuentan.
//! - P4: sin veto en vigor nunca se vuelve a firmar un veto.
//! - P5: da lo mismo en otro orden de entrada al cálculo (al revés y dos
//!   barajadas).
//! - P6: da lo mismo sin lo suyo que pasa del tope (`beyond_limit`), y
//!   guardando como un equipo que lo recibe de uno en uno, en tres órdenes
//!   de llegada: lo que pasa del tope no se guarda hasta que vuelve a
//!   contar.
//! - P7: tras levantar un veto, un alta que no lo conocía (y sí lo demás)
//!   hace volver.
//! - P9: quien estaba dentro y sale por una expulsión o salida nueva queda
//!   con el corte (o la hora) de esa orden: nadie que cuente pierde lo suyo
//!   por otra orden.
//! - P10: una expulsión sin lista que gana se vuelve a firmar.
//! - P11: nadie se queda fuera por la hora (sin lista) sin que se vuelva a
//!   firmar algo con lista.
//! - P12: la dueña lo fija de verdad con un sello: no cambia quién está ni
//!   oculta ningún mensaje, también con relojes adelantados; un alta de Dani
//!   o un levantamiento desde otro equipo que no lo conocían dan lo mismo
//!   que sin haberlo firmado.
//!
//! Dani puede dejar de contar (la expulsa la dueña): sus altas de después
//! no cuentan.
//!
//! Hasta 4 órdenes después de entrar; con el segundo equipo de la dueña y
//! con horas atrasadas, hasta 3. Lo que firma la persona entre orden y
//! orden sube su número de 40 en 40, para que el tope de 64 quite cosas.

use std::cmp::Reverse;
use std::collections::HashMap;

use crate::event::{AuthorId, DeviceId, Id32, Payload};
use crate::store::orders::{Keep, Order, State, after, compute};

use super::arreglo_f::{LOG, person};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Remove,
    Ban,
    Unban,
    Add,
    Leave,
    Write,
    /// La dueña expulsa a Dani: lo que firme después deja de contar.
    RemoveDani,
    /// El sello de la dueña de una orden sin lista, por su posición.
    Seal(usize),
}

const OWNER: usize = 0;
const DANI: usize = 1;
const P: usize = 2;
/// El segundo equipo de la dueña.
const OWNER2: usize = 3;
const WHO: usize = 4;

/// Lo que puede pasar: quién, qué, si lleva lista y si la hora va mal.
type Step = (usize, Kind, bool, Clock);

#[derive(Clone, Copy, PartialEq)]
enum Clock {
    Good,
    /// Anterior a todo lo demás.
    Back,
    /// Más tarde que lo que venga después en la historia.
    Ahead,
}
use Clock::{Ahead, Back, Good};

const MENU: [Step; 13] = [
    (OWNER, Kind::Remove, true, Good),
    (OWNER, Kind::Remove, false, Good),
    (OWNER, Kind::Ban, true, Good),
    (OWNER, Kind::Ban, false, Good),
    (OWNER, Kind::Unban, true, Good),
    (OWNER, Kind::Unban, false, Good),
    (OWNER, Kind::Add, true, Good),
    (DANI, Kind::Add, true, Good),
    (DANI, Kind::Add, false, Good),
    (P, Kind::Leave, true, Good),
    (P, Kind::Leave, false, Good),
    (P, Kind::Write, true, Good),
    (OWNER, Kind::RemoveDani, true, Good),
];

/// Con el segundo equipo de la dueña y horas atrasadas.
const MENU2: [Step; 13] = [
    (OWNER, Kind::Ban, true, Good),
    (OWNER, Kind::Unban, true, Good),
    (OWNER, Kind::Remove, false, Good),
    (OWNER2, Kind::Ban, true, Good),
    (OWNER2, Kind::Unban, true, Good),
    (OWNER2, Kind::Remove, true, Good),
    (OWNER2, Kind::Ban, false, Back),
    (OWNER, Kind::Remove, false, Back),
    (DANI, Kind::Add, true, Good),
    (DANI, Kind::Add, false, Back),
    (P, Kind::Leave, true, Good),
    (P, Kind::Leave, false, Back),
    (P, Kind::Write, true, Good),
];

/// P escribe con el reloj adelantado, lo corrige y sigue.
const MENU3: [Step; 10] = [
    (P, Kind::Write, true, Ahead),
    (P, Kind::Write, true, Good),
    (P, Kind::Leave, false, Good),
    (P, Kind::Leave, false, Ahead),
    (OWNER, Kind::Remove, false, Good),
    (OWNER, Kind::Ban, false, Good),
    (OWNER2, Kind::Remove, false, Good),
    (OWNER, Kind::Unban, true, Good),
    (DANI, Kind::Add, true, Good),
    (DANI, Kind::Add, false, Good),
];

#[derive(Clone, Debug)]
struct Ev {
    who: usize,
    seq: u64,
    ts: u64,
    mts: u64,
    kind: Kind,
    list: bool,
    /// Hasta qué número de cada uno conocía (vacío sin lista).
    knows: [u64; WHO],
}

/// La persona de cada uno: la 1 es P; Dani, la 2; la dueña, la 0.
fn id(who: usize) -> Id32 {
    person([0, 2, 1, 0][who])
}

fn author(who: usize) -> AuthorId {
    if who == OWNER2 {
        AuthorId([8; 32])
    } else {
        AuthorId::first_of(&id(who))
    }
}

/// El principio: el servidor, Dani y P dentro.
fn base() -> Vec<Ev> {
    let mk = |seq, kind| Ev {
        who: OWNER,
        seq,
        ts: seq * 2,
        mts: seq * 2,
        kind,
        list: true,
        knows: [0; WHO],
    };
    // El 1 es la creación; 2, el alta de Dani; 3, el alta de P.
    vec![mk(1, Kind::Write), mk(2, Kind::Add), mk(3, Kind::Add)]
}

/// El id de la orden en la posición `n`.
fn oid(n: usize) -> [u8; 32] {
    let mut id = [0u8; 32];
    id[..8].copy_from_slice(&(n as u64 + 1).to_be_bytes());
    id
}

fn orders(evs: &[Ev]) -> Vec<Order> {
    let mut out = Vec::new();
    for (n, e) in evs.iter().enumerate() {
        let payload = match (n, e.kind) {
            (0, _) => Payload::ServerCreate {
                name: "prueba".into(),
                nonce: [0; 16],
            },
            (1, _) => Payload::MemberAdd { member: id(DANI) },
            (_, Kind::Add) => Payload::MemberAdd { member: id(P) },
            (_, Kind::Remove) => Payload::MemberRemove { member: id(P) },
            (_, Kind::Ban) => Payload::MemberBan {
                member: id(P),
                on: true,
            },
            (_, Kind::Unban) => Payload::MemberBan {
                member: id(P),
                on: false,
            },
            (_, Kind::Leave) => Payload::MemberLeave,
            (_, Kind::Write) => continue,
            (_, Kind::RemoveDani) => Payload::MemberRemove { member: id(DANI) },
            (_, Kind::Seal(t)) => Payload::MemberSeal {
                member: id(P),
                order: oid(t),
            },
        };
        let mut knows = HashMap::new();
        if e.list {
            for (k, upto) in e.knows.iter().enumerate() {
                if k != e.who && *upto > 0 {
                    knows.insert(author(k), *upto);
                }
            }
        }
        out.push(Order {
            n: n as i64 + 1,
            id: oid(n),
            author: author(e.who),
            person: id(e.who),
            device: DeviceId(author(e.who).0),
            seq: e.seq,
            ts: e.ts,
            mts: e.mts,
            payload,
            list: e.list,
            knows,
        });
    }
    out
}

/// Recorre todas las historias de hasta `left` eventos más del menú.
fn walk(evs: &mut Vec<Ev>, menu: &[Step], left: usize, f: &mut dyn FnMut(&[Ev])) {
    f(evs.as_slice());
    if left == 0 {
        return;
    }
    for s in menu {
        step(evs, *s, &mut |evs| walk(evs, menu, left - 1, &mut *f));
    }
}

/// Añade un evento con cada cosa que pudo conocer: un principio de lo de
/// cada uno, que incluya lo que conocía lo conocido.
fn step(evs: &mut Vec<Ev>, (who, kind, list, clock): Step, f: &mut dyn FnMut(&mut Vec<Ev>)) {
    let by: Vec<Vec<Ev>> = (0..WHO)
        .map(|k| evs.iter().filter(|e| e.who == k).cloned().collect())
        .collect();
    let range = |k: usize| -> Vec<usize> {
        if k == who || !list {
            vec![by[k].len()]
        } else if k == OWNER {
            // Todos conocen el servidor y el alta de Dani; P, también la
            // suya.
            ((if who == P { 3 } else { 2 })..=by[k].len()).collect()
        } else {
            (0..=by[k].len()).collect()
        }
    };
    let mut pres = vec![[0usize; WHO]];
    for k in 0..WHO {
        pres = pres
            .into_iter()
            .flat_map(|p| {
                range(k).into_iter().map(move |n| {
                    let mut q = p;
                    q[k] = n;
                    q
                })
            })
            .collect();
    }
    for pre in pres {
        let mut knows = [0u64; WHO];
        for k in 0..WHO {
            if pre[k] > 0 {
                knows[k] = by[k][pre[k] - 1].seq;
            }
        }
        let closed = (0..WHO).all(|k| {
            by[k][..pre[k]]
                .iter()
                .filter(|e| e.list)
                .all(|e| (0..WHO).all(|j| j == who || knows[j] >= e.knows[j]))
        });
        if !closed {
            continue;
        }
        let seq = by[who].last().map_or(0, |e| e.seq) + if who == P { 40 } else { 1 };
        let ts = match clock {
            Good => 10 * (evs.len() as u64 + 1),
            Back => 5,
            Ahead => 1_000 + 10 * (evs.len() as u64 + 1),
        };
        let mts = by[who].last().map_or(ts, |e| e.mts.max(ts));
        knows[who] = 0;
        evs.push(Ev {
            who,
            seq,
            ts,
            mts,
            kind,
            list,
            knows: if list { knows } else { [0; WHO] },
        });
        f(evs);
        evs.pop();
    }
}

#[derive(Debug, PartialEq, Clone)]
struct Seen {
    member: bool,
    quiet: bool,
    cut: Option<Vec<(AuthorId, u64)>>,
    keep: Option<Keep>,
    stale: Option<Payload>,
}

fn seen(st: &State) -> Seen {
    let p = id(P);
    Seen {
        member: st.members.contains(&p),
        quiet: st.quiet.contains(&p),
        cut: st.cuts.get(&p).map(|c| {
            let mut v: Vec<_> = c.iter().map(|(a, n)| (*a, *n)).collect();
            v.sort();
            v
        }),
        keep: st.keeps.get(&p).copied(),
        stale: st.stale.get(&p).cloned(),
    }
}

fn run(os: Vec<Order>) -> Seen {
    seen(&compute(&LOG, os))
}

// ── La regla, escrita aparte ─────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq)]
enum Move {
    Add,
    Leave,
    Out,
}

fn is_p(o: &Order, f: impl Fn(&Payload) -> bool) -> bool {
    f(&o.payload)
}

fn on(o: &Order) -> bool {
    is_p(o, |p| matches!(p, Payload::MemberBan { on: true, .. }))
}

/// La que gana: sin otra posterior (según `covers`); entre las que quedan,
/// rango, la que quita, hora, autor menor y número.
fn best<'a>(
    c: &[(&'a Order, u8, bool, Move)],
    covers: &dyn Fn(&Order, &Order) -> bool,
) -> Option<(&'a Order, u8, bool, Move)> {
    let alive: Vec<_> = c
        .iter()
        .filter(|x| !c.iter().any(|d| covers(d.0, x.0)))
        .copied()
        .collect();
    let pool = if alive.is_empty() { c.to_vec() } else { alive };
    pool.into_iter()
        .max_by_key(|(o, rank, rm, _)| (*rank, *rm, o.ts, Reverse(o.author), o.seq))
}

fn cut_of(o: &Order) -> Vec<(AuthorId, u64)> {
    let mut c = o.knows.clone();
    c.insert(o.author, o.seq - 1);
    let mut v: Vec<_> = c.into_iter().collect();
    v.sort();
    v
}

/// Lo que debería quedar de quien sale por `o`.
fn out_by(o: &Order) -> (Option<Vec<(AuthorId, u64)>>, Option<Keep>) {
    let leave = matches!(o.payload, Payload::MemberLeave);
    (
        (o.list || leave).then(|| cut_of(o)),
        (!o.list).then_some(Keep {
            ts: o.ts,
            author: o.author,
            seq: o.seq,
        }),
    )
}

/// Lo de P que se ve: sus mensajes que cuentan, por número.
fn visible(evs: &[Ev]) -> Vec<u64> {
    let st = compute(&LOG, orders(evs));
    let (p, pa) = (id(P), author(P));
    let by_number = st.cuts.get(&p).is_some_and(|c| c.contains_key(&pa));
    evs.iter()
        .filter(|e| e.who == P && e.kind == Kind::Write)
        .filter(|e| {
            st.counts(&p, &pa, e.seq) || (!by_number && st.keeps.get(&p).is_some_and(|k| e.ts < k.ts))
        })
        .map(|e| e.seq)
        .collect()
}

/// El veto en vigor: el posterior y, a la vez, el que veta.
fn banned(os: &[&Order]) -> Option<Order> {
    let bans: Vec<(&Order, u8, bool, Move)> = os
        .iter()
        .filter(|o| is_p(o, |p| matches!(p, Payload::MemberBan { .. })))
        .map(|o| (*o, 3, on(o), Move::Out))
        .collect();
    best(&bans, &|d, c| after(d, c))
        .filter(|b| on(b.0))
        .map(|b| clone_order(b.0))
}

/// El veto que estaba en vigor antes de levantarlo.
fn before_lift<'a>(os: &[&'a Order]) -> Option<&'a Order> {
    let mut bans: Vec<(&Order, u8, bool, Move)> = os
        .iter()
        .filter(|o| is_p(o, |p| matches!(p, Payload::MemberBan { .. })))
        .map(|o| (*o, 3, on(o), Move::Out))
        .collect();
    loop {
        let b = best(&bans, &|d, c| after(d, c))?;
        if on(b.0) {
            return Some(b.0);
        }
        bans.retain(|x| !std::ptr::eq(x.0, b.0));
    }
}

fn maybe_after(w: &Order, a: &Order) -> bool {
    after(w, a) || (w.list != a.list && !after(a, w))
}

/// Un alta de la versión anterior, firmada después de una salida que no la
/// conocía: vuelve a entrar.
fn returns(a: &Order, l: &Order) -> bool {
    is_p(a, |p| matches!(p, Payload::MemberAdd { .. }))
        && is_p(l, |p| matches!(p, Payload::MemberLeave))
        && (a.list, l.list) == (false, true)
        && l.knows.get(&a.author).is_none_or(|n| *n < a.seq)
        && a.mts > l.mts
}

/// La regla del comentario de `seat`, escrita aparte.
fn expected(all: &[Order]) -> Seen {
    let p = id(P);
    let by_owner = |o: &Order| o.person == id(OWNER);
    // Dani, si la dueña la expulsó: de lo suyo cuenta hasta lo que conocía
    // la última expulsión (todas con lista, de la dueña).
    let dani_cut: Option<u64> = all
        .iter()
        .filter(|o| by_owner(o) && o.payload == Payload::MemberRemove { member: id(DANI) })
        .max_by_key(|o| (o.author == author(OWNER), o.seq))
        .map(|o| o.knows.get(&author(DANI)).copied().unwrap_or(0));
    let counts = |o: &Order| o.person != id(DANI) || dani_cut.is_none_or(|c| o.seq <= c);
    let os: Vec<&Order> = all
        .iter()
        .filter(|o| match &o.payload {
            Payload::MemberAdd { member } => *member == p && counts(o),
            Payload::MemberRemove { member } | Payload::MemberBan { member, .. } => *member == p,
            Payload::MemberLeave => o.person == p,
            _ => false,
        })
        .collect();
    let seal_of = |o: &Order| {
        all.iter()
            .filter(|s| {
                by_owner(s)
                    && s.list
                    && s.payload
                        == Payload::MemberSeal {
                            member: p,
                            order: o.id,
                        }
            })
            .min_by_key(|s| (s.ts, s.author, s.seq))
    };
    let ban = banned(&os);
    let lifted: Vec<&Order> = if ban.is_some() {
        vec![]
    } else {
        os.iter().filter(|o| o.list && on(o)).copied().collect()
    };
    let is_lifted = |o: &Order| lifted.iter().any(|l| std::ptr::eq(*l, o));
    let adds: Vec<&Order> = os
        .iter()
        .filter(|o| is_p(o, |p| matches!(p, Payload::MemberAdd { .. })))
        .copied()
        .collect();
    let leaves: Vec<&Order> = os
        .iter()
        .filter(|o| is_p(o, |p| matches!(p, Payload::MemberLeave)))
        .copied()
        .collect();
    // Posterior por una cadena de órdenes suyas: cierre de `after`.
    // Posterior por una cadena de órdenes suyas, sin pasar por lo que firma
    // la propia persona: cierre de `edge` (Floyd-Warshall).
    let n = os.len();
    let close = |edge: &dyn Fn(&Order, &Order) -> bool| {
        let mut m = vec![vec![false; n]; n];
        for x in 0..n {
            for y in 0..n {
                m[x][y] = edge(os[x], os[y]);
            }
        }
        for k in (0..n).filter(|k| os[*k].person != p) {
            for x in 0..n {
                for y in 0..n {
                    m[x][y] |= m[x][k] && m[k][y];
                }
            }
        }
        m
    };
    let chain = close(&|x, y| after(x, y) || returns(x, y));
    let dom = close(&|d, x| {
        !(is_lifted(d) && !is_p(x, |p| matches!(p, Payload::MemberAdd { .. })) && !on(x))
            && (after(d, x) || returns(d, x))
    });
    let at = |o: &Order| {
        os.iter()
            .position(|x| std::ptr::eq(*x, o))
            .expect("es suya")
    };
    let later = |x: &Order, y: &Order| chain[at(x)][at(y)];
    // Salidas de quien ya había salido, en orden: cada una mira las de antes.
    let mut again: Vec<bool> = Vec::new();
    let mut order: Vec<usize> = (0..leaves.len()).collect();
    order.sort_by_key(|i| leaves.iter().filter(|l0| after(leaves[*i], l0)).count());
    let mut done: Vec<Option<bool>> = vec![None; leaves.len()];
    for i in order {
        let l = leaves[i];
        let r = (0..leaves.len()).any(|j| {
            j != i
                && after(l, leaves[j])
                && done[j] == Some(false)
                && !adds.iter().any(|a| {
                    later(a, leaves[j]) && (later(l, a) || (!l.list && a.list && !later(a, l)))
                })
        });
        done[i] = Some(r);
    }
    again.extend(done.iter().map(|d| d.unwrap_or(false)));
    let repeated = |l: &Order| {
        leaves
            .iter()
            .zip(&again)
            .any(|(x, r)| *r && std::ptr::eq(*x, l))
    };
    let mut c: Vec<(&Order, u8, bool, Move)> = Vec::new();
    for o in os.iter().copied() {
        match &o.payload {
            Payload::MemberAdd { .. } => c.push((
                o,
                if o.person == id(OWNER) { 3 } else { 1 },
                false,
                Move::Add,
            )),
            Payload::MemberLeave if !repeated(o) => c.push((o, 4, true, Move::Leave)),
            Payload::MemberRemove { .. } => c.push((o, 3, true, Move::Out)),
            Payload::MemberBan { on: true, .. } => {
                c.push((o, if is_lifted(o) { 0 } else { 3 }, true, Move::Out))
            }
            _ => {}
        }
    }
    let covers = |d: &Order, x: &Order| dom[at(d)][at(x)];
    let others: Vec<_> = c.iter().filter(|x| x.3 != Move::Leave).copied().collect();
    let won = match best(&others, &covers) {
        Some(w) if w.3 == Move::Out => Some(w),
        _ => best(&c, &covers),
    };
    let quiet = others.len() < c.len() && won.is_some_and(|w| w.3 == Move::Out);
    let mut s = Seen {
        member: false,
        quiet,
        cut: None,
        keep: None,
        stale: None,
    };
    let out: &Order = match (&ban, won) {
        (None, Some((_, _, _, Move::Add))) => {
            s.member = true;
            return s;
        }
        (Some(b), _) => b,
        (None, None) => return s,
        (None, Some((w, _, _, m))) => {
            if !w.list
                && is_p(w, |p| matches!(p, Payload::MemberRemove { .. }))
                && seal_of(w).is_none()
            {
                s.stale = Some(Payload::MemberSeal {
                    member: p,
                    order: w.id,
                });
            }
            match before_lift(&os) {
                Some(b) if b.list && m != Move::Leave => {
                    let fresh = adds.iter().filter(|a| !lifted.iter().any(|l| after(l, a)));
                    if fresh.clone().any(|a| maybe_after(w, a)) {
                        w
                    } else {
                        b
                    }
                }
                _ => w,
            }
        }
    };
    let sealed = if out.list { None } else { seal_of(out) };
    match sealed {
        Some(seal) => {
            let mut cut = cut_of(seal);
            if matches!(out.payload, Payload::MemberLeave) {
                cut.retain(|(a, _)| *a != out.author);
                cut.push((out.author, out.seq - 1));
                cut.sort();
            }
            (s.cut, s.keep) = (Some(cut), None);
        }
        None => (s.cut, s.keep) = out_by(out),
    }
    if !out.list && sealed.is_none() {
        s.stale = Some(Payload::MemberSeal {
            member: p,
            order: out.id,
        });
    }
    s
}

// ── Las comprobaciones ───────────────────────────────────────────────────

fn clone_order(o: &Order) -> Order {
    Order {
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
    }
}

/// Barajadas fijas, sin depender del azar.
fn shuffle<T>(v: &mut [T], seed: u64) {
    let mut x = seed;
    for i in (1..v.len()).rev() {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        v.swap(i, (x % (i as u64 + 1)) as usize);
    }
}

/// Si saca a P: la expulsión de Dani no cuenta.
fn removes(o: &Order) -> bool {
    match &o.payload {
        Payload::MemberRemove { member } | Payload::MemberBan { member, on: true } => {
            *member == id(P)
        }
        Payload::MemberLeave => o.person == id(P),
        _ => false,
    }
}

/// Lo que se guarda (`beyond_limit`): de quien está fuera, lo suyo hasta su
/// corte o lo que cita de él alguien que cuenta, más 64.
fn limit(os: &[Order], r: &Seen) -> u64 {
    let pa = author(P);
    let mine = r
        .cut
        .as_ref()
        .and_then(|c| c.iter().find(|(a, _)| *a == pa).map(|(_, n)| *n))
        .unwrap_or(0);
    let cited = os
        .iter()
        .filter(|o| o.author != pa && o.list)
        .filter_map(|o| o.knows.get(&pa).copied())
        .max()
        .unwrap_or(0);
    mine.max(cited) + 64
}

/// Un orden de llegada: lo de cada autor, en su orden (el almacén espera
/// al anterior), mezclado con lo de los demás.
fn arrival(os: &[Order], seed: u64) -> Vec<Order> {
    let mut queues: Vec<Vec<&Order>> = Vec::new();
    for o in os {
        match queues.iter_mut().find(|q| q[0].author == o.author) {
            Some(q) => q.push(o),
            None => queues.push(vec![o]),
        }
    }
    for q in &mut queues {
        q.reverse();
    }
    let mut x = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    let mut out = Vec::new();
    while queues.iter().any(|q| !q.is_empty()) {
        let open: Vec<usize> = (0..queues.len())
            .filter(|i| !queues[*i].is_empty())
            .collect();
        let pick = if seed == 0 {
            // El orden en que se firmaron.
            open.iter()
                .copied()
                .min_by_key(|i| queues[*i].last().map(|o| o.n))
                .unwrap_or(0)
        } else {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            open[(x % open.len() as u64) as usize]
        };
        out.push(clone_order(queues[pick].pop().expect("no está vacía")));
    }
    out
}

/// Un equipo que lo recibe de uno en uno: lo de P que pasa del tope no lo
/// guarda, y lo vuelve a recibir en cada sincronización: se vuelve a probar
/// tras cada evento guardado, con el tope de entonces.
fn stored(arrival: &[Order]) -> Seen {
    let pa = author(P);
    let over = |kept: &[Order], o: &Order| {
        if o.author != pa || kept.is_empty() {
            return false;
        }
        let r = run(kept.iter().map(clone_order).collect());
        !r.member && (r.cut.is_some() || r.keep.is_some()) && o.seq > limit(kept, &r)
    };
    let mut kept: Vec<Order> = Vec::new();
    let mut dropped: Vec<Order> = Vec::new();
    for o in arrival {
        if over(&kept, o) {
            dropped.push(clone_order(o));
            continue;
        }
        kept.push(clone_order(o));
        while !dropped.is_empty() && !over(&kept, &dropped[0]) {
            kept.push(dropped.remove(0));
        }
    }
    run(kept)
}

fn check(evs: &[Ev], fails: &mut Vec<String>) {
    let os = orders(evs);
    let r = run(orders(evs));
    let mut bad = |what: &str, more: String| {
        if fails.len() < 20 {
            fails.push(format!("{what}: {evs:?} -> {r:?} {more}"));
        }
    };
    // La regla escrita aparte.
    let want = expected(&os);
    if want != r {
        bad("distinto de la regla escrita aparte", format!("{want:?}"));
    }
    // P1
    if r.member {
        let adds = os
            .iter()
            .filter(|o| o.payload == Payload::MemberAdd { member: id(P) });
        if !adds
            .clone()
            .any(|a| !os.iter().any(|x| removes(x) && after(x, a)))
        {
            bad("P1 vuelve sin alta nueva", String::new());
        }
    }
    // P2
    let refs: Vec<&Order> = os.iter().collect();
    let b = banned(&refs);
    if let Some(b) = &b {
        let (cut, keep) = out_by(b);
        let sealed = evs.iter().any(|e| matches!(e.kind, Kind::Seal(_)));
        if r.member || (!sealed && (r.cut != cut || r.keep != keep)) {
            bad("P2 veto en vigor", String::new());
        }
    }
    // P4
    if r.stale.is_some() && !matches!(r.stale, Some(Payload::MemberSeal { .. })) {
        bad("P4 repone el veto", String::new());
    }
    // P5
    if run(os.iter().rev().map(clone_order).collect()) != r {
        bad("P5 orden al revés", String::new());
    }
    for seed in [7, 11] {
        let mut os2: Vec<Order> = os.iter().map(clone_order).collect();
        shuffle(&mut os2, seed + evs.len() as u64);
        if run(os2) != r {
            bad("P5 orden barajado", String::new());
        }
    }
    // P6: sin lo que pasa del tope, y guardando de uno en uno. Las salidas
    // que no cuentan pueden no estar: `quiet` da igual.
    let same = |a: &Seen, b: &Seen| {
        (a.member, &a.cut, &a.keep, &a.stale) == (b.member, &b.cut, &b.keep, &b.stale)
    };
    if !r.member {
        let lim = limit(&os, &r);
        let kept: Vec<Order> = os
            .iter()
            .filter(|o| !(o.author == author(P) && o.seq > lim))
            .map(clone_order)
            .collect();
        if kept.len() < os.len() {
            let r2 = run(kept);
            if !same(&r2, &r) {
                bad("P6 tope", format!("{r2:?}"));
            }
        }
    }
    for seed in [0, 3, 5] {
        let r2 = stored(&arrival(&os, seed));
        if !same(&r2, &r) {
            bad("P6 tope guardando de uno en uno", format!("{r2:?}"));
            break;
        }
    }
    // P3
    if b.as_ref().is_some_and(|b| b.list) {
        let lifted: Vec<&Order> = os.iter().filter(|o| o.list && on(o)).collect();
        let fresh = os
            .iter()
            .filter(|o| o.payload == Payload::MemberAdd { member: id(P) })
            .any(|a| !lifted.iter().any(|l| after(l, a)));
        if !fresh {
            let r2 = run(orders(&lift(evs)));
            if r2.member || r2.cut != r.cut || r2.keep != r.keep || r2.quiet != r.quiet {
                bad("P3 levantar cambia algo", format!("{r2:?}"));
            }
        }
    }
    // P7
    let ons: Vec<&Ev> = evs.iter().filter(|e| e.kind == Kind::Ban).collect();
    let simple = evs.iter().skip(3).all(|e| {
        matches!(e.kind, Kind::Ban | Kind::Unban | Kind::Write | Kind::Add)
            && e.who != DANI
            && e.who != OWNER2
    });
    if b.is_none() && !ons.is_empty() && ons.iter().all(|e| e.list) && simple {
        let first = ons.iter().map(|e| e.seq).min().unwrap_or(0);
        let mut knows = [first - 1, 0, 0, 0];
        knows[P] = evs
            .iter()
            .filter(|e| e.who == P)
            .map(|e| e.seq)
            .max()
            .unwrap_or(0);
        let closed = evs
            .iter()
            .filter(|e| e.list && ((e.who == OWNER && e.seq < first) || e.who == P))
            .all(|e| e.knows[OWNER] <= knows[OWNER] && e.knows[DANI] == 0);
        if closed {
            let ts = 10 * (evs.len() as u64 + 1);
            let mut evs2 = evs.to_vec();
            evs2.push(Ev {
                who: DANI,
                seq: 1,
                ts,
                mts: ts,
                kind: Kind::Add,
                list: true,
                knows,
            });
            let r3 = run(orders(&evs2));
            if !r3.member {
                bad("P7 alta nueva no hace volver", format!("{r3:?}"));
            }
        }
    }
    // P9: quien está dentro y sale por una orden nueva, con su corte.
    if r.member {
        for x in exits(evs) {
            let mut evs2 = evs.to_vec();
            evs2.push(x);
            let os2 = orders(&evs2);
            let r9 = run(orders(&evs2));
            if !r9.member && (r9.cut.clone(), r9.keep) != out_by(os2.last().expect("la nueva")) {
                bad(
                    "P9 corte de quien estaba dentro",
                    format!("{r9:?} {:?}", evs2.last()),
                );
                break;
            }
        }
    }
    // P10
    if !r.member
        && let Some(w) = os
            .iter()
            .find(|o| !o.list && matches!(o.payload, Payload::MemberRemove { .. }))
        && r.keep
            .is_some_and(|k| k.seq == w.seq && k.author == w.author)
        && r.stale.is_none()
    {
        bad("P10 expulsión sin lista sin volver a firmar", String::new());
    }
    // P11
    if r.keep.is_some() && r.stale.is_none() {
        bad("P11 fuera por la hora sin volver a firmar", String::new());
    }
    // P12: la dueña lo firma de verdad, conociéndolo todo menos lo de P de
    // después (`build_known`). Queda fijado, sin nada más que firmar ni
    // cambiar quién está; y un alta de Dani que no lo conocía (con lista o
    // sin ella) da lo mismo que sin haberlo firmado.
    if let Some(stale) = &r.stale {
        let (re, at) = resign(evs, &os, stale);
        let mut evs2 = evs.to_vec();
        evs2.push(re.clone());
        let r2 = run(orders(&evs2));
        if r2.member != r.member || r2.keep.is_some() || r2.stale.is_some() {
            bad(
                "P12 firmarlo no lo deja fijado",
                format!("{re:?} -> {r2:?}"),
            );
        }
        // Lo que se veía se sigue viendo, y de más solo lo de antes de la
        // orden. Si la firmó otro equipo, un reloj adelantado sí quita.
        let (before, now) = (visible(evs), visible(&evs2));
        let mine = evs[at].who != OWNER2;
        let later = |s: &u64| evs[at + 1..].iter().any(|e| e.who == P && e.seq == *s);
        if (mine && before.iter().any(|s| !now.contains(s)))
            || now.iter().any(|s| !before.contains(s) && later(s))
        {
            bad(
                "P12 firmarlo cambia lo que se ve",
                format!("{re:?}: {before:?} -> {now:?}"),
            );
        }
        if evs[at].kind == Kind::Leave
            && r.keep.is_some()
            && r2.cut.as_ref().and_then(|c| c.iter().find(|(a, _)| *a == author(P)).map(|(_, n)| *n))
                != Some(evs[at].seq - 1)
        {
            bad("P12 el corte no es el de la salida", format!("{r2:?}"));
        }
        // El otro equipo de la dueña levanta el veto sin saber del sello, y
        // Dani invita: P vuelve igual que sin haberlo firmado.
        let lifted = |evs2: &[Ev]| {
            let mut v = evs2.to_vec();
            let mut unban = lift(evs).pop().expect("el levantamiento");
            unban.knows[OWNER] = unban.seq - 1;
            unban.who = OWNER2;
            unban.seq = evs.iter().filter(|e| e.who == OWNER2).map(|e| e.seq).max().unwrap_or(0) + 1;
            unban.knows[OWNER2] = 0;
            let mut add = late_add(evs, true);
            add.knows[OWNER2] = unban.seq;
            v.push(unban);
            v.push(add);
            run(orders(&v))
        };
        let (la, lb) = (lifted(&evs2), lifted(evs));
        if la.member != lb.member {
            bad("P12 repone un veto levantado", format!("{re:?} {la:?} / {lb:?}"));
        }
        for list in [true, false] {
            let add = late_add(evs, list);
            let mut with = evs2.clone();
            with.push(add.clone());
            let mut without = evs.to_vec();
            without.push(add);
            let (ra, rb) = (run(orders(&with)), run(orders(&without)));
            if ra.member != rb.member {
                bad(
                    "P12 lo firmado gana a un alta que no conocía",
                    format!("{re:?} {ra:?} / {rb:?}"),
                );
                break;
            }
        }
    }
}

/// El sello que firma la dueña y la posición de la orden que fija: conoce
/// todo, y de P solo lo de antes de esa orden (`sealed_upto`), con todo lo
/// anterior ya recibido al firmarla.
fn resign(evs: &[Ev], os: &[Order], stale: &Payload) -> (Ev, usize) {
    let Payload::MemberSeal { order, .. } = stale else { panic!("no se fija así: {stale:?}") };
    let at = os.iter().find(|o| o.id == *order).map(|o| (o.n - 1) as usize).expect("sella una orden");
    let out = &evs[at];
    let mut knows = [0u64; WHO];
    for e in evs {
        knows[e.who] = knows[e.who].max(e.seq);
    }
    let theirs = |evs: &[Ev]| evs.iter().filter(|e| e.who == P).map(|e| e.seq).max().unwrap_or(0);
    let by_time = evs
        .iter()
        .filter(|e| e.who == P)
        .take_while(|e| e.ts < out.ts)
        .map(|e| e.seq)
        .last()
        .unwrap_or(0);
    knows[P] = match (out.kind, out.who) {
        (Kind::Leave, _) => out.seq - 1,
        (_, OWNER) => by_time.max(theirs(&evs[..at])),
        _ => by_time,
    };
    let seq = knows[OWNER] + 1;
    knows[OWNER] = 0;
    let ts = 10 * (evs.len() as u64 + 1);
    let mts = evs
        .iter()
        .filter(|e| e.who == OWNER)
        .map(|e| e.mts)
        .max()
        .unwrap_or(0)
        .max(ts);
    let seal = Ev {
        who: OWNER,
        seq,
        ts,
        mts,
        kind: Kind::Seal(at),
        list: true,
        knows,
    };
    (seal, at)
}

/// Un alta de Dani firmada después que no conoce lo que la dueña acaba de
/// firmar: con lista, conoce todo lo demás.
fn late_add(evs: &[Ev], list: bool) -> Ev {
    let mut knows = [0u64; WHO];
    for e in evs {
        knows[e.who] = knows[e.who].max(e.seq);
    }
    let seq = knows[DANI] + 1;
    knows[DANI] = 0;
    let ts = 10 * (evs.len() as u64 + 3);
    let mts = evs
        .iter()
        .filter(|e| e.who == DANI)
        .map(|e| e.mts)
        .max()
        .unwrap_or(0)
        .max(ts);
    Ev {
        who: DANI,
        seq,
        ts,
        mts,
        kind: Kind::Add,
        list,
        knows: if list { knows } else { [0; WHO] },
    }
}

/// Lo que puede sacar a quien está dentro: una expulsión con o sin lista,
/// o su salida, conociéndolo todo.
fn exits(evs: &[Ev]) -> Vec<Ev> {
    let mut knows = [0u64; WHO];
    for e in evs {
        knows[e.who] = knows[e.who].max(e.seq);
    }
    let ts = 10 * (evs.len() as u64 + 1);
    let mts = |who: usize| {
        evs.iter()
            .filter(|e| e.who == who)
            .map(|e| e.mts)
            .max()
            .unwrap_or(0)
            .max(ts)
    };
    let mut k_owner = knows;
    k_owner[OWNER] = 0;
    let mut k_p = knows;
    k_p[P] = 0;
    vec![
        Ev {
            who: OWNER,
            seq: knows[OWNER] + 1,
            ts,
            mts: mts(OWNER),
            kind: Kind::Remove,
            list: true,
            knows: k_owner,
        },
        Ev {
            who: OWNER,
            seq: knows[OWNER] + 1,
            ts,
            mts: mts(OWNER),
            kind: Kind::Remove,
            list: false,
            knows: [0; WHO],
        },
        Ev {
            who: P,
            seq: knows[P] + 40,
            ts,
            mts: mts(P),
            kind: Kind::Leave,
            list: true,
            knows: k_p,
        },
    ]
}

/// La dueña levanta el veto, conociéndolo todo.
fn lift(evs: &[Ev]) -> Vec<Ev> {
    let mut knows = [0u64; WHO];
    for e in evs {
        knows[e.who] = knows[e.who].max(e.seq);
    }
    let seq = knows[OWNER] + 1;
    knows[OWNER] = 0;
    let ts = 10 * (evs.len() as u64 + 1);
    let mut v = evs.to_vec();
    v.push(Ev {
        who: OWNER,
        seq,
        ts,
        mts: ts,
        kind: Kind::Unban,
        list: true,
        knows,
    });
    v
}

/// Todas las historias que empiezan por `menu[first]`, con `more` más.
fn all_from(menu: &[Step], first: usize, more: usize) {
    let mut evs = base();
    let mut fails = Vec::new();
    let mut n = 0u64;
    step(&mut evs, menu[first], &mut |evs| {
        walk(evs, menu, more, &mut |evs| {
            n += 1;
            check(evs, &mut fails);
        })
    });
    assert!(n > 0);
    assert!(
        fails.is_empty(),
        "{n} historias, fallan:\n{}",
        fails.join("\n")
    );
}

macro_rules! desde {
    ($menu:ident, $more:expr; $($name:ident = $k:expr),* $(,)?) => {
        $(#[test] fn $name() { all_from(&$menu, $k, $more); })*
    };
}

desde! { MENU, 3;
    tras_expulsar = 0,
    tras_expulsar_sin_lista = 1,
    tras_vetar = 2,
    tras_vetar_sin_lista = 3,
    tras_levantar = 4,
    tras_levantar_sin_lista = 5,
    tras_un_alta_del_dueno = 6,
    tras_un_alta_de_dani = 7,
    tras_un_alta_de_dani_sin_lista = 8,
    tras_salir = 9,
    tras_salir_sin_lista = 10,
    tras_escribir = 11,
    tras_expulsar_a_dani = 12,
}

desde! { MENU2, 2;
    dos_equipos_tras_vetar = 0,
    dos_equipos_tras_levantar = 1,
    dos_equipos_tras_expulsar_sin_lista = 2,
    dos_equipos_el_otro_veta = 3,
    dos_equipos_el_otro_levanta = 4,
    dos_equipos_el_otro_expulsa = 5,
    atrasada_el_otro_veta_sin_lista = 6,
    atrasada_expulsion_sin_lista = 7,
    dos_equipos_alta_de_dani = 8,
    atrasada_alta_de_dani_sin_lista = 9,
    dos_equipos_tras_salir = 10,
    atrasada_salida_sin_lista = 11,
    dos_equipos_tras_escribir = 12,
}

desde! { MENU3, 3;
    adelantado_tras_escribir_adelantado = 0,
    adelantado_tras_escribir = 1,
    adelantado_tras_salir = 2,
    adelantado_tras_salir_adelantado = 3,
    adelantado_tras_expulsar = 4,
    adelantado_tras_vetar = 5,
    adelantado_el_otro_expulsa = 6,
    adelantado_tras_levantar = 7,
    adelantado_tras_un_alta = 8,
    adelantado_tras_un_alta_sin_lista = 9,
}
