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
use friendzz_core::{Attachment, Config, DbKey, Error, KeyStore, Network, Node};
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
        b.create_channel(&server, "trampa", false),
        Err(Error::Forbidden)
    ));
    let juegos = a.create_channel(&server, "juegos", false).unwrap();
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
        b.create_channel(&server, "juegos", false),
        Err(Error::Forbidden)
    ));
    assert!(b.set_admin(&server, &c_id, true).is_err());
    a.set_admin(&server, &b_id, true).unwrap();
    eventually("Beto sabe que es administrador", || async {
        b.servers().unwrap()[0].is_admin
    })
    .await;
    let juegos = b.create_channel(&server, "juegos", false).unwrap();
    b.rename_channel(&server, &juegos, "partidas").unwrap();
    assert!(c.create_channel(&server, "otro", false).is_err());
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
    assert!(b.create_channel(&server, "más", false).is_err());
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
    let juegos = a.create_channel(&server, "juegos", false).unwrap();
    let sala = a.create_channel(&server, "sala", true).unwrap();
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
    *bytes.last_mut().unwrap() ^= 1;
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
    a.send_sticker(&chat, None, None, &pack, &second).unwrap();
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
    b.send_sticker(&chat, None, Some(&msg.id), &pack, &saved.stickers[0].id)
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
    b.send_gif(&notes, None, None, &got.file.id).unwrap();
    let mine = b.messages(&notes, None, None, 10).unwrap();
    assert_eq!(mine[0].file.as_ref().unwrap().id, got.file.id);
    assert_eq!(b.gifs().unwrap().len(), 1);
    // Una foto no se puede enviar como GIF.
    let photo = b.messages(&chat, None, None, 10).unwrap()[1].file.clone().unwrap();
    assert!(b.send_gif(&notes, None, None, &photo.id).is_err());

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
    let sala = a.create_channel(&server, "Sala", true).unwrap();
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
