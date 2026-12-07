//! Carcasa de escritorio: arranca el nodo y conecta la interfaz web con él.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use friendzz_core::{Config, DbKey, KeyStore, Network, Node, NodeEvent, api};
use serde_json::{Value, json};
use tauri::{Emitter, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder};
use tokio::sync::broadcast::error::RecvError;

struct AppState {
    node: Node,
    /// Cuántas veces ha pedido la interfaz el vídeo: solo se sirve a la última.
    video_watch: Arc<AtomicU64>,
}

/// Si al cerrar la ventana la app sigue en marcha, en la bandeja del
/// sistema: lo pide la interfaz mientras este equipo aloje algún servidor,
/// y trae los textos del menú en el idioma del usuario.
#[derive(Default)]
struct Background(Mutex<Option<TrayLabels>>);

#[derive(Clone)]
struct TrayLabels {
    open: String,
    quit: String,
    tip: String,
}

const TRAY_ID: &str = "friendzz";

/// La interfaz dice si hay que seguir en marcha con la ventana cerrada.
#[tauri::command]
fn keep_running(
    app: tauri::AppHandle,
    on: bool,
    open: String,
    quit: String,
    tip: String,
) {
    let labels = on.then_some(TrayLabels { open, quit, tip });
    *app.state::<Background>().0.lock().unwrap() = labels;
    if !on {
        // Con la ventana escondida y sin bandeja no habría forma de volver.
        app.remove_tray_by_id(TRAY_ID);
        if let Some(window) = app.get_webview_window("main")
            && !window.is_visible().unwrap_or(true)
        {
            let _ = window.show();
        }
    }
}

/// Pone el icono en la bandeja, con su menú. Devuelve si se pudo: hay
/// escritorios sin bandeja.
fn show_tray(app: &tauri::AppHandle, labels: &TrayLabels) -> bool {
    use tauri::{
        menu::{Menu, MenuItem},
        tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    };
    app.remove_tray_by_id(TRAY_ID);
    let app = app.clone();
    let labels = labels.clone();
    // En Linux, sin la biblioteca de la bandeja la creación aborta.
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        let open = MenuItem::with_id(&app, "open", &labels.open, true, None::<&str>)?;
        let quit = MenuItem::with_id(&app, "quit", &labels.quit, true, None::<&str>)?;
        let menu = Menu::with_items(&app, &[&open, &quit])?;
        let mut tray = TrayIconBuilder::with_id(TRAY_ID)
            .tooltip(&labels.tip)
            .menu(&menu)
            .show_menu_on_left_click(false)
            .on_menu_event(|app, event| match event.id().as_ref() {
                "open" => focus_main(app),
                "quit" => app.exit(0),
                _ => {}
            })
            .on_tray_icon_event(|tray, event| {
                if let TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } = event
                {
                    focus_main(tray.app_handle());
                }
            });
        if let Some(icon) = app.default_window_icon() {
            tray = tray.icon(icon.clone());
        }
        tray.build(&app).map(|_| ())
    }))
    .is_ok_and(|built: tauri::Result<()>| built.is_ok())
}

/// Carpetas donde las distribuciones de Linux dejan los diccionarios.
#[cfg(target_os = "linux")]
const DICT_DIRS: [&str; 3] = [
    "/usr/share/hunspell",
    "/usr/share/myspell",
    "/usr/share/myspell/dicts",
];

/// Si un nombre es el de un diccionario de un idioma, como `es` o `es_MX`.
#[cfg(target_os = "linux")]
fn is_dict_name(name: &str) -> bool {
    let (lang, region) = name.split_once('_').unwrap_or((name, ""));
    (2..=3).contains(&lang.len())
        && lang.bytes().all(|b| b.is_ascii_lowercase())
        && (region.is_empty() || (region.len() == 2 && region.bytes().all(|b| b.is_ascii_uppercase())))
}

/// Lo que la interfaz necesita saber del corrector ortográfico: si los
/// idiomas se eligen aquí (Linux) o los pone el sistema, y qué diccionarios
/// hay instalados.
#[tauri::command]
fn spellcheck_info() -> Value {
    #[cfg(target_os = "linux")]
    {
        let mut dicts: Vec<String> = DICT_DIRS
            .iter()
            .filter_map(|dir| std::fs::read_dir(dir).ok())
            .flatten()
            .filter_map(|entry| {
                let path = entry.ok()?.path();
                let stem = path.file_stem()?.to_str()?;
                (path.extension()?.to_str()? == "dic" && is_dict_name(stem)).then(|| stem.to_string())
            })
            .collect();
        dicts.sort();
        dicts.dedup();
        json!({ "picks": true, "dicts": dicts })
    }
    #[cfg(not(target_os = "linux"))]
    json!({ "picks": false, "dicts": [] })
}

