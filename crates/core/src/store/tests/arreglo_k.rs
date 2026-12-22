//! Revisión rápida de las decisiones de Alvaro: las salidas de quien está
//! fuera tampoco cuentan como cese, el cese automático pierde ante un
//! nombramiento a mano, y solo se cesa a quien era administrador cuando le
//! expulsaron. Con órdenes inventadas (`Script`), sin firmas.

use crate::event::{AuthorId, DeviceId, Payload};
use crate::store::orders::{AUTO_CEASE, compute};

use super::arreglo_f::{LOG, Script, person};

/// MEDIO 1. Carla es administradora y tiene dos equipos. La expulsión con
/// lista conoce lo de su segundo equipo (B) hasta el 3; Carla sale desde el
/// primero, que no tenía nada de B. Un equipo que guarda esa salida (más
/// allá del tope, no todos la guardan) y otro que no deben ver los mismos
/// cargos: la salida de quien está fuera no cuenta como cese.
#[test]
fn la_salida_de_un_expulsado_no_cambia_los_cargos() {
    let carla = person(1);
    let b = AuthorId([9; 32]);
    // Que la salida conozca la expulsión (a propósito) o no (a la vez).
    for conoce in [true, false] {
        let mut s = Script::new();
        s.push(person(0), Payload::MemberAdd { member: carla }, 10, true, None);
        s.push(person(0), Payload::MemberRole { member: carla, admin: true, seq: 0 }, 11, true, None);
        let antes = s.everything();
        let mut k = s.everything();
        k.insert(b, 3);
        s.push(person(0), Payload::MemberRemove { member: carla }, 20, true, Some(k));
        let sin = compute(&LOG, s.copy());
        let knows = if conoce { None } else { Some(antes) };
        s.push(carla, Payload::MemberLeave, 30, true, knows);
        let con = compute(&LOG, s.copy());
        assert!(!sin.members.contains(&carla) && !con.members.contains(&carla));
        assert_eq!(sin.cuts, con.cuts, "conoce {conoce}: el corte es el de la expulsión");
        assert_eq!(sin.admins, con.admins, "conoce {conoce}");
        assert_eq!(sin.admin_spans(), con.admin_spans(), "conoce {conoce}: los mismos cargos");
        // Lo de B que conocía la expulsión cuenta, y como de administradora.
        assert!(sin.admin_spans().iter().any(|(p, a, from, admin)| *p == carla && *a == b && *from <= 1 && *admin));
    }
}

/// MEDIO 3. La dueña vuelve a nombrar a Carla desde un equipo y, a la vez,
/// otro equipo suyo que no lo ha visto firma el cese automático: gana el
/// nombramiento a mano.
#[test]
fn el_cese_automatico_pierde_ante_un_nombramiento_a_la_vez() {
    let carla = person(1);
    let mut s = Script::new();
    s.push(person(0), Payload::MemberAdd { member: carla }, 10, true, None);
    s.push(person(0), Payload::MemberRole { member: carla, admin: true, seq: 0 }, 11, true, None);
    // La expulsión de la versión publicada, sin lista, y el alta de nuevo.
    s.push(person(0), Payload::MemberRemove { member: carla }, 20, false, None);
    s.push(person(0), Payload::MemberAdd { member: carla }, 25, true, None);
    let antes = s.everything();
    assert!(compute(&LOG, s.copy()).stale_roles.contains_key(&carla), "habría cese automático");
    // A mano, desde el portátil.
    s.push(person(0), Payload::MemberRole { member: carla, admin: true, seq: 0 }, 30, true, None);
    // Automático, desde otro equipo de la dueña que no ha visto lo anterior,
    // con hora posterior.
    s.push(person(0), Payload::MemberRole { member: carla, admin: false, seq: AUTO_CEASE }, 31, true, None);
    let otro = s.orders.last_mut().unwrap();
    otro.author = AuthorId([8; 32]);
    otro.device = DeviceId([8; 32]);
    otro.seq = 1;
    otro.knows = antes;
    let st = compute(&LOG, s.copy());
    assert!(st.members.contains(&carla));
    assert!(st.admins.contains(&carla), "manda el nombramiento a mano");
    assert!(st.stale_roles.is_empty(), "y ya no queda cese que firmar");
    // Un cese a mano a la vez, en cambio, sí gana (quitar gana al empate).
    let mut m = s.copy();
    if let Payload::MemberRole { seq, .. } = &mut m.last_mut().unwrap().payload {
        *seq = 0;
    }
    assert!(!compute(&LOG, m).admins.contains(&carla));
}

