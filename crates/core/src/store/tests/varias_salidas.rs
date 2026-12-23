//! Quien sale más de una vez, o por más de una orden: de lo suyo cuenta hasta
//! donde diga la que menos conocía de las que siguen en pie (`standing`).

use std::collections::{BTreeSet, HashMap};

use super::arreglo_f::{Dice, Script, both, person};
use crate::event::{AuthorId, Id32, Payload};
use crate::store::orders::{Order, State};

const DUENA: u32 = 0;
const BETO: u32 = 1;
const CARLA: u32 = 2;

type Conoce = HashMap<AuthorId, u64>;

/// El equipo `n` de esa persona; el 0 es el primero.
fn equipo(k: u32, n: u8) -> AuthorId {
    if n == 0 { AuthorId::first_of(&person(k)) } else { AuthorId([100 + 10 * n + k as u8; 32]) }
}

fn conoce(list: &[(AuthorId, u64)]) -> Option<Conoce> {
    Some(list.iter().copied().collect())
}

fn alta(k: u32) -> Payload {
    Payload::MemberAdd { member: person(k) }
}

fn fuera(k: u32) -> Payload {
    Payload::MemberRemove { member: person(k) }
}

fn veto(k: u32, on: bool) -> Payload {
    Payload::MemberBan { member: person(k), on }
}

/// La dueña (número 1, el servidor) da de alta a Beto (2) y a Carla (3).
fn servidor() -> Script {
    let mut s = Script::new();
    s.push(person(DUENA), alta(BETO), 10, true, None);
    s.push(person(DUENA), alta(CARLA), 11, true, None);
    s
}

fn corte(st: &State, k: u32, author: AuthorId) -> Option<u64> {
    st.cuts.get(&person(k)).and_then(|c| c.get(&author)).copied()
}

fn dentro(st: &State, k: u32) -> bool {
    st.members.contains(&person(k))
}

#[test]
fn dos_a_la_vez_cuentan_hasta_la_que_menos_conocia() {
    let (d1, d2, b1, b2) = (equipo(DUENA, 0), equipo(DUENA, 1), equipo(BETO, 0), equipo(BETO, 1));
    for (una, otra) in [(fuera(BETO), fuera(BETO)), (fuera(BETO), veto(BETO, true)), (veto(BETO, true), fuera(BETO))] {
        for (ts1, ts2) in [(50, 60), (60, 50)] {
            let mut s = servidor();
            s.push_from(person(DUENA), d1, una.clone(), ts1, true, conoce(&[(b1, 3), (b2, 9)]));
            s.push_from(person(DUENA), d2, otra.clone(), ts2, true, conoce(&[(d1, 3), (b1, 7)]));
            let (st, _) = both(&s);
            assert!(!dentro(&st, BETO));
            assert_eq!(corte(&st, BETO, b1), Some(3));
            // El segundo equipo no lo cita: para la dueña no contaba nada.
            assert_eq!(corte(&st, BETO, b2), None);
        }
    }
}

#[test]
fn volver_entre_medias_deja_atras_lo_de_antes() {
    let (d1, d2, b1) = (equipo(DUENA, 0), equipo(DUENA, 1), equipo(BETO, 0));
    let mut s = servidor();
    s.push_from(person(DUENA), d1, fuera(BETO), 50, true, conoce(&[(b1, 3)]));
    s.push_from(person(DUENA), d2, alta(BETO), 60, true, conoce(&[(d1, 4), (b1, 3)]));
    let (st, _) = both(&s);
    assert!(dentro(&st, BETO));
    // Le vuelven a sacar desde los dos equipos: el límite de la primera no
    // reaparece, aunque estas tapen el alta.
    s.push_from(person(DUENA), d1, fuera(BETO), 70, true, conoce(&[(d2, 1), (b1, 20)]));
    s.push_from(person(DUENA), d2, veto(BETO, true), 80, true, conoce(&[(d1, 4), (b1, 30)]));
    let (st, _) = both(&s);
    assert!(!dentro(&st, BETO));
    assert_eq!(corte(&st, BETO, b1), Some(20));
}