/// Enciende o apaga el corrector y dice qué idiomas corrige. Fuera de
/// Linux no hace nada: allí manda el sistema y basta con lo que la interfaz
/// marca en cada cuadro de texto.
#[tauri::command]
fn spellcheck_set(app: tauri::AppHandle, on: bool, langs: Vec<String>) {
    #[cfg(target_os = "linux")]
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.with_webview(move |webview| {
            use webkit2gtk::{WebContextExt, WebViewExt};
            let Some(context) = webview.inner().context() else {
                return;
            };
            let langs: Vec<&str> = langs
                .iter()
                .map(String::as_str)
                .filter(|lang| is_dict_name(lang))
                .collect();
            context.set_spell_checking_languages(&langs);
            context.set_spell_checking_enabled(on && !langs.is_empty());
        });
    }
    #[cfg(not(target_os = "linux"))]
    let _ = (app, on, langs);
}

/// Archivos que el usuario acaba de soltar sobre la ventana: los únicos que
/// la interfaz puede pedir que se lean del disco.
#[derive(Default)]
struct Dropped(Mutex<Vec<PathBuf>>);

/// Tamaño máximo de un adjunto; el mismo límite que aplica la interfaz.
const MAX_DROPPED_BYTES: u64 = 100 * 1024 * 1024;

/// Contenido de un archivo recién soltado sobre la ventana.
#[tauri::command]
async fn read_dropped(
    dropped: tauri::State<'_, Dropped>,
    path: String,
) -> Result<tauri::ipc::Response, String> {
    let path = PathBuf::from(path);
    if !dropped.0.lock().unwrap().contains(&path) {
        return Err("ese archivo no se soltó aquí".into());
    }
    let bytes = tauri::async_runtime::spawn_blocking(move || {
        let meta = std::fs::metadata(&path).map_err(|e| e.to_string())?;
        if !meta.is_file() {
            return Err("Las carpetas no se pueden enviar; suelta un archivo.".to_string());
        }
        if meta.len() > MAX_DROPPED_BYTES {
            return Err("Ese archivo supera el máximo de 100 MB.".to_string());
        }
        std::fs::read(&path).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())??;
    Ok(tauri::ipc::Response::new(bytes))
}

/// Única orden que usa la interfaz; el núcleo decide qué hacer con ella.
/// Abre un enlace web en el navegador del equipo. Solo direcciones web: la
/// dirección va como un único argumento, sin pasar por ningún intérprete.
/// Trae la ventana al frente.
fn focus_main(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

/// Enseña un aviso del sistema. Los que llevan la misma `tag` se sustituyen
/// entre sí donde el sistema lo permite, y `target` vuelve a la interfaz si
/// se pulsa el aviso, para que abra ese chat.
#[tauri::command]
fn notify(app: tauri::AppHandle, title: String, body: String, tag: String, target: String) {
    #[cfg(target_os = "linux")]
    {
        // Esperar a que lo pulsen o lo cierren ocupa un hilo.
        std::thread::spawn(move || {
            // Hay escritorios que leen el texto como HTML.
            let plain = body.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
            let id = tag.bytes().fold(2166136261u32, |h, b| (h ^ b as u32).wrapping_mul(16777619));
            let shown = notify_rust::Notification::new()
                .appname("friendzz")
                .summary(&title)
                .body(&plain)
                .icon("friendzz")
                .id(id.max(1))
                .action("default", "friendzz")
                .show();
            if let Ok(handle) = shown {
                handle.wait_for_action(|action| {
                    if action == "default" {
                        focus_main(&app);
                        let _ = app.emit("notice-open", target.clone());
                    }
                });
            }
        });
    }
    #[cfg(not(target_os = "linux"))]
    {
        use tauri_plugin_notification::{NotificationExt, PermissionState};
        let _ = (tag, target);
        let notifications = app.notification();
        if !matches!(notifications.permission_state(), Ok(PermissionState::Granted)) {
            let _ = notifications.request_permission();
        }
        let _ = notifications.builder().title(title).body(body).show();
    }
}

#[tauri::command]
fn open_link(url: String) -> Result<(), String> {
    let parsed = tauri::Url::parse(&url).map_err(|_| "enlace no válido".to_string())?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err("enlace no válido".into());
    }
    let mut command = if cfg!(target_os = "windows") {
        let mut c = std::process::Command::new("rundll32");
        c.arg("url.dll,FileProtocolHandler");
        c
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("open")
    } else {
        std::process::Command::new("xdg-open")
    };
    command
        .arg(parsed.as_str())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("no se pudo abrir el navegador: {e}"))
}

