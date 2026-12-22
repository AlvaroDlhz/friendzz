//! friendzz en el navegador.
//!
//! El mismo nodo que el de escritorio, compilado a WebAssembly. Vive en un
//! Web Worker (`app/src/lib/web/worker.ts`): la base de datos va al
//! almacenamiento privado del sitio (OPFS), que solo se puede usar desde ahí,
//! y la red pasa siempre por el relay de iroh, porque una página no puede
//! abrir conexiones directas.
//!
//! La interfaz le habla igual que a la app de escritorio: una orden con sus
//! argumentos en JSON, y una corriente de eventos.

#![cfg(target_family = "wasm")]

use std::{path::PathBuf, sync::Arc, time::Duration};

mod audio;

use friendzz_core::{Config, DbKey, KeyStore, Network, Node, api, voice::AudioHost};
use js_sys::{Function, Uint8Array};
use sqlite_wasm_rs::WasmOsCallback;
use sqlite_wasm_vfs::sahpool::{OpfsSAHError, OpfsSAHPoolCfgBuilder, install};
use tokio::sync::broadcast::error::RecvError;
use wasm_bindgen::prelude::*;

/// Carpeta del perfil dentro del almacenamiento del sitio.
const DATA_DIR: &str = "/friendzz";

fn js_err(e: impl std::fmt::Display) -> JsValue {
    JsValue::from_str(&e.to_string())
}

/// Si el navegador no deja guardar nada aquí, en vez de tenerlo ocupado otra
/// pestaña. Una pestaña con el nodo abierto deja llegar hasta la carpeta y
/// falla después, al tomar los archivos (`NoModificationAllowedError`, o
/// `InvalidStateError` en Safari): eso y lo que no se conozca no entra aquí.
fn storage_denied(e: &OpfsSAHError) -> bool {
    match e {
        OpfsSAHError::NotSupported => true,
        OpfsSAHError::Opfs {
            operation, value, ..
        } => {
            let name = js_sys::Reflect::get(value, &JsValue::from_str("name"))
                .ok()
                .and_then(|name| name.as_string());
            *operation == "get OPFS root"
                || matches!(
                    name.as_deref(),
                    Some("SecurityError" | "NotAllowedError" | "NotSupportedError")
                )
        }
        _ => false,
    }
}

/// Cada cuánto y cuántas veces se vuelve a probar si otro tiene los archivos:
/// unos 6 segundos. Al recargar, el nodo de la página anterior puede seguir
/// vivo un momento; si está en mitad de un trabajo largo (poner al día una
/// base anterior), Chrome espera un par de segundos antes de cortarlo.
const RETRY_EVERY: Duration = Duration::from_millis(150);
const RETRIES: u32 = 40;

/// Si los archivos los tiene otro nodo, de otra pestaña o de la página que se
/// acaba de recargar. Es el único fallo que se arregla esperando: los demás
/// tienen que salir enseguida.
fn in_use(e: &OpfsSAHError) -> bool {
    let OpfsSAHError::Opfs { value, .. } = e else {
        return false;
    };
    let name = js_sys::Reflect::get(value, &JsValue::from_str("name"))
        .ok()
        .and_then(|name| name.as_string());
    // Safari usa el segundo.
    matches!(name.as_deref(), Some("NoModificationAllowedError" | "InvalidStateError"))
}

#[wasm_bindgen(start)]
fn init() {
    console_error_panic_hook::set_once();
    tracing_wasm::set_as_global_default_with_config(
        tracing_wasm::WASMLayerConfigBuilder::new()
            .set_max_level(tracing::Level::INFO)
            .build(),
    );
}

#[wasm_bindgen]
pub struct WebNode {
    node: Node,
}

