//! Arreglo I: desde qué número era cada uno administrador se calcula una
//! sola vez y sin comparar todas las decisiones con todas por cada número;
//! las salidas de quien nunca tuvo cargo no entran en ese cálculo; un
//! `OwnerRoot` defectuoso no tapa a uno bueno; y casos de la capa 3 con el
//! resultado escrito a mano, no solo comparados con la versión de antes.

use std::collections::{BTreeSet, HashMap};

use super::arreglo_f::{Dice, LOG, Script, both, person, random};
use super::*;
use crate::account::{Act, ServerAct};
use crate::store::orders::{AFTERS, State, compute};

/// Cuántas comparaciones de «posterior» hace `f`.
fn afters<T>(f: impl FnOnce() -> T) -> (T, u64) {
    AFTERS.with(|n| n.set(0));
    let out = f();
    (out, AFTERS.with(|n| n.get()))
}

fn spans_match(st: &State) {
    assert_eq!(st.admin_spans(), &st.admin_spans_slow(), "los tramos nuevos no dan lo mismo que los de antes");
}

/// Un servidor al azar con muchas decisiones de cargo sobre pocas personas,
/// salidas y expulsiones, y listas que conocen solo una parte.
fn many_roles(d: &mut Dice) -> Script {
    let mut s = Script::new();
    let people = 1 + d.below(4) as u32;
    for k in 1..=people {
        s.push(person(0), Payload::MemberAdd { member: person(k) }, 2, true, None);
    }
    let count = 5 + d.below(50);
    for _ in 0..count {
        let k = 1 + d.below(people as u64) as u32;
        let payload = match d.below(6) {
            0..=2 => Payload::MemberRole { member: person(k), admin: d.below(2) == 0, seq: d.below(4) },
            3 | 4 => Payload::MemberLeave,
            _ => Payload::MemberRemove { member: person(k) },
        };
        let who = if matches!(payload, Payload::MemberLeave) { person(k) } else { person(0) };
        let list = d.below(5) != 0;
        let knows = match d.below(3) {
            0 => None,
            _ => {
                let mut part = HashMap::new();
                for (a, n) in s.everything() {
                    if d.below(3) != 0 {
                        part.insert(a, n.saturating_sub(d.below(4)) + d.below(2));
                    }
                }
                Some(part)
            }
        };
        s.push(who, payload, 3 + d.below(30), list, knows);
    }
    s
}

#[test]
fn los_tramos_dan_lo_mismo_que_antes_en_servidores_al_azar() {
    let mut d = Dice(0x2545_f491_4f6c_dd1d);
    for _ in 0..1_500 {
        let st = compute(&LOG, random(&mut d).copy());
        spans_match(&st);
    }
    for _ in 0..1_500 {
        let st = compute(&LOG, many_roles(&mut d).copy());
        spans_match(&st);
    }
}

/// 300 personas con cargo que salen y 300 sin cargo que también salen.
fn leaves(with_role: u32, without: u32) -> Script {
    let mut s = Script::new();
    let owner = AuthorId::first_of(&person(0));
    // Lo que firma la dueña no dice conocer nada de nadie más, para que la
    // prueba no se llene de autores.
    let none = || Some(HashMap::new());
    for k in 1..=with_role + without {
        s.push(person(0), Payload::MemberAdd { member: person(k) }, 10, true, none());
    }
    for k in 1..=with_role {
        s.push(person(0), Payload::MemberRole { member: person(k), admin: true, seq: 0 }, 20, true, none());
    }
    for k in 1..=with_role + without {
        let seen = s.everything()[&owner];
        s.push(person(k), Payload::MemberLeave, 30, true, Some(HashMap::from([(owner, seen)])));
    }
    s
}

#[test]
fn trescientas_salidas_con_cargo_y_trescientas_sin_cargo_no_tardan() {
    let s = leaves(300, 300);
    let st = compute(&LOG, s.copy());
    // Quien solo sale no entra en el cálculo: nunca tuvo cargo.
    let people: BTreeSet<Id32> = st.admin_spans().iter().map(|t| t.0).collect();
    let expected: BTreeSet<Id32> = (1..=300).map(person).collect();
    assert_eq!(people, expected);
    // Han salido todos: nadie es administrador ni está dentro.
    assert!(st.admins.is_empty());
    assert_eq!(st.members, BTreeSet::from([person(0)]));
    // Dos decisiones por persona: cuatro comparaciones cada una.
    let (spans, cost) = afters(|| st.admin_spans_now());
    assert_eq!(&spans, st.admin_spans());
    assert!(cost <= 300 * 4, "{cost} comparaciones");
    spans_match(&st);
}

