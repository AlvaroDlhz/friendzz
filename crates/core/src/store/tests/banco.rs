//! Banco del paso 1, a partir del de la revisión: cuánto cuesta cada cosa con
//! 50.000 eventos. Se ejecuta a mano y no se entrega.
use super::*;
use std::time::Instant;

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
}

struct Banco {
    store: Store,
    log: Id32,
    gente: Vec<Id32>,
    seqs: Vec<u64>,
    claves: Vec<Key>,
    ts: u64,
    now: u64,
}

const ME: Id32 = [9u8; 32];

impl Banco {
    fn pon(&mut self, i: usize, p: Payload, known: Option<&Known>) -> (Id32, Duration) {
        self.seqs[i] += 1;
        self.ts += 1000;
        let author = AuthorId(self.gente[i]);
        let orden = is_order(&p);
        let payload = if p.is_content() {
            seal_payload(&self.claves[i], &self.log, &author, self.seqs[i], &p)
        } else {
            p
        };
        let body = EventBody { log: self.log, author, seq: self.seqs[i], ts: self.ts, payload };
        let mut bytes = postcard::to_stdvec(&body).unwrap();
        if orden {
            bytes.extend(postcard::to_stdvec(known.unwrap_or(&Known::default())).unwrap());
        }
        let raw = SignedEvent { sig: vec![1; 64], pq_sig: vec![2; 3309], body: bytes };
        let ev = Event::stored(*blake3::hash(&raw.body).as_bytes(), body, raw);
        let t = Instant::now();
        match self.store.ingest(&ev, &ME, self.now).unwrap() {
            Ingest::Applied(_) => {}
            other => panic!("no entra: {other:?}"),
        }
        (ev.id, t.elapsed())
    }

    fn nuevo(path: &Path, n: u32) -> (Banco, Duration) {
        let key = [7u8; 32];
        let store = Store::open(path, Some(&key)).unwrap();
        let gente: Vec<Id32> = (0..21u8).map(|i| crypto::derive("banco", &[i])).collect();
        let owner = gente[0];
        let log = server_log_id(&owner, &[8; 16]);
        let claves: Vec<Key> = gente.iter().map(|g| crypto::derive("clave", g)).collect();
        let mut b = Banco { store, log, gente: gente.clone(), seqs: vec![0; 21], claves, ts: 1_000_000, now: 2_000_000_000 };
        b.store.add_pending_join(&log, &[0; 16], &owner, true, &[]).unwrap();
        for k in b.claves.clone() {
            b.store.add_epoch(&log, &k, 1).unwrap();
        }
        let mut az = Azar(42);
        let mut ids: Vec<(usize, Id32)> = Vec::new();
        let mut canales = vec![[1u8; 16]];
        let t = Instant::now();
        b.pon(0, Payload::ServerCreate { name: "S".into(), nonce: [8; 16] }, None);
        for i in 1..21 {
            b.pon(0, Payload::MemberAdd { member: gente[i] }, None);
        }
        b.pon(0, Payload::ChannelCreate { channel: [1; 16], name: "uno".into() }, None);
        for i in 1..4 {
            b.pon(0, Payload::MemberRole { member: gente[i], admin: true, seq: 0 }, None);
        }
        let texto = "Un mensaje de los de siempre, con unas cuantas palabras y poco más que contar.";
        for k in 0..n {
            let i = az.below(gente.len());
            let ch = canales[az.below(canales.len())];
            let blanco = if ids.is_empty() {
                (i, [0; 32])
            } else {
                let d = ids.len().min(200);
                ids[ids.len() - 1 - az.below(d)]
            };
            match az.below(1000) {
                0..700 => {
                    let id = b.pon(i, Payload::Message { channel: ch, text: format!("{texto} {k}") }, None).0;
                    ids.push((i, id));
                }
                700..800 => {
                    let p = Payload::Reply { channel: ch, text: format!("{texto} {k}"), reply_to: blanco.1 };
                    let id = b.pon(i, p, None).0;
                    ids.push((i, id));
                }
                800..900 => {
                    b.pon(i, Payload::React { target: blanco.1, emoji: "👍".into(), on: true }, None);
                }
                900..960 => {
                    b.pon(blanco.0, Payload::Edit { target: blanco.1, text: format!("{texto} editado {k}") }, None);
                }
                960..990 => {
                    b.pon(blanco.0, Payload::Delete { target: blanco.1 }, None);
                }
                _ => {
                    if canales.len() < 20 {
                        let c: ChannelId = crypto::derive("canal", &k.to_le_bytes())[..16].try_into().unwrap();
                        b.pon(az.below(4), Payload::ChannelCreate { channel: c, name: "otro".into() }, None);
                        canales.push(c);
                    } else {
                        b.pon(az.below(4), Payload::ChannelRename { channel: ch, name: format!("c{k}") }, None);
                    }
                }
            }
        }
        let took = t.elapsed();
        (b, took)
    }

    fn filas(&self, sql: &str) -> i64 {
        self.store.db.query_row(sql, [], |r| r.get(0)).unwrap()
    }