/// Entrega a la interfaz el vídeo de la llamada, imagen a imagen.
#[tauri::command]
fn video_watch(
    state: tauri::State<'_, AppState>,
    on_frame: tauri::ipc::Channel<tauri::ipc::InvokeResponseBody>,
) {
    let mut frames = state.node.subscribe_video();
    let (turn, latest) = (
        state.video_watch.fetch_add(1, Ordering::Relaxed) + 1,
        state.video_watch.clone(),
    );
    tauri::async_runtime::spawn(async move {
        loop {
            let frame = match frames.recv().await {
                Ok(frame) => frame,
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => break,
            };
            // Si la interfaz se recargó, hay otra entrega más nueva.
            if latest.load(Ordering::Relaxed) != turn
                || on_frame
                    .send(tauri::ipc::InvokeResponseBody::Raw(frame.to_ui()))
                    .is_err()
            {
                break;
            }
        }
    });
}

#[tauri::command]
async fn call(
    state: tauri::State<'_, AppState>,
    cmd: String,
    args: Option<Value>,
) -> Result<Value, String> {
    api::call(&state.node, &cmd, args.unwrap_or(Value::Null))
        .await
        .map_err(|e| e.to_string())
}

/// Pregunta dónde guardar un archivo adjunto y lo deja allí descifrado.
/// Devuelve `false` si el usuario cancela.
#[tauri::command]
async fn save_file(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    id: String,
    name: String,
) -> Result<bool, String> {
    use tauri_plugin_dialog::DialogExt;
    let Some(dest) = app.dialog().file().set_file_name(name).blocking_save_file() else {
        return Ok(false);
    };
    let dest = dest.into_path().map_err(|e| e.to_string())?;
    let node = state.node.clone();
    // Descifrar un archivo grande tarda: fuera del hilo de la interfaz.
    tauri::async_runtime::spawn_blocking(move || {
        node.export_file(&id, &dest)?;
        mark_downloaded(&dest);
        Ok::<_, friendzz_core::Error>(())
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;
    Ok(true)
}

/// Deja dicho al sistema que el archivo vino de fuera, como hace un
/// navegador con lo que descarga: en Windows, así avisa antes de abrir un
/// programa y abre los documentos en modo protegido. Si no se puede, el
/// archivo se queda guardado igual.
#[cfg(windows)]
fn mark_downloaded(dest: &std::path::Path) {
    // Es un flujo de datos aparte del mismo archivo, que solo existe en NTFS.
    let mut mark = dest.as_os_str().to_owned();
    mark.push(":Zone.Identifier");
    // La zona 3 es «internet».
    let _ = std::fs::write(mark, "[ZoneTransfer]\r\nZoneId=3\r\n");
}

/// En los demás sistemas no hay marca que poner: el archivo se guarda sin
/// permiso de ejecución, y para abrir un programa hay que dárselo a mano.
#[cfg(not(windows))]
fn mark_downloaded(_dest: &std::path::Path) {}

/// De dónde se descargan las actualizaciones y con qué clave se comprueban.
/// Solo existen en las versiones publicadas (ver `build.rs`).
const UPDATE_URL: Option<&str> = option_env!("FRIENDZZ_UPDATE_URL");
const UPDATE_PUBKEY: Option<&str> = option_env!("FRIENDZZ_UPDATE_PUBKEY");

fn updates_enabled() -> bool {
    UPDATE_URL.is_some() && UPDATE_PUBKEY.is_some()
}

/// Versión instalada y si este programa sabe actualizarse solo.
#[tauri::command]
fn app_version(app: tauri::AppHandle) -> Value {
    json!({
        "version": app.package_info().version.to_string(),
        "updates": updates_enabled(),
    })
}

async fn find_update(
    app: &tauri::AppHandle,
) -> Result<Option<tauri_plugin_updater::Update>, String> {
    use tauri_plugin_updater::UpdaterExt;
    let (Some(url), Some(key)) = (UPDATE_URL, UPDATE_PUBKEY) else {
        return Ok(None);
    };
    let url = url
        .parse()
        .map_err(|_| "dirección de actualizaciones no válida")?;
    app.updater_builder()
        .pubkey(key)
        .endpoints(vec![url])
        .map_err(|e| e.to_string())?
        .build()
        .map_err(|e| e.to_string())?
        .check()
        .await
        .map_err(|e| format!("no se pudo buscar actualizaciones: {e}"))
}

/// Versión nueva disponible, si la hay.
#[tauri::command]
async fn update_check(app: tauri::AppHandle) -> Result<Option<Value>, String> {
    Ok(find_update(&app)
        .await?
        .map(|update| json!({ "version": update.version, "notes": update.body })))
}

/// Descarga la versión nueva, comprueba su firma, la instala y reinicia.
/// Va avisando del progreso con el evento `update`.
#[tauri::command]
async fn update_install(app: tauri::AppHandle) -> Result<(), String> {
    let Some(update) = find_update(&app).await? else {
        return Err("ya tienes la última versión".into());
    };
    let progress = app.clone();
    let mut done = 0u64;
    update
        .download_and_install(
            move |chunk, total| {
                done += chunk as u64;
                let _ = progress.emit("update", json!({ "done": done, "total": total }));
            },
            || {},
        )
        .await
        .map_err(|e| format!("no se pudo instalar la actualización: {e}"))?;
    app.restart()
}

/// Perfil elegido con `FRIENDZZ_PROFILE`. Cada perfil es una identidad
/// distinta, lo que permite abrir varias instancias en el mismo equipo.
fn profile_name() -> String {
    std::env::var("FRIENDZZ_PROFILE")
        .ok()
        .filter(|p| {
            !p.is_empty()
                && p.len() <= 32
                && p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        })
        .unwrap_or_else(|| "default".into())
}

/// Clave que cifra la base de datos del perfil. Vive en el llavero del
/// sistema; si no hay ninguno disponible, en un archivo junto a la base.
fn db_key(data_dir: &Path, profile: &str) -> Result<DbKey, Box<dyn std::error::Error>> {
    // Un perfil que ya usa archivo sigue con él.
    if data_dir.join("db.key").exists() {
        return Ok(DbKey::from_file(data_dir)?);
    }
    let needed = DbKey::needed(data_dir)?;
    let lost = || "no se encontró en el llavero del sistema la clave de la base de datos";
    let entry = match keyring::Entry::new("friendzz", profile) {
        Ok(entry) => entry,
        Err(_) if needed => return Err(lost().into()),
        Err(_) => return Ok(DbKey::from_file(data_dir)?),
    };
    match entry.get_secret() {
        Ok(secret) => {
            let key = <[u8; 32]>::try_from(secret).map_err(|_| lost())?;
            Ok(DbKey {
                key,
                store: KeyStore::Keyring,
            })
        }
        // Nunca se crea una clave nueva si ya hay una base cifrada con otra.
        Err(_) if needed => Err(lost().into()),
        Err(keyring::Error::NoEntry) => {
            let mut key = [0u8; 32];
            getrandom::fill(&mut key).map_err(|e| e.to_string())?;
            // Solo se usa si el llavero la devuelve igual al releerla.
            let saved =
                entry.set_secret(&key).is_ok() && entry.get_secret().is_ok_and(|s| s == key);
            if saved {
                Ok(DbKey {
                    key,
                    store: KeyStore::Keyring,
                })
            } else {
                let _ = entry.delete_credential();
                Ok(DbKey::from_file(data_dir)?)
            }
        }
        Err(_) => Ok(DbKey::from_file(data_dir)?),
    }
}

/// Respuesta a una petición de un adjunto hecha por la vista web.
fn media_response(
    app: &tauri::AppHandle,
    request: &tauri::http::Request<Vec<u8>>,
) -> tauri::http::Response<Vec<u8>> {
    use tauri::http::{Response, StatusCode, header};
    let empty = |status: StatusCode| Response::builder().status(status).body(Vec::new()).unwrap();
    let Some(state) = app.try_state::<AppState>() else {
        return empty(StatusCode::SERVICE_UNAVAILABLE);
    };
    let id = request.uri().path().trim_start_matches('/');
    let range = request
        .headers()
        .get(header::RANGE)
        .and_then(|value| value.to_str().ok());
    match api::file(&state.node, id, range) {
        Ok(file) => {
            let mut response = Response::builder()
                .status(file.status)
                .header(header::CONTENT_TYPE, file.mime)
                .header(header::ACCEPT_RANGES, "bytes")
                .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
                .header(header::CONTENT_LENGTH, file.body.len());
            if file.status == 206 {
                let (from, to) = file.range;
                response = response.header(
                    header::CONTENT_RANGE,
                    format!("bytes {from}-{to}/{}", file.size),
                );
            }
            response.body(file.body).unwrap()
        }
        Err(friendzz_core::Error::Invalid(_)) => empty(StatusCode::RANGE_NOT_SATISFIABLE),
        Err(_) => empty(StatusCode::NOT_FOUND),
    }
}

fn main() {
    let mut builder = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init());
    if updates_enabled() {
        builder = builder.plugin(tauri_plugin_updater::Builder::new().build());
    }
    let app = builder
        .manage(Dropped::default())
        .manage(Background::default())
        // Los archivos soltados sobre la ventana los recoge la app y avisa a
        // la interfaz con su ruta; aquí se apunta cuáles son.
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::DragDrop(tauri::DragDropEvent::Drop { paths, .. }) = event {
                *window.state::<Dropped>().0.lock().unwrap() = paths.clone();
            }
            // Alojando un servidor, cerrar la ventana no apaga la app: se
            // queda en la bandeja. Si no hay bandeja, se minimiza.
            if let tauri::WindowEvent::CloseRequested { api, .. } = event
                && window.label() == "main"
            {
                let labels = window.state::<Background>().0.lock().unwrap().clone();
                if let Some(labels) = labels {
                    api.prevent_close();
                    if show_tray(window.app_handle(), &labels) {
                        let _ = window.hide();
                    } else {
                        let _ = window.minimize();
                    }
                }
            }
        })
        // Los adjuntos se muestran pidiéndolos por esta dirección: la vista
        // web los recibe por tramos, sin cargar el archivo entero.
        .register_asynchronous_uri_scheme_protocol("media", |ctx, request, responder| {
            let app = ctx.app_handle().clone();
            tauri::async_runtime::spawn_blocking(move || {
                responder.respond(media_response(&app, &request))
            });
        })
        .setup(|app| {
            let profile = profile_name();
            let data_dir = app.path().app_data_dir()?.join("profiles").join(&profile);
            std::fs::create_dir_all(&data_dir)?;
            let db_key = Some(db_key(&data_dir, &profile)?);
            let node = tauri::async_runtime::block_on(Node::start(Config {
                data_dir,
                network: Network::Public,
                db_key,
                audio: None,
                games: true,
            }))?;

            // Reenvía los avisos del nodo a la interfaz.
            let mut events = node.subscribe();
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    let event = match events.recv().await {
                        Ok(event) => event,
                        // Si se perdieron avisos, la interfaz recarga todo.
                        Err(RecvError::Lagged(_)) => NodeEvent::Changed,
                        Err(RecvError::Closed) => break,
                    };
                    let _ = handle.emit("node", event);
                }
            });
            app.manage(AppState {
                node,
                video_watch: Arc::default(),
            });

            let title = if profile == "default" {
                "friendzz".to_string()
            } else {
                format!("friendzz — {profile}")
            };
            WebviewWindowBuilder::new(app, "main", WebviewUrl::default())
                .title(title)
                .inner_size(1120.0, 720.0)
                .min_inner_size(720.0, 480.0)
                // La interfaz dibuja su propia barra superior.
                .decorations(false)
                .build()?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            call,
            video_watch,
            open_link,
            notify,
            keep_running,
            spellcheck_info,
            spellcheck_set,
            save_file,
            read_dropped,
            app_version,
            update_check,
            update_install
        ])
        .build(tauri::generate_context!())
        .expect("no se pudo iniciar friendzz");

    app.run(|handle, event| {
        if let RunEvent::Exit = event {
            // Cierra las conexiones avisando a los demás nodos.
            let node = handle.state::<AppState>().node.clone();
            tauri::async_runtime::block_on(node.shutdown());
        }
    });
}