#[test]
fn muchas_decisiones_sobre_una_persona_cuestan_r2_y_no_r3() {
    let mut s = Script::new();
    s.push(person(0), Payload::MemberAdd { member: person(1) }, 10, true, None);
    for i in 0..60u64 {
        s.push(person(0), Payload::MemberRole { member: person(1), admin: i % 2 == 0, seq: 0 }, 20 + i, true, None);
        s.push(person(1), Payload::MemberLeave, 20 + i, true, None);
    }
    let st = compute(&LOG, s.copy());
    let (fast, cost) = afters(|| st.admin_spans_now());
    let (slow, before) = afters(|| st.admin_spans_slow());
    assert_eq!(fast, slow);
    // 120 decisiones: se compara cada par una vez y nada más.
    assert!(cost <= 120 * 120, "{cost} comparaciones");
    assert!(before >= 5 * cost, "antes {before}, ahora {cost}");
    // La última palabra es la salida: no es administradora ni está dentro.
    assert!(!st.admins.contains(&person(1)));
    assert!(!st.members.contains(&person(1)));
}

// Capa 3 con el resultado escrito a mano: `both` compara `layer3` con
// `layer3_all`, pero las dos usan el mismo `seat`, así que además se dice
// quién debe quedar dentro.

fn members(st: &State) -> BTreeSet<Id32> {
    st.members.clone()
}

fn set(people: &[u32]) -> BTreeSet<Id32> {
    people.iter().map(|k| person(*k)).collect()
}

#[test]
fn a_mano_quien_sale_queda_fuera_y_lo_suyo_hasta_su_salida() {
    let mut s = Script::new();
    s.push(person(0), Payload::MemberAdd { member: person(1) }, 2, true, None);
    s.push(person(1), Payload::MemberAdd { member: person(2) }, 3, true, None);
    s.push(person(2), Payload::MemberLeave, 4, true, None);
    let (st, _) = both(&s);
    assert_eq!(members(&st), set(&[0, 1]));
    // Lo de la 2 cuenta hasta antes de su salida (la primera suya).
    let cut = &st.cuts[&person(2)];
    assert_eq!(cut.get(&AuthorId::first_of(&person(2))), Some(&0));
    assert!(st.times[&person(2)].kick.is_none());
}

#[test]
fn a_mano_lo_que_firma_un_vetado_tras_el_veto_no_cuenta() {
    let mut s = Script::new();
    s.push(person(0), Payload::MemberAdd { member: person(1) }, 2, true, None);
    s.push(person(0), Payload::MemberBan { member: person(1), on: true }, 3, true, None);
    s.push(person(1), Payload::MemberAdd { member: person(2) }, 4, true, None);
    let (st, _) = both(&s);
    assert_eq!(members(&st), set(&[0]));
    assert!(st.times[&person(1)].ban > 0);
    assert!(st.times[&person(1)].kick.is_some());
}

#[test]
fn a_mano_tras_levantar_el_veto_se_puede_volver() {
    let mut s = Script::new();
    s.push(person(0), Payload::MemberAdd { member: person(1) }, 2, true, None);
    s.push(person(0), Payload::MemberBan { member: person(1), on: true }, 3, true, None);
    s.push(person(0), Payload::MemberBan { member: person(1), on: false }, 4, true, None);
    s.push(person(0), Payload::MemberAdd { member: person(1) }, 5, true, None);
    let (st, _) = both(&s);
    assert_eq!(members(&st), set(&[0, 1]));
    assert!(st.times[&person(1)].unban > 0);
    assert_eq!(st.times[&person(1)].added, 5);
}

#[test]
fn a_mano_salir_gana_a_un_alta_a_la_vez() {
    let mut s = Script::new();
    s.push(person(0), Payload::MemberAdd { member: person(1) }, 2, true, None);
    s.push(person(0), Payload::MemberAdd { member: person(2) }, 3, true, None);
    s.push(person(1), Payload::MemberLeave, 4, true, None);
    // La 2 vuelve a dar de alta a la 1 sin saber que ha salido.
    let mut knows = s.everything();
    knows.remove(&AuthorId::first_of(&person(1)));
    s.push(person(2), Payload::MemberAdd { member: person(1) }, 5, true, Some(knows));
    let (st, _) = both(&s);
    assert_eq!(members(&st), set(&[0, 2]));
}

#[test]
fn a_mano_un_alta_que_conoce_la_salida_vuelve_a_meter() {
    let mut s = Script::new();
    s.push(person(0), Payload::MemberAdd { member: person(1) }, 2, true, None);
    s.push(person(1), Payload::MemberLeave, 3, true, None);
    s.push(person(0), Payload::MemberAdd { member: person(1) }, 4, true, None);
    let (st, _) = both(&s);
    assert_eq!(members(&st), set(&[0, 1]));
    assert!(!st.cuts.contains_key(&person(1)));
}

