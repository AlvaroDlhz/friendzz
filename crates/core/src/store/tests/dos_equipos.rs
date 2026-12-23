//! Órdenes desde los dos equipos de la dueña: cuenta lo
//! mismo en todos los equipos.

use super::cinco_equipos::{Azar, BETO, Mundo, Tema, foto};
use super::*;

/// Los dos equipos de la dueña.
const ANA: [usize; 2] = [0, 1];
const CARLA: usize = 4;

/// Beto y una persona más, con órdenes cruzadas.
/// Devuelve a quién.
fn prepara(w: &mut Mundo) -> Id32 {
    let (beto, nueva) = (w.peers[BETO].id, peer().id);
    w.act(ANA[0], Payload::MemberRemove { member: beto });
    w.act(BETO, Payload::MemberAdd { member: nueva });
    nueva
}

/// Los equipos de la dueña y el de Carla, al día entre ellos.
fn al_dia(w: &mut Mundo) {
    for _ in 0..2 {
        for from in [ANA[0], ANA[1], CARLA] {
            for to in [ANA[0], ANA[1], CARLA] {
                if from != to {
                    w.sync(from, to);
                }
            }
        }
    }
}

/// En cuáles de esos equipos está dentro esa persona.
fn dentro(w: &Mundo, who: &Id32) -> Vec<usize> {
    [ANA[0], ANA[1], CARLA].into_iter().filter(|i| w.peers[*i].store.is_member(&w.log, who).unwrap()).collect()
}

#[test]
fn ordenes_desde_dos_equipos() {
    let mut mal = Vec::new();
    for caso in ["uno", "dos", "tres", "cuatro"] {
        let mut w = Mundo::new(&mut Azar(1), false);
        let beto = w.peers[BETO].id;
        let nueva = prepara(&mut w);
        let veto = Payload::MemberBan { member: beto, on: true };
        match caso {
            "uno" => w.sync(BETO, ANA[1]),
            "dos" => {
                w.sync(BETO, ANA[0]);
                w.act(ANA[0], veto);
            }
            "tres" => {
                w.sync(BETO, ANA[1]);
                w.act(ANA[1], veto);
            }
            _ => {
                w.sync(BETO, ANA[1]);
                w.act(ANA[1], Payload::ChannelCreate { channel: [3; 16], name: "tres".into() });
                w.sync(ANA[0], ANA[1]);
                w.act(ANA[1], veto);
            }
        }
        al_dia(&mut w);
        assert!(dentro(&w, &beto).is_empty(), "{caso}: Beto está fuera");
        let con = dentro(&w, &nueva);
        if !con.is_empty() {
            mal.push(format!("{caso}: dentro en {con:?}"));
        }
    }
    assert!(mal.is_empty(), "{mal:#?}");
}

/// Si `i` tiene ese mensaje a la vista.
fn se_ve(w: &Mundo, i: usize, id: &Id32) -> bool {
    let mut q = w.peers[i].store.db.prepare("SELECT 1 FROM messages WHERE id = ?1").unwrap();
    q.exists(params![id]).unwrap()
}

/// Sale, vuelve, escribe y le vuelven a sacar desde los dos equipos a la vez:
/// lo que escribió al volver se conserva.
#[test]
fn quien_vuelve_conserva_lo_que_escribio_al_volver() {
    let mut w = Mundo::new(&mut Azar(2), false);
    let beto = w.peers[BETO].id;
    let todos = [ANA[0], ANA[1], BETO, CARLA];
    let al_dia = |w: &mut Mundo| {
        for _ in 0..2 {
            for from in todos {
                for to in todos {
                    if from != to {
                        w.sync(from, to);
                    }
                }
            }
        }
    };
    let dice = |w: &mut Mundo, text: &str| {
        w.act(BETO, Payload::Message { channel: [1; 16], text: text.into() }).expect("está dentro")
    };
    let antes = dice(&mut w, "antes");
    al_dia(&mut w);
    w.act(ANA[0], Payload::MemberRemove { member: beto });
    al_dia(&mut w);
    w.act(ANA[1], Payload::MemberAdd { member: beto }).expect("vuelve");
    al_dia(&mut w);
    let vuelta = dice(&mut w, "de vuelta");
    al_dia(&mut w);
    w.act(ANA[0], Payload::MemberRemove { member: beto });
    w.act(ANA[1], Payload::MemberBan { member: beto, on: true });
    al_dia(&mut w);
    for i in [ANA[0], ANA[1], CARLA] {
        assert!(!w.peers[i].store.is_member(&w.log, &beto).unwrap(), "fuera en {i}");
        assert!(se_ve(&w, i, &antes) && se_ve(&w, i, &vuelta), "falta algo en {i}");
    }
}