#[test]
fn un_veto_levantado_no_borra_lo_que_escribio_al_volver() {
    let (d1, d2, c1, b1) = (equipo(DUENA, 0), equipo(DUENA, 1), equipo(CARLA, 0), equipo(BETO, 0));
    let mut s = servidor();
    s.push_from(person(DUENA), d1, veto(BETO, true), 50, true, conoce(&[(b1, 3)]));
    // Carla le invita sin saber del veto; la dueña lo levanta.
    s.push_from(person(CARLA), c1, alta(BETO), 55, true, conoce(&[(d1, 3), (b1, 3)]));
    s.push_from(person(DUENA), d1, veto(BETO, false), 60, true, conoce(&[(b1, 3)]));
    let (st, _) = both(&s);
    assert!(dentro(&st, BETO), "vuelve con el alta que el veto no conocía");
    s.push_from(person(DUENA), d2, fuera(BETO), 70, true, conoce(&[(d1, 5), (c1, 1), (b1, 40)]));
    let (st, _) = both(&s);
    assert!(!dentro(&st, BETO));
    assert_eq!(corte(&st, BETO, b1), Some(40));
}

#[test]
fn levantar_un_veto_sin_que_vuelva_no_cambia_nada() {
    let (d1, d2, b1) = (equipo(DUENA, 0), equipo(DUENA, 1), equipo(BETO, 0));
    let mut s = servidor();
    s.push_from(person(DUENA), d1, veto(BETO, true), 50, true, conoce(&[(b1, 3)]));
    s.push_from(person(DUENA), d2, fuera(BETO), 55, true, conoce(&[(d1, 3), (b1, 9)]));
    s.push_from(person(DUENA), d2, veto(BETO, false), 60, true, conoce(&[(d1, 4), (b1, 9)]));
    let (st, _) = both(&s);
    assert!(!dentro(&st, BETO));
    assert_eq!(corte(&st, BETO, b1), Some(3));
}

#[test]
fn una_salida_que_conocia_el_veto_limita_su_equipo() {
    let (d1, b1, b2) = (equipo(DUENA, 0), equipo(BETO, 0), equipo(BETO, 1));
    for sabe in [true, false] {
        let mut s = servidor();
        for _ in 0..4 {
            s.push_from(person(BETO), b1, Payload::ServerDescribe { text: "x".into() }, 20, true, conoce(&[(d1, 3)]));
        }
        // Sale con el número 5 del primero, y sigue firmando.
        s.push_from(person(BETO), b1, Payload::MemberLeave, 30, true, conoce(&[(d1, 3), (b2, 2)]));
        let upto = if sabe { 8 } else { 3 };
        s.push_from(person(DUENA), d1, veto(BETO, true), 50, true, conoce(&[(b1, upto), (b2, 6)]));
        let (st, _) = both(&s);
        assert!(!dentro(&st, BETO));
        assert_eq!(corte(&st, BETO, b1), Some(if sabe { 4 } else { 3 }));
        assert_eq!(corte(&st, BETO, b2), Some(6), "solo limita el equipo con que salió");
    }
}

#[test]
fn las_que_no_llevan_lista_entran_con_su_sello() {
    let (d1, d2, b1) = (equipo(DUENA, 0), equipo(DUENA, 1), equipo(BETO, 0));
    let mut s = servidor();
    let vieja = s.push_from(person(DUENA), d1, fuera(BETO), 50, false, None);
    let sello = |order| Payload::MemberSeal { member: person(BETO), order };
    let (st, _) = both(&s);
    assert_eq!(st.keeps[&person(BETO)].ts, 50, "sola, por la hora");
    // Otra que sí la lleva manda mientras la vieja no se fije, y se pide.
    s.push_from(person(DUENA), d2, veto(BETO, true), 60, true, conoce(&[(b1, 9)]));
    let (st, _) = both(&s);
    assert_eq!(corte(&st, BETO, b1), Some(9));
    assert!(!st.keeps.contains_key(&person(BETO)));
    assert_eq!(st.stale.get(&person(BETO)), Some(&sello(vieja)));
    // Con el sello entra su lista, y no falta nada más por fijar.
    s.push_from(person(DUENA), d2, sello(vieja), 70, true, conoce(&[(d1, 4), (b1, 4)]));
    let (st, _) = both(&s);
    assert_eq!(corte(&st, BETO, b1), Some(4));
    assert!(st.stale.is_empty());
}