#[test]
fn un_owner_root_defectuoso_no_tapa_al_bueno() {
    let mut peers: Vec<Peer> = (0..2).map(|_| peer()).collect();
    let others = [peers[1].id];
    let log = srv(&mut peers, &others);
    let ana = peers[0].id;
    // El primero no se puede comprobar; el segundo, sí.
    share(0, &mut peers, log, Payload::OwnerRoot { claim: vec![1, 2, 3] }, 29);
    let claim = postcard::to_stdvec(&SignedClaim::root(peers[0].signer(), &root(1))).unwrap();
    share(0, &mut peers, log, Payload::OwnerRoot { claim }, 30);
    // Con las palabras del bueno se puede borrar.
    let body = ServerAct { server: log, owner: ana, turn: 0, pen: AuthorId::first_of(&ana), prev: [0; 32], act: Act::Delete };
    let signed = body.sign(&root(1));
    share(0, &mut peers, log, Payload::ServerAct { body: signed.body, sig: signed.sig, pq_sig: signed.pq_sig }, 31);
    assert!(peers[1].store.server_deleted(&log).unwrap());
}

/// Revisión de 68ea3d7, ALTO 1. Un miembro con un programa a propósito
/// firma cientos de altas de la misma persona, y ella cientos de salidas,
/// mezcladas con vetos y expulsiones, con y sin lista. Las cadenas se
/// calculan una vez por persona: unas 20 comparaciones por cada par de
/// órdenes más las tablas de bits (órdenes³ / 64 palabras).
#[test]
fn cientos_de_ordenes_sobre_una_persona_cuestan_poco() {
    let cost = |n: u64| {
        let mut s = Script::new();
        s.push(
            person(0),
            Payload::MemberAdd { member: person(1) },
            2,
            true,
            None,
        );
        s.push(
            person(0),
            Payload::MemberAdd { member: person(2) },
            3,
            true,
            None,
        );
        for k in 0..n {
            let ts = 10 + k;
            let p = person(2);
            match k % 6 {
                0 => s.push(person(1), Payload::MemberAdd { member: p }, ts, true, None),
                1 => s.push(person(1), Payload::MemberAdd { member: p }, ts, false, None),
                2 => s.push(p, Payload::MemberLeave, ts, k % 4 == 0, None),
                3 => s.push(
                    person(0),
                    Payload::MemberBan {
                        member: p,
                        on: k % 4 == 1,
                    },
                    ts,
                    k % 5 != 0,
                    None,
                ),
                4 => s.push(
                    person(0),
                    Payload::MemberBan {
                        member: p,
                        on: false,
                    },
                    ts,
                    true,
                    None,
                ),
                _ => s.push(
                    person(0),
                    Payload::MemberRemove { member: p },
                    ts,
                    false,
                    None,
                ),
            }
        }
        let m = s.orders.len() as u64;
        let (_, c) = afters(|| compute(&LOG, s.copy()));
        (m, c)
    };
    let (m1, c1) = cost(150);
    let (m2, c2) = cost(600);
    // Pares de órdenes, más las tablas de bits (órdenes³ / 64).
    let bound = |m: u64| 20 * m * m + m * m * m / 16;
    assert!(c2 < bound(m2), "{c2} comparaciones con {m2} órdenes");
    assert!(c1 < bound(m1), "{c1} comparaciones con {m1} órdenes");
    // Con el cálculo de antes, por cada par se recorrían todas: al
    // multiplicar por cuatro las órdenes, unas 256 veces más.
    assert!(
        c2 < 64 * c1,
        "de {m1} a {m2} órdenes: de {c1} a {c2} comparaciones"
    );
}

/// Mide, sin exigir nada: una cadena de identidades en la que cada una
/// invita a la siguiente y todas a la misma persona, que se vuelve a mirar
/// en cada vuelta.
#[test]
#[ignore = "solo mide"]
fn medir_cadena_de_identidades() {
    for n in [50u32, 100, 200, 400] {
        let mut s = Script::new();
        let p = person(9_999);
        s.push(person(0), Payload::MemberAdd { member: person(1) }, 2, true, None);
        for k in 1..n {
            s.push(person(k), Payload::MemberAdd { member: person(k + 1) }, 10 + k as u64, true, None);
            s.push(person(k), Payload::MemberAdd { member: p }, 10 + k as u64, true, None);
        }
        let t = std::time::Instant::now();
        let (_, c) = afters(|| compute(&LOG, s.copy()));
        eprintln!("MIDE {n} identidades, {} órdenes: {c} comparaciones, {:?}", s.orders.len(), t.elapsed());
    }
}