/// Arranca el nodo. `key` cifra la base (32 bytes); `on_event` recibe cada
/// evento como texto JSON, y `on_video` cada imagen de vídeo de la llamada
/// (como la entrega el escritorio a su interfaz). `network` es `public` o
/// `local`.
#[wasm_bindgen]
pub async fn start(
    key: Uint8Array,
    network: String,
    on_event: Function,
    on_video: Function,
) -> Result<WebNode, JsValue> {
    let key: [u8; 32] = key
        .to_vec()
        .try_into()
        .map_err(|_| js_err("la clave debe tener 32 bytes"))?;

    // Solo un nodo por sitio: el almacenamiento no admite dos a la vez, y
    // la segunda pestaña recibe aquí el error.
    let cfg = OpfsSAHPoolCfgBuilder::new()
        .vfs_name("friendzz")
        .directory("friendzz")
        // La base del perfil, la de los adjuntos y sus diarios, con holgura.
        .initial_capacity(12)
        .build();
    let mut tries = 0;
    while let Err(e) = install::<WasmOsCallback>(&cfg, true).await {
        // Lo que se llegó a tomar en este intento ya se ha soltado.
        if in_use(&e) && !storage_denied(&e) && tries < RETRIES {
            tries += 1;
            friendzz_core::rt::sleep(RETRY_EVERY).await;
            continue;
        }
        tracing::warn!("opfs: {e}");
        let text = if storage_denied(&e) {
            js_err(
                "este navegador no deja guardar datos, quizá por ser una pestaña privada; prueba en una pestaña normal",
            )
        } else {
            js_err(
                "no se pudo abrir el almacenamiento del navegador (¿friendzz está abierto en otra pestaña?)",
            )
        };
        // En otra línea, lo que dijo el navegador (ver `worker.ts`).
        return Err(JsValue::from_str(&format!("{}\n{e}", text.as_string().unwrap_or_default())));
    }
    if tries > 0 {
        tracing::info!("el almacenamiento estaba ocupado: abierto al intento {}", tries + 1);
    }

    // Mientras se ponen al día los datos de una versión anterior, este hilo no
    // contesta a nada, pero sí puede avisar de por dónde va.
    let on_progress = on_event.clone();
    friendzz_core::progress::on_update(move |done, total| {
        let text = format!(r#"{{"type":"updating","done":{done},"total":{total}}}"#);
        let _ = on_progress.call1(&JsValue::NULL, &JsValue::from_str(&text));
    });

    let node = Node::start(Config {
        data_dir: PathBuf::from(DATA_DIR),
        network: if network == "local" {
            Network::Local
        } else {
            Network::Public
        },
        db_key: Some(DbKey {
            key,
            store: KeyStore::Browser,
        }),
        audio: Some(Arc::new(audio::WebHost) as Arc<dyn AudioHost>),
        games: false,
    })
    .await
    .map_err(js_err)?;

    let mut events = node.subscribe();
    wasm_bindgen_futures::spawn_local(async move {
        loop {
            let text = match events.recv().await {
                Ok(event) => serde_json::to_string(&event).unwrap_or_default(),
                Err(RecvError::Lagged(_)) => r#"{"type":"changed"}"#.to_string(),
                Err(RecvError::Closed) => break,
            };
            let _ = on_event.call1(&JsValue::NULL, &JsValue::from_str(&text));
        }
    });

    let mut video = node.subscribe_video();
    wasm_bindgen_futures::spawn_local(async move {
        loop {
            match video.recv().await {
                Ok(frame) => {
                    let data = Uint8Array::from(&frame.to_ui()[..]);
                    let _ = on_video.call1(&JsValue::NULL, &data);
                }
                // Se perdieron imágenes: el descompresor esperará a una completa.
                Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => break,
            }
        }
    });

    Ok(WebNode { node })
}

#[wasm_bindgen]
impl WebNode {
    /// Una orden de la interfaz. Argumentos y respuesta, en texto JSON.
    pub async fn call(&self, cmd: String, args: String) -> Result<String, JsValue> {
        let args = serde_json::from_str(&args).unwrap_or(serde_json::Value::Null);
        let value = api::call(&self.node, &cmd, args).await.map_err(js_err)?;
        Ok(value.to_string())
    }

    /// Un adjunto ya descargado, o un tramo suyo (`range` como en HTTP).
    /// Devuelve `[status, mime, size, from, to, body]`.
    pub fn file(&self, id: String, range: Option<String>) -> Result<js_sys::Array, JsValue> {
        let file = api::file(&self.node, &id, range.as_deref()).map_err(js_err)?;
        let out = js_sys::Array::new();
        out.push(&JsValue::from(file.status));
        out.push(&JsValue::from_str(&file.mime));
        out.push(&JsValue::from_f64(file.size as f64));
        out.push(&JsValue::from_f64(file.range.0 as f64));
        out.push(&JsValue::from_f64(file.range.1 as f64));
        out.push(&Uint8Array::from(&file.body[..]));
        Ok(out)
    }

    /// Una imagen de mi cámara (o de mi pantalla, con `screen`) ya comprimida
    /// por la página. Devuelve si la siguiente ha de ser completa.
    pub fn video_frame(&self, screen: bool, key: bool, width: u16, height: u16, data: Vec<u8>) -> bool {
        self.node.web_video_frame(screen, key, width, height, data)
    }

    /// Conecta el audio de la página para las llamadas (`None` lo
    /// desconecta). `mic_error` dice por qué no hay micrófono, si falta.
    pub fn audio(&self, port: Option<web_sys::MessagePort>, mic_error: Option<String>) {
        audio::connect(port, mic_error);
    }

    /// Cierra las conexiones avisando a los demás.
    pub async fn shutdown(&self) {
        self.node.shutdown().await;
    }
}