#[test]
fn dos_que_se_dan_de_alta_la_una_a_la_otra_no_se_sostienen() {
    let (d1, b1, c1) = (equipo(DUENA, 0), equipo(BETO, 0), equipo(CARLA, 0));
    let mut s = Script::new();
    s.push(person(DUENA), alta(BETO), 10, true, None);
    // Beto da de alta a Carla y Carla a Beto, sin conocer la expulsión.
    s.push_from(person(BETO), b1, alta(CARLA), 20, true, conoce(&[(d1, 2)]));
    s.push_from(person(CARLA), c1, alta(BETO), 30, true, conoce(&[(d1, 2), (b1, 1)]));

    s.push_from(person(DUENA), d1, fuera(BETO), 40, true, conoce(&[]));
    let (st, _) = both(&s);
    assert!(!dentro(&st, BETO) && !dentro(&st, CARLA));
    // Aunque Carla lo vuelva a hacer conociendo la expulsión.
    s.push_from(person(CARLA), c1, alta(BETO), 50, true, conoce(&[(d1, 3), (b1, 1)]));
    let (st, _) = both(&s);
    assert!(!dentro(&st, BETO) && !dentro(&st, CARLA));
    // Si la dueña da de alta a Carla, ese alta ya cuenta, y Beto vuelve.
    s.push_from(person(DUENA), d1, alta(CARLA), 60, true, conoce(&[]));
    let (st, _) = both(&s);
    assert!(dentro(&st, BETO) && dentro(&st, CARLA));
}

/// El límite de Beto sube tantas veces como gente da de alta: cada alta suya
/// que pasa a contar mete a alguien que le vuelve a invitar, y eso deja atrás
/// la expulsión siguiente. Hacen falta más vueltas que personas.
#[test]
fn un_limite_que_sube_muchas_veces_se_asienta() {
    const N: u32 = 60;
    let (d1, b1) = (equipo(DUENA, 0), equipo(BETO, 0));
    let mut s = Script::new();
    s.push(person(DUENA), alta(BETO), 10, true, None);
    for k in 1..=u64::from(N) + 1 {
        // La expulsión k conoce lo de Beto hasta el k.
        s.push_from(person(DUENA), d1, fuera(BETO), 20 + k, true, conoce(&[(b1, k)]));
    }
    for k in 1..=N {
        let nueva = 100 + k;
        s.push_from(person(BETO), b1, alta(nueva), 200, true, conoce(&[(d1, 2)]));
        s.push(person(nueva), alta(BETO), 300, true, conoce(&[(d1, 2 + u64::from(k))]));
    }
    let (st, _) = both(&s);
    assert!(!dentro(&st, BETO), "la última no la conoce nadie");
    assert_eq!(corte(&st, BETO, b1), Some(u64::from(N) + 1));
    let expected: BTreeSet<Id32> = [0].into_iter().chain((1..=N).map(|k| 100 + k)).map(person).collect();
    assert_eq!(st.members, expected);
}

/// Servidores al azar donde cada equipo solo conoce lo que ha recibido, y con
/// ello todo lo que conocía quien se lo dio. Dos equipos de la dueña.
fn al_azar(d: &mut Dice) -> (Script, Vec<(u32, AuthorId, Conoce)>) {
    let mut s = Script::new();
    let gente = 2 + d.below(4) as u32;
    let mut who: Vec<(u32, AuthorId, Conoce)> = vec![
        (DUENA, equipo(DUENA, 0), Conoce::from([(equipo(DUENA, 0), 1)])),
        (DUENA, equipo(DUENA, 1), Conoce::new()),
    ];
    who.extend((1..=gente).map(|k| (k, equipo(k, 0), Conoce::new())));
    for t in 0..5 + d.below(45) {
        let i = d.below(who.len() as u64) as usize;
        if d.below(2) == 0 {
            let from = who[d.below(who.len() as u64) as usize].2.clone();
            for (a, n) in from {
                let e = who[i].2.entry(a).or_insert(0);
                *e = (*e).max(n);
            }
            continue;
        }
        let other = 1 + d.below(u64::from(gente)) as u32;
        let payload = match (who[i].0, d.below(6)) {
            (DUENA, 0 | 1) => fuera(other),
            (DUENA, 2) => veto(other, true),
            (DUENA, 3) => veto(other, false),
            (k, 4) if k != DUENA => Payload::MemberLeave,
            _ => alta(other),
        };
        firma(&mut s, &mut who[i], payload, 10 + t);
    }
    (s, who)
}

fn firma(s: &mut Script, who: &mut (u32, AuthorId, Conoce), payload: Payload, ts: u64) {
    s.push_from(person(who.0), who.1, payload, ts, true, Some(who.2.clone()));
    *who.2.entry(who.1).or_insert(0) += 1;
}