    fn foto(&self) -> String {
        let mut h = String::new();
        for s in [
            "SELECT COUNT(*) FROM messages",
            "SELECT COALESCE(SUM(length(text)),0) FROM messages",
            "SELECT COUNT(*) FROM reactions",
            "SELECT COUNT(*) FROM channels WHERE deleted=0",
            "SELECT COUNT(*) FROM members",
        ] {
            h += &format!("{} ", self.filas(s));
        }
        h
    }

    /// Lo que conoce el dueño de una persona, hasta el número `upto`.
    fn hasta(&self, i: usize, upto: u64) -> Known {
        let author = AuthorId(self.gente[i]);
        let chain = chain_at(&self.store.db, &self.log, &author, upto).unwrap().unwrap();
        Known { authors: vec![(author, upto, chain)] }
    }
}

use std::time::Duration;

fn say(k: u32) -> Payload {
    Payload::Message { channel: [1; 16], text: format!("en tanda {k}") }
}

#[test]
#[ignore = "banco: se ejecuta a mano"]
fn banco_50k() {
    let n: u32 = std::env::var("EVENTOS").ok().and_then(|v| v.parse().ok()).unwrap_or(50_000);
    let dir = tempfile::TempDir::new().unwrap();
    let path = dir.path().join("b.db");
    let (mut b, took) = Banco::nuevo(&path, n);
    let bytes = b.filas("SELECT page_count * page_size FROM pragma_page_count(), pragma_page_size()");
    println!("n={n} recibir todo: {took:?}; base {} MB; {}", bytes / 1_000_000, b.foto());
    let antes = b.foto();

    // Al actualizar: llenar `targets`, `orders` y las huellas de una base
    // anterior. Se simula vaciando lo nuevo.
    b.store
        .db
        .execute_batch(
            "DELETE FROM targets; DELETE FROM orders; DELETE FROM known; DELETE FROM arrivals;
             DELETE FROM meta WHERE key IN ('targets_filled', 'orders_filled') OR key LIKE 'orders:%'
                 OR key LIKE 'orders_filled:%';",
        )
        .unwrap();
    drop(b.store);
    let key = [7u8; 32];
    let t = Instant::now();
    b.store = Store::open(&path, Some(&key)).unwrap();
    let huellas = t.elapsed();
    let t = Instant::now();
    content::fill_targets(&b.store.db, b.now).unwrap();
    let destinos = t.elapsed();
    let t = Instant::now();
    fill_orders(&b.store.db, &ME).unwrap();
    let ordenes = t.elapsed();
    let t = Instant::now();
    content::redo_old(&b.store.db).unwrap();
    let rehacer = t.elapsed();
    println!(
        "  actualizar: huellas {huellas:?}, destinos {destinos:?}, órdenes {ordenes:?}, rehacer {rehacer:?}; igual={}",
        antes == b.foto()
    );

    // Una expulsión que llega tarde y conoce la mitad de lo de esa persona.
    let quien = 10;
    let mitad = b.seqs[quien] / 2;
    let known = b.hasta(quien, mitad);
    let (_, t) = b.pon(0, Payload::MemberRemove { member: b.gente[quien] }, Some(&known));
    println!("  expulsar con corte a la mitad ({} de {}): {t:?}; {}", mitad, b.seqs[quien], b.foto());
    // Vuelve: cuenta todo otra vez.
    let (_, t) = b.pon(0, Payload::MemberAdd { member: b.gente[quien] }, None);
    println!("  readmitir: {t:?}; igual={}", antes == b.foto());

    // Un cese que llega tarde: sin canales del cesado, apenas cambia nada.
    let (_, t) = b.pon(0, Payload::MemberRole { member: b.gente[2], admin: false, seq: 0 }, None);
    println!("  cesar: {t:?}");

    // Una orden cualquiera.
    let (_, t) = b.pon(0, Payload::ServerRename { name: "otro".into() }, None);
    println!("  renombrar: {t:?}");

    // Una tanda: 500 mensajes y 5 órdenes, como al ponerse al día.
    b.store.begin_batch();
    let t = Instant::now();
    for k in 0..500u32 {
        let i = 1 + (k as usize % 20);
        if k % 100 == 0 {
            b.pon(0, Payload::ChannelRename { channel: [1; 16], name: format!("t{k}") }, None);
        } else {
            b.pon(i, say(k), None);
        }
    }
    let done = b.store.end_batch(&ME);
    println!("  tanda de 500 (5 órdenes): {:?}; {} servidor", t.elapsed(), done.len());

    // Rehacer todo el contenido desde sus eventos.
    let keys: BTreeSet<content::Key> = {
        let mut q = b.store.db.prepare("SELECT DISTINCT target FROM targets").unwrap();
        q.query_map([], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect()
    };
    let antes = b.foto();
    let t = Instant::now();
    let tx = b.store.db.transaction().unwrap();
    content::rederive(&tx, &b.log, keys, None).unwrap();
    tx.commit().unwrap();
    println!("  rehacer todo el contenido: {:?}; igual={}", t.elapsed(), antes == b.foto());
}
