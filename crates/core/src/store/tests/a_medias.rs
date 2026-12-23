//! Lo que se queda a medias si la página se cierra mientras recibe: al volver
//! a abrir se termina, sin esperar a que llegue nada más.

use super::*;

/// Ana es la dueña; Beto, miembro; Carla, todavía no.
fn dos() -> ([Peer; 3], Id32) {
    let mut peers = [peer(), peer(), peer()];
    let others = [peers[1].id];
    let log = srv(&mut peers, &others);
    (peers, log)
}

fn act(p: &mut Peer, log: Id32, payload: Payload, ts: u64) -> Event {
    p.store.mark_caught_up(&log).unwrap();
    p.store.append(&p.sk, &p.pq, log, payload, ts).unwrap().0
}

fn llega(p: &mut Peer, ev: &Event, now: u64) {
    let ev = Event::verify(ev.raw.clone()).unwrap();
    let me = p.id;
    assert!(matches!(p.store.ingest(&ev, &me, now).unwrap(), Ingest::Applied(_)));
}

/// Se cierra tal como está y se vuelve a abrir, como hace el nodo.
fn reabre(p: &mut Peer, now: u64) {
    p.store = Store::open(&p.dir.path().join("t.db"), None).unwrap();
    let me = p.id;
    p.store.retry_unknown(&me, now).unwrap();
}

fn lee(p: &Peer, log: &Id32, channel: &ChannelId) -> Vec<String> {
    p.store.messages(log, channel, &p.id, None, 100).unwrap().into_iter().map(|m| m.text).collect()
}

/// Las claves de `from`, a `to`.
fn claves(from: &Peer, to: &mut Peer, log: &Id32) {
    let keys: Vec<Key> = {
        let mut q = from.store.db.prepare("SELECT key FROM epochs WHERE log = ?1").unwrap();
        q.query_map(params![log], |r| r.get(0)).unwrap().map(|k| k.unwrap()).collect()
    };
    for k in &keys {
        to.store.add_epoch(log, k, 40).unwrap();
    }
}

