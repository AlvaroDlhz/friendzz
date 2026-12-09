//! Servidor de desarrollo: arranca un nodo y lo expone por HTTP en
//! `127.0.0.1` para poder usar la interfaz desde un navegador, sin Tauri.
//!
//!     cargo run -p friendzz-core --example devserver -- <carpeta> <puerto> [local] [mudo] [camara-prueba]
//!
//! - `POST /call/<orden>` con los argumentos en JSON.
//! - `GET /file/<id>` devuelve un adjunto descargado, entero o por tramos.
//! - `GET /video` devuelve el vídeo de la llamada: cada imagen, precedida
//!   de su tamaño en cuatro bytes.
//! - `GET /events` devuelve los avisos del nodo como Server-Sent Events.
//!
//! Solo para desarrollo: no tiene autenticación.

use std::{path::PathBuf, sync::Arc};

use friendzz_core::{
    Config, DbKey, Network, Node, api,
    voice::{AudioHost, SilentHost},
};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    sync::broadcast::error::RecvError,
};

/// Origen de la interfaz en desarrollo (Vite).
const UI_ORIGIN: &str = "http://localhost:5173";

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt::init();
    let mut args = std::env::args().skip(1);
    let data_dir = PathBuf::from(args.next().ok_or("falta la carpeta del perfil")?);
    let port: u16 = args.next().ok_or("falta el puerto")?.parse()?;
    let rest: Vec<String> = args.collect();
    let network = if rest.iter().any(|a| a == "local") {
        Network::Local
    } else {
        Network::Public
    };
    // Con `mudo` no se toca el micrófono ni los altavoces del equipo.
    let audio = rest
        .iter()
        .any(|a| a == "mudo")
        .then(|| Arc::new(SilentHost) as Arc<dyn AudioHost>);

    // Con `camara-prueba` la cámara es una imagen inventada: sirve para
    // probar con varios nodos en un equipo, que solo tiene una de verdad.
    let fake_camera = rest.iter().any(|a| a == "camara-prueba");
    // Con `pantalla-prueba`, lo mismo al compartir pantalla.
    let fake_screen = rest.iter().any(|a| a == "pantalla-prueba");

    let db_key = Some(DbKey::from_file(&data_dir)?);
    let node = Node::start(Config {
        data_dir,
        network,
        db_key,
        audio,
        games: true,
    })
    .await?;
    let listener = TcpListener::bind(("127.0.0.1", port)).await?;
    println!("nodo {} en http://127.0.0.1:{port}", node.me()?.id);

    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let (stream, _) = accepted?;
                let node = node.clone();
                tokio::spawn(async move {
                    let _ = serve(stream, node, fake_camera, fake_screen).await;
                });
            }
            _ = tokio::signal::ctrl_c() => break,
        }
    }
    node.shutdown().await;
    Ok(())
}