/// Una orden en una línea: quién, su número, qué y qué conocía.
fn lee(o: &Order, mal: bool) -> String {
    let quien = |p: &Id32| p[3];
    let equipo = |a: &AuthorId| if a.0[31] == 7 { format!("{}", a.0[3]) } else { "0'".into() };
    let que = match &o.payload {
        Payload::MemberAdd { member } => format!("alta de {}", quien(member)),
        Payload::MemberRemove { member } => format!("expulsa a {}", quien(member)),
        Payload::MemberBan { member, on } => format!("veto {on} a {}", quien(member)),
        Payload::MemberLeave => "sale".into(),
        _ => "otra".into(),
    };
    let mut sabe: Vec<String> = o.knows.iter().map(|(a, n)| format!("{}:{n}", equipo(a))).collect();
    sabe.sort();
    format!("{} #{} t{} {que} [{}]{}", equipo(&o.author), o.seq, o.ts, sabe.join(" "), if mal { " <--" } else { "" })
}

#[test]
fn una_orden_mas_al_azar() {
    let mut d = Dice(0x51ed_270b_9f3a_44c7);
    // El caso más corto, para poder leerlo.
    let mut peor: Option<Vec<String>> = None;
    for ronda in 0..3_000 {
        let (mut s, mut who) = al_azar(&mut d);
        let (antes, _) = both(&s);
        let gente = who.len() as u64 - 2;
        let k = 1 + d.below(gente) as u32;
        let payload = if d.below(2) == 0 { fuera(k) } else { veto(k, true) };
        firma(&mut s, &mut who[d.below(2) as usize], payload.clone(), 1_000);
        let (luego, _) = both(&s);
        let mal = |o: &Order| {
            !antes.counts(&o.person, &o.author, o.seq) && luego.counts(&o.person, &o.author, o.seq)
        };
        let todas = s.copy();
        if todas.iter().any(mal) && peor.as_ref().is_none_or(|p| todas.len() < p.len()) {
            peor = Some(todas.iter().map(|o| lee(o, mal(o))).collect());
        }
        assert!(ronda < 2_999 || peor.is_none(), "caso:\n{}", peor.unwrap().join("\n"));
    }
}

/// La dueña le veta sin lista (versión de antes) y otra vez con ella, lo
/// levanta, vuelve con un alta que no conocía esos vetos, escribe y sale otra
/// vez: el veto antiguo ya no limita lo que escribió al volver.
#[test]
fn quien_vuelve_tras_un_veto_antiguo_y_sale_otra_vez_conserva_lo_suyo() {
    let (d1, d2, c1, b1) = (equipo(DUENA, 0), equipo(DUENA, 1), equipo(CARLA, 0), equipo(BETO, 0));
    for con_lista in [true, false] {
        for salida in [fuera(BETO), veto(BETO, true)] {
            let mut s = servidor();
            s.push_from(person(DUENA), d1, veto(BETO, true), 40, false, None);
            s.push_from(person(DUENA), d1, veto(BETO, true), 50, true, conoce(&[(b1, 3)]));
            s.push_from(person(DUENA), d1, veto(BETO, false), 60, true, conoce(&[(b1, 3)]));
            s.push_from(person(CARLA), c1, alta(BETO), 70, true, conoce(&[(d1, 3), (b1, 3)]));
            let (st, _) = both(&s);
            assert!(dentro(&st, BETO), "vuelve");
            s.push_from(person(DUENA), d2, salida.clone(), 90, con_lista, conoce(&[(d1, 6), (c1, 1), (b1, 40)]));
            let (st, _) = both(&s);
            assert!(!dentro(&st, BETO));
            if con_lista {
                assert_eq!(corte(&st, BETO, b1), Some(40));
                assert!(st.stale.is_empty(), "el veto antiguo ya no hay que fijarlo");
            } else {
                assert_eq!(st.keeps[&person(BETO)].ts, 90, "por la hora de esta salida, no la del veto antiguo");
            }
        }
    }
}