/// Si cuando la expulsaron ya no era administradora (la habían cesado), no
/// se firma ningún cese aunque lo fuera antes.
#[test]
fn no_se_cesa_a_quien_ya_no_lo_era_al_expulsarla() {
    let carla = person(1);
    let mut s = Script::new();
    s.push(person(0), Payload::MemberAdd { member: carla }, 10, true, None);
    s.push(person(0), Payload::MemberRole { member: carla, admin: true, seq: 0 }, 11, true, None);
    s.push(person(0), Payload::MemberRole { member: carla, admin: false, seq: 0 }, 12, true, None);
    s.push(person(0), Payload::MemberRemove { member: carla }, 20, false, None);
    s.push(person(0), Payload::MemberAdd { member: carla }, 25, true, None);
    let st = compute(&LOG, s.copy());
    assert!(st.members.contains(&carla));
    assert!(st.stale_roles.is_empty());
}

/// Lo que encontró la pasada de red: a Carla la expulsa la dueña, la vuelve
/// a meter otro miembro con su invitación, la dueña la nombra otra vez y
/// Carla sale. Esa salida sí cuenta (ya estaba dentro): si vuelve, vuelve
/// sin cargo.
#[test]
fn quien_volvio_por_otro_y_sale_pierde_el_cargo() {
    let (carla, dani) = (person(1), person(2));
    let mut s = Script::new();
    s.push(person(0), Payload::MemberAdd { member: carla }, 10, true, None);
    s.push(person(0), Payload::MemberAdd { member: dani }, 11, true, None);
    s.push(person(0), Payload::MemberRole { member: carla, admin: true, seq: 0 }, 12, true, None);
    s.push(person(0), Payload::MemberRemove { member: carla }, 20, true, None);
    s.push(dani, Payload::MemberAdd { member: carla }, 25, true, None);
    s.push(person(0), Payload::MemberRole { member: carla, admin: true, seq: 0 }, 30, true, None);
    assert!(compute(&LOG, s.copy()).admins.contains(&carla));
    s.push(carla, Payload::MemberLeave, 40, true, None);
    s.push(dani, Payload::MemberAdd { member: carla }, 50, true, None);
    let st = compute(&LOG, s.copy());
    assert!(st.members.contains(&carla), "ha vuelto");
    assert!(!st.admins.contains(&carla), "sin cargo");
}

/// La prueba de red que fallaba a veces («salir y vetar»): Beto sale, Ana
/// le veta y le levanta el veto, y Caro le vuelve a dar de alta sin haber
/// recibido aún ni el veto ni el levantamiento. Ese alta no conocía el veto,
/// pero el veto ya estaba levantado: Beto vuelve a estar dentro, y lo mismo
/// si Caro sí lo conocía.
#[test]
fn un_alta_que_no_conocia_un_veto_ya_levantado_vale() {
    let (beto, caro) = (person(1), person(2));
    for conoce in [false, true] {
        let mut s = Script::new();
        s.push(person(0), Payload::MemberAdd { member: beto }, 10, true, None);
        s.push(person(0), Payload::MemberAdd { member: caro }, 11, true, None);
        s.push(beto, Payload::MemberLeave, 20, true, None);
        let caro_sabe = s.everything();
        s.push(person(0), Payload::MemberBan { member: beto, on: true }, 30, true, None);
        s.push(person(0), Payload::MemberBan { member: beto, on: false }, 31, true, None);
        let knows = if conoce { None } else { Some(caro_sabe) };
        s.push(caro, Payload::MemberAdd { member: beto }, 40, true, knows);
        let st = compute(&LOG, s.copy());
        assert!(st.members.contains(&beto), "conoce {conoce}: ha vuelto");
    }
}