fn apuntados(s: &Store) -> i64 {
    s.db.query_row("SELECT COUNT(*) FROM meta WHERE key LIKE 'recalc:%'", [], |r| r.get(0)).unwrap()
}

/// Como si viniera de antes de este cambio: sin la marca, sin la huella, y
/// con alguien dentro que ya no cuenta.
fn como_antes(s: &Store, log: &Id32, de_mas: &Id32) {
    s.db.execute("DELETE FROM meta WHERE key = 'standing_rule' OR key LIKE 'orders:%'", []).unwrap();
    s.db.execute("INSERT INTO members(log, member) VALUES(?1, ?2)", params![log, de_mas]).unwrap();
}

fn reabre(w: &mut Mundo, i: usize) {
    let p = &mut w.peers[i];
    p.store = Store::open(&p.dir.path().join("t.db"), None).unwrap();
}

/// Al actualizarse se recalcula una vez, aunque se cierre a la mitad.
#[test]
fn al_actualizarse_se_recalcula_una_sola_vez() {
    let mut w = Mundo::new(&mut Azar(3), false);
    let nueva = prepara(&mut w);
    w.sync(BETO, ANA[0]);
    let log = w.log;
    let me = w.peers[ANA[0]].id;
    como_antes(&w.peers[ANA[0]].store, &log, &nueva);
    // Se cierra después de apuntarlo y antes de recalcular.
    w.peers[ANA[0]].store.mark_new_rule().unwrap();
    reabre(&mut w, ANA[0]);
    let s = &mut w.peers[ANA[0]].store;
    assert_eq!(apuntados(s), 1);
    assert!(s.is_member(&log, &nueva).unwrap(), "aún sin recalcular");
    s.retry_unknown(&me, 2_000_000).unwrap();
    assert!(!s.is_member(&log, &nueva).unwrap(), "ya recalculado");
    assert_eq!(apuntados(s), 0);
    // La segunda vez no apunta nada.
    s.mark_new_rule().unwrap();
    assert_eq!(apuntados(s), 0);
}

/// Donde no ha salido nadie no se toca nada.
#[test]
fn sin_expulsiones_no_cambia_nada_al_actualizarse() {
    let mut azar = Azar(4);
    let mut w = Mundo::new(&mut azar, false);
    for _ in 0..60 {
        w.step(&mut azar, Tema::Mensajes);
        w.step(&mut azar, Tema::Listas);
    }
    for i in 0..w.peers.len() {
        let me = w.peers[i].id;
        let antes = foto(&w.peers[i]);
        let s = &mut w.peers[i].store;
        s.db.execute("DELETE FROM meta WHERE key = 'standing_rule'", []).unwrap();
        s.mark_new_rule().unwrap();
        assert_eq!(apuntados(s), 0);
        s.db.execute("DELETE FROM meta WHERE key = 'standing_rule'", []).unwrap();
        reabre(&mut w, i);
        w.peers[i].store.retry_unknown(&me, 2_000_000).unwrap();
        assert_eq!(foto(&w.peers[i]), antes, "equipo {i}");
    }
}