/// Vetado desde los dos equipos, levantado en cada uno por su lado: manda el
/// último que le sacó de verdad, no el que tenga la hora mayor.
#[test]
fn entre_dos_vetos_levantados_no_decide_la_hora() {
    let (d1, d2, b1) = (equipo(DUENA, 0), equipo(DUENA, 1), equipo(BETO, 0));
    let mut s = servidor();
    s.push_from(person(DUENA), d1, veto(BETO, true), 40, true, conoce(&[(b1, 9)]));
    // El segundo equipo aún no tenía el alta de Beto: con ella habría vuelto.
    s.push_from(person(DUENA), d2, veto(BETO, true), 50, true, conoce(&[(d1, 1), (b1, 2)]));
    s.push_from(person(DUENA), d2, veto(BETO, false), 60, true, conoce(&[(d1, 1), (b1, 2)]));
    let (antes, _) = both(&s);
    assert_eq!(corte(&antes, BETO, b1), Some(9));
    s.push_from(person(DUENA), d1, veto(BETO, false), 70, true, conoce(&[(d2, 2), (b1, 9)]));
    let (st, _) = both(&s);
    assert!(!dentro(&st, BETO));
    assert_eq!(corte(&st, BETO, b1), Some(9), "levantarlo no cambia nada");
}

/// Punto 8 de `seat`.
#[test]
fn corte_vacio() {
    let (d1, b1) = (equipo(DUENA, 0), equipo(BETO, 0));
    let nueva = 7;
    for salida in [None, Some(fuera(nueva)), Some(veto(nueva, true)), Some(Payload::MemberLeave)] {
        for con_lista in [true, false] {
            let mut s = servidor();
            s.push_from(person(DUENA), d1, fuera(BETO), 20, true, conoce(&[]));
            s.push_from(person(BETO), b1, alta(nueva), 30, true, conoce(&[(d1, 3)]));
            s.push(person(nueva), alta(8), 40, true, conoce(&[(d1, 3), (b1, 1)]));
            if let Some(salida) = &salida {
                let quien = if *salida == Payload::MemberLeave { nueva } else { DUENA };
                s.push(person(quien), salida.clone(), 50, con_lista, None);
            }
            let (st, _) = both(&s);
            assert!(!dentro(&st, nueva) && !dentro(&st, 8), "tras {salida:?}");
            assert!(!st.counts(&person(nueva), &equipo(nueva, 0), 1), "tras {salida:?}");
        }
    }
}

/// Con un alta que cuenta se conserva lo escrito, también si es de la versión
/// de antes o si luego sale quien la firmó.
#[test]
fn corte_con_alta() {
    let nueva = 7;
    for con_lista in [true, false] {
        for salida in [fuera(nueva), veto(nueva, true), Payload::MemberLeave] {
            for sale_beto in [None, Some(true), Some(false)] {
                let mut s = servidor();
                s.push(person(BETO), alta(nueva), 30, con_lista, None);
                s.push(person(nueva), alta(8), 40, true, None);
                if let Some(lista) = sale_beto {
                    s.push(person(DUENA), fuera(BETO), 45, lista, None);
                }
                let quien = if salida == Payload::MemberLeave { nueva } else { DUENA };
                s.push(person(quien), salida.clone(), 50, true, None);
                let (st, _) = both(&s);
                let caso = format!("lista {con_lista}, {salida:?}, Beto {sale_beto:?}");
                assert!(!dentro(&st, nueva), "{caso}");
                assert!(st.counts(&person(nueva), &equipo(nueva, 0), 1), "{caso}");
                assert!(dentro(&st, 8), "{caso}");
            }
        }
    }
}

/// Lo mismo con altas en cadena: cuentan todas o ninguna.
#[test]
fn cortes_en_cadena() {
    let (d1, b1) = (equipo(DUENA, 0), equipo(BETO, 0));
    for cuenta in [true, false] {
        for salen in [true, false] {
            let mut s = servidor();
            let sabe = if cuenta { conoce(&[(b1, 1)]) } else { conoce(&[]) };
            s.push_from(person(BETO), b1, alta(10), 20, true, conoce(&[(d1, 3)]));
            for k in 10..20 {
                s.push(person(k), alta(k + 1), 20 + u64::from(k), true, conoce(&[(d1, 3)]));
            }
            s.push_from(person(DUENA), d1, fuera(BETO), 60, true, sabe);
            for k in 10..20 {
                if salen {
                    s.push(person(k), Payload::MemberLeave, 70, true, None);
                } else {
                    s.push(person(DUENA), fuera(k), 70, true, None);
                }
            }
            let (st, _) = both(&s);
            for k in 10..20 {
                assert!(!dentro(&st, k));
                assert_eq!(st.counts(&person(k), &equipo(k, 0), 1), cuenta, "{k}, salen {salen}");
            }
            assert_eq!(dentro(&st, 20), cuenta, "salen {salen}");
        }
    }
}
