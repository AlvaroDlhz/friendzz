//! Pruebas de extremo a extremo con varios nodos reales en la misma máquina,
//! sin relay ni internet.

use std::{
    future::Future,
    sync::{Arc, Mutex},
    time::Duration,
};

use friendzz_core::voice::{
    AudioDevices, AudioHost, AudioIo, Capture, Paced, Playback, SAMPLE_RATE, SilentHost,
};
use friendzz_core::{Attachment, ChannelKind, Mention, Config, DbKey, Error, KeyStore, Network, Node, NodeEvent};
use tempfile::TempDir;

async fn start(dir: &TempDir, name: &str) -> Node {
    start_with(dir, name, Arc::new(SilentHost)).await
}

async fn start_with(dir: &TempDir, name: &str, audio: Arc<dyn AudioHost>) -> Node {
    let node = Node::start(Config {
        data_dir: dir.path().to_path_buf(),
        network: Network::Local,
        db_key: Some(DbKey {
            key: [7; 32],
            store: KeyStore::File,
        }),
        audio: Some(audio),
        games: false,
    })
    .await
    .expect("arrancar nodo");
    if node.me().unwrap().name.is_empty() {
        node.set_name(name).unwrap();
    }
    node
}

/// Espera hasta que `check` devuelva verdadero, o falla a los 15 segundos.
async fn eventually<F, Fut>(what: &str, check: F)
where
    F: Fn() -> Fut,
    Fut: Future<Output = bool>,
{
    for _ in 0..300 {
        if check().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("no se cumplió a tiempo: {what}");
}

fn texts(node: &Node, chat: &str, channel: Option<&str>) -> Vec<String> {
    node.messages(chat, channel, None, 100)
        .unwrap()
        .into_iter()
        .map(|m| m.text)
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn mensajes_directos_en_vivo_y_tras_reconectar() {
    let (da, db) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let a = start(&da, "Ana").await;
    let b = start(&db, "Beto").await;
    let a_id = a.me().unwrap().id;

    // Beto añade a Ana y le escribe; Ana no ha hecho nada todavía.
    b.add_contact(&a.friend_code().await).unwrap();
    let chat = b.contacts().unwrap()[0].chat.clone();
    b.send_message(&chat, None, "hola Ana", None).unwrap();

    eventually("Ana recibe el primer mensaje", || async {
        a.contacts().unwrap().len() == 1 && texts(&a, &chat, None) == ["hola Ana"]
    })
    .await;
    eventually("Ana ve el nombre de Beto", || async {
        a.contacts().unwrap()[0].name == "Beto" && a.contacts().unwrap()[0].online
    })
    .await;

    // Para Ana es alguien nuevo con un mensaje por leer; para Beto, que lo
    // escribió, no hay nada pendiente.
    let unread = |node: &Node| {
        let inbox = node.inbox().unwrap();
        let entry = inbox.iter().find(|i| i.chat == chat).unwrap();
        (entry.unread, entry.last.as_ref().map(|l| l.text.clone()))
    };
    assert_eq!(unread(&a), (1, Some("hola Ana".into())));
    assert_eq!(unread(&b), (0, Some("hola Ana".into())));
    assert!(a.contacts().unwrap()[0].is_new);
    assert!(!b.contacts().unwrap()[0].is_new);
    // Al abrir el chat queda leído; el siguiente mensaje vuelve a contar.
    a.mark_read(&chat, None).unwrap();
    assert_eq!(unread(&a).0, 0);
    assert!(!a.contacts().unwrap()[0].is_new);
    b.send_message(&chat, None, "¿estás?", None).unwrap();
    eventually("Ana tiene otro por leer", || async { unread(&a).0 == 1 }).await;
    a.mark_read(&chat, None).unwrap();
    // (Se borra para que el resto de la prueba siga con un solo mensaje.)
    b.delete_message(&chat, &b.messages(&chat, None, None, 10).unwrap()[1].id)
        .unwrap();
    eventually("se borra el segundo", || async {
        texts(&a, &chat, None) == ["hola Ana"]
    })
    .await;

    // Las notas privadas de Ana son un chat solo suyo: no cuenta como
    // contacto ni llega a Beto, aunque estén conectados.
    let notes = a.notes();
    a.send_message(&notes, None, "comprar pan", None).unwrap();
    assert_eq!(texts(&a, &notes, None), ["comprar pan"]);
    assert_eq!(a.contacts().unwrap().len(), 1);
    assert_ne!(notes, b.notes());

    a.send_message(&chat, None, "hola Beto", None).unwrap();
    eventually("Beto recibe la respuesta", || async {
        texts(&b, &chat, None) == ["hola Ana", "hola Beto"]
    })
    .await;
    let msgs = b.messages(&chat, None, None, 100).unwrap();
    assert!(msgs[0].mine && !msgs[1].mine);
    assert_eq!(msgs[1].author_name, "Ana");

    // Ana cierra la app; Beto sigue escribiendo.
    a.shutdown().await;
    drop(a);
    eventually("Beto ve a Ana desconectada", || async {
        !b.contacts().unwrap()[0].online
    })
    .await;
    b.send_message(&chat, None, "¿sigues ahí?", None).unwrap();

    // Ana vuelve con la misma identidad e historial, y se pone al día.
    let a = start(&da, "otro nombre").await;
    assert_eq!(a.me().unwrap().id, a_id);
    assert_eq!(a.me().unwrap().name, "Ana");
    assert_eq!(texts(&a, &chat, None), ["hola Ana", "hola Beto"]);
    eventually("Ana recibe lo que se perdió", || async {
        texts(&a, &chat, None) == ["hola Ana", "hola Beto", "¿sigues ahí?"]
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn servidor_con_tres_miembros() {
    let dirs = [
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
    ];
    let a = start(&dirs[0], "Ana").await;
    let b = start(&dirs[1], "Beto").await;
    let c = start(&dirs[2], "Caro").await;

    let server = a.create_server("Amigos").unwrap();
    let general = a.channels(&server).unwrap()[0].id.clone();
    a.send_message(&server, Some(&general), "bienvenidos", None)
        .unwrap();

    // Beto entra con la invitación de Ana y ve el historial.
    let invite = a.create_invite(&server, None, None).await.unwrap();
    assert_eq!(b.join_server(&invite).await.unwrap(), server);
    assert_eq!(b.servers().unwrap()[0].name, "Amigos");
    eventually("Beto ve el historial", || async {
        texts(&b, &server, Some(&general)) == ["bienvenidos"]
    })
    .await;

    // Caro entra con una invitación de Beto: no conoce a Ana directamente.
    let invite = b.create_invite(&server, None, None).await.unwrap();
    c.join_server(&invite).await.unwrap();
    eventually("los tres ven a tres miembros", || async {
        [&a, &b, &c]
            .iter()
            .all(|n| n.members(&server).unwrap().len() == 3)
    })
    .await;

    c.send_message(&server, Some(&general), "hola a todos", None)
        .unwrap();
    eventually("el mensaje de Caro llega a Ana y a Beto", || async {
        [&a, &b]
            .iter()
            .all(|n| texts(n, &server, Some(&general)) == ["bienvenidos", "hola a todos"])
    })
    .await;

    // Caro acaba conectada con Ana, a la que solo conoce por el servidor.
    eventually("Caro y Ana se ven en línea con su nombre", || async {
        let from_c = c.members(&server).unwrap();
        let from_a = a.members(&server).unwrap();
        from_c
            .iter()
            .any(|m| m.name == "Ana" && m.online && m.is_owner)
            && from_a.iter().any(|m| m.name == "Caro" && m.online)
    })
    .await;

    // Solo la dueña crea canales, y el canal nuevo llega a todos.
    assert!(matches!(
        b.create_channel(&server, "trampa", ChannelKind::Text),
        Err(Error::Forbidden)
    ));
    let juegos = a.create_channel(&server, "juegos", ChannelKind::Text).unwrap();
    eventually("el canal nuevo llega a todos", || async {
        [&b, &c].iter().all(|n| {
            n.channels(&server)
                .unwrap()
                .iter()
                .any(|ch| ch.id == juegos && ch.name == "juegos")
        })
    })
    .await;
    b.send_message(&server, Some(&juegos), "¿una partida?", None)
        .unwrap();
    eventually("los mensajes van al canal correcto", || async {
        texts(&c, &server, Some(&juegos)) == ["¿una partida?"]
            && texts(&c, &server, Some(&general)).len() == 2
    })
    .await;

    // Con Ana desconectada, Beto y Caro siguen hablando; Ana se pone al día.
    a.shutdown().await;
    drop(a);
    c.send_message(&server, Some(&general), "Ana se fue", None)
        .unwrap();
    eventually("Beto recibe sin Ana", || async {
        texts(&b, &server, Some(&general)).len() == 3
    })
    .await;
    let a = start(&dirs[0], "Ana").await;
    eventually("Ana se pone al día al volver", || async {
        texts(&a, &server, Some(&general))
            .last()
            .map(String::as_str)
            == Some("Ana se fue")
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn miembros_administradores_e_invitaciones() {
    let dirs = [
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
    ];
    let a = start(&dirs[0], "Ana").await;
    let b = start(&dirs[1], "Beto").await;
    let c = start(&dirs[2], "Caro").await;
    let d = start(&dirs[3], "Dani").await;
    let (b_id, c_id) = (b.me().unwrap().id, c.me().unwrap().id);
    let server = a.create_server("Amigos").unwrap();

    // Una invitación de un solo uso: entra Beto y a Caro ya no le sirve.
    let once = a.create_invite(&server, None, Some(1)).await.unwrap();
    b.join_server(&once).await.unwrap();
    assert!(matches!(c.join_server(&once).await, Err(Error::JoinDenied)));
    assert!(c.servers().unwrap().is_empty());
    assert!(a.invites(&server).await.unwrap().is_empty());

    // Una revocada tampoco; una normal sí, y cuenta sus usos.
    let revoked = a.create_invite(&server, Some(3600), None).await.unwrap();
    let id = a.invites(&server).await.unwrap()[0].id.clone();
    a.revoke_invite(&server, &id).unwrap();
    assert!(matches!(
        c.join_server(&revoked).await,
        Err(Error::JoinDenied)
    ));
    let open = a.create_invite(&server, Some(3600), Some(5)).await.unwrap();
    c.join_server(&open).await.unwrap();
    let mine = a.invites(&server).await.unwrap();
    assert_eq!(mine.len(), 1);
    assert_eq!((mine[0].uses, mine[0].max_uses), (1, Some(5)));
    assert_eq!(mine[0].code, open);
    assert!(mine[0].expires.is_some());
    eventually("los tres ven a tres miembros", || async {
        [&a, &b, &c]
            .iter()
            .all(|n| n.members(&server).is_ok_and(|m| m.len() == 3))
    })
    .await;

    // Beto, administrador: gestiona canales; Caro no, y nadie más nombra.
    assert!(matches!(
        b.create_channel(&server, "juegos", ChannelKind::Text),
        Err(Error::Forbidden)
    ));
    assert!(b.set_admin(&server, &c_id, true).is_err());
    a.set_admin(&server, &b_id, true).unwrap();
    eventually("Beto sabe que es administrador", || async {
        b.servers().unwrap()[0].is_admin
    })
    .await;
    let juegos = b.create_channel(&server, "juegos", ChannelKind::Text).unwrap();
    b.rename_channel(&server, &juegos, "partidas").unwrap();
    assert!(c.create_channel(&server, "otro", ChannelKind::Text).is_err());
    assert!(b.expel_member(&server, &c_id).is_err());
    eventually("todos ven el canal de Beto y su cargo", || async {
        [&a, &b, &c].iter().all(|n| {
            n.channels(&server)
                .unwrap()
                .iter()
                .any(|ch| ch.name == "partidas")
                && n.members(&server)
                    .unwrap()
                    .iter()
                    .any(|m| m.id == b_id && m.is_admin)
        })
    })
    .await;

    // Invitar pasa a ser cosa del dueño y los administradores.
    let old = c.create_invite(&server, None, None).await.unwrap();
    b.set_invites_open(&server, false).unwrap();
    eventually("a Caro le llega que ya no puede invitar", || async {
        !c.servers().unwrap()[0].can_invite
    })
    .await;
    assert!(matches!(
        c.create_invite(&server, None, None).await,
        Err(Error::Forbidden)
    ));
    assert!(matches!(d.join_server(&old).await, Err(Error::JoinDenied)));
    assert!(c.set_invites_open(&server, true).is_err());

    // Sin el cargo, Beto ya no gestiona nada.
    a.set_admin(&server, &b_id, false).unwrap();
    eventually("Beto deja de ser administrador", || async {
        !b.servers().unwrap()[0].is_admin
    })
    .await;
    assert!(b.create_channel(&server, "más", ChannelKind::Text).is_err());
    assert!(b.create_invite(&server, None, None).await.is_err());

    // Expulsar: Caro deja de verlo, los demás dejan de verla a ella y lo
    // que se escriba después ya no le llega.
    let general = a.channels(&server).unwrap()[0].id.clone();
    a.send_message(&server, Some(&general), "antes", None).unwrap();
    eventually("Caro lee el mensaje", || async {
        texts(&c, &server, Some(&general)) == ["antes"]
    })
    .await;
    a.expel_member(&server, &c_id).unwrap();
    eventually("Caro queda fuera para todos", || async {
        c.servers().unwrap().is_empty()
            && [&a, &b]
                .iter()
                .all(|n| n.members(&server).unwrap().len() == 2)
    })
    .await;
    assert!(c.send_message(&server, Some(&general), "sigo aquí", None).is_err());
    a.send_message(&server, Some(&general), "después", None).unwrap();
    eventually("Beto lee lo nuevo", || async {
        texts(&b, &server, Some(&general)) == ["antes", "después"]
    })
    .await;

    // Con otra invitación vuelve a entrar, y Dani entra por primera vez.
    let again = a.create_invite(&server, None, None).await.unwrap();
    c.join_server(&again).await.unwrap();
    d.join_server(&again).await.unwrap();
    eventually("vuelven a ser cuatro y Caro lee lo nuevo", || async {
        [&a, &b, &c, &d]
            .iter()
            .all(|n| n.members(&server).is_ok_and(|m| m.len() == 4))
            && texts(&c, &server, Some(&general)) == ["antes", "después"]
    })
    .await;

    // A quien expulsan estando desconectado se le dice al volver.
    b.shutdown().await;
    drop(b);
    a.expel_member(&server, &b_id).unwrap();
    let b = start(&dirs[1], "Beto").await;
    eventually("Beto se entera al reconectar", || async {
        b.servers().unwrap().is_empty()
    })
    .await;

    for n in [a, b, c, d] {
        n.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ajustes_del_servidor() {
    let dirs = [
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
    ];
    let a = start(&dirs[0], "Ana").await;
    let b = start(&dirs[1], "Beto").await;
    let c = start(&dirs[2], "Caro").await;
    let server = a.create_server("Amigos").unwrap();
    let general = a.channels(&server).unwrap()[0].id.clone();
    for n in [&b, &c] {
        let invite = a.create_invite(&server, None, None).await.unwrap();
        n.join_server(&invite).await.unwrap();
    }
    eventually("los tres ven a tres miembros", || async {
        [&a, &b, &c]
            .iter()
            .all(|n| n.members(&server).unwrap().len() == 3)
    })
    .await;
    let names = |n: &Node| -> Vec<String> {
        n.channels(&server)
            .unwrap()
            .into_iter()
            .map(|c| c.name)
            .collect()
    };

    // Descripción, canales nuevos, otro nombre y otro orden: solo la dueña.
    a.set_server_description(&server, " Los de siempre ").unwrap();
    let juegos = a.create_channel(&server, "juegos", ChannelKind::Text).unwrap();
    let sala = a.create_channel(&server, "sala", ChannelKind::Voice).unwrap();
    a.rename_channel(&server, &juegos, "partidas").unwrap();
    a.order_channels(&server, &[sala.clone(), juegos.clone(), general.clone()])
        .unwrap();
    assert!(matches!(
        b.rename_channel(&server, &juegos, "mío"),
        Err(Error::Forbidden)
    ));
    assert!(b.delete_channel(&server, &juegos).is_err());
    assert!(b.set_server_description(&server, "otra").is_err());
    eventually("a todos les llegan los cambios", || async {
        [&a, &b, &c].iter().all(|n| {
            n.servers().unwrap()[0].description == "Los de siempre"
                && names(n) == ["sala", "partidas", "general"]
        })
    })
    .await;

    // Al eliminar un canal desaparecen sus mensajes en todos los equipos.
    b.send_message(&server, Some(&juegos), "¿una partida?", None)
        .unwrap();
    eventually("el mensaje llega", || async {
        a.messages(&server, Some(&juegos), None, 10)
            .is_ok_and(|m| m.len() == 1)
    })
    .await;
    a.delete_channel(&server, &juegos).unwrap();
    eventually("el canal desaparece para todos", || async {
        [&a, &b, &c].iter().all(|n| names(n) == ["sala", "general"])
    })
    .await;
    assert!(b.send_message(&server, Some(&juegos), "hola", None).is_err());
    // El último canal de texto no se puede eliminar; el de voz sí.
    assert!(matches!(
        a.delete_channel(&server, &general),
        Err(Error::Invalid(_))
    ));
    a.delete_channel(&server, &sala).unwrap();

    // Silenciar es cosa de cada uno.
    b.set_server_muted(&server, true).unwrap();
    assert!(b.servers().unwrap()[0].muted);
    assert!(!a.servers().unwrap()[0].muted);
    b.set_server_muted(&server, false).unwrap();
    assert!(!b.servers().unwrap()[0].muted);
    // Y de qué se avisa: de todo, solo de las menciones o de nada.
    let level = |n: &Node| {
        let s = n.servers().unwrap().remove(0);
        (s.notify_all, s.muted)
    };
    assert_eq!(level(&b), (false, false));
    b.set_server_notify(&server, "all").unwrap();
    assert_eq!(level(&b), (true, false));
    b.set_server_notify(&server, "none").unwrap();
    assert_eq!(level(&b), (false, true));
    assert!(b.set_server_notify(&server, "a veces").is_err());
    b.set_server_notify(&server, "mentions").unwrap();
    assert_eq!((level(&b), level(&a)), ((false, false), (false, false)));

    // Beto sale: deja de verlo y los demás dejan de contarlo. La dueña no puede.
    assert!(a.leave_server(&server).is_err());
    b.leave_server(&server).unwrap();
    assert!(b.servers().unwrap().is_empty());
    eventually("quedan dos miembros", || async {
        [&a, &c]
            .iter()
            .all(|n| n.members(&server).unwrap().len() == 2)
    })
    .await;
    a.send_message(&server, Some(&general), "ya no está Beto", None)
        .unwrap();
    eventually("Caro lo lee", || async {
        texts(&c, &server, Some(&general)) == ["ya no está Beto"]
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(b.servers().unwrap().is_empty());

    // Con otra invitación vuelve, y lee lo que se dijo mientras tanto.
    let invite = c.create_invite(&server, None, None).await.unwrap();
    b.join_server(&invite).await.unwrap();
    eventually("Beto vuelve a estar", || async {
        b.servers().is_ok_and(|s| s.len() == 1)
            && [&a, &b, &c]
                .iter()
                .all(|n| n.members(&server).unwrap().len() == 3)
            && texts(&b, &server, Some(&general)) == ["ya no está Beto"]
    })
    .await;
    b.send_message(&server, Some(&general), "he vuelto", None)
        .unwrap();
    eventually("a Ana le llega", || async {
        texts(&a, &server, Some(&general)) == ["ya no está Beto", "he vuelto"]
    })
    .await;

    for n in [a, b, c] {
        n.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn invitacion_falsa_y_extranos() {
    let dirs = [
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
    ];
    let a = start(&dirs[0], "Ana").await;
    let b = start(&dirs[1], "Beto").await;
    let x = start(&dirs[2], "Extraño").await;

    let server = a.create_server("Privado").unwrap();
    let general = a.channels(&server).unwrap()[0].id.clone();
    a.send_message(&server, Some(&general), "secreto", None)
        .unwrap();
    let good = a.create_invite(&server, None, None).await.unwrap();
    b.join_server(&good).await.unwrap();

    // Una invitación de otro servidor de Ana no sirve para entrar en este.
    let other = a.create_server("Otro").unwrap();
    let other_invite = a.create_invite(&other, None, None).await.unwrap();
    assert!(matches!(
        x.join_server(&tamper(&other_invite, &good)).await,
        Err(Error::JoinDenied)
    ));
    assert!(x.servers().unwrap().is_empty());

    // Aunque el extraño hable con Ana, no recibe nada del servidor.
    x.add_contact(&a.friend_code().await).unwrap();
    let chat = x.contacts().unwrap()[0].chat.clone();
    x.send_message(&chat, None, "hola", None).unwrap();
    eventually("Ana recibe el mensaje directo", || async {
        a.contacts().unwrap().len() == 1
    })
    .await;
    assert!(x.servers().unwrap().is_empty());
    assert!(matches!(
        x.messages(&server, Some(&general), None, 10),
        Err(Error::NotFound)
    ));
    assert_eq!(a.members(&server).unwrap().len(), 2);

    assert!(matches!(a.add_contact("fzu_basura"), Err(Error::BadCode)));
    assert!(matches!(a.join_server("hola").await, Err(Error::BadCode)));
    // Un código pegado en el sitio equivocado dice dónde va.
    assert!(matches!(a.add_contact("fzs_algo"), Err(Error::Invalid(_))));
    assert!(matches!(a.join_server("fzu_algo").await, Err(Error::Invalid(_))));

    // Lo que enseña Ajustes responde, y el nodo sigue atendiendo después
    // (hubo una versión en que pedirlo lo dejaba bloqueado).
    let security = a.security().unwrap();
    assert!(security.link_previews && !security.relay_only);
    assert_eq!(a.members(&server).unwrap().len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn responder_editar_reaccionar_y_eliminar() {
    let dirs = [
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
    ];
    let a = start(&dirs[0], "Ana").await;
    let b = start(&dirs[1], "Beto").await;

    let server = a.create_server("Amigos").unwrap();
    let general = a.channels(&server).unwrap()[0].id.clone();
    let ch = Some(general.as_str());
    b.join_server(&a.create_invite(&server, None, None).await.unwrap())
        .await
        .unwrap();

    a.send_message(&server, ch, "¿pizza o sushi?", None)
        .unwrap();
    eventually("Beto recibe la pregunta", || async {
        b.messages(&server, ch, None, 10).unwrap().len() == 1
    })
    .await;
    let question = b.messages(&server, ch, None, 10).unwrap()[0].id.clone();

    // Beto responde citando y reacciona; Ana lo ve todo.
    b.send_message(&server, ch, "pizza", Some(&question))
        .unwrap();
    b.react(&server, &question, "🍕", true).unwrap();
    b.react(&server, &question, "🍕", true).unwrap(); // repetir no duplica
    a.react(&server, &question, "🍕", true).unwrap();
    eventually("Ana ve la respuesta y las reacciones", || async {
        let msgs = a.messages(&server, ch, None, 10).unwrap();
        msgs.len() == 2
            && msgs[1].reply_to.as_ref().is_some_and(|r| {
                r.id == question && r.author_name == "Ana" && r.text == "¿pizza o sushi?"
            })
            && msgs[0].reactions.len() == 1
            && msgs[0].reactions[0].count == 2
            && msgs[0].reactions[0].mine
    })
    .await;

    // Quitar una reacción y editar el mensaje original.
    b.react(&server, &question, "🍕", false).unwrap();
    a.edit_message(&server, &question, "¿pizza o ramen?")
        .unwrap();
    eventually("Beto ve la edición y una reacción menos", || async {
        let msgs = b.messages(&server, ch, None, 10).unwrap();
        msgs[0].text == "¿pizza o ramen?"
            && msgs[0].edited
            && msgs[0].reactions[0].count == 1
            && !msgs[0].reactions[0].mine
            && msgs[1].reply_to.as_ref().unwrap().text == "¿pizza o ramen?"
    })
    .await;

    // Nadie puede editar ni eliminar mensajes ajenos.
    assert!(matches!(
        b.edit_message(&server, &question, "trampa"),
        Err(Error::Forbidden)
    ));
    assert!(matches!(
        b.delete_message(&server, &question),
        Err(Error::Forbidden)
    ));

    // Un miembro que entra después recibe el estado final.
    let c = start(&dirs[2], "Caro").await;
    c.join_server(&b.create_invite(&server, None, None).await.unwrap())
        .await
        .unwrap();
    eventually("Caro ve el historial ya editado", || async {
        let msgs = c.messages(&server, ch, None, 10).unwrap();
        msgs.len() == 2 && msgs[0].text == "¿pizza o ramen?" && msgs[0].reactions.len() == 1
    })
    .await;

    // Al eliminar, desaparece para todos y la cita queda marcada.
    a.delete_message(&server, &question).unwrap();
    eventually("el mensaje desaparece para todos", || async {
        [&a, &b, &c].iter().all(|n| {
            let msgs = n.messages(&server, ch, None, 10).unwrap();
            msgs.len() == 1 && msgs[0].reply_to.as_ref().unwrap().missing
        })
    })
    .await;
    assert!(matches!(
        b.react(&server, &question, "🍕", true),
        Err(Error::NotFound)
    ));
}

/// Construye una invitación para el servidor de `target` con el token de
/// `source`, que pertenece a otro servidor.
fn tamper(source: &str, target: &str) -> String {
    use data_encoding::BASE64URL_NOPAD as B64;
    let src = B64
        .decode(source.strip_prefix("fzs_").unwrap().as_bytes())
        .unwrap();
    let mut dst = B64
        .decode(target.strip_prefix("fzs_").unwrap().as_bytes())
        .unwrap();
    // Formato: 32 bytes de servidor, 16 de token y la dirección de quien invita.
    dst[32..48].copy_from_slice(&src[32..48]);
    format!("fzs_{}", B64.encode(&dst))
}

/// Imagen mínima con cabecera de JPEG; el núcleo no decodifica las imágenes.
fn image(seed: u8) -> Vec<u8> {
    let mut data = vec![0xFF, 0xD8, 0xFF, 0xE0];
    data.extend(std::iter::repeat_n(seed, 200));
    data
}

#[tokio::test(flavor = "multi_thread")]
async fn fotos_de_perfil_e_iconos_de_servidor() {
    let dirs = [
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
    ];
    let a = start(&dirs[0], "Ana").await;
    let b = start(&dirs[1], "Beto").await;
    let c = start(&dirs[2], "Caro").await;

    // Formatos no admitidos o demasiado grandes se rechazan.
    assert!(a.set_avatar(Some(b"GIF89a no vale")).is_err());
    assert!(a.set_avatar(Some(&[0xFF; 200_000])).is_err());

    // Ana pone su foto antes de conocer a Beto: él la recibe al conectar.
    a.set_avatar(Some(&image(1))).unwrap();
    let first = a.me().unwrap().avatar.expect("Ana ve su foto");
    b.add_contact(&a.friend_code().await).unwrap();
    eventually("Beto descarga la foto de Ana", || async {
        b.contacts().unwrap()[0].avatar.as_deref() == Some(&first)
    })
    .await;
    assert_eq!(b.blob(&first).unwrap().unwrap().1, image(1));

    // Al cambiarla, la anterior desaparece también del equipo de Beto.
    a.set_avatar(Some(&image(2))).unwrap();
    let second = a.me().unwrap().avatar.unwrap();
    assert_ne!(first, second);
    assert!(a.blob(&first).unwrap().is_none());
    eventually("Beto cambia a la foto nueva y borra la vieja", || async {
        b.contacts().unwrap()[0].avatar.as_deref() == Some(&second)
            && b.blob(&first).unwrap().is_none()
    })
    .await;

    // Cambiar el nombre conserva la foto.
    a.set_name("Ana María").unwrap();
    assert_eq!(a.me().unwrap().avatar.as_deref(), Some(second.as_str()));
    eventually("Beto ve el nombre nuevo con la misma foto", || async {
        let ana = &b.contacts().unwrap()[0];
        ana.name == "Ana María" && ana.avatar.as_deref() == Some(&second)
    })
    .await;

    // Al quitarla, no queda ninguna copia.
    a.set_avatar(None).unwrap();
    eventually("Beto se queda sin la foto de Ana", || async {
        b.contacts().unwrap()[0].avatar.is_none() && b.blob(&second).unwrap().is_none()
    })
    .await;

    // Servidor: solo la dueña cambia nombre e icono.
    let server = a.create_server("Amigos").unwrap();
    let invite = a.create_invite(&server, None, None).await.unwrap();
    b.join_server(&invite).await.unwrap();
    assert!(matches!(
        b.rename_server(&server, "De Beto"),
        Err(Error::Forbidden)
    ));
    assert!(matches!(
        b.set_server_icon(&server, Some(&image(3))),
        Err(Error::Forbidden)
    ));

    a.rename_server(&server, "Los del viernes").unwrap();
    a.set_server_icon(&server, Some(&image(3))).unwrap();
    let icon = a.servers().unwrap()[0].icon.clone().expect("icono propio");
    eventually("Beto ve el nombre y el icono nuevos", || async {
        let s = &b.servers().unwrap()[0];
        s.name == "Los del viernes" && s.icon.as_deref() == Some(&icon)
    })
    .await;

    // Caro entra después, invitada por Beto, y también recibe el icono.
    let invite = b.create_invite(&server, None, None).await.unwrap();
    c.join_server(&invite).await.unwrap();
    eventually("Caro ve el nombre y el icono", || async {
        let s = &c.servers().unwrap()[0];
        s.name == "Los del viernes" && s.icon.as_deref() == Some(&icon)
    })
    .await;

    a.set_server_icon(&server, None).unwrap();
    eventually("el icono desaparece de todos los equipos", || async {
        [&b, &c]
            .iter()
            .all(|n| n.servers().unwrap()[0].icon.is_none() && n.blob(&icon).unwrap().is_none())
    })
    .await;

    for n in [a, b, c] {
        n.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn estados_de_usuario() {
    let (da, db) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let a = start(&da, "Ana").await;
    let b = start(&db, "Beto").await;
    b.add_contact(&a.friend_code().await).unwrap();
    let ana = || b.contacts().unwrap().remove(0);
    eventually("Beto ve a Ana en línea", || async {
        ana().status == "online"
    })
    .await;

    assert!(a.set_status("durmiendo", "").is_err());
    assert!(a.set_status("away", &"x".repeat(81)).is_err());

    a.set_status("dnd", "  en clase ").unwrap();
    let me = a.me().unwrap();
    assert_eq!((me.status, me.status_text.as_str()), ("dnd", "en clase"));
    eventually("Beto ve el estado y la frase de Ana", || async {
        let c = ana();
        c.online && c.status == "dnd" && c.status_text == "en clase"
    })
    .await;

    // Invisible: Beto la ve desconectada y sin frase, pero siguen hablando.
    a.set_status("invisible", "en clase").unwrap();
    assert_eq!(a.me().unwrap().status, "invisible");
    eventually("Beto ve a Ana desconectada", || async {
        let c = ana();
        !c.online && c.status == "offline" && c.status_text.is_empty()
    })
    .await;
    let chat = ana().chat;
    b.send_message(&chat, None, "¿estás?", None).unwrap();
    eventually("el mensaje llega a Ana aunque sea invisible", || async {
        // Ana no conoce la conversación hasta que le llega algo de Beto.
        a.messages(&chat, None, None, 10)
            .is_ok_and(|m| m.len() == 1 && m[0].text == "¿estás?")
    })
    .await;

    // Cambiar el nombre conserva el estado.
    a.set_name("Ana María").unwrap();
    assert_eq!(a.me().unwrap().status, "invisible");

    a.set_status("online", "").unwrap();
    eventually("Beto vuelve a ver a Ana en línea", || async {
        let c = ana();
        c.name == "Ana María" && c.status == "online" && c.status_text.is_empty()
    })
    .await;

    for n in [a, b] {
        n.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn quien_entra_despues_lee_el_historial_cifrado() {
    let dirs = [
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
    ];
    let a = start(&dirs[0], "Ana").await;
    let b = start(&dirs[1], "Beto").await;

    let server = a.create_server("Amigos").unwrap();
    let general = a.channels(&server).unwrap()[0].id.clone();
    a.send_message(&server, Some(&general), "uno", None)
        .unwrap();
    let invite = a.create_invite(&server, None, None).await.unwrap();
    b.join_server(&invite).await.unwrap();
    a.send_message(&server, Some(&general), "dos", None)
        .unwrap();
    eventually("Beto lee a Ana", || async {
        texts(&b, &server, Some(&general)) == ["uno", "dos"]
    })
    .await;
    let first = a.messages(&server, Some(&general), None, 10).unwrap()[0]
        .id
        .clone();
    a.edit_message(&server, &first, "uno, corregido").unwrap();
    b.react(&server, &first, "👍", true).unwrap();
    b.send_message(&server, Some(&general), "tres", None)
        .unwrap();
    eventually("Beto ve la edición y Ana la reacción", || async {
        texts(&b, &server, Some(&general)) == ["uno, corregido", "dos", "tres"]
            && a.messages(&server, Some(&general), None, 10).unwrap()[0]
                .reactions
                .len()
                == 1
    })
    .await;

    // Ana se va. Caro entra invitada por Beto: las claves con las que Ana
    // cifró sus mensajes se las tiene que dar Beto.
    let invite = b.create_invite(&server, None, None).await.unwrap();
    a.shutdown().await;
    let c = start(&dirs[2], "Caro").await;
    c.join_server(&invite).await.unwrap();
    eventually("Caro lee todo el historial", || async {
        let messages = c.messages(&server, Some(&general), None, 10).unwrap();
        messages.iter().map(|m| m.text.as_str()).collect::<Vec<_>>()
            == ["uno, corregido", "dos", "tres"]
            && messages[0].edited
            && messages[0].reactions.len() == 1
    })
    .await;

    for n in [b, c] {
        n.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn codigo_con_otra_clave_post_cuantica() {
    use data_encoding::BASE64URL_NOPAD as B64;
    let (da, db) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let a = start(&da, "Ana").await;
    let b = start(&db, "Beto").await;

    // Un código de Ana con la huella de otra clave post-cuántica: como si
    // alguien intentara hacerse pasar por ella con una clave propia.
    let code = a.friend_code().await;
    let mut bytes = B64
        .decode(code.strip_prefix("fzu_").unwrap().as_bytes())
        .unwrap();
    // Detrás de la huella van la versión, la tarjeta (no hay) y las demás
    // direcciones (ninguna).
    let end = bytes.len() - 3;
    assert_eq!(bytes[end..], [1, 0, 0]);
    bytes[end - 1] ^= 1;
    let forged = format!("fzu_{}", B64.encode(&bytes));

    b.add_contact(&forged).unwrap();
    let chat = b.contacts().unwrap()[0].chat.clone();
    a.add_contact(&b.friend_code().await).unwrap();
    a.send_message(&chat, None, "soy Ana", None).unwrap();
    eventually("Ana y Beto llegan a conectarse", || async {
        a.contacts().unwrap()[0].online
    })
    .await;
    tokio::time::sleep(Duration::from_millis(1500)).await;

    // Beto no acepta ni el perfil ni los mensajes de esa Ana.
    assert_ne!(b.contacts().unwrap()[0].name, "Ana");
    assert!(texts(&b, &chat, None).is_empty());
    // Y el código bueno ya no cuadra con lo que tiene fijado.
    assert!(b.add_contact(&code).is_err());

    for n in [a, b] {
        n.shutdown().await;
    }
}

/// Entrega un archivo al nodo a trozos y lo envía.
fn send_file(node: &Node, chat: &str, name: &str, mime: &str, data: &[u8], text: &str) {
    let upload = node.upload_begin().unwrap();
    for piece in data.chunks(300_000) {
        node.upload_append(&upload, piece).unwrap();
    }
    node.send_file(
        chat,
        None,
        text,
        None,
        None,
        Attachment {
            upload: &upload,
            name,
            mime,
            thumb: Some(image(1)),
            width: 640,
            height: 480,
        },
    )
    .unwrap();
}

fn read_all(node: &Node, id: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let mut part = 0;
    while let Ok(data) = node.read_file(id, part) {
        out.extend(data);
        part += 1;
    }
    out
}

/// Entrega al nodo una imagen que va a ser un sticker.
fn sticker<'a>(node: &Node, upload: &'a mut String, name: &'a str, data: &[u8]) -> Attachment<'a> {
    *upload = node.upload_begin().unwrap();
    node.upload_append(upload, data).unwrap();
    Attachment {
        upload,
        name,
        mime: "image/png",
        thumb: None,
        width: 128,
        height: 128,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn stickers_y_packs() {
    let (da, db) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let a = start(&da, "Ana").await;
    let b = start(&db, "Beto").await;
    b.add_contact(&a.friend_code().await).unwrap();
    a.add_contact(&b.friend_code().await).unwrap();
    let chat = b.contacts().unwrap()[0].chat.clone();
    eventually("se conectan", || async {
        a.contacts().unwrap()[0].online && b.contacts().unwrap()[0].online
    })
    .await;

    // Ana crea un pack con tres stickers.
    let images: Vec<Vec<u8>> = (1..=3u32)
        .map(|n| (0..40_000 * n).map(|i| (i * n % 251) as u8).collect())
        .collect();
    let (mut u1, mut u2, mut u3) = (String::new(), String::new(), String::new());
    let pack = a
        .sticker_pack_create(
            " Gatos ",
            vec![
                sticker(&a, &mut u1, "hola.png", &images[0]),
                sticker(&a, &mut u2, "risa.png", &images[1]),
                sticker(&a, &mut u3, "sueño.png", &images[2]),
            ],
        )
        .unwrap();
    let packs = a.sticker_packs().unwrap();
    assert_eq!(packs.len(), 1);
    assert!(packs[0].mine && packs[0].ready && packs[0].name == "Gatos");
    assert_eq!(packs[0].stickers.len(), 3);
    assert!(packs[0].stickers.iter().all(|s| s.ready));
    let second = packs[0].stickers[1].id.clone();
    assert_eq!(read_all(&a, &second), images[1]);

    // Algo que no es una imagen no vale de sticker.
    let mut bad = String::new();
    let mut zip = sticker(&a, &mut bad, "cosa.zip", b"no soy una imagen");
    zip.mime = "application/zip";
    assert!(matches!(
        a.sticker_pack_create("Malo", vec![zip]),
        Err(Error::Invalid(_))
    ));
    assert_eq!(a.sticker_packs().unwrap().len(), 1);

    // Envía uno: a Beto le llega como sticker, con su imagen y su pack.
    a.send_sticker(&chat, None, None, None, &pack, &second).unwrap();
    eventually("Beto recibe el sticker con su imagen", || async {
        b.messages(&chat, None, None, 10)
            .is_ok_and(|m| m.len() == 1 && m[0].file.as_ref().is_some_and(|f| f.ready))
    })
    .await;
    let msg = b.messages(&chat, None, None, 10).unwrap()[0].clone();
    let info = msg.sticker.clone().expect("es un sticker");
    assert_eq!((info.pack.as_str(), info.pack_name.as_str()), (pack.as_str(), "Gatos"));
    assert!(msg.text.is_empty());
    assert_eq!(read_all(&b, &second), images[1]);
    // No cuenta como imagen del chat.
    assert_eq!(b.media_counts(&chat, None).unwrap().images, 0);
    assert!(b.sticker_packs().unwrap().is_empty());

    // Beto guarda el pack entero: le llegan también los que no se enviaron.
    b.sticker_pack_save(&chat, &msg.id).unwrap();
    eventually("Beto tiene el pack completo", || async {
        b.sticker_packs().is_ok_and(|p| {
            p.len() == 1
                && p[0].ready
                && !p[0].mine
                && p[0].stickers.len() == 3
                && p[0].stickers.iter().all(|s| s.ready)
        })
    })
    .await;
    let saved = b.sticker_packs().unwrap()[0].clone();
    assert_eq!(saved.id, pack);
    assert_eq!(read_all(&b, &saved.stickers[2].id), images[2]);
    // No es suyo: no puede cambiarlo, pero sí usarlo.
    assert!(b.sticker_pack_edit(&pack, Some("Mío"), vec![], &[]).is_err());
    b.send_sticker(&chat, None, Some(&msg.id), None, &pack, &saved.stickers[0].id)
        .unwrap();
    eventually("Ana recibe el sticker de vuelta", || async {
        a.messages(&chat, None, None, 10).unwrap().len() == 2
    })
    .await;
    let back = a.messages(&chat, None, None, 10).unwrap()[1].clone();
    assert!(back.sticker.is_some());
    assert_eq!(back.reply_to.unwrap().text, "Sticker");

    // Ana quita un sticker y cambia el nombre: el pack pasa a ser otro.
    let edited = a
        .sticker_pack_edit(&pack, Some("Gatitos"), vec![], &[second.clone()])
        .unwrap();
    assert_ne!(edited, pack);
    let packs = a.sticker_packs().unwrap();
    assert_eq!(packs.len(), 1);
    assert_eq!((packs[0].name.as_str(), packs[0].stickers.len()), ("Gatitos", 2));
    // El que se envió sigue viéndose en el chat.
    assert_eq!(read_all(&a, &second), images[1]);

    // Al quitar el pack, Beto conserva solo lo que está en mensajes.
    b.sticker_pack_delete(&pack).unwrap();
    assert!(b.sticker_packs().unwrap().is_empty());
    assert_eq!(read_all(&b, &second), images[1]);
    assert!(b.read_file(&saved.stickers[2].id, 0).is_err());

    for n in [a, b] {
        n.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn gifs_de_los_chats_y_favoritos() {
    let (da, db) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let a = start(&da, "Ana").await;
    let b = start(&db, "Beto").await;
    b.add_contact(&a.friend_code().await).unwrap();
    a.add_contact(&b.friend_code().await).unwrap();
    let chat = b.contacts().unwrap()[0].chat.clone();
    eventually("se conectan", || async {
        a.contacts().unwrap()[0].online && b.contacts().unwrap()[0].online
    })
    .await;
    let notes = b.notes();

    // Ana envía un GIF y una foto: solo el GIF sale en la lista de GIFs.
    let gif: Vec<u8> = (0..90_000u32).map(|i| (i * 3 % 247) as u8).collect();
    send_file(&a, &chat, "baile.gif", "image/gif", &gif, "");
    send_file(&a, &chat, "foto.png", "image/png", &gif[..500], "");
    eventually("Beto tiene el GIF", || async {
        b.gifs().is_ok_and(|g| g.len() == 1 && g[0].file.ready)
    })
    .await;
    let got = b.gifs().unwrap()[0].clone();
    assert!(!got.favorite && got.file.name == "baile.gif");

    // Lo reenvía a sus notas sin volver a entregarlo, y sigue saliendo una vez.
    b.send_gif(&notes, None, None, None, &got.file.id).unwrap();
    let mine = b.messages(&notes, None, None, 10).unwrap();
    assert_eq!(mine[0].file.as_ref().unwrap().id, got.file.id);
    assert_eq!(b.gifs().unwrap().len(), 1);
    // Una foto no se puede enviar como GIF.
    let photo = b.messages(&chat, None, None, 10).unwrap()[1].file.clone().unwrap();
    assert!(b.send_gif(&notes, None, None, None, &photo.id).is_err());

    // De favorito sobrevive a que se borren los mensajes.
    b.gif_favorite(&got.file.id, true).unwrap();
    assert!(b.gifs().unwrap()[0].favorite);
    b.delete_message(&notes, &mine[0].id).unwrap();
    let sent = a.messages(&chat, None, None, 10).unwrap()[0].id.clone();
    a.delete_message(&chat, &sent).unwrap();
    eventually("a Beto le desaparece el mensaje", || async {
        b.messages(&chat, None, None, 10).unwrap().len() == 1
    })
    .await;
    let favs = b.gifs().unwrap();
    assert!(favs.len() == 1 && favs[0].favorite && favs[0].file.ready);
    assert_eq!(read_all(&b, &got.file.id), gif);
    // Y al quitarlo de favoritos ya no queda nada.
    b.gif_favorite(&got.file.id, false).unwrap();
    assert!(b.gifs().unwrap().is_empty());
    assert!(b.read_file(&got.file.id, 0).is_err());

    for n in [a, b] {
        n.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn archivos_adjuntos() {
    let (da, db) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let a = start(&da, "Ana").await;
    let b = start(&db, "Beto").await;
    b.add_contact(&a.friend_code().await).unwrap();
    a.add_contact(&b.friend_code().await).unwrap();
    let chat = b.contacts().unwrap()[0].chat.clone();
    eventually("se conectan", || async {
        a.contacts().unwrap()[0].online && b.contacts().unwrap()[0].online
    })
    .await;

    // Una imagen pequeña se descarga sola.
    let photo: Vec<u8> = (0..700_000u32).map(|i| (i * 7 % 253) as u8).collect();
    send_file(&a, &chat, "playa.png", "image/png", &photo, "mira");
    let mine = a.messages(&chat, None, None, 10).unwrap();
    let file = mine[0].file.clone().expect("adjunto");
    assert!(file.ready && file.kind == "image" && file.thumb.is_some());
    assert_eq!((file.size, file.name.as_str()), (700_000, "playa.png"));
    assert_eq!(read_all(&a, &file.id), photo);
    eventually("Beto descarga la imagen sin pedirla", || async {
        b.messages(&chat, None, None, 10)
            .is_ok_and(|m| m.len() == 1 && m[0].file.as_ref().is_some_and(|f| f.ready))
    })
    .await;
    assert_eq!(b.messages(&chat, None, None, 10).unwrap()[0].text, "mira");
    assert_eq!(read_all(&b, &file.id), photo);
    let saved = db.path().join("guardada.png");
    b.export_file(&file.id, &saved).unwrap();
    assert_eq!(std::fs::read(&saved).unwrap(), photo);

    // Otro tipo de archivo, sin texto, espera a que se pida.
    let zip: Vec<u8> = (0..1_300_000u32).map(|i| (i * 13 % 251) as u8).collect();
    send_file(&a, &chat, "../apuntes.zip", "application/zip", &zip, "");
    eventually("Beto ve el archivo sin descargarlo", || async {
        b.messages(&chat, None, None, 10).unwrap().len() == 2
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let msg = b.messages(&chat, None, None, 10).unwrap()[1].clone();
    let doc = msg.file.clone().unwrap();
    assert!(!doc.ready && doc.kind == "file" && msg.text.is_empty());
    assert_eq!(doc.name, ".._apuntes.zip");
    assert!(b.read_file(&doc.id, 0).is_err());
    b.download(&doc.id).unwrap();
    eventually("Beto termina la descarga", || async {
        b.messages(&chat, None, None, 10).unwrap()[1]
            .file
            .as_ref()
            .unwrap()
            .ready
    })
    .await;
    assert_eq!(read_all(&b, &doc.id), zip);

    // En disco solo existe cifrado.
    let stored = std::fs::read(db.path().join("files").join(&doc.id)).unwrap();
    assert!(!stored.windows(64).any(|w| w == &zip[..64]));

    // Al eliminar el mensaje, el archivo desaparece en los dos lados.
    a.delete_message(&chat, &msg.id).unwrap();
    eventually("el archivo se borra en los dos equipos", || async {
        !da.path().join("files").join(&doc.id).exists()
            && !db.path().join("files").join(&doc.id).exists()
    })
    .await;
    assert!(db.path().join("files").join(&file.id).exists());
    assert!(b.download(&doc.id).is_err());
}

/// Audio de prueba: el micrófono "oye" un tono de 440 Hz (o silencio) y lo
/// que sonaría por los altavoces queda grabado.
struct TestAudio {
    tone: bool,
    heard: Arc<Mutex<Vec<f32>>>,
}

struct ToneMic {
    clock: Paced,
    tone: bool,
    n: usize,
}

impl Capture for ToneMic {
    fn read(&mut self, out: &mut Vec<f32>) {
        for _ in 0..self.clock.due() {
            let t = self.n as f32 / SAMPLE_RATE as f32;
            let s = 0.4 * (2.0 * std::f32::consts::PI * 440.0 * t).sin();
            out.push(if self.tone { s } else { 0.0 });
            self.n += 1;
        }
    }
}

struct Recorder {
    clock: Paced,
    heard: Arc<Mutex<Vec<f32>>>,
}

impl Playback for Recorder {
    fn queued(&self) -> usize {
        self.clock.queued()
    }

    fn write(&mut self, samples: &[f32]) {
        self.clock.write(samples);
        self.heard.lock().unwrap().extend_from_slice(samples);
    }
}

impl AudioHost for TestAudio {
    fn devices(&self) -> AudioDevices {
        AudioDevices {
            inputs: vec!["Micro de prueba".into()],
            outputs: vec!["Cascos de prueba".into()],
        }
    }

    fn open(&self, _: Option<&str>, _: Option<&str>, playback: bool) -> AudioIo {
        AudioIo {
            capture: Some(Box::new(ToneMic {
                clock: Paced::new(),
                tone: self.tone,
                n: 0,
            })),
            playback: playback.then(|| {
                Box::new(Recorder {
                    clock: Paced::new(),
                    heard: self.heard.clone(),
                }) as Box<dyn Playback>
            }),
            error: None,
        }
    }
}

fn level(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
}

/// Nivel y tono (Hz) del último medio segundo que sonó.
fn last_heard(heard: &Mutex<Vec<f32>>) -> (f32, f32) {
    let heard = heard.lock().unwrap();
    let tail = &heard[heard.len().saturating_sub(SAMPLE_RATE / 2)..];
    let crossings = tail
        .windows(2)
        .filter(|w| w[0] <= 0.0 && w[1] > 0.0)
        .count();
    (
        level(tail),
        crossings as f32 * SAMPLE_RATE as f32 / tail.len().max(1) as f32,
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn canal_de_video() {
    let dirs = [TempDir::new().unwrap(), TempDir::new().unwrap()];
    let a = start(&dirs[0], "Ana").await;
    let b = start(&dirs[1], "Beto").await;
    let server = a.create_server("Amikos").unwrap();
    let general = a.channels(&server).unwrap()[0].id.clone();
    let create = |kind: &'static str| {
        let args = serde_json::json!({ "server": server, "name": "Cámaras", "kind": kind });
        let a = &a;
        async move { friendzz_core::api::call(a, "createChannel", args).await }
    };
    let video = create("video").await.unwrap().as_str().unwrap().to_string();
    assert!(create("holograma").await.is_err());
    let invite = a.create_invite(&server, None, None).await.unwrap();
    b.join_server(&invite).await.unwrap();
    let kinds = |n: &Node| -> Vec<(String, &'static str)> {
        let channels = n.channels(&server).unwrap_or_default();
        channels.into_iter().map(|c| (c.name, c.kind)).collect()
    };
    let expected = [("general".into(), "text"), ("Cámaras".into(), "video")];
    eventually("Beto ve el canal de vídeo", || async { kinds(&b) == expected }).await;
    assert_eq!(kinds(&a), expected);
    assert!(matches!(
        b.create_channel(&server, "mío", ChannelKind::Video),
        Err(Error::Forbidden)
    ));
    // Como en uno de voz, no se escribe.
    assert!(a.send_message(&server, Some(&video), "hola", None).is_err());

    // Se entra igual que en uno de voz, y la cámara no se enciende sola.
    a.voice_join(&server, &video).unwrap();
    b.voice_join(&server, &video).unwrap();
    eventually("los dos se ven dentro", || async {
        [&a, &b].iter().all(|n| {
            let inside = n.voice().participants;
            inside.len() == 2 && inside.iter().all(|p| p.channel == video)
        })
    })
    .await;
    for n in [&a, &b] {
        let current = n.voice().current.unwrap();
        assert!(!current.video && !current.screen);
    }
    b.voice_leave().unwrap();
    eventually("Ana ve salir a Beto", || async {
        a.voice().participants.len() == 1
    })
    .await;
    b.voice_join(&server, &video).unwrap();

    // Renombrar y ordenar conservan el tipo.
    a.rename_channel(&server, &video, "Caras").unwrap();
    a.order_channels(&server, &[video.clone(), general.clone()])
        .unwrap();
    let expected = [("Caras".into(), "video"), ("general".into(), "text")];
    eventually("llegan el nombre y el orden", || async {
        kinds(&a) == expected && kinds(&b) == expected
    })
    .await;

    // No cuenta como canal de texto: el último de texto no se puede borrar,
    // y el de vídeo sí. Al borrarlo, la llamada se acaba.
    assert!(a.delete_channel(&server, &general).is_err());
    a.delete_channel(&server, &video).unwrap();
    eventually("se acaba la llamada para los dos", || async {
        kinds(&b) == [("general".into(), "text")]
            && a.voice().current.is_none()
            && b.voice().current.is_none()
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn canal_de_voz() {
    let dirs = [
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
    ];
    let heard: Vec<Arc<Mutex<Vec<f32>>>> = (0..3).map(|_| Arc::default()).collect();
    let audio = |i: usize, tone: bool| {
        Arc::new(TestAudio {
            tone,
            heard: heard[i].clone(),
        })
    };
    // Ana habla (un tono); Beto y Carla tienen el micrófono en silencio.
    let a = start_with(&dirs[0], "Ana", audio(0, true)).await;
    let b = start_with(&dirs[1], "Beto", audio(1, false)).await;
    let c = start_with(&dirs[2], "Carla", audio(2, false)).await;
    let (a_id, b_id) = (a.me().unwrap().id, b.me().unwrap().id);

    let server = a.create_server("Amikos").unwrap();
    let sala = a.create_channel(&server, "Sala", ChannelKind::Voice).unwrap();
    let invite = a.create_invite(&server, None, None).await.unwrap();
    b.join_server(&invite).await.unwrap();
    c.join_server(&invite).await.unwrap();
    eventually("todos ven el canal de voz", || async {
        [&b, &c].iter().all(|n| {
            n.channels(&server)
                .is_ok_and(|ch| ch.iter().any(|c| c.id == sala && c.kind == "voice"))
        }) && a
            .members(&server)
            .unwrap()
            .iter()
            .filter(|m| m.online)
            .count()
            == 3
    })
    .await;
    assert_eq!(
        a.channels(&server)
            .unwrap()
            .iter()
            .map(|c| c.kind)
            .collect::<Vec<_>>(),
        ["text", "voice"]
    );
    // En un canal de voz no se escribe.
    assert!(a.send_message(&server, Some(&sala), "hola", None).is_err());

    a.voice_join(&server, &sala).unwrap();
    b.voice_join(&server, &sala).unwrap();
    let inside = |n: &Node| {
        let mut ids: Vec<String> = n
            .voice()
            .participants
            .into_iter()
            .filter(|p| p.channel == sala)
            .map(|p| p.id)
            .collect();
        ids.sort();
        ids
    };
    let mut both = vec![a_id.clone(), b_id.clone()];
    both.sort();
    eventually("los tres ven quién está en el canal", || async {
        [&a, &b, &c].iter().all(|n| inside(n) == both)
    })
    .await;
    assert!(c.voice().current.is_none());
    assert_eq!(b.voice().current.unwrap().channel, sala);

    // La voz de Ana llega a Beto, y se reconoce el tono.
    eventually("Beto oye a Ana", || async {
        let (level, pitch) = last_heard(&heard[1]);
        level > 0.1 && (400.0..480.0).contains(&pitch)
    })
    .await;
    eventually("se ve que Ana está hablando", || async {
        let speaking = |n: &Node| {
            n.voice()
                .participants
                .iter()
                .any(|p| p.id == a_id && p.speaking)
        };
        speaking(&a) && speaking(&b)
    })
    .await;
    // Beto no habla, así que Ana no oye nada; Carla no está en el canal.
    assert!(last_heard(&heard[0]).0 < 0.01);
    assert!(level(&heard[2].lock().unwrap()) == 0.0);

    // Ana se silencia: los demás lo ven y dejan de oírla.
    a.voice_set(Some(true), None).unwrap();
    eventually("se ve a Ana silenciada y sin hablar", || async {
        c.voice()
            .participants
            .iter()
            .any(|p| p.id == a_id && p.muted)
            && !b.voice().participants.iter().any(|p| p.speaking)
    })
    .await;
    tokio::time::sleep(Duration::from_millis(900)).await;
    assert!(last_heard(&heard[1]).0 < 0.01);

    // Vuelve a hablar y se la oye otra vez.
    a.voice_set(Some(false), None).unwrap();
    eventually("Beto vuelve a oír a Ana", || async {
        last_heard(&heard[1]).0 > 0.1
    })
    .await;

    // Beto se ensordece: sigue en el canal pero no le suena nada.
    b.voice_set(None, Some(true)).unwrap();
    tokio::time::sleep(Duration::from_millis(900)).await;
    assert!(last_heard(&heard[1]).0 < 0.01);
    assert!(
        a.voice()
            .participants
            .iter()
            .any(|p| p.id == b_id && p.deafened && p.muted)
    );

    // Al salir o desconectarse, desaparecen del canal.
    a.voice_leave().unwrap();
    eventually("Ana ya no está en el canal", || async {
        [&a, &b, &c].iter().all(|n| inside(n) == [b_id.clone()])
    })
    .await;
    b.shutdown().await;
    eventually("Beto desaparece al desconectarse", || async {
        inside(&a).is_empty() && inside(&c).is_empty()
    })
    .await;

    // Los dispositivos elegidos se recuerdan.
    let devices = a.audio_devices().unwrap();
    assert_eq!(devices.inputs, ["Micro de prueba"]);
    assert!(devices.input.is_none());
    a.set_audio_devices(Some("Micro de prueba"), None).unwrap();
    assert_eq!(
        a.audio_devices().unwrap().input.as_deref(),
        Some("Micro de prueba")
    );
}

/// Quitar un servidor de mi lista es cosa mía: no avisa ni cuenta como
/// pendiente, pero sigue llegando todo y los demás no notan nada.
#[tokio::test(flavor = "multi_thread")]
async fn quitar_un_servidor_de_mi_lista() {
    let dirs = [TempDir::new().unwrap(), TempDir::new().unwrap()];
    let a = start(&dirs[0], "Ana").await;
    let b = start(&dirs[1], "Beto").await;
    let server = a.create_server("Amigos").unwrap();
    let other = a.create_server("Otro").unwrap();
    let general = a.channels(&server).unwrap()[0].id.clone();
    let invite = a.create_invite(&server, None, None).await.unwrap();
    b.join_server(&invite).await.unwrap();
    eventually("entra", || async {
        a.members(&server).is_ok_and(|m| m.len() == 2)
            && b.members(&server).is_ok_and(|m| m.len() == 2)
    })
    .await;
    let ids = |n: &Node| -> Vec<String> {
        n.servers().unwrap().into_iter().map(|s| s.id).collect()
    };

    // La dueña, que además lo aloja, también puede.
    a.set_server_hosted(&server, true).unwrap();
    let mut events = a.subscribe();
    a.set_server_hidden(&server, true).unwrap();
    assert_eq!(ids(&a), vec![other.clone()]);
    let hidden = a.hidden_servers().unwrap();
    assert_eq!(hidden.len(), 1);
    assert_eq!(hidden[0].name, "Amigos");
    assert!(hidden[0].is_owner && hidden[0].hosted_here);

    // Beto no nota nada, y lo que escribe sigue llegando, sin avisos.
    assert_eq!(ids(&b), vec![server.clone()]);
    assert_eq!(b.servers().unwrap()[0].owner, a.me().unwrap().id);
    b.send_message(&server, Some(&general), "hola", None).unwrap();
    eventually("llega por debajo", || async {
        texts(&a, &server, Some(&general)) == ["hola"]
    })
    .await;
    assert!(a.inbox().unwrap().iter().all(|e| e.chat != server));
    while let Ok(event) = events.try_recv() {
        assert!(!matches!(event, NodeEvent::Message { .. } | NodeEvent::Mentioned { .. }));
    }

    // Se recuerda al volver a abrir.
    a.shutdown().await;
    drop(a);
    let a = start(&dirs[0], "Ana").await;
    assert_eq!(ids(&a), vec![other.clone()]);

    // Al devolverlo está completo, con lo nuevo por leer y los avisos.
    a.set_server_hidden(&server, false).unwrap();
    assert_eq!(ids(&a).len(), 2);
    assert!(a.hidden_servers().unwrap().is_empty());
    assert!(a.inbox().unwrap().iter().any(|e| e.chat == server));
    let events = Mutex::new(a.subscribe());
    eventually("se reconectan", || async {
        b.send_message(&server, Some(&general), "otra", None).unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
        let mut seen = false;
        while let Ok(event) = events.lock().unwrap().try_recv() {
            seen |= matches!(event, NodeEvent::Message { .. });
        }
        seen
    })
    .await;

    // Usar una invitación también lo devuelve.
    b.set_server_hidden(&server, true).unwrap();
    assert!(ids(&b).is_empty());
    let invite = a.create_invite(&server, None, None).await.unwrap();
    b.join_server(&invite).await.unwrap();
    assert_eq!(ids(&b), vec![server.clone()]);
    assert!(b.set_server_hidden("00", true).is_err());

    a.shutdown().await;
    b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn encuestas() {
    let (da, db) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let a = start(&da, "Ana").await;
    let b = start(&db, "Beto").await;
    b.add_contact(&a.friend_code().await).unwrap();
    let chat = b.contacts().unwrap()[0].chat.clone();
    b.send_message(&chat, None, "hola", None).unwrap();
    eventually("Ana recibe el saludo", || async {
        a.contacts().unwrap().len() == 1 && texts(&a, &chat, None) == ["hola"]
    })
    .await;

    // Una encuesta necesita pregunta y al menos dos opciones distintas.
    let options = |list: &[&str]| list.iter().map(|o| o.to_string()).collect::<Vec<_>>();
    assert!(a.send_poll(&chat, None, "¿Dónde?", &options(&["Bar"]), false).is_err());
    assert!(a.send_poll(&chat, None, "¿Dónde?", &options(&["Bar", "Bar"]), false).is_err());
    assert!(a.send_poll(&chat, None, " ", &options(&["Bar", "Casa"]), false).is_err());
    a.send_poll(&chat, None, "¿Dónde quedamos?", &options(&["Bar", "Casa", "Parque"]), false)
        .unwrap();

    let poll = |node: &Node| {
        node.messages(&chat, None, None, 10)
            .unwrap()
            .into_iter()
            .find(|m| m.poll.is_some())
    };
    // Votos de cada opción y cuáles son míos, visto desde un nodo.
    let tally = |node: &Node| {
        let p = poll(node).unwrap().poll.unwrap();
        (
            p.options.iter().map(|o| o.votes).collect::<Vec<_>>(),
            p.options.iter().map(|o| o.mine).collect::<Vec<_>>(),
            p.voters,
            p.closed,
        )
    };
    eventually("Beto recibe la encuesta", || async { poll(&b).is_some() }).await;
    let msg = poll(&b).unwrap();
    assert_eq!(msg.text, "¿Dónde quedamos?");
    assert_eq!(msg.author_name, "Ana");
    let id = msg.id.clone();
    assert_eq!(tally(&b), (vec![0, 0, 0], vec![false; 3], 0, false));
    // En la lista de conversaciones sale como encuesta.
    let last = b.inbox().unwrap().into_iter().find(|i| i.chat == chat).unwrap();
    assert_eq!(last.last.unwrap().attachment, Some("poll"));

    // Solo se elige una, y tiene que existir.
    assert!(b.vote_poll(&chat, &id, &[0, 1]).is_err());
    assert!(b.vote_poll(&chat, &id, &[3]).is_err());
    b.vote_poll(&chat, &id, &[1]).unwrap();
    a.vote_poll(&chat, &id, &[1]).unwrap();
    eventually("los dos ven dos votos a Casa", || async {
        tally(&a) == (vec![0, 2, 0], vec![false, true, false], 2, false)
            && tally(&b) == (vec![0, 2, 0], vec![false, true, false], 2, false)
    })
    .await;
    let seen = poll(&a).unwrap().poll.unwrap();
    assert_eq!(seen.options[1].voters.len(), 2);
    assert!(seen.options[1].voters.contains(&"Beto".to_string()));

    // Beto cambia de opinión y Ana retira su voto.
    b.vote_poll(&chat, &id, &[2]).unwrap();
    a.vote_poll(&chat, &id, &[]).unwrap();
    eventually("queda un voto a Parque", || async {
        tally(&a) == (vec![0, 0, 1], vec![false; 3], 1, false)
            && tally(&b) == (vec![0, 0, 1], vec![false, false, true], 1, false)
    })
    .await;

    // La pregunta no se edita, y solo quien la hizo la cierra.
    a.edit_message(&chat, &id, "otra pregunta").ok();
    assert!(b.close_poll(&chat, &id).is_err());
    a.close_poll(&chat, &id).unwrap();
    eventually("Beto la ve cerrada", || async { tally(&b).3 }).await;
    assert_eq!(poll(&b).unwrap().text, "¿Dónde quedamos?");
    assert!(b.vote_poll(&chat, &id, &[0]).is_err());
    assert_eq!(tally(&a), (vec![0, 0, 1], vec![false; 3], 1, true));

    // Con varias opciones se pueden marcar varias.
    a.send_poll(&chat, None, "¿Qué llevo?", &options(&["Pan", "Vino"]), true)
        .unwrap();
    eventually("llega la segunda", || async {
        b.messages(&chat, None, None, 10).unwrap().iter().filter(|m| m.poll.is_some()).count() == 2
    })
    .await;
    let second = b.messages(&chat, None, None, 10).unwrap().pop().unwrap();
    b.vote_poll(&chat, &second.id, &[0, 1]).unwrap();
    eventually("Ana ve los dos votos de Beto", || async {
        let p = a.messages(&chat, None, None, 10).unwrap().pop().unwrap().poll.unwrap();
        p.options.iter().map(|o| o.votes).collect::<Vec<_>>() == [1, 1] && p.voters == 1
    })
    .await;

    // Al borrarla desaparece para los dos.
    a.delete_message(&chat, &id).unwrap();
    eventually("Beto ya no ve la primera", || async {
        b.messages(&chat, None, None, 10).unwrap().iter().all(|m| m.id != id)
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn moderacion_y_eliminar_el_servidor() {
    let dirs = [
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
    ];
    let a = start(&dirs[0], "Ana").await;
    let b = start(&dirs[1], "Beto").await;
    let c = start(&dirs[2], "Caro").await;
    let (a_id, b_id, c_id) = (a.me().unwrap().id, b.me().unwrap().id, c.me().unwrap().id);

    let server = a.create_server("Amigos").unwrap();
    let general = a.channels(&server).unwrap()[0].id.clone();
    let invite = a.create_invite(&server, None, None).await.unwrap();
    b.join_server(&invite).await.unwrap();
    c.join_server(&invite).await.unwrap();
    eventually("son tres", || async {
        [&a, &b, &c]
            .iter()
            .all(|n| n.members(&server).is_ok_and(|m| m.len() == 3))
    })
    .await;
    a.set_admin(&server, &b_id, true).unwrap();
    eventually("Beto es administrador para todos", || async {
        [&a, &b, &c].iter().all(|n| {
            n.members(&server)
                .unwrap()
                .iter()
                .any(|m| m.id == b_id && m.is_admin)
        })
    })
    .await;

    let all = |text: &'static [&'static str]| {
        let (a, b, c, server, general) = (&a, &b, &c, &server, &general);
        async move {
            [a, b, c]
                .iter()
                .all(|n| texts(n, server, Some(general)) == text)
        }
    };
    let id_of = |node: &Node, text: &str| {
        node.messages(&server, Some(&general), None, 50)
            .unwrap()
            .into_iter()
            .find(|m| m.text == text)
            .unwrap()
            .id
    };

    // Un administrador quita el mensaje de otro; un miembro corriente no,
    // y lo de la dueña solo lo quita ella.
    a.send_message(&server, Some(&general), "normas", None).unwrap();
    c.send_message(&server, Some(&general), "spam", None).unwrap();
    eventually("llegan los dos", || all(&["normas", "spam"])).await;
    assert!(c.delete_message(&server, &id_of(&c, "normas")).is_err());
    assert!(b.delete_message(&server, &id_of(&b, "normas")).is_err());
    b.delete_message(&server, &id_of(&b, "spam")).unwrap();
    eventually("el spam desaparece para todos", || all(&["normas"])).await;
    b.send_message(&server, Some(&general), "de Beto", None).unwrap();
    eventually("llega lo de Beto", || all(&["normas", "de Beto"])).await;
    a.delete_message(&server, &id_of(&a, "de Beto")).unwrap();
    eventually("la dueña quita lo del administrador", || all(&["normas"])).await;

    // Silenciar: lo hace quien modera, nunca a la dueña.
    assert!(c.silence_member(&server, &b_id, Some(60)).is_err());
    assert!(b.silence_member(&server, &a_id, Some(60)).is_err());
    b.silence_member(&server, &c_id, Some(3600)).unwrap();
    eventually("Caro se sabe silenciada", || async {
        let mine = c.servers().unwrap()[0].clone();
        mine.silenced
            && mine.silenced_until.is_some()
            && a.members(&server)
                .unwrap()
                .iter()
                .any(|m| m.id == c_id && m.silenced)
    })
    .await;
    assert!(c.send_message(&server, Some(&general), "no debería", None).is_err());
    let voice = a.create_channel(&server, "sala", ChannelKind::Voice).unwrap();
    eventually("Caro ve la sala", || async {
        c.channels(&server).unwrap().len() == 2
    })
    .await;
    assert!(c.voice_join(&server, &voice).is_err());
    a.silence_member(&server, &c_id, Some(0)).unwrap();
    eventually("Caro vuelve a poder escribir", || async {
        !c.servers().unwrap()[0].silenced
    })
    .await;
    c.send_message(&server, Some(&general), "ya puedo", None).unwrap();
    eventually("y se lee", || all(&["normas", "ya puedo"])).await;
    // Sin límite, hasta que se levante.
    a.silence_member(&server, &c_id, None).unwrap();
    eventually("silenciada sin fecha", || async {
        let mine = c.servers().unwrap()[0].clone();
        mine.silenced && mine.silenced_until.is_none()
    })
    .await;
    a.silence_member(&server, &c_id, Some(0)).unwrap();

    // Vetar: solo la dueña. Quien está vetado sale y no entra ni con
    // invitación, hasta que se le levante el veto.
    assert!(b.ban_member(&server, &c_id).is_err());
    a.ban_member(&server, &c_id).unwrap();
    eventually("Caro queda fuera", || async {
        c.servers().unwrap().is_empty()
            && [&a, &b]
                .iter()
                .all(|n| n.members(&server).unwrap().len() == 2)
    })
    .await;
    assert_eq!(a.bans(&server).unwrap()[0].id, c_id);
    assert_eq!(b.bans(&server).unwrap().len(), 1);
    let again = b.create_invite(&server, None, None).await.unwrap();
    assert!(matches!(
        c.join_server(&again).await,
        Err(Error::JoinDenied)
    ));
    assert!(c.servers().unwrap().is_empty());
    assert_eq!(a.members(&server).unwrap().len(), 2);
    a.unban_member(&server, &c_id).unwrap();
    eventually("a Beto le llega que ya no está vetada", || async {
        b.bans(&server).unwrap().is_empty()
    })
    .await;
    assert_eq!(a.members(&server).unwrap().len(), 2);
    c.join_server(&again).await.unwrap();
    eventually("Caro vuelve a entrar", || async {
        [&a, &b, &c]
            .iter()
            .all(|n| n.members(&server).is_ok_and(|m| m.len() == 3))
    })
    .await;

    // Eliminar el servidor: solo la dueña, y desaparece para todos,
    // también para quien estaba desconectado.
    assert!(b.delete_server(&server).is_err());
    c.shutdown().await;
    drop(c);
    a.delete_server(&server).unwrap();
    eventually("desaparece para Ana y Beto", || async {
        a.servers().unwrap().is_empty() && b.servers().unwrap().is_empty()
    })
    .await;
    // Sin palabras solo se esconde: lo escrito se guarda 30 días.
    let c = start(&dirs[2], "Caro").await;
    eventually("Caro se entera al volver", || async {
        c.servers().unwrap().is_empty()
    })
    .await;
    assert!(b.join_server(&again).await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn arrobas_y_menciones() {
    let dirs = [
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
    ];
    let a = start(&dirs[0], "Ana").await;
    let b = start(&dirs[1], "Álvaro").await;
    let c = start(&dirs[2], "Alvaro").await;
    let (b_id, c_id) = (b.me().unwrap().id, c.me().unwrap().id);
    // Sin elegirlo, el @ sale del nombre.
    assert_eq!(b.me().unwrap().handle, "alvaro");
    assert!(!b.me().unwrap().handle_set);

    let server = a.create_server("Amigos").unwrap();
    let general = a.channels(&server).unwrap()[0].id.clone();
    let invite = a.create_invite(&server, None, None).await.unwrap();
    b.join_server(&invite).await.unwrap();
    eventually("entra el primero", || async {
        a.members(&server).is_ok_and(|m| m.len() == 2)
    })
    .await;
    c.join_server(&invite).await.unwrap();
    eventually("son tres", || async {
        [&a, &b, &c]
            .iter()
            .all(|n| n.members(&server).is_ok_and(|m| m.len() == 3))
    })
    .await;

    // Cómo ve `node` el @ de `id`: el texto, si está repetido y si lo puso
    // la dueña.
    let seen = |node: &Node, id: &str| {
        let m = node
            .members(&server)
            .unwrap()
            .into_iter()
            .find(|m| m.id == id)
            .unwrap();
        (m.handle, m.handle_clash, m.handle_fixed)
    };
    let everyone_sees = |id: &'static str, handle: String, clash: bool, fixed: bool| {
        let (a, b, c, seen) = (&a, &b, &c, &seen);
        async move {
            [a, b, c]
                .iter()
                .all(|n| seen(n, id) == (handle.clone(), clash, fixed))
        }
    };
    let (b_id, c_id): (&'static str, &'static str) = (b_id.leak(), c_id.leak());
    let marked = |id: &str| format!("alvaro#{}", &id[..4]);

    // Dos con el mismo @: lo conserva quien entró antes; al otro se le ve
    // con la marca de su clave, y lo sabe.
    eventually("el primero lo conserva", || {
        everyone_sees(b_id, "alvaro".into(), false, false)
    })
    .await;
    eventually("el segundo queda marcado", || {
        everyone_sees(c_id, marked(c_id), true, false)
    })
    .await;
    assert!(c.servers().unwrap()[0].handle_clash);
    assert!(!b.servers().unwrap()[0].handle_clash);

    // Elegir el que ya tenía no cambia nada: sigue siendo de quien llegó
    // antes. Los reservados y los demasiado cortos no valen.
    assert!(c.set_handle("Todos").is_err());
    assert!(c.set_handle("al").is_err());
    c.set_handle("@Alvaro").unwrap();
    assert!(c.me().unwrap().handle_set);
    assert!(seen(&a, b_id) == ("alvaro".into(), false, false));
    assert!(seen(&a, c_id) == (marked(c_id), true, false));

    // La dueña le pone otro al repetido, solo en su servidor.
    assert!(b.set_member_handle(&server, c_id, "alvaro_c").is_err());
    assert!(a.set_member_handle(&server, b_id, "otro").is_err());
    assert!(a.set_member_handle(&server, c_id, "alvaro").is_err());
    a.set_member_handle(&server, c_id, "alvaro_c").unwrap();
    eventually("vale el que puso la dueña", || {
        everyone_sees(c_id, "alvaro_c".into(), false, true)
    })
    .await;
    assert_eq!(c.me().unwrap().handle, "alvaro");
    assert!(!c.servers().unwrap()[0].handle_clash);
    // Si él elige otro, vuelve a mandar el suyo.
    c.set_handle("caro").unwrap();
    eventually("vale el que eligió después", || {
        everyone_sees(c_id, "caro".into(), false, false)
    })
    .await;
    // Quien deja libre un @ y lo vuelve a pedir se pone a la cola.
    b.set_handle("beto").unwrap();
    eventually("Beto cambia el suyo", || {
        everyone_sees(b_id, "beto".into(), false, false)
    })
    .await;

    // Menciones: a alguien y a todos.
    let mention = |start: u16, len: u16, who: Option<&str>| Mention {
        start,
        len,
        who: who.map(|id| {
            data_encoding::HEXLOWER
                .decode(id.as_bytes())
                .unwrap()
                .try_into()
                .unwrap()
        }),
    };
    let last = |node: &Node| {
        node.messages(&server, Some(&general), None, 10)
            .unwrap()
            .pop()
    };
    a.send_message_with(
        &server,
        Some(&general),
        "hola @beto y @todos",
        None,
        None,
        &[mention(5, 5, Some(b_id)), mention(13, 6, None)],
    )
    .unwrap();
    eventually("a Beto le consta la mención", || async {
        last(&b).is_some_and(|m| {
            m.mentions_me
                && m.mentions.len() == 2
                && m.mentions[0].id.as_deref() == Some(b_id)
                && m.mentions[1].id.is_none()
        })
    })
    .await;
    eventually("a Caro le llega por ser a todos", || async {
        last(&c).is_some_and(|m| m.mentions_me && !m.mentions[0].me && m.mentions[1].me)
    })
    .await;
    assert!(!last(&a).unwrap().mentions_me);
    let pending = b
        .inbox()
        .unwrap()
        .into_iter()
        .find(|e| e.chat == server)
        .unwrap();
    assert_eq!((pending.unread, pending.mentions), (1, 1));

    // Al editar, las menciones del texto anterior dejan de valer.
    let id = last(&a).unwrap().id;
    a.edit_message(&server, &id, "hola a nadie").unwrap();
    eventually("sin menciones tras editar", || async {
        last(&b).is_some_and(|m| m.text == "hola a nadie" && m.mentions.is_empty() && !m.mentions_me)
    })
    .await;

    // Mencionar a todos es cosa de quien modera; a alguien de fuera o un
    // tramo que no cabe, tampoco vale.
    c.send_message_with(
        &server,
        Some(&general),
        "@todos mirad",
        None,
        None,
        &[mention(0, 6, None), mention(7, 50, Some(b_id))],
    )
    .unwrap();
    eventually("llega sin menciones", || async {
        last(&a).is_some_and(|m| m.text == "@todos mirad" && m.mentions.is_empty())
    })
    .await;

    // Buscar por @ entre la gente de mis servidores y añadirla sin código.
    assert!(c.find_people("@nadie").unwrap().is_empty());
    let found = c.find_people("@Beto").unwrap();
    assert_eq!(found.len(), 1);
    assert!(found[0].exact && !found[0].is_contact);
    assert_eq!(found[0].servers, ["Amigos"]);
    assert_eq!(c.find_people(&format!("be#{}", &b_id[..4])).unwrap().len(), 1);
    assert!(c.find_people("beto#zzzz").unwrap().is_empty());
    assert!(c.add_person(c_id).is_err());
    let chat = c.add_person(b_id).unwrap();
    assert!(c.find_people("beto").unwrap()[0].is_contact);
    c.send_message(&chat, None, "hola, soy el otro Álvaro", None)
        .unwrap();
    eventually("Beto recibe el mensaje directo", || async {
        b.contacts()
            .unwrap()
            .iter()
            .any(|p| p.id == c_id && p.handle == "caro")
            && texts(&b, &chat, None) == ["hola, soy el otro Álvaro"]
    })
    .await;
    assert_eq!(c.contacts().unwrap()[0].handle, "beto");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_que_juega_cada_uno() {
    let (da, db, dc) = (TempDir::new().unwrap(), TempDir::new().unwrap(), TempDir::new().unwrap());
    let a = start(&da, "Ana").await;
    let b = start(&db, "Beto").await;
    b.add_contact(&a.friend_code().await).unwrap();
    let ana = || b.contacts().unwrap().remove(0);
    eventually("Beto ve a Ana conectada", || async { ana().online }).await;
    assert_eq!(ana().activity, None);

    // Ana abre un juego: Beto lo ve en sus contactos y en el servidor.
    let server = a.create_server("Los del viernes").unwrap();
    b.join_server(&a.create_invite(&server, None, None).await.unwrap())
        .await
        .unwrap();
    a.set_playing(Some("Hades  II\n")).unwrap();
    let mine = a.me().unwrap().activity.expect("Ana ve su propio juego");
    assert_eq!(mine.name, "Hades  II\n");
    eventually("Beto ve a qué juega Ana", || async {
        ana().activity.is_some_and(|g| g.name == "Hades II" && g.since == mine.since)
    })
    .await;
    let playing = |node: &Node, name: &str| {
        let members = node.members(&server).unwrap_or_default();
        let member = members.into_iter().find(|m| m.name == name);
        member.and_then(|m| m.activity).map(|g| g.name)
    };
    eventually("también entre los miembros", || async {
        playing(&b, "Ana").as_deref() == Some("Hades II")
    })
    .await;
    assert_eq!(playing(&a, "Ana").as_deref(), Some("Hades  II\n"));
    assert_eq!(playing(&a, "Beto"), None);

    // En Inicio sale quién juega, con dónde se le conoce.
    let now = b.playing_now().unwrap();
    assert_eq!(now.len(), 1);
    assert_eq!((now[0].name.as_str(), now[0].game.as_str()), ("Ana", "Hades II"));
    assert_eq!(now[0].servers, ["Los del viernes"]);
    assert_eq!(now[0].chat.as_deref(), Some(ana().chat.as_str()));
    assert!(a.playing_now().unwrap().is_empty(), "yo no salgo en mi lista");

    // Mientras sigue el mismo juego, cuenta desde que se abrió.
    tokio::time::sleep(Duration::from_millis(5)).await;
    a.set_playing(Some("Hades  II\n")).unwrap();
    assert_eq!(a.me().unwrap().activity.unwrap().since, mine.since);

    // Quien llega después también se entera.
    let c = start(&dc, "Carla").await;
    c.add_contact(&a.friend_code().await).unwrap();
    eventually("Carla ve el juego al conectar", || async {
        c.contacts().unwrap()[0].activity.is_some()
    })
    .await;

    // Invisible, nadie ve a qué juega; al volver, sí.
    a.set_status("invisible", "").unwrap();
    assert_eq!(a.me().unwrap().activity, None);
    assert!(a.games().unwrap().playing.is_some(), "se sigue detectando");
    a.set_status("online", "").unwrap();
    eventually("Beto vuelve a ver el juego", || async {
        ana().online && ana().activity.is_some()
    })
    .await;

    // Con el ajuste apagado no se enseña nada.
    assert!(a.games().unwrap().enabled);
    a.set_game_activity(false).unwrap();
    assert!(!a.games().unwrap().enabled);
    eventually("Beto deja de ver el juego", || async { ana().activity.is_none() }).await;
    a.set_playing(Some("Hades II")).unwrap();
    assert_eq!(a.me().unwrap().activity, None);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(ana().activity, None);
    a.set_game_activity(true).unwrap();
    eventually("y lo vuelve a ver al encenderlo", || async { ana().activity.is_some() }).await;

    // Al cerrar el juego desaparece, y al desconectarse no queda nada.
    a.set_playing(None).unwrap();
    eventually("Ana ya no juega", || async {
        ana().activity.is_none() && c.contacts().unwrap()[0].activity.is_none()
    })
    .await;
    b.set_playing(Some("Celeste")).unwrap();
    eventually("Ana ve a qué juega Beto", || async {
        playing(&a, "Beto").as_deref() == Some("Celeste")
    })
    .await;
    b.shutdown().await;
    eventually("Beto se fue y su juego con él", || async { playing(&a, "Beto").is_none() }).await;

    // Juegos añadidos a mano.
    assert!(a.add_game(" ", "juego.exe").is_err());
    assert!(a.add_game("Juego", "/usr/bin/juego").is_err());
    a.add_game("Mi  juego", "juego.exe").unwrap();
    a.add_game("Mi juego 2", "JUEGO.EXE").unwrap();
    a.add_game("Otro", "otro").unwrap();
    let manual = a.games().unwrap().manual;
    assert_eq!(manual.len(), 2, "el mismo programa no se repite");
    assert_eq!((manual[0].name.as_str(), manual[0].exe.as_str()), ("Mi juego 2", "JUEGO.EXE"));
    a.remove_game("JUEGO.EXE").unwrap();
    assert_eq!(a.games().unwrap().manual.len(), 1);
    assert!(!a.games().unwrap().available);

    for n in [a, c] {
        n.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn conversaciones_dentro_de_un_mensaje() {
    let dirs = [
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
    ];
    let a = start(&dirs[0], "Ana").await;
    let b = start(&dirs[1], "Beto").await;
    let c = start(&dirs[2], "Carla").await;

    let server = a.create_server("Amigos").unwrap();
    let general = a.channels(&server).unwrap()[0].id.clone();
    let ch = Some(general.as_str());
    let invite = a.create_invite(&server, None, None).await.unwrap();
    b.join_server(&invite).await.unwrap();
    c.join_server(&invite).await.unwrap();
    for node in [&a, &b, &c] {
        node.mark_read(&server, ch).unwrap();
    }

    a.send_message(&server, ch, "¿quedamos el viernes?", None)
        .unwrap();
    eventually("llega la pregunta", || async {
        texts(&b, &server, ch).len() == 1 && texts(&c, &server, ch).len() == 1
    })
    .await;
    let root = a.messages(&server, ch, None, 10).unwrap().remove(0);
    assert!(root.thread.is_none() && root.thread_root.is_none());
    let root_of = |node: &Node| {
        node.messages(&server, ch, None, 10)
            .unwrap()
            .into_iter()
            .find(|m| m.id == root.id)
    };
    let thread = |node: &Node| -> Vec<String> {
        node.thread(&server, &root.id)
            .unwrap()
            .into_iter()
            .map(|m| m.text)
            .collect()
    };
    let unread = |node: &Node| {
        node.inbox()
            .unwrap()
            .into_iter()
            .find(|i| i.chat == server)
            .map_or(0, |i| i.unread)
    };

    // Beto contesta dentro del mensaje: no sale en el chat, sino colgado.
    b.send_message_with(&server, ch, "yo puedo", None, Some(&root.id), &[])
        .unwrap();
    eventually("a Ana le llega la conversación", || async {
        thread(&a) == ["yo puedo"] && thread(&c) == ["yo puedo"]
    })
    .await;
    assert_eq!(texts(&a, &server, ch), ["¿quedamos el viernes?"]);
    let inside = a.thread(&server, &root.id).unwrap().remove(0);
    assert_eq!(inside.thread_root.as_deref(), Some(root.id.as_str()));

    // A Ana, que escribió el mensaje, le cuenta como algo por leer; a
    // Carla, que no ha dicho nada ahí, solo le sube el contador.
    let (ana, beto, carla) = (
        root_of(&a).unwrap().thread.unwrap(),
        root_of(&b).unwrap().thread.unwrap(),
        root_of(&c).unwrap().thread.unwrap(),
    );
    assert_eq!((ana.count, ana.unread, ana.involved), (1, 1, true));
    assert_eq!((beto.count, beto.unread, beto.involved), (1, 0, true));
    assert_eq!((carla.count, carla.unread, carla.involved), (1, 1, false));
    assert_eq!(unread(&a), 1);
    assert_eq!(unread(&c), 1, "a Carla solo le cuenta la pregunta");
    a.mark_thread_read(&server, &root.id).unwrap();
    assert_eq!(root_of(&a).unwrap().thread.unwrap().unread, 0);

    // Dentro se cita, y lo que se escribe ahí hace partícipe.
    c.send_message_with(&server, ch, "¿a qué hora?", Some(&inside.id), Some(&root.id), &[])
        .unwrap();
    eventually("llega la respuesta de Carla", || async {
        thread(&a) == ["yo puedo", "¿a qué hora?"]
    })
    .await;
    let quoted = a.thread(&server, &root.id).unwrap().remove(1);
    assert_eq!(quoted.reply_to.unwrap().text, "yo puedo");
    assert!(root_of(&c).unwrap().thread.unwrap().involved);

    // Una conversación no abre otra, ni cuelga de un mensaje de otro canal.
    assert!(
        a.send_message_with(&server, ch, "no", None, Some(&inside.id), &[])
            .is_err()
    );
    let other = a.create_channel(&server, "otro", ChannelKind::Text).unwrap();
    assert!(
        a.send_message_with(&server, Some(&other), "no", None, Some(&root.id), &[])
            .is_err()
    );

    // Se busca también en las conversaciones, y de ahí se salta al mensaje
    // del que cuelgan.
    let found = b.search(&server, ch, "hora", None, 10).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].thread_root.as_deref(), Some(root.id.as_str()));
    let around = b.messages_from(&server, ch, &found[0].id, 5).unwrap();
    assert_eq!(around.len(), 1);
    assert_eq!(around[0].id, root.id);

    // Borrar un mensaje de dentro baja el contador; borrar el de arriba se
    // lleva la conversación entera.
    b.delete_message(&server, &inside.id).unwrap();
    eventually("se va el mensaje de Beto", || async {
        thread(&a) == ["¿a qué hora?"]
    })
    .await;
    assert_eq!(root_of(&a).unwrap().thread.unwrap().count, 1);
    a.delete_message(&server, &root.id).unwrap();
    eventually("se va todo", || async {
        texts(&c, &server, ch).is_empty() && thread(&c).is_empty()
    })
    .await;
    assert!(b.search(&server, ch, "hora", None, 10).unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn el_dueno_reparte_tareas() {
    let dirs = [
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
    ];
    let a = start(&dirs[0], "Ana").await;
    let b = start(&dirs[1], "Beto").await;
    let c = start(&dirs[2], "Caro").await;
    let (b_id, c_id) = (b.me().unwrap().id, c.me().unwrap().id);

    let server = a.create_server("Empresa").unwrap();
    let general = a.channels(&server).unwrap()[0].id.clone();
    for n in [&b, &c] {
        let invite = a.create_invite(&server, None, None).await.unwrap();
        n.join_server(&invite).await.unwrap();
    }
    eventually("entran los dos", || async {
        b.servers().unwrap().len() == 1
            && c.servers().unwrap().len() == 1
            && a.members(&server).unwrap().len() == 3
    })
    .await;
    let tasks = |n: &Node| n.tasks(&server, Some(&general)).unwrap();

    // La lista la activa y la lleva el dueño.
    assert!(b.add_tasks(&server, Some(&general)).is_err());
    a.add_tasks(&server, Some(&general)).unwrap();
    eventually("todos ven la lista", || async {
        [&b, &c].iter().all(|n| {
            n.artifacts(&server, Some(&general))
                .unwrap()
                .contains(&"tasks".to_string())
        })
    })
    .await;
    assert!(b.task_add(&server, Some(&general), "Colarme", "", &b_id).is_err());
    let task = a
        .task_add(&server, Some(&general), "Cerrar las cuentas", "Antes del viernes", &b_id)
        .unwrap();
    eventually("a Beto le llega su tarea", || async {
        let (mine, theirs) = (tasks(&b), tasks(&c));
        mine.len() == 1
            && mine[0].mine
            && !mine[0].done
            && mine[0].assignee_name == "Beto"
            && theirs.len() == 1
            && !theirs[0].mine
    })
    .await;

    // La marca quien la tiene; los demás no.
    assert!(c.task_done(&server, &task, true).is_err());
    b.task_done(&server, &task, true).unwrap();
    eventually("Ana la ve hecha", || async { tasks(&a)[0].done }).await;

    // De la tarea cuelga una conversación, que no sale en el canal.
    b.send_message_with(&server, Some(&general), "¿las del trimestre?", None, Some(&task), &[])
        .unwrap();
    eventually("Ana ve la pregunta en la tarea", || async {
        tasks(&a)[0]
            .thread
            .as_ref()
            .is_some_and(|t| t.count == 1 && t.unread == 1 && t.involved)
    })
    .await;
    assert_eq!(a.thread(&server, &task).unwrap()[0].text, "¿las del trimestre?");
    assert!(a.messages(&server, Some(&general), None, 10).unwrap().is_empty());
    assert_eq!(a.inbox().unwrap().iter().map(|i| i.unread).sum::<u32>(), 1);

    // Al pasarla a otra persona vuelve a estar por hacer.
    a.task_edit(&server, &task, "Cerrar las cuentas del trimestre", "", &c_id)
        .unwrap();
    eventually("ahora le toca a Caro", || async {
        let (old, new) = (tasks(&b), tasks(&c));
        !old[0].mine
            && new[0].mine
            && !new[0].done
            && new[0].title == "Cerrar las cuentas del trimestre"
            && new[0].note.is_empty()
    })
    .await;
    assert!(b.task_done(&server, &task, true).is_err());
    assert!(b.task_delete(&server, &task).is_err());

    // Al quitarla se va con su conversación.
    a.task_delete(&server, &task).unwrap();
    eventually("ya no está", || async {
        tasks(&b).is_empty() && tasks(&c).is_empty() && b.thread(&server, &task).unwrap().is_empty()
    })
    .await;

    a.shutdown().await;
    b.shutdown().await;
    c.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn el_conversor_se_activa_en_chats_y_servidores() {
    let dirs = [TempDir::new().unwrap(), TempDir::new().unwrap()];
    let a = start(&dirs[0], "Ana").await;
    let b = start(&dirs[1], "Beto").await;
    let server = a.create_server("Taller").unwrap();
    let general = a.channels(&server).unwrap()[0].id.clone();
    let sala = a.create_channel(&server, "sala", ChannelKind::Voice).unwrap();
    let invite = a.create_invite(&server, None, None).await.unwrap();
    b.join_server(&invite).await.unwrap();
    eventually("Beto entra", || async {
        b.channels(&server).is_ok_and(|c| c.len() == 2)
    })
    .await;
    // En un servidor lo activa su dueña, y solo en canales de texto.
    assert!(b.add_converter(&server, Some(&general)).is_err());
    assert!(a.add_converter(&server, Some(&sala)).is_err());
    let args = serde_json::json!({ "chat": server, "channel": general });
    friendzz_core::api::call(&a, "addConverter", args).await.unwrap();
    // Repetirlo no cambia nada, y convive con el tablero.
    a.add_converter(&server, Some(&general)).unwrap();
    a.add_board(&server, Some(&general)).unwrap();
    eventually("Beto ve el conversor y el tablero", || async {
        [&a, &b]
            .iter()
            .all(|n| n.artifacts(&server, Some(&general)).unwrap() == ["board", "converter"])
    })
    .await;

    // En una conversación directa, cualquiera de los dos.
    b.add_contact(&a.friend_code().await).unwrap();
    let chat = b.contacts().unwrap()[0].chat.clone();
    b.add_converter(&chat, None).unwrap();
    eventually("Ana lo ve en el chat", || async {
        a.artifacts(&chat, None).is_ok_and(|k| k == ["converter"])
    })
    .await;
    a.shutdown().await;
    b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn las_skills_de_la_wiki_se_guardan_exactas() {
    let dirs = [TempDir::new().unwrap(), TempDir::new().unwrap()];
    let a = start(&dirs[0], "Ana").await;
    let b = start(&dirs[1], "Beto").await;
    let server = a.create_server("Taller").unwrap();
    let general = a.channels(&server).unwrap()[0].id.clone();
    a.add_wiki(&server, Some(&general)).unwrap();
    let invite = a.create_invite(&server, None, None).await.unwrap();
    b.join_server(&invite).await.unwrap();
    let add = |kind: Option<&'static str>, text: String| {
        let args = serde_json::json!({
            "chat": server, "channel": general, "title": " Revisar ", "text": text, "kind": kind,
        });
        let a = &a;
        async move { friendzz_core::api::call(a, "wikiAdd", args).await }
    };
    let id = |v: serde_json::Value| v.as_str().unwrap().to_string();

    // Cabecera, tabuladores, saltos de Windows, código y espacios finales.
    let text = "\n---\nname: revisar\ndescription: Repasa el código\n---\n\n\tsangría  \r\n\n```sh\n  ls   \n\n\n```\n\n  \n";
    let skill = id(add(Some("skill"), text.into()).await.unwrap());
    let article = id(add(None, "  Un artículo.\n".into()).await.unwrap());
    let seen = |n: &Node, id: &str| {
        n.wiki_article(&server, id)
            .map(|w| (w.kind, w.title, w.body))
            .ok()
    };
    let exact = |text: &str| Some(("skill", "Revisar".to_string(), text.to_string()));
    eventually("llega exacta", || async { seen(&b, &skill) == exact(text) }).await;
    assert_eq!(seen(&a, &skill), exact(text));
    eventually("el artículo se recorta", || async {
        seen(&b, &article) == Some(("article", "Revisar".into(), "Un artículo.".into()))
    })
    .await;
    // La lista y la búsqueda dicen qué es cada cosa.
    let mut kinds: Vec<_> = b
        .wiki(&server, Some(&general), "")
        .unwrap()
        .into_iter()
        .map(|w| w.kind)
        .collect();
    kinds.sort();
    assert_eq!(kinds, ["article", "skill"]);
    let found = b.wiki(&server, Some(&general), "sangria").unwrap();
    assert_eq!((found.len(), found[0].kind), (1, "skill"));

    // Se vota y se edita como un artículo, y sigue siendo una skill.
    b.wiki_vote(&server, &skill, "up").unwrap();
    eventually("llega el voto", || async {
        a.wiki_article(&server, &skill).unwrap().up == 1
    })
    .await;
    assert!(b.wiki_edit(&server, &skill, "Mía", "Mía").is_err());
    // Cambiar solo los espacios del final también se guarda.
    let shorter = text.trim_end();
    a.wiki_edit(&server, &skill, "Revisar", shorter).unwrap();
    eventually("llega sin los espacios", || async {
        seen(&b, &skill) == exact(shorter)
    })
    .await;
    a.wiki_edit(&server, &skill, "Revisar", " # Otra\n").unwrap();
    eventually("llega el texto nuevo", || async {
        seen(&b, &skill) == exact(" # Otra\n")
    })
    .await;

    // El límite cuenta los espacios de los extremos.
    assert!(add(Some("skill"), format!("{}\n", "a".repeat(19_999))).await.is_ok());
    assert!(add(Some("skill"), format!("{}\n", "a".repeat(20_000))).await.is_err());
    assert!(add(Some("skill"), " \n ".into()).await.is_err());
    assert!(add(Some("receta"), "x".into()).await.is_err());

    a.wiki_delete(&server, &skill).unwrap();
    eventually("se borra para los dos", || async { seen(&b, &skill).is_none() }).await;
    a.shutdown().await;
    b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn la_wiki_valida_articulos_entre_todos() {
    let dirs = [
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
    ];
    let a = start(&dirs[0], "Ana").await;
    let b = start(&dirs[1], "Beto").await;
    let c = start(&dirs[2], "Caro").await;

    let server = a.create_server("Cocina").unwrap();
    let general = a.channels(&server).unwrap()[0].id.clone();
    for n in [&b, &c] {
        let invite = a.create_invite(&server, None, None).await.unwrap();
        n.join_server(&invite).await.unwrap();
    }
    eventually("entran los dos", || async {
        [&a, &b, &c]
            .iter()
            .all(|n| n.servers().unwrap().len() == 1 && n.members(&server).unwrap().len() == 3)
    })
    .await;
    let wiki = |n: &Node, query: &str| n.wiki(&server, Some(&general), query).unwrap();

    // La activa el dueño; escribe cualquiera.
    assert!(b.add_wiki(&server, Some(&general)).is_err());
    assert!(b.wiki_add(&server, Some(&general), "Colarme", "Sin wiki", false).is_err());
    a.add_wiki(&server, Some(&general)).unwrap();
    eventually("todos ven la wiki", || async {
        [&b, &c].iter().all(|n| {
            n.artifacts(&server, Some(&general))
                .unwrap()
                .contains(&"wiki".to_string())
        })
    })
    .await;
    assert!(b.wiki_add(&server, Some(&general), "", "Sin título", false).is_err());
    let slot = Mutex::new(String::new());
    eventually("Beto publica", || async {
        match b.wiki_add(
            &server,
            Some(&general),
            "Paella valenciana",
            "## Ingredientes\n\nArroz, pollo, conejo y **azafrán** de verdad.",
            false,
        ) {
            Ok(id) => {
                *slot.lock().unwrap() = id;
                true
            }
            Err(_) => false,
        }
    })
    .await;
    let paella = slot.into_inner().unwrap();
    a.wiki_add(&server, Some(&general), "Árbol de recetas", "Índice de todo lo demás.", false)
        .unwrap();
    eventually("llegan sin validar", || async {
        [&a, &b, &c].iter().all(|n| {
            let list = wiki(n, "");
            list.len() == 2
                && list[0].title == "Árbol de recetas"
                && list.iter().all(|w| w.status == "unverified" && w.need == 2 && w.body.is_empty())
        })
    })
    .await;
    assert_eq!(
        wiki(&c, "")[1].excerpt,
        "Ingredientes Arroz, pollo, conejo y azafrán de verdad."
    );

    // El buscador no mira acentos ni mayúsculas, y enseña dónde lo encontró.
    let found = wiki(&c, "AZAFRAN arroz");
    assert_eq!(found.len(), 1);
    assert!(found[0].excerpt.contains("azafrán"));
    assert_eq!(wiki(&c, "recetas")[0].title, "Árbol de recetas");
    assert!(wiki(&c, "sushi").is_empty());

    // Hace falta más de la mitad de los demás; lo propio no se vota.
    assert!(b.wiki_vote(&server, &paella, "up").is_err());
    a.wiki_vote(&server, &paella, "up").unwrap();
    eventually("con un voto no basta", || async {
        let w = b.wiki_article(&server, &paella).unwrap();
        w.up == 1 && w.status == "unverified"
    })
    .await;
    c.wiki_vote(&server, &paella, "up").unwrap();
    eventually("queda validado", || async {
        [&a, &b, &c].iter().all(|n| {
            let w = n.wiki_article(&server, &paella).unwrap();
            w.up == 2 && w.status == "validated" && !w.body.is_empty()
        })
    })
    .await;
    assert_eq!(c.wiki_article(&server, &paella).unwrap().my_vote, 1);

    // Un voto en contra resta: ya no hay ventaja suficiente.
    c.wiki_vote(&server, &paella, "down").unwrap();
    eventually("vuelve a estar sin validar", || async {
        let w = b.wiki_article(&server, &paella).unwrap();
        w.up == 1 && w.down == 1 && w.status == "unverified"
    })
    .await;

    // Al cambiar el texto, lo votado deja de contar.
    assert!(c.wiki_edit(&server, &paella, "Paella", "Con chorizo.").is_err());
    b.wiki_edit(&server, &paella, "Paella valenciana", "Con chorizo y guisantes.")
        .unwrap();
    eventually("se reinician los votos", || async {
        [&a, &c].iter().all(|n| {
            let w = n.wiki_article(&server, &paella).unwrap();
            w.up == 0 && w.down == 0 && w.my_vote == 0 && w.body == "Con chorizo y guisantes."
        })
    })
    .await;

    // Si la mayoría lo marca como falso, así queda.
    a.wiki_vote(&server, &paella, "down").unwrap();
    c.wiki_vote(&server, &paella, "down").unwrap();
    eventually("queda como falso", || async {
        b.wiki_article(&server, &paella).unwrap().status == "false"
    })
    .await;
    c.wiki_vote(&server, &paella, "none").unwrap();
    eventually("Caro retira lo dicho", || async {
        let w = b.wiki_article(&server, &paella).unwrap();
        w.down == 1 && w.status == "unverified"
    })
    .await;

    // Del artículo cuelga una conversación, que no sale en el canal.
    c.send_message_with(&server, Some(&general), "La paella no lleva chorizo", None, Some(&paella), &[])
        .unwrap();
    eventually("Beto ve la conversación", || async {
        b.wiki_article(&server, &paella)
            .unwrap()
            .thread
            .is_some_and(|t| t.count == 1 && t.unread == 1 && t.involved)
    })
    .await;
    assert_eq!(b.thread(&server, &paella).unwrap()[0].text, "La paella no lleva chorizo");
    assert!(b.messages(&server, Some(&general), None, 10).unwrap().is_empty());

    // Lo quita quien lo escribió o quien modera; los demás no.
    assert!(c.wiki_delete(&server, &paella).is_err());
    a.wiki_delete(&server, &paella).unwrap();
    eventually("ya no está", || async {
        [&b, &c].iter().all(|n| {
            wiki(n, "").len() == 1 && n.thread(&server, &paella).unwrap().is_empty()
        })
    })
    .await;

    a.shutdown().await;
    b.shutdown().await;
    c.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn el_dueno_decide_el_tamano_maximo_de_los_archivos() {
    const MB: u64 = 1024 * 1024;
    let dirs = [
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
    ];
    let a = start(&dirs[0], "Ana").await;
    let b = start(&dirs[1], "Beto").await;

    let server = a.create_server("Empresa").unwrap();
    let general = a.channels(&server).unwrap()[0].id.clone();
    let invite = a.create_invite(&server, None, None).await.unwrap();
    b.join_server(&invite).await.unwrap();
    eventually("Beto entra", || async { b.servers().unwrap().len() == 1 }).await;
    assert_eq!(a.servers().unwrap()[0].file_limit, 100 * MB);

    let big: Vec<u8> = (0..11 * MB as u32).map(|i| (i * 13 % 251) as u8).collect();
    let send = |data: &[u8], text: &str| {
        let upload = b.upload_begin().unwrap();
        b.upload_append(&upload, data).unwrap();
        b.send_file(
            &server,
            Some(&general),
            text,
            None,
            None,
            Attachment {
                upload: &upload,
                name: "copia.zip",
                mime: "application/zip",
                thumb: None,
                width: 0,
                height: 0,
            },
        )
    };
    let seen = |n: &Node| n.messages(&server, Some(&general), None, 10).unwrap().len();

    // Solo el dueño lo cambia, y solo a uno de los tamaños previstos.
    assert!(b.set_server_file_limit(&server, 10 * MB).is_err());
    assert!(a.set_server_file_limit(&server, 11 * MB).is_err());
    a.set_server_file_limit(&server, 10 * MB).unwrap();
    eventually("Beto ve el máximo nuevo", || async {
        b.servers().unwrap()[0].file_limit == 10 * MB
    })
    .await;
    assert!(send(&big, "no cabe").is_err());
    send(&big[..1000], "pequeño").unwrap();
    eventually("llega el pequeño", || async { seen(&a) == 1 }).await;

    // Al subirlo ya cabe.
    a.set_server_file_limit(&server, 500 * MB).unwrap();
    eventually("Beto ve el máximo subido", || async {
        b.servers().unwrap()[0].file_limit == 500 * MB
    })
    .await;
    send(&big, "ahora sí").unwrap();
    eventually("llega el grande", || async { seen(&a) == 2 }).await;
    assert!(b.server_storage(&server).unwrap() > 11 * MB);

    // Bajarlo no toca lo ya enviado, tampoco para quien entra después.
    a.set_server_file_limit(&server, 10 * MB).unwrap();
    eventually("Beto ve el máximo bajado", || async {
        b.servers().unwrap()[0].file_limit == 10 * MB
    })
    .await;
    assert!(send(&big, "otra vez no").is_err());
    let c = start(&dirs[2], "Caro").await;
    let invite = a.create_invite(&server, None, None).await.unwrap();
    c.join_server(&invite).await.unwrap();
    eventually("Caro ve los dos archivos", || async {
        c.servers().unwrap().len() == 1
            && c.servers().unwrap()[0].file_limit == 10 * MB
            && seen(&c) == 2
    })
    .await;
    assert_eq!(seen(&a), 2);

    a.shutdown().await;
    b.shutdown().await;
    c.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn el_dueno_decide_quien_envia_archivos() {
    let dirs = [TempDir::new().unwrap(), TempDir::new().unwrap()];
    let a = start(&dirs[0], "Ana").await;
    let b = start(&dirs[1], "Beto").await;
    let b_id = b.me().unwrap().id;

    let server = a.create_server("Empresa").unwrap();
    let general = a.channels(&server).unwrap()[0].id.clone();
    let invite = a.create_invite(&server, None, None).await.unwrap();
    b.join_server(&invite).await.unwrap();
    eventually("Beto entra", || async { b.servers().unwrap().len() == 1 }).await;
    assert!(b.servers().unwrap()[0].can_send_files);

    let send = |n: &Node, mime: &str, text: &str| {
        let upload = n.upload_begin().unwrap();
        n.upload_append(&upload, text.as_bytes()).unwrap();
        n.send_file(
            &server,
            Some(&general),
            text,
            None,
            None,
            Attachment {
                upload: &upload,
                name: "foto.png",
                mime,
                thumb: None,
                width: 0,
                height: 0,
            },
        )
    };
    let seen = |n: &Node| n.messages(&server, Some(&general), None, 10).unwrap();

    // Recién llegado y sin ser contacto: su imagen no llega sola, aunque
    // sea pequeña. La del dueño sí.
    eventually("Beto envía la suya", || async { send(&b, "image/png", "de Beto").is_ok() }).await;
    send(&a, "image/png", "de Ana").unwrap();
    eventually("se ven las dos", || async { seen(&a).len() == 2 && seen(&b).len() == 2 }).await;
    eventually("a Beto le llega sola la de Ana", || async {
        seen(&b).iter().all(|m| m.file.as_ref().is_some_and(|f| f.trusted && f.ready))
    })
    .await;
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let beto = seen(&a).into_iter().find(|m| !m.mine).unwrap().file.unwrap();
    assert!(!beto.trusted && !beto.ready);
    // Pidiéndola, llega.
    a.download(&beto.id).unwrap();
    eventually("llega al pedirla", || async {
        seen(&a).iter().all(|m| m.file.as_ref().is_some_and(|f| f.ready))
    })
    .await;
    // Con el ajuste en «nadie», ni la del dueño.
    assert!(b.set_auto_images("los martes").is_err());
    b.set_auto_images("none").unwrap();
    send(&a, "image/png", "otra de Ana").unwrap();
    eventually("Beto ve la tercera", || async { seen(&b).len() == 3 }).await;
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let last = seen(&b).into_iter().find(|m| m.text == "otra de Ana").unwrap().file.unwrap();
    assert!(!last.trusted && !last.ready);
    // Al volver a aceptarlas se pide la que faltaba.
    b.set_auto_images("all").unwrap();
    eventually("llega la que faltaba", || async {
        seen(&b).iter().all(|m| m.file.as_ref().is_some_and(|f| f.ready))
    })
    .await;

    // Solo el dueño decide quién envía archivos.
    assert!(b.set_server_files_open(&server, false).is_err());
    a.set_server_files_open(&server, false).unwrap();
    eventually("Beto ya no puede", || async { !b.servers().unwrap()[0].can_send_files }).await;
    assert!(send(&b, "application/zip", "no puedo").is_err());
    send(&a, "application/zip", "el dueño sí").unwrap();
    eventually("llega el del dueño", || async { seen(&b).len() == 4 }).await;

    // Un administrador sí puede.
    a.set_admin(&server, &b_id, true).unwrap();
    eventually("Beto es administrador", || async { b.servers().unwrap()[0].can_send_files }).await;
    send(&b, "application/zip", "como administrador").unwrap();
    eventually("llega el del administrador", || async { seen(&a).len() == 5 }).await;
    a.set_admin(&server, &b_id, false).unwrap();
    eventually("Beto deja de serlo", || async { !b.servers().unwrap()[0].can_send_files }).await;
    assert!(send(&b, "application/zip", "ya no").is_err());

    // Al abrirlo de nuevo, cualquiera.
    a.set_server_files_open(&server, true).unwrap();
    eventually("Beto puede otra vez", || async { b.servers().unwrap()[0].can_send_files }).await;
    send(&b, "application/zip", "otra vez").unwrap();
    eventually("llega", || async { seen(&a).len() == 6 }).await;

    a.shutdown().await;
    b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn el_calendario_reserva_eventos_a_quien_elija_el_dueno() {
    const HOUR: u64 = 3600 * 1000;
    let dirs = [
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
    ];
    let a = start(&dirs[0], "Ana").await;
    let b = start(&dirs[1], "Beto").await;
    let c = start(&dirs[2], "Caro").await;
    let (b_id, c_id) = (b.me().unwrap().id, c.me().unwrap().id);

    let server = a.create_server("Empresa").unwrap();
    let general = a.channels(&server).unwrap()[0].id.clone();
    for n in [&b, &c] {
        let invite = a.create_invite(&server, None, None).await.unwrap();
        n.join_server(&invite).await.unwrap();
        eventually("entra", || async { n.channels(&server).is_ok_and(|c| !c.is_empty()) }).await;
    }
    eventually("Ana los ve", || async { a.members(&server).unwrap().len() == 3 }).await;

    // Solo el dueño lo activa y lo lleva.
    assert!(b.add_calendar(&server, Some(&general)).is_err());
    a.add_calendar(&server, Some(&general)).unwrap();
    let titles = |n: &Node| -> Vec<String> {
        n.calendar(&server, Some(&general))
            .unwrap()
            .into_iter()
            .map(|e| e.title)
            .collect()
    };
    let put = |n: &Node, id: Option<&str>, title: &str, who: &[&String]| {
        let who: Vec<String> = who.iter().map(|s| s.to_string()).collect();
        n.calendar_put(&server, Some(&general), id, title, "", 10 * HOUR, 11 * HOUR, false, 2, &who)
    };
    assert!(put(&b, None, "de Beto", &[]).is_err());
    assert!(put(&a, None, "  ", &[]).is_err());

    // Uno para todos.
    put(&a, None, "Reunión general", &[]).unwrap();
    eventually("todos ven el general", || async {
        titles(&b) == ["Reunión general"] && titles(&c) == ["Reunión general"]
    })
    .await;

    // Uno solo para Beto: Caro lo recibe, pero no lo puede leer.
    let secret = put(&a, None, "Revisión de Beto", &[&b_id]).unwrap();
    eventually("Beto ve el suyo", || async { titles(&b).len() == 2 }).await;
    let seen = b.calendar(&server, Some(&general)).unwrap();
    let event = seen.iter().find(|e| e.title == "Revisión de Beto").unwrap();
    assert!(event.private && event.audience.len() == 1 && event.audience[0].id == b_id);
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(titles(&c), ["Reunión general"]);
    assert_eq!(titles(&a).len(), 2);

    // Cambiarlo sin tocar quién lo ve es el mismo evento.
    let again = put(&a, Some(&secret), "Revisión de Beto (nueva hora)", &[&b_id]).unwrap();
    assert_eq!(again, secret);
    eventually("Beto ve el cambio", || async {
        titles(&b).contains(&"Revisión de Beto (nueva hora)".to_string()) && titles(&b).len() == 2
    })
    .await;
    assert_eq!(titles(&c).len(), 1);

    // Al pasárselo a Caro, Beto lo pierde y Caro lo gana.
    let moved = put(&a, Some(&secret), "Revisión de Caro", &[&c_id]).unwrap();
    assert_ne!(moved, secret);
    eventually("cambia de manos", || async {
        titles(&b) == ["Reunión general"] && titles(&c).contains(&"Revisión de Caro".to_string())
    })
    .await;
    assert_eq!(titles(&a).len(), 2);

    // Quien no estaba conectado pide la clave al volver, y solo se le da
    // si el evento es para él.
    b.shutdown().await;
    put(&a, None, "Para Beto, en su ausencia", &[&b_id]).unwrap();
    put(&a, None, "Otro para Caro", &[&c_id]).unwrap();
    eventually("Caro ve el suyo", || async { titles(&c).len() == 3 }).await;
    let b = start(&dirs[1], "Beto").await;
    eventually("Beto lo ve al volver", || async {
        titles(&b).contains(&"Para Beto, en su ausencia".to_string())
    })
    .await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(titles(&b).len(), 2);
    assert!(!titles(&b).contains(&"Otro para Caro".to_string()));

    // Al abrirlo a todos lo ve cualquiera, y al quitarlo desaparece.
    let open = put(&a, Some(&moved), "Revisión abierta", &[]).unwrap();
    eventually("lo ven todos", || async {
        titles(&b).contains(&"Revisión abierta".to_string())
            && titles(&c).contains(&"Revisión abierta".to_string())
    })
    .await;
    assert!(b.calendar_delete(&server, &open).is_err());
    a.calendar_delete(&server, &open).unwrap();
    eventually("desaparece", || async {
        !titles(&b).contains(&"Revisión abierta".to_string())
            && !titles(&c).contains(&"Revisión abierta".to_string())
    })
    .await;

    a.shutdown().await;
    b.shutdown().await;
    c.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn el_dueno_aloja_el_servidor_en_su_equipo() {
    let dirs = [
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
        TempDir::new().unwrap(),
    ];
    let a = start(&dirs[0], "Ana").await;
    let b = start(&dirs[1], "Beto").await;

    let server = a.create_server("Empresa").unwrap();
    let general = a.channels(&server).unwrap()[0].id.clone();
    let invite = a.create_invite(&server, None, None).await.unwrap();
    b.join_server(&invite).await.unwrap();
    eventually("Beto entra", || async { b.servers().unwrap().len() == 1 }).await;
    assert!(a.servers().unwrap()[0].host.is_none());

    // Un archivo que no se descarga solo: Ana no lo tiene.
    let zip: Vec<u8> = (0..300_000u32).map(|i| (i * 13 % 251) as u8).collect();
    let send_zip = |text: &'static str| {
        let upload = b.upload_begin().unwrap();
        b.upload_append(&upload, &zip).unwrap();
        b.send_file(
            &server,
            Some(&general),
            text,
            None,
            None,
            Attachment {
                upload: &upload,
                name: "cuentas.zip",
                mime: "application/zip",
                thumb: None,
                width: 0,
                height: 0,
            },
        )
        .unwrap();
    };
    send_zip("antes");
    eventually("Ana ve el archivo sin descargarlo", || async {
        a.messages(&server, Some(&general), None, 10).unwrap().len() == 1
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let ready = |n: &Node, at: usize| {
        n.messages(&server, Some(&general), None, 10)
            .unwrap()
            .get(at)
            .and_then(|m| m.file.as_ref().map(|f| f.ready))
            == Some(true)
    };
    assert!(!ready(&a, 0));

    // Solo el dueño decide alojarlo. Al hacerlo, su equipo lo guarda todo:
    // lo que ya había y lo que llegue.
    assert!(b.set_server_hosted(&server, true).is_err());
    a.set_server_hosted(&server, true).unwrap();
    eventually("todos ven quién lo aloja y Ana baja el archivo", || async {
        let mine = a.servers().unwrap()[0].host.as_ref().map(|h| (h.mine, h.online));
        let theirs = b.servers().unwrap()[0]
            .host
            .as_ref()
            .map(|h| (h.mine, h.online, h.name.clone()));
        mine == Some((true, true))
            && theirs == Some((false, true, "Ana".to_string()))
            && ready(&a, 0)
    })
    .await;
    send_zip("después");
    eventually("Ana baja también el nuevo", || async { ready(&a, 1) }).await;

    // Beto invita a Caro y se va: Caro entra por el equipo de Ana.
    let invite = b.create_invite(&server, None, Some(1)).await.unwrap();
    assert_eq!(b.invites(&server).await.unwrap()[0].code, invite);
    tokio::time::sleep(Duration::from_millis(500)).await;
    b.shutdown().await;
    let c = start(&dirs[2], "Caro").await;
    c.join_server(&invite).await.unwrap();
    eventually("Caro entra y lee lo que había", || async {
        texts(&c, &server, Some(&general)) == ["antes", "después"]
    })
    .await;
    // Era de un solo uso: el equipo de Ana lleva la cuenta.
    let d = TempDir::new().unwrap();
    let dani = start(&d, "Dani").await;
    assert!(dani.join_server(&invite).await.is_err());

    // Ana deja de alojarlo: todo vuelve a ser como antes.
    a.set_server_hosted(&server, false).unwrap();
    eventually("ya nadie lo aloja", || async {
        a.servers().unwrap()[0].host.is_none() && c.servers().unwrap()[0].host.is_none()
    })
    .await;

    for n in [a, c, dani] {
        n.shutdown().await;
    }
}

/// Llama como lo hace la interfaz.
async fn draft(node: &Node, args: serde_json::Value) -> Result<(), String> {
    friendzz_core::api::call(node, "setDraft", args)
        .await
        .map(|v| assert!(v.is_null()))
        .map_err(|e| e.to_string())
}

/// Los textos a medio escribir, en orden.
fn draft_texts(node: &Node) -> Vec<String> {
    let mut texts: Vec<String> = node.drafts().unwrap().into_iter().map(|d| d.text).collect();
    texts.sort();
    texts
}

#[tokio::test(flavor = "multi_thread")]
async fn los_borradores_hablan_como_la_interfaz() {
    use serde_json::json;
    let dir = TempDir::new().unwrap();
    let a = start(&dir, "Ana").await;
    let notes = a.notes();
    let mut events = a.subscribe();
    let gone = "ab".repeat(32);

    // Un mensaje, respondiendo a otro que ya no existe, y el perfil.
    let args = json!({ "chat": notes, "text": "a med\u{1F600}ias", "caret": 4, "replyTo": gone });
    draft(&a, args).await.unwrap();
    draft(&a, json!({ "kind": "profile", "text": "{}", "caret": 0 })).await.unwrap();
    let all = friendzz_core::api::call(&a, "drafts", json!(null)).await.unwrap();
    assert_eq!(
        all,
        json!([
            {
                "chat": notes, "channel": null, "thread": null, "kind": null,
                "text": "a med\u{1F600}ias", "caret": 4, "replyTo": gone,
            },
            {
                "chat": null, "channel": null, "thread": null, "kind": "profile",
                "text": "{}", "caret": 0, "replyTo": null,
            },
        ])
    );
    // No avisan de nada.
    assert!(events.try_recv().is_err());

    // Cabe lo más largo que se puede enviar, en el peor de los casos: una
    // skill en JSON con todo escapado. Lo que pasa del tope no se guarda y
    // deja lo que había.
    let id = "cd".repeat(16);
    let place = |text: &str| json!({ "chat": notes, "channel": id, "kind": "skill", "text": text, "caret": 0 });
    let worst = json!({
        "title": "\u{1}".repeat(120), "body": "\u{b}".repeat(40_000), "basis": u64::MAX,
    })
    .to_string();
    assert!(worst.len() > 240_000);
    draft(&a, place(&worst)).await.unwrap();
    draft(&a, place(&"x".repeat(256 * 1024))).await.unwrap();
    let error = draft(&a, place(&"x".repeat(256 * 1024 + 1))).await.unwrap_err();
    assert_eq!(error, "el borrador es demasiado largo");
    assert!(a.drafts().unwrap().iter().any(|d| d.text.len() == 256 * 1024));
    draft(&a, place("")).await.unwrap();

    // Lo que no encaja se rechaza.
    for bad in [
        json!({ "chat": notes, "kind": "otro", "text": "x", "caret": 0 }),
        json!({ "chat": notes, "kind": "profile", "text": "x", "caret": 0 }),
        json!({ "text": "x", "caret": 0 }),
        json!({ "kind": "skill", "text": "x", "caret": 0 }),
        json!({ "kind": "profile", "thread": gone, "text": "x", "caret": 0 }),
        json!({ "chat": "zz", "text": "x", "caret": 0 }),
        json!({ "chat": notes, "channel": "zz", "text": "x", "caret": 0 }),
        json!({ "chat": notes, "text": "x", "caret": -1 }),
        json!({ "chat": notes, "caret": 0 }),
    ] {
        assert!(draft(&a, bad.clone()).await.is_err(), "{bad}");
    }
    assert_eq!(a.drafts().unwrap().len(), 2);

    // Siguen al volver a abrir.
    let before = a.drafts().unwrap();
    a.shutdown().await;
    drop(a);
    let a = start(&dir, "Ana").await;
    assert_eq!(a.drafts().unwrap(), before);
    a.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn los_borradores_se_van_con_su_sitio() {
    use serde_json::json;
    let dirs = [TempDir::new().unwrap(), TempDir::new().unwrap()];
    let a = start(&dirs[0], "Ana").await;
    let b = start(&dirs[1], "Beto").await;
    let b_id = b.me().unwrap().id;
    // Un servidor de Ana para cada manera de perderlo.
    let mut servers = Vec::new();
    for name in ["canales", "salir", "expulsar", "vetar", "eliminar"] {
        let server = a.create_server(name).unwrap();
        let invite = a.create_invite(&server, None, None).await.unwrap();
        b.join_server(&invite).await.unwrap();
        eventually("entra", || async {
            a.members(&server).is_ok_and(|m| m.len() == 2)
                && b.channels(&server).is_ok_and(|c| c.len() == 1)
        })
        .await;
        servers.push(server);
    }
    let server = servers[0].clone();
    let general = a.channels(&server).unwrap()[0].id.clone();
    let extra = a.create_channel(&server, "extra", ChannelKind::Text).unwrap();
    for channel in [&general, &extra] {
        a.add_tasks(&server, Some(channel)).unwrap();
        a.add_wiki(&server, Some(channel)).unwrap();
    }

    // ── Mensajes, tareas y artículos: en quien los quita y, por red, en el otro.
    let add = |channel: &str, n: &str| {
        a.send_message(&server, Some(channel), n, None).unwrap();
        let message = a.messages(&server, Some(channel), None, 50).unwrap().pop().unwrap().id;
        let task = a.task_add(&server, Some(channel), n, "", &b_id).unwrap();
        let article = a.wiki_add(&server, Some(channel), n, "texto", false).unwrap();
        (message, task, article)
    };
    let (message, task, article) = add(&general, "uno");
    let inside = add(&extra, "dos");
    let spam = add(&general, "tres").0;
    eventually("llega todo a Beto", || async {
        b.messages(&server, Some(&general), None, 50).unwrap().len() == 2
            && [&general, &extra].iter().all(|c| {
                b.tasks(&server, Some(c)).unwrap().len() == a.tasks(&server, Some(c)).unwrap().len()
                    && b.wiki(&server, Some(c), "").unwrap().len()
                        == a.wiki(&server, Some(c), "").unwrap().len()
            })
            && b.messages(&server, Some(&extra), None, 50).unwrap().len() == 1
    })
    .await;
    for n in [&a, &b] {
        for (channel, thread, kind, text) in [
            (Some(&general), None, None, "canal"),
            (Some(&general), Some(&message), None, "en mensaje"),
            (Some(&general), Some(&spam), None, "en spam"),
            (Some(&general), Some(&task), None, "en tarea"),
            (Some(&general), Some(&article), None, "en artículo"),
            (Some(&general), Some(&article), Some("article"), "cambio de artículo"),
            (Some(&extra), None, None, "extra"),
            (Some(&extra), None, Some("skill"), "extra skill"),
            (Some(&extra), Some(&inside.0), None, "extra mensaje"),
            (None, Some(&inside.0), None, "extra sin canal"),
            (None, Some(&inside.1), None, "extra tarea sin canal"),
            (None, Some(&inside.2), None, "extra artículo sin canal"),
        ] {
            let args = json!({
                "chat": server, "channel": channel, "thread": thread, "kind": kind,
                "text": text, "caret": 1, "replyTo": spam,
            });
            draft(n, args).await.unwrap();
        }
        assert_eq!(n.drafts().unwrap().len(), 12);
    }
    let both = |gone: &'static [&'static str]| {
        let (a, b) = (&a, &b);
        async move {
            [a, b].iter().all(|n| {
                let left = draft_texts(n);
                gone.iter().all(|g| !left.iter().any(|t| t == g))
            })
        }
    };
    let count = |n: usize| [&a, &b].iter().all(|node| node.drafts().unwrap().len() == n);
    a.delete_message(&server, &message).unwrap();
    eventually("se va lo del mensaje", || both(&["en mensaje"])).await;
    assert!(count(11));
    a.task_delete(&server, &task).unwrap();
    eventually("se va lo de la tarea", || both(&["en tarea"])).await;
    assert!(count(10));
    a.wiki_delete(&server, &article).unwrap();
    eventually("se va lo del artículo", || both(&["en artículo", "cambio de artículo"])).await;
    assert!(count(8));
    a.delete_channel(&server, &extra).unwrap();
    eventually("se va lo del canal", || async { count(2) }).await;
    assert_eq!(draft_texts(&b), ["canal", "en spam"]);

    // El mensaje al que respondía desaparece: lo escrito se queda.
    a.delete_message(&server, &spam).unwrap();
    eventually("se va la conversación del otro", || both(&["en spam"])).await;
    let left = b.drafts().unwrap();
    assert_eq!((left.len(), left[0].reply_to.as_ref()), (1, Some(&spam)));

    // Lo que se teclea justo antes y llega después no resucita nada.
    for late in [
        json!({ "chat": server, "channel": extra, "text": "tarde", "caret": 0 }),
        json!({ "chat": server, "channel": general, "thread": message, "text": "tarde", "caret": 0 }),
    ] {
        draft(&b, late).await.unwrap();
    }
    assert_eq!(draft_texts(&b), ["canal"]);

    // ── Servidores enteros. Cada uno se lleva lo suyo y nada más.
    for (n, id) in servers.iter().enumerate().skip(1) {
        let channel = b.channels(id).unwrap()[0].id.clone();
        let args = json!({ "chat": id, "channel": channel, "text": format!("s{n}"), "caret": 0 });
        draft(&b, args).await.unwrap();
    }
    assert_eq!(draft_texts(&b), ["canal", "s1", "s2", "s3", "s4"]);
    b.leave_server(&servers[1]).unwrap();
    assert_eq!(draft_texts(&b), ["canal", "s2", "s3", "s4"]);
    a.expel_member(&servers[2], &b_id).unwrap();
    eventually("expulsado", || async { draft_texts(&b) == ["canal", "s3", "s4"] }).await;
    a.ban_member(&servers[3], &b_id).unwrap();
    eventually("vetado", || async { draft_texts(&b) == ["canal", "s4"] }).await;
    a.delete_server(&servers[4]).unwrap();
    eventually("eliminado", || async { draft_texts(&b) == ["canal"] }).await;
    draft(&b, json!({ "chat": servers[2], "text": "tarde", "caret": 0 })).await.unwrap();
    assert_eq!(draft_texts(&b), ["canal"]);
    // Quitarlo de la lista es cosa de cada uno: lo de Ana sigue.
    b.set_server_hidden(&server, true).unwrap();
    assert!(b.drafts().unwrap().is_empty());
    assert_eq!(draft_texts(&a), ["canal"]);
    // Al devolverlo se vuelve a poder.
    b.set_server_hidden(&server, false).unwrap();
    let args = json!({ "chat": server, "channel": general, "text": "de vuelta", "caret": 0 });
    draft(&b, args).await.unwrap();
    assert_eq!(draft_texts(&b), ["de vuelta"]);

    a.shutdown().await;
    b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn un_borrador_no_sale_de_su_equipo() {
    use serde_json::json;
    let dirs = [TempDir::new().unwrap(), TempDir::new().unwrap()];
    let a = start(&dirs[0], "Ana").await;
    let b = start(&dirs[1], "Beto").await;
    b.add_contact(&a.friend_code().await).unwrap();
    let chat = b.contacts().unwrap()[0].chat.clone();
    b.send_message(&chat, None, "hola", None).unwrap();
    eventually("se conocen", || async {
        a.contacts().unwrap().len() == 1 && texts(&a, &chat, None) == ["hola"]
    })
    .await;

    let mut events = b.subscribe();
    while events.try_recv().is_ok() {}
    draft(&a, json!({ "chat": chat, "text": "me lo pienso", "caret": 3 })).await.unwrap();
    // Con algo enviado después y una reconexión, Beto ya tiene todo lo que
    // Ana da; lo que escribía no está.
    a.send_message(&chat, None, "enviado", None).unwrap();
    eventually("llega lo enviado", || async { texts(&b, &chat, None) == ["hola", "enviado"] }).await;
    a.shutdown().await;
    drop(a);
    let a = start(&dirs[0], "Ana").await;
    a.send_message(&chat, None, "otra vez", None).unwrap();
    eventually("se ponen al día", || async {
        texts(&b, &chat, None) == ["hola", "enviado", "otra vez"]
    })
    .await;
    assert!(b.drafts().unwrap().is_empty());
    assert_eq!(draft_texts(&a), ["me lo pienso"]);
    while let Ok(event) = events.try_recv() {
        assert!(!format!("{event:?}").contains("me lo pienso"));
    }
    a.shutdown().await;
    b.shutdown().await;
}

/// Las palabras de la cuenta: se enseñan, se confirman y se olvidan, sin
/// dejar rastro en los registros ni en el disco.
#[tokio::test(flavor = "multi_thread")]
async fn las_palabras_de_la_cuenta() {
    #[derive(Clone, Default)]
    struct Sink(Arc<Mutex<Vec<u8>>>);
    impl std::io::Write for Sink {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(data);
            Ok(data.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let logs = Sink::default();
    let writer = logs.clone();
    // Todo lo que registre cualquier hilo, al nivel más detallado.
    let _ = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .try_init();

    let (da, db) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let a = start(&da, "Ana").await;
    let b = start(&db, "Beto").await;
    let ana = a.me().unwrap().id;
    let code = a.friend_code().await;
    b.add_contact(&code).unwrap();
    let chat = b.contacts().unwrap()[0].chat.clone();
    b.send_message(&chat, None, "hola", None).unwrap();
    eventually("llega", || async {
        a.contacts().unwrap().len() == 1 && texts(&a, &chat, None) == ["hola"]
    })
    .await;

    // Una cuenta que ya existía: son las mismas hasta que las confirme,
    // también tras cerrar y volver a abrir.
    assert_eq!(a.phrase_state().unwrap(), "none");
    assert!(!a.phrase_confirm(&[]).unwrap());
    let other = a.phrase_show("fr", true).unwrap();
    let words = a.phrase_show("es-MX", true).unwrap();
    assert_eq!(words.len(), 12);
    assert_ne!(words, other);
    assert_eq!(a.phrase_show("es", true).unwrap(), words);
    assert_eq!(a.phrase_state().unwrap(), "pending");
    assert_eq!(a.friend_code().await, code);
    a.shutdown().await;
    drop(a);
    let a = start(&da, "x").await;
    assert_eq!(a.phrase_show("es", true).unwrap(), words);

    let ask = |ns: [usize; 3]| ns.map(|n| (n, words[n].clone()));
    let mut wrong = ask([1, 6, 11]);
    wrong[0].1 = "nada".into();
    assert!(!a.phrase_confirm(&wrong).unwrap());
    assert!(!a.phrase_check(&words.join(" ")).unwrap());
    assert!(a.phrase_confirm(&ask([1, 6, 11])).unwrap());

    // Ya no se pueden volver a ver, pero sí comprobar.
    assert_eq!(a.phrase_state().unwrap(), "done");
    assert_eq!(a.phrase_lang().unwrap().as_deref(), Some("es"));
    assert!(matches!(a.phrase_show("es", true), Err(Error::Forbidden)));
    assert!(!a.phrase_confirm(&ask([1, 6, 11])).unwrap());
    assert!(a.phrase_check(&words.join("  ").to_uppercase()).unwrap());
    assert!(!a.phrase_check(&other.join(" ")).unwrap());
    // La cuenta sigue siendo la misma, y a Beto le llega la principal.
    assert_eq!(a.me().unwrap().id, ana);
    let root = a.root_of(&ana).unwrap();
    assert!(root.is_some());
    a.add_contact(&b.friend_code().await).unwrap();
    eventually("Beto la conoce", || async { b.root_of(&ana).unwrap() == root }).await;

    // Una cuenta nueva no las guarda: al volver a abrir no hay nada.
    b.phrase_show("de", false).unwrap();
    assert_eq!(b.phrase_state().unwrap(), "none");
    a.shutdown().await;
    b.shutdown().await;

    let logs = String::from_utf8_lossy(&logs.0.lock().unwrap()).to_lowercase();
    assert!(logs.len() > 1000, "tiene que haber registros que mirar");
    let seen = |list: &[String]| {
        logs.lines()
            .any(|l| list.iter().filter(|w| l.contains(w.as_str())).count() >= 3)
    };
    assert!(!seen(&words) && !seen(&other));
}

/// La dueña cesa a un administrador sin saber que acababa de crear un canal.
/// Lo que otro escribió ahí no le impide leer lo demás de esa persona.
#[tokio::test(flavor = "multi_thread")]
async fn un_canal_de_un_cesado_no_frena_a_nadie() {
    let dirs = [TempDir::new().unwrap(), TempDir::new().unwrap(), TempDir::new().unwrap()];
    let a = start(&dirs[0], "Ana").await;
    let b = start(&dirs[1], "Beto").await;
    let c = start(&dirs[2], "Caro").await;
    let server = a.create_server("Amigos").unwrap();
    let general = a.channels(&server).unwrap()[0].id.clone();
    b.join_server(&a.create_invite(&server, None, None).await.unwrap()).await.unwrap();
    c.join_server(&a.create_invite(&server, None, None).await.unwrap()).await.unwrap();
    let beto = b.me().unwrap().id;
    a.set_admin(&server, &beto, true).unwrap();
    eventually("los tres se ven", || async {
        [&a, &b, &c].iter().all(|n| n.members(&server).unwrap().iter().filter(|m| m.online).count() == 3)
            && c.members(&server).unwrap().iter().any(|m| m.id == beto && m.is_admin)
    })
    .await;

    // Sin Ana, Beto crea un canal y Caro escribe en él y en el de siempre.
    a.shutdown().await;
    drop(a);
    let nuevo = b.create_channel(&server, "de Beto", ChannelKind::Text).unwrap();
    eventually("Caro ve el canal", || async {
        c.channels(&server).unwrap().iter().any(|ch| ch.id == nuevo)
    })
    .await;
    c.send_message(&server, Some(&nuevo), "en el de Beto", None).unwrap();
    c.send_message(&server, Some(&general), "en el de siempre", None).unwrap();
    eventually("Beto lo lee", || async { texts(&b, &server, Some(&general)) == ["en el de siempre"] }).await;
    b.shutdown().await;
    c.shutdown().await;
    drop((b, c));
    tokio::time::sleep(Duration::from_secs(1)).await;

    // Ana, sola, cesa a Beto: no sabe nada del canal.
    let a = start(&dirs[0], "Ana").await;
    a.set_admin(&server, &beto, false).unwrap();
    let c = start(&dirs[2], "Caro").await;
    let caro = c.me().unwrap().id;
    // Los dos han cambiado de dirección al volver: Ana le pasa la suya.
    a.add_contact(&c.friend_code().await).unwrap();
    // Volver a encontrarse tras cambiar los dos de dirección tarda más que
    // lo que espera `eventually`.
    for _ in 0..60 {
        if a.contacts().unwrap().iter().any(|m| m.id == caro && m.online) {
            break;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    eventually("Ana lee a Caro", || async { texts(&a, &server, Some(&general)) == ["en el de siempre"] }).await;
    c.send_message(&server, Some(&general), "y después", None).unwrap();
    eventually("y lo siguiente", || async {
        texts(&a, &server, Some(&general)) == ["en el de siempre", "y después"]
    })
    .await;
    assert!(!a.channels(&server).unwrap().iter().any(|ch| ch.id == nuevo));
    a.shutdown().await;
    c.shutdown().await;
}

/// Un administrador expulsado, vetado o que sale por su cuenta pierde el
/// cargo: si vuelve a entrar, es un miembro más hasta que se lo vuelvan a dar.
#[tokio::test(flavor = "multi_thread")]
async fn un_administrador_expulsado_vuelve_sin_cargo() {
    let dirs = [TempDir::new().unwrap(), TempDir::new().unwrap(), TempDir::new().unwrap()];
    let a = start(&dirs[0], "Ana").await;
    let b = start(&dirs[1], "Beto").await;
    let c = start(&dirs[2], "Caro").await;
    let server = a.create_server("Amigos").unwrap();
    b.join_server(&a.create_invite(&server, None, None).await.unwrap()).await.unwrap();
    c.join_server(&a.create_invite(&server, None, None).await.unwrap()).await.unwrap();
    let beto = b.me().unwrap().id;
    let es_admin = |n: &Node| n.members(&server).unwrap().iter().any(|m| m.id == beto && m.is_admin);
    let dentro = |n: &Node| n.members(&server).unwrap().iter().any(|m| m.id == beto);
    // Expulsado, vetado, que sale por su cuenta, y vetado después de salir.
    for modo in ["expulsar", "vetar", "salir", "salir y vetar"] {
        let vetar = modo.ends_with("vetar");
        a.set_admin(&server, &beto, true).unwrap();
        eventually("Beto manda", || async { [&a, &b, &c].iter().all(|n| es_admin(n)) }).await;
        if modo == "salir y vetar" {
            b.leave_server(&server).unwrap();
            eventually("Ana lo ve salir", || async { !dentro(&a) && !dentro(&c) }).await;
            a.ban_member(&server, &beto).unwrap();
        } else if modo == "salir" {
            b.leave_server(&server).unwrap();
        } else if vetar {
            a.ban_member(&server, &beto).unwrap();
        } else {
            a.expel_member(&server, &beto).unwrap();
        }
        eventually("Beto sale", || async { b.servers().unwrap().is_empty() && !dentro(&c) }).await;
        if vetar {
            a.unban_member(&server, &beto).unwrap();
        }
        // Caro, que no manda, lo vuelve a invitar.
        let code = c.create_invite(&server, None, None).await.unwrap();
        // Ana aloja el servidor: le llega la invitación de Caro en un momento.
        let mut dentro_ya = false;
        for _ in 0..20 {
            if b.join_server(&code).await.is_ok() {
                dentro_ya = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        assert!(dentro_ya, "{modo}: Beto no pudo volver");
        eventually(&format!("{modo}: Beto vuelve (Ana, Beto, Caro)"), || async {
            let v = [&a, &b, &c].map(|n| dentro(n));
            if !v.iter().all(|x| *x) {
                eprintln!("{modo}: dentro {v:?}");
            }
            v.iter().all(|x| *x)
        })
        .await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        for n in [&a, &b, &c] {
            assert!(!es_admin(n), "{modo}: vuelve sin cargo");
        }
        assert!(b.create_channel(&server, "mío", ChannelKind::Text).is_err());
    }
    for n in [a, b, c] {
        n.shutdown().await;
    }
}

/// Con las palabras apuntadas, borrar pide las palabras; ceder pasa el mando
/// y el dueño nuevo puede borrarlo con las suyas (apartado 6 del paso 1).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ceder_y_borrar_con_las_palabras() {
    let dirs = [TempDir::new().unwrap(), TempDir::new().unwrap()];
    let a = start(&dirs[0], "Ana").await;
    let b = start(&dirs[1], "Beto").await;
    let server = a.create_server("Amigos").unwrap();
    let invite = a.create_invite(&server, None, None).await.unwrap();
    b.join_server(&invite).await.unwrap();
    let b_id = b.me().unwrap().id;
    eventually("Beto está dentro", || async { a.members(&server).unwrap().len() == 2 }).await;

    // Frases de prueba, nuevas en cada perfil de prueba.
    let confirm = |n: &Node| {
        let words = n.phrase_show("es", true).unwrap();
        let ask = [1, 6, 11].map(|i| (i, words[i].clone()));
        assert!(n.phrase_confirm(&ask).unwrap());
        words.join(" ")
    };
    let wa = confirm(&a);
    let wb = confirm(&b);
    assert!(a.delete_server(&server).is_err(), "con las palabras apuntadas, sin ellas no se borra");
    assert!(a.delete_server_with_words(&server, &wb).is_err(), "no son las suyas");

    a.offer_server(&server, Some(&b_id)).unwrap();
    eventually("a Beto le llega la propuesta", || async { b.answer_server_offer(&server, true).is_ok() }).await;
    eventually("Ana cede", || async { a.pass_server(&server, &wa).is_ok() }).await;
    eventually("los dos ven a Beto de dueño", || async {
        b.servers().unwrap().first().is_some_and(|s| s.is_owner)
            && a.servers().unwrap().first().is_some_and(|s| !s.is_owner)
    })
    .await;
    assert!(a.pass_server(&server, &wa).is_err(), "ya no es la dueña");

    b.delete_server_with_words(&server, &wb).unwrap();
    eventually("desaparece para los dos", || async {
        a.servers().unwrap().is_empty() && b.servers().unwrap().is_empty()
    })
    .await;
}

/// Carla sale y pide volver con una invitación de Beto, que está apagado:
/// ve el servidor sin estar dentro. Otra invitación, de Ana, la mete; antes
/// decía que ya estaba y no pedía nada. También puede salir estando así.
#[tokio::test(flavor = "multi_thread")]
async fn volver_con_otra_invitacion_si_la_primera_queda_pendiente() {
    let dirs = [TempDir::new().unwrap(), TempDir::new().unwrap(), TempDir::new().unwrap()];
    let a = start(&dirs[0], "Ana").await;
    let b = start(&dirs[1], "Beto").await;
    let c = start(&dirs[2], "Carla").await;
    let server = a.create_server("Amigos").unwrap();
    let general = a.channels(&server).unwrap()[0].id.clone();
    let ch = Some(general.as_str());
    b.join_server(&a.create_invite(&server, None, None).await.unwrap()).await.unwrap();
    c.join_server(&a.create_invite(&server, None, None).await.unwrap()).await.unwrap();
    let carla = c.me().unwrap().id;
    let dentro = |n: &Node| n.members(&server).unwrap().iter().any(|m| m.id == carla);
    eventually("todos ven a Carla", || async { dentro(&a) && dentro(&b) && dentro(&c) }).await;
    c.send_message(&server, ch, "antes", None).unwrap();
    eventually("llega lo de Carla", || async { texts(&a, &server, ch) == ["antes"] }).await;
    let de_beto = b.create_invite(&server, None, None).await.unwrap();
    c.leave_server(&server).unwrap();
    eventually("Carla sale", || async { !dentro(&a) && !dentro(&b) }).await;
    b.shutdown().await;

    assert!(matches!(c.join_server(&de_beto).await, Err(Error::JoinPending)));
    assert_eq!(c.servers().unwrap().len(), 1, "lo ve mientras espera");
    assert!(!dentro(&c));
    // Se arrepiente: sale sin haber entrado.
    c.leave_server(&server).unwrap();
    assert!(c.servers().unwrap().is_empty());

    assert!(matches!(c.join_server(&de_beto).await, Err(Error::JoinPending)));
    c.join_server(&a.create_invite(&server, None, None).await.unwrap()).await.unwrap();
    eventually("Carla vuelve", || async { dentro(&a) && dentro(&c) }).await;
    assert_eq!(texts(&c, &server, ch), ["antes"]);

    // Ya dentro, otra invitación no pide ni cambia nada.
    let before = a.members(&server).unwrap().len();
    c.join_server(&a.create_invite(&server, None, None).await.unwrap()).await.unwrap();
    assert!(dentro(&c));
    assert_eq!(a.members(&server).unwrap().len(), before);
    c.send_message(&server, ch, "después", None).unwrap();
    eventually("llega lo nuevo", || async { texts(&a, &server, ch) == ["antes", "después"] }).await;
    for n in [a, c] {
        n.shutdown().await;
    }
}

/// Lo que se pidió para volver no mete otra vez a quien después sale: al
/// reconectar con quien lo invitó, sigue fuera.
#[tokio::test(flavor = "multi_thread")]
async fn salir_tras_haber_vuelto_no_vuelve_a_meter() {
    let dirs = [TempDir::new().unwrap(), TempDir::new().unwrap()];
    let a = start(&dirs[0], "Ana").await;
    let c = start(&dirs[1], "Carla").await;
    let server = a.create_server("Amigos").unwrap();
    let carla = c.me().unwrap().id;
    let dentro = |n: &Node| n.members(&server).unwrap().iter().any(|m| m.id == carla);
    for _ in 0..2 {
        c.join_server(&a.create_invite(&server, None, None).await.unwrap()).await.unwrap();
        eventually("Carla entra", || async { dentro(&a) && dentro(&c) }).await;
        c.leave_server(&server).unwrap();
        eventually("Carla sale", || async { !dentro(&a) }).await;
    }
    c.shutdown().await;
    drop(c);
    let c = start(&dirs[1], "Carla").await;
    // Que se hayan vuelto a hablar.
    a.add_contact(&c.friend_code().await).unwrap();
    eventually("se reconectan", || async { a.contacts().unwrap().iter().any(|m| m.id == carla && m.online) }).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(!dentro(&a));
    assert!(c.servers().unwrap().is_empty());
    for n in [a, c] {
        n.shutdown().await;
    }
}
