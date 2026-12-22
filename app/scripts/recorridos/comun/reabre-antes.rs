
/// Deja en `REABRE_DIR` dos perfiles cerrados entre guardar algo y aplicar lo
/// que lo esperaba. Lo usa `reabre.mjs`, que lo añade a la versión de antes.
#[cfg(test)]
mod reabre_tests {
    use super::*;
    use crate::event::Event;

    async fn start(dir: &tempfile::TempDir, name: &str) -> Node {
        let node = Node::start(Config {
            data_dir: dir.path().to_path_buf(),
            network: Network::Local,
            db_key: None,
            audio: Some(Arc::new(crate::voice::SilentHost)),
            games: false,
        })
        .await
        .unwrap();
        if !name.is_empty() {
            node.set_name(name).unwrap();
        }
        node
    }

    fn peer(n: &Node) -> Peer {
        Peer { device: n.inner.device, person: n.inner.me }
    }

    /// Dos nodos se ponen al día, como en tres conexiones seguidas.
    fn junta(x: &Node, y: &Node) {
        for _ in 0..3 {
            let (to_y, mut at_y) = mpsc::unbounded_channel();
            let (to_x, mut at_x) = mpsc::unbounded_channel();
            let _ = to_y.send(Msg::Version(PROTO_VERSION));
            let _ = to_x.send(Msg::Version(PROTO_VERSION));
            x.inner.greet(&peer(y), &to_y).unwrap();
            y.inner.greet(&peer(x), &to_x).unwrap();
            for _ in 0..200 {
                let mut any = false;
                while let Ok(msg) = at_y.try_recv() {
                    any = true;
                    let _ = y.inner.handle(&peer(x), msg, &to_x);
                }
                while let Ok(msg) = at_x.try_recv() {
                    any = true;
                    let _ = x.inner.handle(&peer(y), msg, &to_y);
                }
                if !any {
                    break;
                }
            }
        }
    }

    fn textos(n: &Node, server: &str, channel: &str) -> Vec<String> {
        n.messages(server, Some(channel), None, 200)
            .map_or(Vec::new(), |l| l.iter().map(|m| m.text.clone()).collect())
    }

    /// Lo de `person` que tiene `from` y a `to` le falta.
    fn falta(from: &Node, to: &Node, log: &Id32, person: &Id32) -> Vec<Event> {
        let clock = to.inner.store().clock(log).unwrap().clock;
        let all = from.inner.store().events_after(log, &clock).unwrap();
        all.into_iter().filter_map(Event::verify).filter(|e| e.person() == *person).collect()
    }

    /// Guarda sin nada más: como si la página se cerrara justo después.
    fn guarda(n: &Node, evs: &[Event]) {
        for ev in evs {
            n.inner.store().ingest(ev, &n.inner.me, now_ms()).unwrap();
        }
    }

    fn claves(from: &Node, to: &Node, log: &Id32) -> Vec<Key> {
        let want = to.inner.store().pending_epochs(log).unwrap();
        let keys = from.inner.store().epoch_keys(log, &want).unwrap();
        keys
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn mide_reabrir() {
        let mut dice = String::new();
        for caso in ["canal", "clave"] {
            let dirs: Vec<_> = (0..4).map(|_| tempfile::TempDir::new().unwrap()).collect();
            let a = start(&dirs[0], "Ana").await;
            let b = start(&dirs[1], "Beto").await;
            let c = start(&dirs[2], "Carla").await;
            let d = start(&dirs[3], "Dani").await;
            let server = a.create_server("Amikos").unwrap();
            let log = parse_id(&server).unwrap();
            let general = a.channels(&server).unwrap()[0].id.clone();
            for n in [&b, &c, &d] {
                let code = a.create_invite(&server, None, None).await.unwrap();
                let token = ServerInvite::decode(&code).unwrap().token;
                n.inner.store().add_pending_join(&log, &token, &a.inner.me, true, &[a.inner.device]).unwrap();
                junta(n, &a);
                assert!(n.inner.store().is_member(&log, &n.inner.me).unwrap(), "entra");
            }
            junta(&a, &b);
            junta(&b, &c);
            junta(&a, &c);
            // Al salir alguien, lo siguiente va con una clave nueva.
            rt::sleep(Duration::from_millis(20)).await;
            a.expel_member(&server, &hex(&d.inner.me)).unwrap();
            junta(&a, &b);
            junta(&a, &c);
            junta(&b, &c);
            let canal = if caso == "canal" {
                let canal = a.create_channel(&server, "otro", ChannelKind::Text).unwrap();
                junta(&a, &b);
                b.send_message(&server, Some(&canal), "uno", None).unwrap();
                guarda(&c, &falta(&b, &c, &log, &b.inner.me));
                c.inner.learn_keys(log, claves(&b, &c, &log)).unwrap();
                assert!(textos(&c, &server, &canal).is_empty(), "espera el canal");
                guarda(&c, &falta(&a, &c, &log, &a.inner.me));
                canal
            } else {
                b.send_message(&server, Some(&general), "uno", None).unwrap();
                guarda(&c, &falta(&b, &c, &log, &b.inner.me));
                let keys = claves(&b, &c, &log);
                assert!(!keys.is_empty(), "le falta la clave");
                assert!(textos(&c, &server, &general).is_empty(), "espera la clave");
                for key in keys {
                    assert!(c.inner.store().add_epoch(&log, &key, now_ms()).unwrap());
                }
                general.clone()
            };
            c.shutdown().await;
            drop(c);
            rt::sleep(Duration::from_millis(300)).await;
            // El perfil tal como quedó, para abrirlo después con la otra versión.
            let out = std::path::PathBuf::from(std::env::var("REABRE_DIR").unwrap()).join(caso);
            std::fs::create_dir_all(&out).unwrap();
            rusqlite::Connection::open(dirs[2].path().join("friendzz.db"))
                .unwrap()
                .execute("VACUUM INTO ?1", [out.join("friendzz.db").to_str().unwrap()])
                .unwrap();
            std::fs::write(out.join("sitio"), format!("{server} {canal}")).unwrap();
            let c = start(&dirs[2], "").await;
            dice += &format!("caso {caso}, al volver a abrir: {:?}\n", textos(&c, &server, &canal));
            // Con la misma versión no sale: es lo que hay que recuperar.
            assert!(textos(&c, &server, &canal).is_empty(), "caso {caso}: ya se veía");
            for n in [a, b, c, d] {
                n.shutdown().await;
            }
        }
        println!("{dice}");
    }
}