/// Un veto en vigor sí gana a un alta que no lo conocía.
#[test]
fn un_veto_en_vigor_gana_a_un_alta_que_no_lo_conocia() {
    let (beto, caro) = (person(1), person(2));
    let mut s = Script::new();
    s.push(person(0), Payload::MemberAdd { member: beto }, 10, true, None);
    s.push(person(0), Payload::MemberAdd { member: caro }, 11, true, None);
    s.push(beto, Payload::MemberLeave, 20, true, None);
    let caro_sabe = s.everything();
    s.push(person(0), Payload::MemberBan { member: beto, on: true }, 30, true, None);
    s.push(caro, Payload::MemberAdd { member: beto }, 40, true, Some(caro_sabe));
    assert!(!compute(&LOG, s.copy()).members.contains(&beto));
}

/// Revisión de 7bce201, MEDIO 1. Un veto sin lista (de la versión
/// publicada) no dice qué altas conocía: aunque se levante, no deja que un
/// alta vieja vuelva a meter a nadie.
#[test]
fn un_veto_sin_lista_levantado_no_resucita_un_alta_vieja() {
    let (carla, dani) = (person(1), person(2));
    let mut s = Script::new();
    s.push(person(0), Payload::MemberAdd { member: carla }, 10, true, None);
    s.push(person(0), Payload::MemberAdd { member: dani }, 11, true, None);
    s.push(dani, Payload::MemberAdd { member: carla }, 12, true, None);
    s.push(person(0), Payload::MemberBan { member: carla, on: true }, 20, false, None);
    s.push(person(0), Payload::MemberBan { member: carla, on: false }, 21, false, None);
    assert!(!compute(&LOG, s.copy()).members.contains(&carla));
}

/// Revisión de 7bce201, MEDIO 2. Vetar y levantar el veto no borra una
/// expulsión ni una salida de antes: un alta que no conocía ninguna de las
/// dos no le vuelve a meter.
#[test]
fn vetar_y_levantar_no_borra_una_expulsion_ni_una_salida() {
    let (carla, dani) = (person(1), person(2));
    for salida in [false, true] {
        let mut s = Script::new();
        s.push(person(0), Payload::MemberAdd { member: carla }, 10, true, None);
        s.push(person(0), Payload::MemberAdd { member: dani }, 11, true, None);
        let dani_sabe = s.everything();
        if salida {
            s.push(carla, Payload::MemberLeave, 20, true, None);
        } else {
            s.push(person(0), Payload::MemberRemove { member: carla }, 20, true, None);
        }
        s.push(person(0), Payload::MemberBan { member: carla, on: true }, 30, true, None);
        s.push(person(0), Payload::MemberBan { member: carla, on: false }, 31, true, None);
        s.push(dani, Payload::MemberAdd { member: carla }, 40, true, Some(dani_sabe));
        assert!(!compute(&LOG, s.copy()).members.contains(&carla), "salida {salida}");
    }
}

/// Sin un alta nueva nadie vuelve, y un veto puesto otra vez después de
/// levantarlo vuelve a ganar a un alta que no lo conocía.
#[test]
fn sin_alta_nueva_o_con_otro_veto_no_vuelve() {
    let (beto, caro) = (person(1), person(2));
    // Vetado y desvetado, sin alta nueva.
    let mut s = Script::new();
    s.push(person(0), Payload::MemberAdd { member: beto }, 10, true, None);
    s.push(person(0), Payload::MemberBan { member: beto, on: true }, 20, true, None);
    s.push(person(0), Payload::MemberBan { member: beto, on: false }, 21, true, None);
    let st = compute(&LOG, s.copy());
    assert!(!st.members.contains(&beto));
    assert!(st.cuts.contains_key(&beto), "fuera con el corte del veto");
    // Veto, levantamiento y otro veto: el alta de Caro no conocía ninguno.
    let mut s = Script::new();
    s.push(person(0), Payload::MemberAdd { member: beto }, 10, true, None);
    s.push(person(0), Payload::MemberAdd { member: caro }, 11, true, None);
    let caro_sabe = s.everything();
    s.push(person(0), Payload::MemberBan { member: beto, on: true }, 20, true, None);
    s.push(person(0), Payload::MemberBan { member: beto, on: false }, 21, true, None);
    s.push(person(0), Payload::MemberBan { member: beto, on: true }, 22, true, None);
    s.push(caro, Payload::MemberAdd { member: beto }, 40, true, Some(caro_sabe));
    assert!(!compute(&LOG, s.copy()).members.contains(&beto));
}