/// Se cierra con la orden guardada y sin recalcular.
#[test]
fn una_tanda_cortada_se_recalcula_al_abrir() {
    let (mut peers, log) = dos();
    let carla = peers[2].id;
    let alta = act(&mut peers[0], log, Payload::MemberAdd { member: carla }, 30);
    let beto = &mut peers[1];
    beto.store.begin_batch();
    llega(beto, &alta, 31);
    assert!(!beto.store.is_member(&log, &carla).unwrap(), "aún no");
    reabre(beto, 32);
    assert!(beto.store.is_member(&log, &carla).unwrap(), "al abrir, sí");
    // Una vez hecho no queda apuntado.
    let left: i64 = beto
        .store
        .db
        .query_row("SELECT COUNT(*) FROM meta WHERE key LIKE 'recalc:%'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(left, 0);
}

/// Lo que esperaba un canal sale en la misma transacción que lo recalcula: no
/// hay corte posible entre las dos cosas. Si se cierra antes, sale al abrir.
#[test]
fn lo_que_esperaba_un_canal_sale_al_abrir() {
    let mut peers = [peer(), peer(), peer()];
    let others = [peers[1].id, peers[2].id];
    let log = srv(&mut peers, &others);
    let canal = [7; 16];
    let crea = act(&mut peers[0], log, Payload::ChannelCreate { channel: canal, name: "c".into() }, 30);
    llega(&mut peers[1], &crea, 31);
    let dice = act(&mut peers[1], log, Payload::Message { channel: canal, text: "hola".into() }, 32);
    // A Carla le llega lo de Beto antes que el canal.
    let (resto, carla) = peers.split_at_mut(2);
    let carla = &mut carla[0];
    claves(&resto[1], carla, &log);
    llega(carla, &dice, 35);
    carla.store.begin_batch();
    llega(carla, &crea, 36);
    assert!(!carla.store.has_channel(&log, &canal).unwrap(), "aún no");
    reabre(carla, 41);
    assert!(carla.store.has_channel(&log, &canal).unwrap());
    assert_eq!(lee(carla, &log, &canal), ["hola"]);
}

/// Se cierra con la clave guardada y sin leer lo que la esperaba.
#[test]
fn lo_que_esperaba_una_clave_sale_al_abrir() {
    let (mut peers, log) = dos();
    let dice = act(&mut peers[0], log, Payload::Message { channel: [1; 16], text: "hola".into() }, 30);
    let (ana, resto) = peers.split_at_mut(1);
    let beto = &mut resto[0];
    llega(beto, &dice, 31);
    claves(&ana[0], beto, &log);
    assert!(lee(beto, &log, &[1; 16]).is_empty(), "aún no");
    reabre(beto, 41);
    assert_eq!(lee(beto, &log, &[1; 16]), ["hola"]);
}

/// Un perfil de la versión publicada se abre con esta y, en la primera puesta
/// al día, se cierra a media tanda; también si antes se cerró preparándolo.
#[test]
fn el_estreno_cortado_se_acaba_al_abrir() {
    for preparado in [true, false] {
        let (mut peers, log) = dos();
        let carla = peers[2].id;
        let alta = act(&mut peers[0], log, Payload::MemberAdd { member: carla }, 30);
        let beto = &mut peers[1];
        // Como lo deja la versión publicada: sin órdenes ni sus marcas.
        beto.store
            .db
            .execute_batch(
                "DELETE FROM targets; DELETE FROM orders; DELETE FROM known;
                 DELETE FROM meta WHERE key IN ('targets_filled', 'orders_filled', 'targets_cursor')
                     OR key LIKE 'orders:%' OR key LIKE 'orders_filled:%' OR key LIKE 'content_redo:%';",
            )
            .unwrap();
        if preparado {
            reabre(beto, 31);
        }
        beto.store.begin_batch();
        llega(beto, &alta, 32);
        reabre(beto, 33);
        assert!(beto.store.is_member(&log, &carla).unwrap(), "preparado: {preparado}");
        assert!(beto.store.is_member(&log, &beto.id).unwrap(), "sigue dentro");
    }
}

/// A Eva le llega el alta de Carla después que todo lo demás: al final tiene
/// lo mismo que los demás.
#[test]
fn un_alta_que_llega_tarde() {
    let mut peers = [peer(), peer(), peer(), peer()];
    let others = [peers[1].id, peers[3].id];
    let log = srv(&mut peers, &others);
    let [ana, beto, carla, eva] = &mut peers;
    let alta = act(beto, log, Payload::MemberAdd { member: carla.id }, 30);
    llega(ana, &alta, 31);
    llega(carla, &alta, 31);
    claves(ana, carla, &log);
    let dice = act(carla, log, Payload::Message { channel: [1; 16], text: "hola".into() }, 32);
    llega(ana, &dice, 33);
    claves(carla, ana, &log);
    let sale = act(ana, log, Payload::MemberRemove { member: carla.id }, 34);
    claves(ana, eva, &log);
    claves(carla, eva, &log);
    llega(eva, &sale, 41);
    let me = eva.id;
    let suelto = Event::verify(dice.raw.clone()).unwrap();
    let antes = eva.store.ingest(&suelto, &me, 42).unwrap();
    assert!(lee(eva, &log, &[1; 16]).is_empty(), "sin el alta aún no se ve");
    llega(eva, &alta, 43);
    if !matches!(antes, Ingest::Applied(_)) {
        // Se vuelve a pedir al ponerse al día.
        llega(eva, &dice, 44);
    }
    eva.store.apply_pending(&log, 45).unwrap();
    assert!(!eva.store.is_member(&log, &carla.id).unwrap());
    assert_eq!(lee(eva, &log, &[1; 16]), ["hola"]);
}