async fn serve(
    stream: TcpStream,
    node: Node,
    fake_camera: bool,
    fake_screen: bool,
) -> std::io::Result<()> {
    let mut stream = BufReader::new(stream);
    let mut line = String::new();
    stream.read_line(&mut line).await?;
    let mut parts = line.split_whitespace();
    let (method, path) = (
        parts.next().unwrap_or("").to_string(),
        parts.next().unwrap_or("").to_string(),
    );

    let mut length = 0usize;
    let mut range: Option<String> = None;
    loop {
        line.clear();
        if stream.read_line(&mut line).await? == 0 || line.trim().is_empty() {
            break;
        }
        if let Some((key, value)) = line.split_once(':')
            && key.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().unwrap_or(0);
        } else if let Some((key, value)) = line.split_once(':')
            && key.eq_ignore_ascii_case("range")
        {
            range = Some(value.trim().to_string());
        }
    }

    let cors = format!(
        "Access-Control-Allow-Origin: {UI_ORIGIN}\r\n\
         Access-Control-Allow-Headers: content-type\r\n\
         Access-Control-Allow-Methods: GET, POST, OPTIONS\r\n"
    );

    if method == "OPTIONS" {
        let head = format!("HTTP/1.1 204 No Content\r\n{cors}Content-Length: 0\r\n\r\n");
        return stream.write_all(head.as_bytes()).await;
    }

    if method == "GET" && path == "/events" {
        let head = format!(
            "HTTP/1.1 200 OK\r\n{cors}Content-Type: text/event-stream\r\n\
             Cache-Control: no-cache\r\n\r\n"
        );
        stream.write_all(head.as_bytes()).await?;
        let mut events = node.subscribe();
        loop {
            let chunk = match events.recv().await {
                Ok(event) => format!("data: {}\n\n", json!(event)),
                // Si se perdieron avisos, la interfaz recarga todo.
                Err(RecvError::Lagged(_)) => "data: {\"type\":\"changed\"}\n\n".to_string(),
                Err(RecvError::Closed) => return Ok(()),
            };
            stream.write_all(chunk.as_bytes()).await?;
            stream.flush().await?;
        }
    }

    if method == "GET" && path == "/video" {
        let head = format!(
            "HTTP/1.1 200 OK\r\n{cors}Content-Type: application/octet-stream\r\n\
             Cache-Control: no-cache\r\n\r\n"
        );
        stream.write_all(head.as_bytes()).await?;
        stream.flush().await?;
        let mut frames = node.subscribe_video();
        loop {
            let frame = match frames.recv().await {
                Ok(frame) => frame.to_ui(),
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => return Ok(()),
            };
            stream
                .write_all(&(frame.len() as u32).to_le_bytes())
                .await?;
            stream.write_all(&frame).await?;
            stream.flush().await?;
        }
    }

    if let Some(id) = path.strip_prefix("/file/")
        && method == "GET"
    {
        let (head, body) = match api::file(&node, id, range.as_deref()) {
            Ok(file) => {
                let (from, to) = file.range;
                let status = if file.status == 206 {
                    "206 Partial Content"
                } else {
                    "200 OK"
                };
                let span = if file.status == 206 {
                    format!("Content-Range: bytes {from}-{to}/{}\r\n", file.size)
                } else {
                    String::new()
                };
                let head = format!(
                    "HTTP/1.1 {status}\r\n{cors}Content-Type: {}\r\n{span}Accept-Ranges: bytes\r\n\
                     X-Content-Type-Options: nosniff\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    file.mime,
                    file.body.len()
                );
                (head, file.body)
            }
            Err(e) => {
                let status = match e {
                    friendzz_core::Error::Invalid(_) => "416 Range Not Satisfiable",
                    _ => "404 Not Found",
                };
                (
                    format!(
                        "HTTP/1.1 {status}\r\n{cors}Content-Length: 0\r\nConnection: close\r\n\r\n"
                    ),
                    Vec::new(),
                )
            }
        };
        stream.write_all(head.as_bytes()).await?;
        return stream.write_all(&body).await;
    }

    let (status, body) = match path.strip_prefix("/call/") {
        Some(cmd) if method == "POST" && length <= 2_000_000 => {
            let mut raw = vec![0u8; length];
            stream.read_exact(&mut raw).await?;
            let mut args: Value = serde_json::from_slice(&raw).unwrap_or(Value::Null);
            if (fake_camera && cmd == "videoSet") || (fake_screen && cmd == "screenSet") {
                args["device"] = json!("prueba");
            }
            match api::call(&node, cmd, args).await {
                Ok(value) => ("200 OK", value),
                Err(e) => ("400 Bad Request", json!({ "error": e.to_string() })),
            }
        }
        _ => ("404 Not Found", json!({ "error": "no encontrado" })),
    };
    let body = body.to_string();
    let head = format!(
        "HTTP/1.1 {status}\r\n{cors}Content-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(body.as_bytes()).await
}
