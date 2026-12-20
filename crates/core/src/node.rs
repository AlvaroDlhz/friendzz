//! El nodo: mantiene conexiones con los demás, sincroniza los registros y
//! ofrece la API que usa la interfaz.

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
    time::Duration,
};

use iroh::{
    Endpoint, EndpointAddr, PublicKey, SecretKey,
    endpoint::{Connection, presets},
};
use tokio::sync::{Notify, broadcast, mpsc};
use tracing::{debug, warn};

use crate::{
    codes::{FriendCode, ServerInvite},
    crypto::{self, Key, PqSigner},
    error::{Error, Result},
    event::{
        ARTIFACT_BOARD, ARTIFACT_CALENDAR, ARTIFACT_CONVERTER, ARTIFACT_TASKS, ARTIFACT_WIKI, MAX_WIKI_BODY_CHARS, split_skill, valid_wiki, seal_private, valid_calendar, valid_task, BoardItemId, ChannelId, DM_CHANNEL, EpochId, Event, EventBody, Id32,
        MAX_BOARD_ITEMS, MAX_BOARD_LIVE_BYTES, MAX_CHANNELS, Payload, SignedEvent, SignedProfile, blob_hash,
        dm_log_id, epoch_id, hex, image_mime, now_ms, parse_status, pq_pin, status_name, unhex,
        valid_board_put, valid_description, valid_emoji, valid_name, valid_poll,
        valid_poll_vote, valid_status, valid_text, MAX_MENTIONS, Mention, valid_handle, STATUS_INVISIBLE,
    },
    files::{
        BLOCK, DEFAULT_FILE_LIMIT, FILE_LIMITS, FileRef, FileStore, MAX_PACK_STICKERS, MAX_STICKER_BYTES, MAX_THUMB_BYTES, PackRef,
        READ_BLOCKS, Upload, WIRE_CHUNK, clean_file_name, pack_list, read_pack_list,
        valid_pack_name,
    },
    links,
    rt::{self, Instant},
    games::{self, ManualGame, Playing},
    proto::{
        ACTIVITY_VERSION, ALPN, BATCH_BYTES, Msg, PROTO_VERSION, SCREEN_VERSION, VIDEO_VERSION,
        handshake, read_msg,
        write_msg,
    },
    store::{AUTO_IMAGES, AUTO_IMAGES_MODES, Applied, DraftPlace, Ingest, OwnProfile, Store},
    video::{self, Camera, Feed, MAX_FRAME_BYTES, Reorder, VideoFrame},
    views::{
        ActivityView, AudioView, BoardItemView, CalendarEventView, TaskView, WikiArticleView, GameView, GamesView, CamerasView, ScreenView, BanView, ChannelKind, ChannelView, ContactView, DraftView, GifView, InboxView, InviteView, LinkItem, Me,
        MediaCounts,
        MemberView, MessageView, NodeEvent, PersonView, PlayerView, Security, ServerView, StickerPackView, VoiceCurrent,
        VoiceParticipant,
        VoiceView,
    },
    voice::{AudioHost, Engine, EngineConfig, EngineEvent, MAX_VOICE_MEMBERS},
};

const RECONNECT_EVERY: Duration = Duration::from_secs(10);
const DIAL_TIMEOUT: Duration = Duration::from_secs(20);
const JOIN_WAIT: Duration = Duration::from_secs(15);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
const ONLINE_WAIT: Duration = Duration::from_secs(5);
/// Tiempo sin recibir nada tras el que se prueba con otro miembro.
const DOWNLOAD_STALL: Duration = Duration::from_secs(30);
/// Archivos que se pueden estar preparando para enviar a la vez.
const MAX_UPLOADS: usize = 8;
/// Lo más que puede durar una invitación con caducidad, y sus usos.
const MAX_INVITE_SECS: u64 = 365 * 24 * 3600;
const MAX_INVITE_USES: u32 = 1000;
/// GIFs que se ofrecen para enviar.
const MAX_GIFS: u32 = 200;
/// Lo más que ocupa un borrador. Cabe de sobra lo más largo que se puede
/// enviar, una skill en JSON con cada carácter escapado (unos 235 KiB).
const MAX_DRAFT_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Network {
    /// Relays y descubrimiento públicos de iroh: funciona entre equipos
    /// distintos a través de internet.
    Public,
    /// Sin relay ni descubrimiento; solo direcciones directas. Para pruebas.
    Local,
}

#[derive(Clone)]
pub struct Config {
    /// Carpeta del perfil. Cada perfil es una identidad distinta.
    pub data_dir: PathBuf,
    pub network: Network,
    /// Clave con la que se cifra la base en disco. Sin ella queda en claro.
    pub db_key: Option<DbKey>,
    /// Micrófono y altavoces. Sin indicar, los del equipo.
    pub audio: Option<Arc<dyn AudioHost>>,
    /// Mirar a qué se juega en este equipo para enseñárselo a los demás.
    pub games: bool,
}

#[derive(Clone)]
pub struct DbKey {
    pub key: [u8; 32],
    pub store: KeyStore,
}

/// Dónde se guarda la clave de la base de datos.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyStore {
    /// Llavero del sistema operativo.
    Keyring,
    /// Archivo junto a la base, solo legible por el usuario.
    File,
    /// Almacenamiento privado del sitio, en el navegador.
    Browser,
}

impl DbKey {
    /// Clave guardada en un archivo de la carpeta del perfil.
    #[cfg(not(target_family = "wasm"))]
    pub fn from_file(data_dir: &std::path::Path) -> Result<DbKey> {
        std::fs::create_dir_all(data_dir)?;
        Ok(DbKey {
            key: crate::store::file_key(data_dir)?,
            store: KeyStore::File,
        })
    }

    /// Si el perfil ya tiene una base cifrada, cuya clave no se puede perder.
    #[cfg(not(target_family = "wasm"))]
    pub fn needed(data_dir: &std::path::Path) -> Result<bool> {
        crate::store::has_encrypted_db(data_dir)
    }
}

/// Ajuste guardado: no usar conexiones directas.
const RELAY_ONLY: &str = "relay_only";
/// Ajuste de no sacar vistas previas de los enlaces que envío.
const NO_LINK_PREVIEWS: &str = "no_link_previews";

/// Ajuste de no enseñar a qué estoy jugando.
const NO_GAME_ACTIVITY: &str = "no_game_activity";
/// Juegos añadidos a mano, en JSON.
const MANUAL_GAMES: &str = "manual_games";
/// Cada cuánto se mira qué programas hay abiertos, y cada cuántas de esas
/// veces se vuelve a leer qué juegos hay instalados.
const GAMES_EVERY: Duration = Duration::from_secs(15);
const GAMES_RELOAD: u32 = 20;

type Outbox = mpsc::UnboundedSender<Msg>;

/// Una conexión abierta con otro usuario.
struct Link {
    id: u64,
    out: Outbox,
    conn: Connection,
    /// Clave de los paquetes de voz que envío por ella.
    voice_tx: Key,
    /// Paquetes de voz e imágenes de vídeo enviados: ninguno repite número.
    sent: AtomicU64,
    /// Imágenes de vídeo aún saliendo por esta conexión.
    video_pending: AtomicUsize,
    /// La conexión no daba abasto y se dejaron de enviar imágenes: no se
    /// retoma hasta una completa. Así empieza también una recién abierta.
    /// La cámara y la pantalla llevan cada una su cuenta.
    video_skip: [AtomicBool; 2],
}

/// Con cuántas imágenes en cola se da una conexión por saturada, y con
/// cuántas se vuelve a enviar.
const VIDEO_MAX_PENDING: usize = 30;
const VIDEO_RESUME: usize = 4;
/// Marca de un flujo que trae una imagen de vídeo.
const STREAM_VIDEO: u8 = 1;
/// Marca de un flujo que trae una imagen de la pantalla de alguien. Quien no
/// la conoce la descarta sin más.
const STREAM_SCREEN: u8 = 2;

/// Estado de la voz. No se guarda en disco: se pierde al cerrar.
#[derive(Default)]
struct Voice {
    current: Option<Call>,
    /// En qué canal está cada usuario conectado que está en alguno.
    peers: HashMap<Id32, PeerVoice>,
    speaking: HashSet<Id32>,
    /// Prueba de micrófono en curso.
    test: Option<Engine>,
}

/// El canal de voz en el que estoy.
struct Call {
    server: Id32,
    channel: ChannelId,
    muted: bool,
    deafened: bool,
    error: Option<String>,
    engine: Engine,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct PeerVoice {
    server: Id32,
    channel: ChannelId,
    muted: bool,
    deafened: bool,
}

const AUDIO_INPUT: &str = "audio_input";
const AUDIO_OUTPUT: &str = "audio_output";
const VIDEO_INPUT: &str = "video_input";

struct Inner {
    endpoint: Endpoint,
    sk: SecretKey,
    /// Clave de firma post-cuántica, que acompaña a la de `sk`.
    pq: PqSigner,
    key_store: Option<KeyStore>,
    /// Si este arranque se hizo sin conexiones directas.
    relay_only: bool,
    /// Alguien con quien hablo usa una versión más nueva que esta.
    outdated: AtomicBool,
    me: Id32,
    network: Network,
    store: Mutex<Store>,
    /// Conexiones abiertas con cada usuario.
    conns: Mutex<HashMap<Id32, Vec<Arc<Link>>>>,
    /// Usuarios a los que estoy llamando o con los que mantengo una conexión
    /// iniciada por mí.
    dialing: Mutex<HashSet<Id32>>,
    events: broadcast::Sender<NodeEvent>,
    next_conn: AtomicU64,
    /// Despierta al bucle de reconexión.
    kick: Notify,
    /// Imágenes ya pedidas a cada usuario en su conexión actual.
    asked: Mutex<HashSet<(Id32, Id32)>>,
    /// Quién me pidió cada imagen que yo aún no tenía, para enviársela
    /// cuando me llegue.
    waiting: Mutex<HashMap<Id32, HashSet<Id32>>>,
    /// Claves de época y perfiles ya pedidos a cada usuario en su conexión
    /// actual.
    asked_keys: Mutex<HashSet<(Id32, EpochId)>>,
    asked_profiles: Mutex<HashSet<(Id32, Id32)>>,
    /// Quién me pidió una clave de época que yo aún no tenía.
    key_waiting: Mutex<HashMap<(Id32, EpochId), HashSet<Id32>>>,
    audio: Arc<dyn AudioHost>,
    voice: Mutex<Voice>,
    /// Mi cámara, si está encendida, y por qué se apagó si falló.
    camera: Mutex<Option<Camera>>,
    camera_error: Mutex<Option<String>>,
    /// Mi pantalla, si la estoy compartiendo, y por qué se cortó si falló.
    screen: Mutex<Option<Camera>>,
    screen_error: Mutex<Option<String>>,
    /// Vídeo listo para la interfaz: el de los demás y el mío.
    video_tx: broadcast::Sender<Arc<VideoFrame>>,
    /// Orden de las imágenes que llegan de cada persona.
    video_in: Mutex<HashMap<(Id32, bool), Reorder>>,
    /// Versión del protocolo que habla cada usuario conectado.
    versions: Mutex<HashMap<Id32, u32>>,
    /// Si este nodo mira a qué se juega en el equipo.
    games: bool,
    /// Despierta a quien mira los programas abiertos.
    games_kick: Notify,
    /// Cuántos juegos de las tiendas se reconocen solos.
    games_known: AtomicU64,
    /// El juego detectado, se enseñe o no.
    playing: Mutex<Option<Playing>>,
    /// Lo último que conté a los demás sobre a qué juego.
    shared: Mutex<Option<Playing>>,
    /// A qué juega cada usuario conectado.
    activity: Mutex<HashMap<Id32, Playing>>,
    /// Para lanzar tareas de red desde hilos que no son de la red.
    runtime: rt::Handle,
    files: FileStore,
    /// Archivos que la interfaz está entregando para enviarlos.
    uploads: Mutex<HashMap<u64, Upload>>,
    next_upload: AtomicU64,
    downloads: Mutex<HashMap<Id32, Download>>,
    /// Servidores quitados de mi lista.
    hidden: Mutex<HashSet<String>>,
}

/// Descarga en curso de un archivo adjunto.
struct Download {
    log: Id32,
    /// Tamaño del archivo cifrado.
    size: u64,
    done: u64,
    part: crate::disk::DiskFile,
    /// A quién se lo estoy pidiendo.
    peer: Option<Id32>,
    /// Quién ya dijo que no lo tiene.
    tried: HashSet<Id32>,
    last: Instant,
}

/// Datos de un archivo que acompañan a su envío.
pub struct Attachment<'a> {
    pub upload: &'a str,
    pub name: &'a str,
    pub mime: &'a str,
    pub thumb: Option<Vec<u8>>,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone)]
pub struct Node {
    inner: Arc<Inner>,
}

impl Node {
    pub async fn start(config: Config) -> Result<Node> {
        crate::disk::create_dir_all(&config.data_dir)?;
        crate::disk::mount(&config.data_dir)?;
        let mut store = Store::open(
            &config.data_dir.join("friendzz.db"),
            config.db_key.as_ref().map(|k| &k.key),
        )?;
        let key_store = config.db_key.as_ref().map(|k| k.store);
        // Sin transportes IP todo pasa por el relay y nadie ve mi dirección.
        // En el navegador no hay otra forma: todo va siempre por el relay.
        let relay_only = cfg!(target_family = "wasm")
            || (config.network == Network::Public && store.flag(RELAY_ONLY)?);
        let sk = store.secret_key()?;
        let pq = PqSigner::from_seed(&store.pq_seed()?);
        let me = *sk.public().as_bytes();
        store.resign_own(&me, &pq)?;
        // Tras actualizar, lo que la versión anterior no entendía se aplica.
        store.retry_unknown(&me, now_ms())?;
        // El chat de notas privadas existe siempre.
        store.ensure_dm(&me, &me, now_ms())?;
        let outdated = store.has_unknown()?;
        let hidden = store.hidden_marks()?;
        store.gc_blobs()?;
        let files = FileStore::open(config.data_dir.join("files"))?;
        files.gc(&store.file_ids()?)?;
        store.set_files(files.clone());
        // Un perfil anterior a las firmas post-cuánticas se vuelve a firmar.
        let stale_profile =
            valid_name(&store.own_profile(&me)?.name) && store.pq_key(&me)?.is_none();

        let builder = match config.network {
            // En el navegador no hay transportes IP: ya va todo por el relay.
            #[cfg(not(target_family = "wasm"))]
            Network::Public if relay_only => Endpoint::builder(presets::N0).clear_ip_transports(),
            Network::Public => Endpoint::builder(presets::N0),
            Network::Local => Endpoint::builder(presets::Minimal),
        };
        let endpoint = builder
            .secret_key(sk.clone())
            .alpns(vec![ALPN.to_vec()])
            .bind()
            .await
            .map_err(net)?;

        let (events, _) = broadcast::channel(1024);
        let inner = Arc::new(Inner {
            me,
            endpoint,
            sk,
            pq,
            network: config.network,
            key_store,
            relay_only,
            outdated: AtomicBool::new(outdated),
            store: Mutex::new(store),
            conns: Mutex::new(HashMap::new()),
            dialing: Mutex::new(HashSet::new()),
            events,
            next_conn: AtomicU64::new(1),
            kick: Notify::new(),
            asked: Mutex::new(HashSet::new()),
            waiting: Mutex::new(HashMap::new()),
            asked_keys: Mutex::new(HashSet::new()),
            asked_profiles: Mutex::new(HashSet::new()),
            key_waiting: Mutex::new(HashMap::new()),
            audio: config.audio.unwrap_or_else(default_audio),
            voice: Mutex::new(Voice::default()),
            camera: Mutex::new(None),
            camera_error: Mutex::new(None),
            screen: Mutex::new(None),
            screen_error: Mutex::new(None),
            video_tx: broadcast::channel(256).0,
            video_in: Mutex::new(HashMap::new()),
            versions: Mutex::new(HashMap::new()),
            games: config.games,
            games_kick: Notify::new(),
            games_known: AtomicU64::new(0),
            playing: Mutex::new(None),
            shared: Mutex::new(None),
            activity: Mutex::new(HashMap::new()),
            runtime: rt::Handle::current(),
            files,
            uploads: Mutex::new(HashMap::new()),
            next_upload: AtomicU64::new(1),
            downloads: Mutex::new(HashMap::new()),
            hidden: Mutex::new(hidden),
        });
        if stale_profile {
            inner.update_profile(|_, _| Ok(()))?;
        }
        // Quien viene de una versión sin @ se queda con el de su nombre.
        inner.claim_handle()?;

        rt::spawn(accept_loop(inner.clone()));
        rt::spawn(connect_loop(inner.clone()));
        if config.games {
            rt::spawn(games_loop(inner.clone()));
        }
        Ok(Node { inner })
    }

    /// Cierra las conexiones avisando a los demás nodos.
    pub async fn shutdown(&self) {
        self.inner.endpoint.close().await;
        self.inner.kick.notify_one();
    }

    pub fn subscribe(&self) -> broadcast::Receiver<NodeEvent> {
        self.inner.events.subscribe()
    }

    // ── Identidad ───────────────────────────────────────────────────────

    pub fn me(&self) -> Result<Me> {
        let store = self.inner.store();
        let profile = store.own_profile(&self.inner.me)?;
        let (handle, handle_set) = store.own_handle(&self.inner.me)?;
        Ok(Me {
            activity: self.inner.shared.lock().unwrap().as_ref().map(activity_view),
            handle,
            handle_set,
            id: hex(&self.inner.me),
            name: profile.name,
            avatar: store.own_avatar_view(&self.inner.me)?,
            status: status_name(profile.status),
            status_text: profile.status_text,
        })
    }

    // ── Seguridad ───────────────────────────────────────────────────────

    pub fn security(&self) -> Result<Security> {
        // El almacén se toma una sola vez: pedirlo dos veces en la misma
        // expresión deja el hilo esperándose a sí mismo.
        let (relay_only, no_previews, auto_images) = {
            let store = self.inner.store();
            (store.flag(RELAY_ONLY)?, store.flag(NO_LINK_PREVIEWS)?, store.auto_images()?)
        };
        Ok(Security {
            key_store: match self.inner.key_store {
                Some(KeyStore::Keyring) => "keyring",
                Some(KeyStore::File) => "file",
                Some(KeyStore::Browser) => "browser",
                None => "none",
            },
            relay_only: relay_only || cfg!(target_family = "wasm"),
            link_previews: !no_previews && !cfg!(target_family = "wasm"),
            auto_images,
            relay_only_active: self.inner.relay_only,
            public_network: self.inner.network == Network::Public,
        })
    }

    /// Hay algo que esta versión no entiende: conviene actualizar.
    pub fn outdated(&self) -> bool {
        self.inner.outdated.load(Ordering::Relaxed)
    }

    /// Lo que tengo a medio escribir en cada sitio. Solo está en este equipo.
    pub fn drafts(&self) -> Result<Vec<DraftView>> {
        self.inner.store().drafts()
    }

    /// Guarda lo que hay escrito en un sitio, o lo borra si no hay texto. No
    /// se firma ni se envía: es solo mío.
    pub fn set_draft(&self, draft: &DraftView) -> Result<()> {
        let kind = draft.kind.as_deref();
        if !matches!(kind, None | Some("skill" | "article" | "profile")) {
            return Err(Error::Invalid("tipo de borrador no válido"));
        }
        // El perfil es uno y no está en ningún chat; lo demás, siempre.
        let placed = draft.chat.is_some();
        let inside = draft.channel.is_some() || draft.thread.is_some();
        if (kind == Some("profile")) == placed || (!placed && inside) {
            return Err(Error::Invalid("sitio de borrador no válido"));
        }
        if draft.text.len() > MAX_DRAFT_BYTES {
            return Err(Error::Invalid("el borrador es demasiado largo"));
        }
        let id = |id: &Option<String>| id.as_deref().map(parse_id).transpose();
        let place = DraftPlace {
            log: id(&draft.chat)?,
            channel: draft.channel.as_deref().map(parse_channel).transpose()?,
            thread: id(&draft.thread)?,
            kind,
        };
        let reply_to = id(&draft.reply_to)?;
        self.inner
            .store()
            .set_draft(&place, &draft.text, draft.caret, reply_to.as_ref())
    }

    /// Elige de quién se descargan solas las imágenes: `all`, `contacts` o
    /// `none`. Si ahora se aceptan de más gente, se piden las que faltaban.
    pub fn set_auto_images(&self, mode: &str) -> Result<()> {
        if !AUTO_IMAGES_MODES.contains(&mode) {
            return Err(Error::Invalid("ese ajuste no vale"));
        }
        let me = self.inner.me;
        let wanted: Vec<Id32> = {
            let store = self.inner.store();
            store.set_setting(AUTO_IMAGES, Some(mode))?;
            let mut all = Vec::new();
            for log in store.live_logs()? {
                let hosted = store.host_of(&log)? == Some(me);
                all.extend(store.wanted_files(&log, hosted, &me, now_ms())?);
            }
            all
        };
        for id in wanted {
            self.inner.start_download(&id, None)?;
        }
        self.inner.emit(NodeEvent::Changed);
        Ok(())
    }

    /// Guarda el ajuste; se aplica en el siguiente arranque.
    pub fn set_relay_only(&self, on: bool) -> Result<()> {
        self.inner.store().set_flag(RELAY_ONLY, on)
    }

    pub fn set_name(&self, name: &str) -> Result<()> {
        let name = name.trim().to_string();
        if !valid_name(&name) {
            return Err(Error::Invalid(
                "el nombre debe tener entre 1 y 64 caracteres",
            ));
        }
        self.inner.update_profile(|_, profile| {
            profile.name = name;
            Ok(())
        })?;
        self.inner.claim_handle()
    }

    /// Elige mi @ y lo dice en todos los sitios en los que estoy.
    pub fn set_handle(&self, handle: &str) -> Result<()> {
        let handle = clean_handle(handle);
        if !valid_handle(&handle) {
            return Err(Error::Invalid(
                "el @ debe tener entre 3 y 20 letras minúsculas, números, puntos o guiones bajos",
            ));
        }
        let logs = {
            let store = self.inner.store();
            store.set_own_handle(&handle, false)?;
            store.open_logs()?
        };
        for log in logs {
            self.inner.bring_handle(log, false);
        }
        self.inner.emit(NodeEvent::Changed);
        Ok(())
    }

    /// Pone el @ con el que se ve en mi servidor a un miembro que lo tenía
    /// repetido. Solo el dueño.
    pub fn set_member_handle(&self, server: &str, member: &str, handle: &str) -> Result<()> {
        let log = parse_id(server)?;
        let member = parse_id(member)?;
        self.require_owner(&log)?;
        let handle = clean_handle(handle);
        if !valid_handle(&handle) {
            return Err(Error::Invalid(
                "el @ debe tener entre 3 y 20 letras minúsculas, números, puntos o guiones bajos",
            ));
        }
        {
            let store = self.inner.store();
            let handles = store.server_handles(&log)?;
            let info = handles.get(&member).ok_or(Error::NotFound)?;
            if member == self.inner.me {
                return Err(Error::Invalid("tu @ se cambia en tu perfil"));
            }
            if !info.clash && !info.fixed {
                return Err(Error::Invalid("ese miembro no tiene el @ repetido"));
            }
            if handles.iter().any(|(id, i)| *id != member && i.handle == handle) {
                return Err(Error::Invalid("ese @ ya lo usa otro miembro"));
            }
        }
        self.inner.publish(log, Payload::MemberHandle { member, handle })
    }

    /// Gente de mis servidores con ese @ (`nombre` o `nombre#clave`).
    pub fn find_people(&self, query: &str) -> Result<Vec<PersonView>> {
        let query = clean_handle(query);
        let (name, suffix) = match query.split_once('#') {
            Some((name, suffix)) => (name, Some(suffix)),
            None => (query.as_str(), None),
        };
        let plain = |s: &str, max: usize| {
            !s.is_empty()
                && s.len() <= max
                && s.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'.')
        };
        if !plain(name, 20) || suffix.is_some_and(|s| !plain(s, 16)) {
            return Ok(Vec::new());
        }
        self.inner.store().find_people(&self.inner.me, name, suffix)
    }

    /// Añade como contacto a alguien con quien comparto un servidor, sin
    /// código: su clave ya la conozco de allí. Devuelve el chat con él.
    pub fn add_person(&self, id: &str) -> Result<String> {
        let peer = parse_id(id)?;
        if peer == self.inner.me {
            return Err(Error::Invalid("no puedes añadirte a ti mismo"));
        }
        let log = {
            let mut store = self.inner.store();
            if !store.shares_server(&peer)? {
                return Err(Error::NotFound);
            }
            if let Some(key) = store.pq_key(&peer)? {
                store.set_pq_pin(&peer, &pq_pin(&key))?;
            }
            store.ensure_dm(&self.inner.me, &peer, now_ms())?
        };
        self.inner.emit(NodeEvent::Changed);
        self.inner.kick.notify_one();
        Ok(hex(&log))
    }

    /// Pone mi foto de perfil, o la quita con `None`. La imagen debe llegar
    /// ya recortada y comprimida.
    pub fn set_avatar(&self, image: Option<&[u8]>) -> Result<()> {
        let avatar = image.map(check_image).transpose()?;
        self.inner.update_profile(|store, profile| {
            if let (Some(hash), Some(data)) = (&avatar, image) {
                store.put_blob(hash, data)?;
            }
            profile.avatar = avatar;
            Ok(())
        })
    }

    /// Cambia mi estado (`online`, `away`, `dnd` o `invisible`) y mi frase
    /// de estado, que puede ir vacía.
    pub fn set_status(&self, status: &str, text: &str) -> Result<()> {
        let status = parse_status(status).ok_or(Error::Invalid("estado desconocido"))?;
        let text = text.trim().to_string();
        if !valid_status(status, &text) {
            return Err(Error::Invalid(
                "la frase de estado admite hasta 80 caracteres",
            ));
        }
        self.inner.update_profile(|_, profile| {
            profile.status = status;
            profile.status_text = text;
            Ok(())
        })?;
        // Quien se hace invisible deja también de enseñar a qué juega.
        self.inner.sync_activity()
    }

    // ── Juegos ──────────────────────────────────────────────────────────

    /// Lo que este equipo sabe de a qué se juega en él.
    pub fn games(&self) -> Result<GamesView> {
        let inner = &self.inner;
        let (off, manual) = {
            let store = inner.store();
            (store.flag(NO_GAME_ACTIVITY)?, manual_games(&store)?)
        };
        Ok(GamesView {
            enabled: !off,
            available: inner.games,
            playing: inner.playing.lock().unwrap().as_ref().map(activity_view),
            known: inner.games_known.load(Ordering::Relaxed) as usize,
            manual: manual
                .into_iter()
                .map(|g| GameView {
                    name: g.name,
                    exe: g.exe,
                })
                .collect(),
        })
    }

    /// Contactos y gente de mis servidores que están jugando ahora.
    pub fn playing_now(&self) -> Result<Vec<PlayerView>> {
        let playing: Vec<(Id32, Playing)> = {
            let activity = self.inner.activity.lock().unwrap();
            activity.iter().map(|(id, p)| (*id, p.clone())).collect()
        };
        let store = self.inner.store();
        let mut out = Vec::new();
        for (id, game) in playing {
            let (name, avatar, chat, servers) = store.person(&id)?;
            // De quien ya no comparte nada conmigo no se enseña nada.
            if chat.is_none() && servers.is_empty() {
                continue;
            }
            out.push(PlayerView {
                id: hex(&id),
                name,
                avatar: avatar.as_ref().map(|h| hex(h)),
                game: game.name,
                since: game.since,
                chat: chat.as_ref().map(|c| hex(c)),
                servers,
            });
        }
        out.sort_by(|a, b| (&a.game, a.since, &a.id).cmp(&(&b.game, b.since, &b.id)));
        Ok(out)
    }

    /// Enseña o deja de enseñar a los demás a qué juego.
    pub fn set_game_activity(&self, on: bool) -> Result<()> {
        self.inner.store().set_flag(NO_GAME_ACTIVITY, !on)?;
        if !on {
            *self.inner.playing.lock().unwrap() = None;
        }
        self.inner.games_kick.notify_one();
        self.inner.sync_activity()
    }

    /// Programas abiertos ahora, para elegir cuál es un juego.
    pub async fn running_apps(&self) -> Result<Vec<String>> {
        Ok(rt::blocking(|| games::apps(&games::Watcher::default().procs())).await)
    }

    /// Cuenta como juego, con ese nombre, cualquier programa cuyo archivo se
    /// llame `exe`.
    pub fn add_game(&self, name: &str, exe: &str) -> Result<()> {
        let name = games::clean_name(name).ok_or(Error::Invalid("ponle un nombre al juego"))?;
        let exe = exe.trim();
        if exe.is_empty() || exe.len() > 255 || exe.contains(['/', '\\']) {
            return Err(Error::Invalid("elige un programa de la lista"));
        }
        {
            let store = self.inner.store();
            let mut list = manual_games(&store)?;
            list.retain(|g| !g.exe.eq_ignore_ascii_case(exe));
            if list.len() >= games::MAX_MANUAL_GAMES {
                return Err(Error::Invalid("ya hay demasiados juegos añadidos"));
            }
            list.push(ManualGame {
                name,
                exe: exe.to_string(),
            });
            save_manual_games(&store, &list)?;
        }
        self.inner.games_kick.notify_one();
        Ok(())
    }

    pub fn remove_game(&self, exe: &str) -> Result<()> {
        {
            let store = self.inner.store();
            let mut list = manual_games(&store)?;
            list.retain(|g| g.exe != exe);
            save_manual_games(&store, &list)?;
        }
        self.inner.games_kick.notify_one();
        Ok(())
    }

    /// Da por detectado un juego, o ninguno. Para pruebas: en uso normal lo
    /// decide lo que haya abierto en el equipo.
    #[doc(hidden)]
    pub fn set_playing(&self, game: Option<&str>) -> Result<()> {
        self.inner.found_game(game.map(|name| Playing {
            name: name.to_string(),
            since: now_ms(),
        }))
    }

    /// Imagen guardada (foto de perfil o icono) y su tipo MIME.
    pub fn blob(&self, hash: &str) -> Result<Option<(&'static str, Vec<u8>)>> {
        let data = self.inner.store().blob(&parse_id(hash)?)?;
        Ok(data.and_then(|d| image_mime(&d).map(|mime| (mime, d))))
    }

    /// Código que otra persona pega para añadirme como contacto.
    pub async fn friend_code(&self) -> String {
        FriendCode {
            addr: self.inner.dialable_addr().await,
            pq: pq_pin(self.inner.pq.public()),
        }
        .encode()
    }

    // ── Contactos y mensajes directos ───────────────────────────────────

    /// Añade un contacto a partir de su código y devuelve su identificador.
    pub fn add_contact(&self, code: &str) -> Result<String> {
        let code = FriendCode::decode(code)?;
        let peer = *code.addr.id.as_bytes();
        if peer == self.inner.me {
            return Err(Error::Invalid("ese es tu propio código"));
        }
        {
            let mut store = self.inner.store();
            if !store.set_pq_pin(&peer, &code.pq)? {
                return Err(Error::Invalid(
                    "ese código no coincide con la clave que ya conocías de esa persona",
                ));
            }
            store.set_addr(&peer, &encode_addr(&code.addr), true)?;
            store.ensure_dm(&self.inner.me, &peer, now_ms())?;
        }
        self.inner.emit(NodeEvent::Changed);
        self.inner.kick.notify_one();
        Ok(hex(&peer))
    }

    pub fn contacts(&self) -> Result<Vec<ContactView>> {
        let inner = &self.inner;
        let mut list = inner.store().contacts(&inner.me, |id| inner.is_online(id))?;
        let activity = inner.activity.lock().unwrap();
        for contact in list.iter_mut().filter(|c| c.online) {
            contact.activity = activity.get(&contact.raw).map(activity_view);
        }
        Ok(list)
    }

    /// Lo último de cada conversación y canal, y cuánto hay por leer.
    pub fn inbox(&self) -> Result<Vec<InboxView>> {
        self.inner.store().inbox(&self.inner.me)
    }

    /// Da por leído un chat (o un canal de un servidor) hasta ahora.
    pub fn mark_read(&self, chat: &str, channel: Option<&str>) -> Result<()> {
        let log = parse_id(chat)?;
        let channel = self.resolve_channel(&log, channel)?;
        self.inner.store().mark_read(&log, &channel)
    }

    /// Mi chat de notas privadas: una conversación solo conmigo, que no sale
    /// de este equipo.
    pub fn notes(&self) -> String {
        hex(&dm_log_id(&self.inner.me, &self.inner.me))
    }

    // ── Servidores ──────────────────────────────────────────────────────

    /// Crea un servidor con un canal `general` y devuelve su identificador.
    pub fn create_server(&self, name: &str) -> Result<String> {
        let name = name.trim().to_string();
        if !valid_name(&name) {
            return Err(Error::Invalid(
                "el nombre debe tener entre 1 y 64 caracteres",
            ));
        }
        let nonce: [u8; 16] = rand::random();
        let log = crate::event::server_log_id(&self.inner.me, &nonce);
        self.inner
            .publish(log, Payload::ServerCreate { name, nonce })?;
        self.inner.publish(
            log,
            Payload::ChannelCreate {
                channel: rand::random(),
                name: "general".into(),
            },
        )?;
        Ok(hex(&log))
    }

    pub fn rename_server(&self, server: &str, name: &str) -> Result<()> {
        let log = parse_id(server)?;
        let name = name.trim().to_string();
        if !valid_name(&name) {
            return Err(Error::Invalid(
                "el nombre debe tener entre 1 y 64 caracteres",
            ));
        }
        self.require_owner(&log)?;
        self.inner.publish(log, Payload::ServerRename { name })
    }

    /// Pone el icono del servidor, o lo quita con `None`. Solo su dueño.
    pub fn set_server_icon(&self, server: &str, image: Option<&[u8]>) -> Result<()> {
        let log = parse_id(server)?;
        let icon = image.map(check_image).transpose()?;
        self.require_owner(&log)?;
        // La imagen y el evento que la usa se guardan sin soltar el cerrojo,
        // para que la limpieza de imágenes sin uso no la borre entre medias.
        let (event, applied) = {
            let mut store = self.inner.store();
            if let (Some(hash), Some(data)) = (&icon, image) {
                store.put_blob(hash, data)?;
            }
            store.append(
                &self.inner.sk,
                &self.inner.pq,
                log,
                Payload::ServerIcon { icon },
                now_ms(),
            )?
        };
        self.inner.after_applied(&event, &applied, None)
    }

    /// Pone la descripción del servidor, o la quita si va vacía. Solo su dueño.
    pub fn set_server_description(&self, server: &str, text: &str) -> Result<()> {
        let log = parse_id(server)?;
        let text = text.trim().to_string();
        if !valid_description(&text) {
            return Err(Error::Invalid(
                "la descripción puede tener 200 caracteres como mucho, en una línea",
            ));
        }
        self.require_owner(&log)?;
        self.inner.publish(log, Payload::ServerDescribe { text })
    }

    pub fn rename_channel(&self, server: &str, channel: &str, name: &str) -> Result<()> {
        let log = parse_id(server)?;
        let channel = parse_channel(channel)?;
        let name = name.trim().to_string();
        if !valid_name(&name) {
            return Err(Error::Invalid(
                "el nombre debe tener entre 1 y 64 caracteres",
            ));
        }
        self.require_manager(&log)?;
        if !self.inner.store().has_channel(&log, &channel)? {
            return Err(Error::NotFound);
        }
        self.inner
            .publish(log, Payload::ChannelRename { channel, name })
    }

    /// Elimina un canal con todos sus mensajes, para todos. Solo el dueño,
    /// y nunca el último canal de texto.
    pub fn delete_channel(&self, server: &str, channel: &str) -> Result<()> {
        let log = parse_id(server)?;
        let channel = parse_channel(channel)?;
        self.require_manager(&log)?;
        {
            let store = self.inner.store();
            if !store.has_channel(&log, &channel)? {
                return Err(Error::NotFound);
            }
            if !store.is_voice_channel(&log, &channel)? && store.text_channels(&log)? <= 1 {
                return Err(Error::Invalid(
                    "el servidor necesita al menos un canal de texto",
                ));
            }
        }
        self.inner.publish(log, Payload::ChannelDelete { channel })
    }

    /// Deja los canales en ese orden para todos. Solo el dueño.
    pub fn order_channels(&self, server: &str, channels: &[String]) -> Result<()> {
        let log = parse_id(server)?;
        let channels: Vec<ChannelId> = channels
            .iter()
            .map(|c| parse_channel(c))
            .collect::<Result<_>>()?;
        if channels.len() > MAX_CHANNELS {
            return Err(Error::Invalid("demasiados canales"));
        }
        self.require_manager(&log)?;
        self.inner.publish(log, Payload::ChannelOrder { channels })
    }

    /// Sale de un servidor: deja de enseñarse aquí y los demás dejan de
    /// enviarme lo suyo. Para volver hace falta otra invitación.
    pub fn leave_server(&self, server: &str) -> Result<()> {
        let log = parse_id(server)?;
        let info = self
            .inner
            .store()
            .log_info(&log)?
            .filter(|i| i.is_server)
            .ok_or(Error::NotFound)?;
        if info.owner == Some(self.inner.me) {
            return Err(Error::Invalid(
                "el servidor es tuyo: no puedes salir de él",
            ));
        }
        if self.inner.voice_place().is_some_and(|(s, _)| s == log) {
            self.inner.leave_voice()?;
        }
        self.inner.publish(log, Payload::MemberLeave)?;
        self.inner.emit(NodeEvent::Changed);
        Ok(())
    }

    /// De qué aviso en un servidor: `all` (cada mensaje), `mentions` (solo
    /// cuando me mencionan) o `none` (silenciado: tampoco se marca como
    /// pendiente).
    pub fn set_server_notify(&self, server: &str, level: &str) -> Result<()> {
        let log = parse_id(server)?;
        let (all, muted) = match level {
            "all" => (true, false),
            "mentions" => (false, false),
            "none" => (false, true),
            _ => return Err(Error::Invalid("argumentos no válidos")),
        };
        {
            let store = self.inner.store();
            store.set_server_notify_all(&log, all)?;
            store.set_server_muted(&log, muted)?;
        }
        self.inner.emit(NodeEvent::Changed);
        Ok(())
    }

    /// Deja de avisar (o vuelve a avisar) de lo nuevo de un servidor.
    pub fn set_server_muted(&self, server: &str, on: bool) -> Result<()> {
        let log = parse_id(server)?;
        self.inner.store().set_server_muted(&log, on)?;
        self.inner.emit(NodeEvent::Changed);
        Ok(())
    }

    fn require_owner(&self, log: &Id32) -> Result<()> {
        let info = self
            .inner
            .store()
            .log_info(log)?
            .filter(|i| i.is_server)
            .ok_or(Error::NotFound)?;
        if info.owner != Some(self.inner.me) {
            return Err(Error::Forbidden);
        }
        Ok(())
    }

    /// Canales e invitaciones: el dueño y los administradores.
    fn require_manager(&self, log: &Id32) -> Result<()> {
        let store = self.inner.store();
        if store.log_info(log)?.filter(|i| i.is_server).is_none() {
            return Err(Error::NotFound);
        }
        if !store.can_manage(log, &self.inner.me)? {
            return Err(Error::Forbidden);
        }
        Ok(())
    }

    /// Expulsa a un miembro. Solo el dueño. Podrá volver si alguien le da
    /// otra invitación.
    pub fn expel_member(&self, server: &str, member: &str) -> Result<()> {
        let log = parse_id(server)?;
        let member = parse_id(member)?;
        self.require_owner(&log)?;
        if member == self.inner.me {
            return Err(Error::Invalid("no puedes expulsarte"));
        }
        let (inside, admin) = {
            let store = self.inner.store();
            (store.is_member(&log, &member)?, store.is_admin(&log, &member)?)
        };
        if !inside {
            return Err(Error::NotFound);
        }
        if admin {
            self.set_role(log, member, false)?;
        }
        self.inner.publish(log, Payload::MemberRemove { member })?;
        if self.inner.store().is_member(&log, &member)? {
            // Su alta lleva una hora posterior a la mía: relojes desajustados.
            return Err(Error::Invalid(
                "no se pudo expulsar ahora mismo; inténtalo dentro de un momento",
            ));
        }
        Ok(())
    }

    /// Veta a alguien: sale del servidor y no puede volver, ni con otra
    /// invitación, hasta que se le levante el veto. Solo el dueño.
    pub fn ban_member(&self, server: &str, member: &str) -> Result<()> {
        let log = parse_id(server)?;
        let member = parse_id(member)?;
        self.require_owner(&log)?;
        if member == self.inner.me {
            return Err(Error::Invalid("no puedes vetarte"));
        }
        let (inside, admin) = {
            let store = self.inner.store();
            (store.is_member(&log, &member)?, store.is_admin(&log, &member)?)
        };
        if inside && admin {
            self.set_role(log, member, false)?;
        }
        self.inner.publish(log, Payload::MemberBan { member, on: true })
    }

    /// Levanta un veto. Para volver, esa persona necesita otra invitación.
    pub fn unban_member(&self, server: &str, member: &str) -> Result<()> {
        let log = parse_id(server)?;
        let member = parse_id(member)?;
        self.require_owner(&log)?;
        if !self.inner.store().is_banned(&log, &member)? {
            return Ok(());
        }
        self.inner
            .publish(log, Payload::MemberBan { member, on: false })
    }

    /// Los vetados de un servidor. Los ve quien lo modera.
    pub fn bans(&self, server: &str) -> Result<Vec<BanView>> {
        let log = parse_id(server)?;
        self.require_manager(&log)?;
        self.inner.store().bans(&log)
    }

    /// Silencia a un miembro durante `seconds` (sin límite si falta), o
    /// deja de silenciarlo con 0. El dueño y los administradores; un
    /// administrador no silencia a otro, y al dueño no lo silencia nadie.
    pub fn silence_member(&self, server: &str, member: &str, seconds: Option<u64>) -> Result<()> {
        let log = parse_id(server)?;
        let member = parse_id(member)?;
        self.require_manager(&log)?;
        let now = now_ms();
        {
            let store = self.inner.store();
            let info = store.log_info(&log)?.ok_or(Error::NotFound)?;
            if member == self.inner.me || !store.is_member(&log, &member)? {
                return Err(Error::NotFound);
            }
            let me_owner = info.owner == Some(self.inner.me);
            if info.owner == Some(member) || (!me_owner && store.is_admin(&log, &member)?) {
                return Err(Error::Forbidden);
            }
            // Nada que hacer si ya no está silenciado.
            if seconds == Some(0) && !store.silence(&log, &member, now)?.0 {
                return Ok(());
            }
        }
        let until = match seconds {
            Some(0) => 0,
            Some(s) => now.saturating_add(s.saturating_mul(1000)),
            None => u64::MAX,
        };
        self.inner.publish(log, Payload::MemberMute { member, until })
    }

    /// Elimina un servidor para todos sus miembros. Solo su dueño, y no se
    /// puede deshacer.
    pub fn delete_server(&self, server: &str) -> Result<()> {
        let log = parse_id(server)?;
        self.require_owner(&log)?;
        self.inner.publish(log, Payload::ServerDelete)
    }

    /// Nombra o cesa a un administrador. Solo el dueño.
    pub fn set_admin(&self, server: &str, member: &str, on: bool) -> Result<()> {
        let log = parse_id(server)?;
        let member = parse_id(member)?;
        self.require_owner(&log)?;
        {
            let store = self.inner.store();
            if member == self.inner.me || !store.is_member(&log, &member)? {
                return Err(Error::NotFound);
            }
            if store.is_admin(&log, &member)? == on {
                return Ok(());
            }
        }
        self.set_role(log, member, on)
    }

    fn set_role(&self, log: Id32, member: Id32, admin: bool) -> Result<()> {
        let seq = self.inner.store().author_seq(&log, &member)?;
        self.inner
            .publish(log, Payload::MemberRole { member, admin, seq })
    }

    /// Deja invitar a cualquier miembro, o solo al dueño y a los
    /// administradores. Lo deciden estos.
    pub fn set_invites_open(&self, server: &str, open: bool) -> Result<()> {
        let log = parse_id(server)?;
        self.require_manager(&log)?;
        self.inner.publish(log, Payload::InvitePolicy { open })
    }

    pub fn servers(&self) -> Result<Vec<ServerView>> {
        let mut servers = self.inner.store().servers(&self.inner.me, now_ms())?;
        for server in &mut servers {
            if let Some(host) = &mut server.host {
                host.online = host.mine || self.inner.is_online(&host.raw);
            }
        }
        Ok(servers)
    }

    /// Quita un servidor de mi lista o lo devuelve. Solo cambia lo que veo
    /// yo: sigo siendo miembro, sigue llegando todo y, si lo alojo, lo sigo
    /// alojando.
    pub fn set_server_hidden(&self, server: &str, on: bool) -> Result<()> {
        let log = parse_id(server)?;
        {
            let store = self.inner.store();
            store
                .log_info(&log)?
                .filter(|i| i.is_server)
                .ok_or(Error::NotFound)?;
        }
        // No puedo seguir hablando en un sitio que ya no veo.
        if on && self.inner.voice_place().is_some_and(|(s, _)| s == log) {
            self.inner.leave_voice()?;
        }
        self.inner.set_hidden(&log, on)?;
        self.inner.emit(NodeEvent::Changed);
        Ok(())
    }

    pub fn hidden_servers(&self) -> Result<Vec<crate::views::HiddenServerView>> {
        self.inner.store().hidden_servers(&self.inner.me)
    }

    /// Pone o quita un servidor mío de alojarse en este equipo. Alojándolo,
    /// este equipo guarda todos sus archivos y deja entrar a los invitados
    /// de cualquier miembro, mientras tenga la app abierta.
    pub fn set_server_hosted(&self, server: &str, on: bool) -> Result<()> {
        let log = parse_id(server)?;
        let me = self.inner.me;
        {
            let store = self.inner.store();
            let info = store.log_info(&log)?.ok_or(Error::NotFound)?;
            if !info.is_server || info.owner != Some(me) {
                return Err(Error::Forbidden);
            }
            let host = store.host_of(&log)?;
            if (on && host == Some(me)) || (!on && host.is_none()) {
                return Ok(());
            }
        }
        self.inner.publish(
            log,
            Payload::ServerHost {
                host: on.then_some(me),
            },
        )?;
        if on {
            // Lo que falte de sus archivos se pide a quien esté conectado.
            let wanted = self.inner.store().wanted_files(&log, true, &me, now_ms())?;
            for id in wanted {
                self.inner.start_download(&id, None)?;
            }
        } else {
            self.inner.store().drop_member_invites(&log)?;
        }
        self.inner.emit(NodeEvent::Changed);
        Ok(())
    }

    /// Cambia lo más que puede ocupar cada archivo que se envíe a un
    /// servidor mío. Lo ya enviado se queda como está.
    pub fn set_server_file_limit(&self, server: &str, bytes: u64) -> Result<()> {
        let log = parse_id(server)?;
        if !FILE_LIMITS.contains(&bytes) {
            return Err(Error::Invalid("ese tamaño máximo no vale"));
        }
        {
            let store = self.inner.store();
            let info = store.log_info(&log)?.ok_or(Error::NotFound)?;
            if !info.is_server || info.owner != Some(self.inner.me) {
                return Err(Error::Forbidden);
            }
            if store.file_limit(&log, now_ms())? == bytes {
                return Ok(());
            }
        }
        self.inner.publish(log, Payload::ServerFileLimit { bytes })?;
        self.inner.emit(NodeEvent::Changed);
        Ok(())
    }

    /// Deja enviar archivos a cualquier miembro de un servidor mío, o solo a
    /// mí y a los administradores. Lo ya enviado se queda como está.
    pub fn set_server_files_open(&self, server: &str, open: bool) -> Result<()> {
        let log = parse_id(server)?;
        {
            let store = self.inner.store();
            let info = store.log_info(&log)?.ok_or(Error::NotFound)?;
            if !info.is_server || info.owner != Some(self.inner.me) {
                return Err(Error::Forbidden);
            }
            if store.files_open(&log, now_ms())? == open {
                return Ok(());
            }
        }
        self.inner.publish(log, Payload::ServerFilePolicy { open })?;
        self.inner.emit(NodeEvent::Changed);
        Ok(())
    }

    /// Lo que ocupan en este equipo los archivos de un servidor.
    pub fn server_storage(&self, server: &str) -> Result<u64> {
        self.inner.store().server_files_bytes(&parse_id(server)?)
    }

    pub fn create_channel(&self, server: &str, name: &str, kind: ChannelKind) -> Result<String> {
        let log = parse_id(server)?;
        let name = name.trim().to_string();
        if !valid_name(&name) {
            return Err(Error::Invalid(
                "el nombre debe tener entre 1 y 64 caracteres",
            ));
        }
        self.require_manager(&log)?;
        let channel: ChannelId = rand::random();
        let payload = match kind {
            ChannelKind::Text => Payload::ChannelCreate { channel, name },
            ChannelKind::Voice | ChannelKind::Video => Payload::VoiceChannelCreate { channel, name },
        };
        self.inner.publish(log, payload)?;
        if kind == ChannelKind::Video {
            self.inner.publish(log, Payload::ChannelVideo { channel })?;
        }
        Ok(hex(&channel))
    }

    pub fn channels(&self, server: &str) -> Result<Vec<ChannelView>> {
        self.inner.store().channels(&parse_id(server)?)
    }

    pub fn members(&self, server: &str) -> Result<Vec<MemberView>> {
        let inner = &self.inner;
        let mut list = inner
            .store()
            .members(&parse_id(server)?, &inner.me, now_ms(), |id| inner.is_online(id))?;
        let mine = inner.shared.lock().unwrap().clone();
        let activity = inner.activity.lock().unwrap();
        for member in list.iter_mut().filter(|m| m.online) {
            let playing = if member.is_me { mine.as_ref() } else { activity.get(&member.raw) };
            member.activity = playing.map(activity_view);
        }
        Ok(list)
    }

    /// Genera un código de invitación. Quien lo use entra a través de mí,
    /// así que tengo que estar en línea en ese momento. Puede caducar a los
    /// `expires_in` segundos y valer solo para `max_uses` personas.
    pub async fn create_invite(
        &self,
        server: &str,
        expires_in: Option<u64>,
        max_uses: Option<u32>,
    ) -> Result<String> {
        let log = parse_id(server)?;
        if expires_in.is_some_and(|s| s == 0 || s > MAX_INVITE_SECS)
            || max_uses.is_some_and(|n| n == 0 || n > MAX_INVITE_USES)
        {
            return Err(Error::Invalid("caducidad o número de usos no válidos"));
        }
        let token: [u8; 16] = rand::random();
        {
            let mut store = self.inner.store();
            if !store.is_member(&log, &self.inner.me)? {
                return Err(Error::NotFound);
            }
            if store.invites_closed(&log)? && !store.can_manage(&log, &self.inner.me)? {
                return Err(Error::Forbidden);
            }
            let now = now_ms();
            store.create_invite(
                &log,
                &token,
                now,
                expires_in.map(|s| now + s * 1000),
                max_uses,
            )?;
        }
        self.inner.share_invites(&log)?;
        Ok(self.invite_code(log, token).await)
    }

    async fn invite_code(&self, server: Id32, token: [u8; 16]) -> String {
        // Si el servidor se aloja en otro equipo, se entra por él: suele
        // estar encendido cuando yo no.
        let host = (|| {
            let store = self.inner.store();
            let host = store.host_of(&server).ok()??;
            if host == self.inner.me {
                return None;
            }
            let addr = postcard::from_bytes::<EndpointAddr>(&store.addr(&host).ok()??).ok()?;
            Some((addr, pq_pin(&store.pq_key(&host).ok()??)))
        })();
        if let Some((inviter, inviter_pq)) = host {
            return ServerInvite {
                server,
                token,
                inviter,
                inviter_pq,
            }
            .encode();
        }
        ServerInvite {
            server,
            token,
            inviter: self.inner.dialable_addr().await,
            inviter_pq: pq_pin(self.inner.pq.public()),
        }
        .encode()
    }

    /// Mis invitaciones a un servidor que siguen valiendo.
    pub async fn invites(&self, server: &str) -> Result<Vec<InviteView>> {
        let log = parse_id(server)?;
        let rows = self.inner.store().invites(&log, now_ms())?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            out.push(InviteView {
                id: hex(&row.token),
                code: self.invite_code(log, row.token).await,
                created: row.created,
                expires: row.expires,
                max_uses: row.max_uses,
                uses: row.uses,
            });
        }
        Ok(out)
    }

    /// Anula una invitación mía: su código deja de servir.
    pub fn revoke_invite(&self, server: &str, id: &str) -> Result<()> {
        let log = parse_id(server)?;
        let token = parse_channel(id)?;
        if !self.inner.store().delete_invite(&log, &token)? {
            return Err(Error::NotFound);
        }
        self.inner.share_invites(&log)
    }

    /// Entra en un servidor con un código de invitación.
    pub async fn join_server(&self, code: &str) -> Result<String> {
        let invite = ServerInvite::decode(code)?;
        let inviter = *invite.inviter.id.as_bytes();
        let server = hex(&invite.server);
        if inviter == self.inner.me {
            return Err(Error::Invalid("esa invitación la creaste tú"));
        }
        // Usar una invitación es querer verlo, aunque lo hubiera quitado de
        // mi lista.
        if self.inner.hidden.lock().unwrap().contains(&server) {
            self.inner.set_hidden(&invite.server, false)?;
            self.inner.emit(NodeEvent::Changed);
        }
        let mut updates = self.subscribe();
        // Vuelvo a un servidor del que salí: ya lo tengo guardado, y estaré
        // dentro cuando llegue mi alta.
        let back;
        {
            let mut store = self.inner.store();
            if store.server_deleted(&invite.server)? {
                return Err(Error::Invalid("ese servidor se eliminó"));
            }
            back = store.left_server(&invite.server)?;
            if !back && store.log_info(&invite.server)?.is_some() {
                return Ok(server);
            }
            if !store.set_pq_pin(&inviter, &invite.inviter_pq)? {
                return Err(Error::Invalid(
                    "esa invitación no coincide con la clave que ya conocías de quien invita",
                ));
            }
            store.set_addr(&inviter, &encode_addr(&invite.inviter), true)?;
            store.add_pending_join(&invite.server, &invite.token, &inviter)?;
        }
        // Si ya hay conexión, se pide ahora; si no, se pedirá al conectar.
        self.inner.send_to(
            &inviter,
            Msg::Join {
                server: invite.server,
                token: invite.token,
            },
        );
        self.inner.kick.notify_one();

        let wait = async {
            loop {
                let inside = {
                    let store = self.inner.store();
                    if back {
                        store.is_member(&invite.server, &self.inner.me)?
                    } else {
                        store.log_info(&invite.server)?.is_some()
                    }
                };
                if inside {
                    return Ok(server.clone());
                }
                match updates.recv().await {
                    Ok(NodeEvent::JoinDenied { server: s }) if s == server => {
                        return Err(Error::JoinDenied);
                    }
                    Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(broadcast::error::RecvError::Closed) => return Err(Error::JoinPending),
                }
            }
        };
        rt::timeout(JOIN_WAIT, wait)
            .await
            .unwrap_or(Err(Error::JoinPending))
    }

    // ── Mensajes ────────────────────────────────────────────────────────

    /// Envía un mensaje, opcionalmente como respuesta a otro. `channel` se
    /// ignora en las conversaciones directas.
    pub fn send_message(
        &self,
        chat: &str,
        channel: Option<&str>,
        text: &str,
        reply_to: Option<&str>,
    ) -> Result<()> {
        self.send_message_with(chat, channel, text, reply_to, None, &[])
    }

    /// Como `send_message`, diciendo a quién menciona el texto. Los tramos
    /// se cuentan sobre el texto sin espacios al principio ni al final.
    pub fn send_message_with(
        &self,
        chat: &str,
        channel: Option<&str>,
        text: &str,
        reply_to: Option<&str>,
        thread: Option<&str>,
        mentions: &[Mention],
    ) -> Result<()> {
        let log = parse_id(chat)?;
        let text = text.trim().to_string();
        if !valid_text(&text) {
            return Err(Error::Invalid("el mensaje está vacío o es demasiado largo"));
        }
        let channel = self.text_channel(&log, channel)?;
        let payload = match reply_to {
            Some(id) => Payload::Reply {
                channel,
                text: text.clone(),
                reply_to: parse_id(id)?,
            },
            None => Payload::Message {
                channel,
                text: text.clone(),
            },
        };
        let root = self.thread_of(&log, &channel, thread)?;
        let id = self.inner.publish_id(log, threaded(root, payload))?;
        self.mention(log, id, &text, mentions)?;
        self.preview_links(log, id, &text);
        Ok(())
    }

    /// El mensaje de cuya conversación se trata, si se indica uno: ha de
    /// estar en el mismo canal y no ir él mismo dentro de otra.
    fn thread_of(
        &self,
        log: &Id32,
        channel: &ChannelId,
        thread: Option<&str>,
    ) -> Result<Option<Id32>> {
        let Some(thread) = thread else {
            return Ok(None);
        };
        let root = parse_id(thread)?;
        let store = self.inner.store();
        // De una tarea también cuelga una conversación.
        if store.task_info(log, &root)?.map(|t| t.channel) == Some(*channel)
            || store.wiki_info(log, &root)?.map(|w| w.channel) == Some(*channel)
        {
            return Ok(Some(root));
        }
        if store.message_channel(log, &root)? != Some(*channel) {
            return Err(Error::NotFound);
        }
        if store.thread_root(log, &root)?.is_some() {
            return Err(Error::Invalid(
                "dentro de una conversación no se abre otra",
            ));
        }
        Ok(Some(root))
    }

    /// Un mensaje concreto, si sigue ahí.
    pub fn message(&self, chat: &str, id: &str) -> Result<Option<MessageView>> {
        let (log, id) = (parse_id(chat)?, parse_id(id)?);
        self.inner.store().message_view(&log, &id, &self.inner.me)
    }

    /// Los mensajes de la conversación que cuelga de un mensaje.
    pub fn thread(&self, chat: &str, id: &str) -> Result<Vec<MessageView>> {
        let (log, root) = (parse_id(chat)?, parse_id(id)?);
        self.inner
            .store()
            .thread_messages(&log, &root, &self.inner.me)
    }

    /// Da por leída la conversación de un mensaje.
    pub fn mark_thread_read(&self, chat: &str, id: &str) -> Result<()> {
        let (log, root) = (parse_id(chat)?, parse_id(id)?);
        let message = {
            let store = self.inner.store();
            store.mark_thread_read(&log, &root)?;
            store.message_view(&log, &root, &self.inner.me)?
        };
        if let Some(message) = message {
            self.inner.emit(NodeEvent::MessageUpdated {
                chat: chat.to_string(),
                message,
            });
        } else if let Some(task) = self.inner.store().task_info(&log, &root)? {
            self.inner.emit(NodeEvent::Tasks {
                chat: chat.to_string(),
                channel: hex(&task.channel),
            });
        } else if let Some(article) = self.inner.store().wiki_info(&log, &root)? {
            self.inner.emit(NodeEvent::Wiki {
                chat: chat.to_string(),
                channel: hex(&article.channel),
            });
        }
        Ok(())
    }

    /// Adjunta a un mensaje mío las menciones que valen: las que caben en
    /// su texto y son a alguien del chat (o a todos, si modero el servidor).
    fn mention(&self, log: Id32, target: Id32, text: &str, mentions: &[Mention]) -> Result<()> {
        if mentions.is_empty() {
            return Ok(());
        }
        let units = text.encode_utf16().count() as u32;
        let mut items: Vec<Mention> = Vec::new();
        {
            let store = self.inner.store();
            let info = store.log_info(&log)?.ok_or(Error::NotFound)?;
            let everyone = info.is_server && store.can_manage(&log, &self.inner.me)?;
            let mut sorted: Vec<&Mention> = mentions.iter().collect();
            sorted.sort_by_key(|m| m.start);
            let mut end = 0u32;
            for m in sorted {
                let fits = m.len > 0 && m.start as u32 >= end && m.start as u32 + m.len as u32 <= units;
                let known = match &m.who {
                    None => everyone,
                    Some(id) if info.is_server => store.is_member(&log, id)?,
                    Some(id) => *id == self.inner.me || info.peer == Some(*id),
                };
                if fits && known && items.len() < MAX_MENTIONS {
                    end = m.start as u32 + m.len as u32;
                    items.push(m.clone());
                }
            }
        }
        if items.is_empty() {
            return Ok(());
        }
        self.inner.publish(log, Payload::Mentions { target, items })
    }

    /// Busca la vista previa de los enlaces de un mensaje recién enviado y
    /// la adjunta. No retrasa el envío: llega unos instantes después.
    fn preview_links(&self, log: Id32, message: Id32, text: &str) {
        if !text.contains('.') {
            return;
        }
        let urls: Vec<String> = links::extract(text)
            .into_iter()
            .take(links::MAX_PREVIEWS)
            .collect();
        if urls.is_empty() || !self.link_previews().unwrap_or(false) {
            return;
        }
        let inner = Arc::downgrade(&self.inner);
        rt::spawn(async move {
            let mut tasks = rt::JoinSet::new();
            for url in urls {
                tasks.spawn(async move { links::fetch(&url).await });
            }
            let mut previews = Vec::new();
            while let Some(done) = tasks.join_next().await {
                if let Ok(Some(preview)) = done {
                    previews.push(preview);
                }
            }
            let Some(inner) = inner.upgrade() else {
                return;
            };
            // Mientras tanto el mensaje pudo borrarse.
            let still = inner.store().message_author(&log, &message);
            if previews.is_empty() || !matches!(still, Ok(Some(author)) if author == inner.me) {
                return;
            }
            let sent = inner.publish(
                log,
                Payload::Links {
                    target: message,
                    previews,
                },
            );
            if let Err(e) = sent {
                debug!("no se pudo adjuntar la vista previa: {e}");
            }
        });
    }

    /// Si se sacan vistas previas de los enlaces que envío. Con la
    /// dirección IP oculta no: visitar la página la enseñaría.
    fn link_previews(&self) -> Result<bool> {
        let store = self.inner.store();
        Ok(!store.flag(NO_LINK_PREVIEWS)? && !store.flag(RELAY_ONLY)?)
    }

    pub fn set_link_previews(&self, on: bool) -> Result<()> {
        self.inner.store().set_flag(NO_LINK_PREVIEWS, !on)
    }

    /// Enlaces enviados en un chat, con su vista previa si la tienen.
    pub fn links(
        &self,
        chat: &str,
        channel: Option<&str>,
        query: &str,
        before: Option<u64>,
        limit: u32,
    ) -> Result<Vec<LinkItem>> {
        let log = parse_id(chat)?;
        let channel = self.resolve_channel(&log, channel)?;
        self.inner.store().links(
            &log,
            &channel,
            &self.inner.me,
            query,
            before,
            limit.min(200),
        )
    }

    // ── Artefactos ──────────────────────────────────────────────────────

    /// Artefactos activados en un chat.
    pub fn artifacts(&self, chat: &str, channel: Option<&str>) -> Result<Vec<String>> {
        let log = parse_id(chat)?;
        let channel = self.resolve_channel(&log, channel)?;
        self.inner.store().artifacts(&log, &channel)
    }

    /// Activa el tablero en un chat. En un servidor, solo su dueño.
    pub fn add_board(&self, chat: &str, channel: Option<&str>) -> Result<()> {
        let denied = Error::Invalid("solo quien creó el servidor puede activar el tablero");
        self.add_artifact(chat, channel, ARTIFACT_BOARD, denied)
    }

    /// Activa el conversor de archivos en un chat. En un servidor, solo su
    /// dueño.
    pub fn add_converter(&self, chat: &str, channel: Option<&str>) -> Result<()> {
        let denied = Error::Invalid("solo quien creó el servidor puede activar el conversor");
        self.add_artifact(chat, channel, ARTIFACT_CONVERTER, denied)
    }

    /// Activa un artefacto que vale en cualquier chat. Si ya lo estaba, nada.
    fn add_artifact(
        &self,
        chat: &str,
        channel: Option<&str>,
        kind: &str,
        denied: Error,
    ) -> Result<()> {
        let log = parse_id(chat)?;
        let channel = self.text_channel(&log, channel)?;
        {
            let store = self.inner.store();
            let info = store.log_info(&log)?.ok_or(Error::NotFound)?;
            if info.is_server && info.owner != Some(self.inner.me) {
                return Err(denied);
            }
            if store.artifacts(&log, &channel)?.iter().any(|k| k == kind) {
                return Ok(());
            }
        }
        self.inner.publish(
            log,
            Payload::ArtifactAdd {
                channel,
                kind: kind.to_string(),
            },
        )
    }

    // ── Calendario ──────────────────────────────────────────────────────

    /// Comprueba que el servidor es mío: solo su dueño lleva el calendario.
    fn require_calendar_owner(&self, log: &Id32) -> Result<()> {
        let info = self.inner.store().log_info(log)?.ok_or(Error::NotFound)?;
        if !info.is_server || info.owner != Some(self.inner.me) {
            return Err(Error::Invalid("solo quien creó el servidor lleva el calendario"));
        }
        Ok(())
    }

    /// Activa el calendario en un canal de un servidor mío.
    pub fn add_calendar(&self, chat: &str, channel: Option<&str>) -> Result<()> {
        let log = parse_id(chat)?;
        let channel = self.text_channel(&log, channel)?;
        self.require_calendar_owner(&log)?;
        if self
            .inner
            .store()
            .artifacts(&log, &channel)?
            .iter()
            .any(|k| k == ARTIFACT_CALENDAR)
        {
            return Ok(());
        }
        self.inner.publish(
            log,
            Payload::ArtifactAdd {
                channel,
                kind: ARTIFACT_CALENDAR.to_string(),
            },
        )
    }

    /// Los eventos del calendario de un canal que puedo ver.
    pub fn calendar(&self, chat: &str, channel: Option<&str>) -> Result<Vec<CalendarEventView>> {
        let log = parse_id(chat)?;
        let channel = self.resolve_channel(&log, channel)?;
        self.inner.store().calendar(&log, &channel)
    }

    /// Crea un evento del calendario o, con `id`, lo cambia. Con `audience`
    /// solo lo ven esas personas: va cifrado con una clave que solo se les
    /// entrega a ellas. Devuelve el identificador con el que queda.
    #[allow(clippy::too_many_arguments)]
    pub fn calendar_put(
        &self,
        chat: &str,
        channel: Option<&str>,
        id: Option<&str>,
        title: &str,
        note: &str,
        start: u64,
        end: u64,
        all_day: bool,
        color: u8,
        audience: &[String],
    ) -> Result<String> {
        let log = parse_id(chat)?;
        let me = self.inner.me;
        let (title, note) = (title.trim().to_string(), note.trim().to_string());
        let mut audience: Vec<Id32> = audience
            .iter()
            .map(|id| parse_id(id))
            .collect::<Result<_>>()?;
        // Quien lo crea lo ve siempre: no hace falta que se elija.
        audience.retain(|id| *id != me);
        audience.sort();
        audience.dedup();
        if !valid_calendar(&title, &note, start, end, color, &audience) {
            return Err(Error::Invalid(
                "un evento necesita un título de hasta 120 caracteres y no puede acabar antes de empezar",
            ));
        }
        self.require_calendar_owner(&log)?;
        let old = match id {
            Some(id) => Some(
                self.inner
                    .store()
                    .calendar_event(&log, &parse_id(id)?)?
                    .ok_or(Error::NotFound)?,
            ),
            None => None,
        };
        let channel = match &old {
            Some(old) => old.channel,
            None => self.text_channel(&log, channel)?,
        };
        {
            let store = self.inner.store();
            for member in &audience {
                if !store.is_member(&log, member)? {
                    return Err(Error::Invalid("esa persona no está en el servidor"));
                }
            }
        }
        // Si lo ven los mismos que antes, es el mismo evento con la misma
        // clave. Si cambia quién lo ve, el de antes se quita y se crea otro
        // con una clave nueva: así quien deja de verlo lo pierde, y no puede
        // leer lo que venga después.
        let same = old.as_ref().is_some_and(|old| {
            let before: Vec<Id32> = old.audience.iter().copied().filter(|id| *id != me).collect();
            before == audience
        });
        if let Some(old) = old.as_ref().filter(|_| !same) {
            self.inner.publish(log, Payload::CalendarDelete { id: old.id })?;
        }
        let id = match old.as_ref().filter(|_| same) {
            Some(old) => old.id,
            None => crate::crypto::random(),
        };
        let put = Payload::CalendarPut {
            channel,
            id,
            title,
            note,
            start,
            end,
            all_day,
            color,
            audience: audience.clone(),
        };
        if audience.is_empty() {
            self.inner.publish(log, put)?;
        } else {
            let known = old.as_ref().filter(|_| same).and_then(|old| old.secret);
            let key = match known {
                Some(secret) => self
                    .inner
                    .store()
                    .private_key(&log, &secret)?
                    .ok_or(Error::NotFound)?,
                None => {
                    let mut members = audience.clone();
                    members.push(me);
                    self.inner.store().new_secret(&log, &members)?
                }
            };
            // La clave llega a cada uno antes que el evento; a quien no esté
            // conectado se la doy cuando la pida.
            for peer in &audience {
                self.inner.send_to(
                    peer,
                    Msg::Secrets {
                        log,
                        keys: vec![key],
                    },
                );
            }
            self.inner.publish(log, seal_private(&key, &log, &me, &put))?;
        }
        self.inner.emit(NodeEvent::Calendar { chat: hex(&log) });
        Ok(hex(&id))
    }

    /// Quita un evento del calendario.
    pub fn calendar_delete(&self, chat: &str, id: &str) -> Result<()> {
        let (log, id) = (parse_id(chat)?, parse_id(id)?);
        self.require_calendar_owner(&log)?;
        if self.inner.store().calendar_event(&log, &id)?.is_none() {
            return Err(Error::NotFound);
        }
        self.inner.publish(log, Payload::CalendarDelete { id })?;
        self.inner.emit(NodeEvent::Calendar { chat: hex(&log) });
        Ok(())
    }

    // ── Wiki ────────────────────────────────────────────────────────────

    /// Activa la wiki en un canal de un servidor mío.
    pub fn add_wiki(&self, chat: &str, channel: Option<&str>) -> Result<()> {
        let log = parse_id(chat)?;
        let channel = self.text_channel(&log, channel)?;
        let info = self.inner.store().log_info(&log)?.ok_or(Error::NotFound)?;
        if !info.is_server || info.owner != Some(self.inner.me) {
            return Err(Error::Invalid("solo quien creó el servidor activa la wiki"));
        }
        if self
            .inner
            .store()
            .artifacts(&log, &channel)?
            .iter()
            .any(|k| k == ARTIFACT_WIKI)
        {
            return Ok(());
        }
        self.inner.publish(
            log,
            Payload::ArtifactAdd {
                channel,
                kind: ARTIFACT_WIKI.to_string(),
            },
        )
    }

    /// Los artículos de la wiki de un canal; con `query`, los que la contienen.
    pub fn wiki(
        &self,
        chat: &str,
        channel: Option<&str>,
        query: &str,
    ) -> Result<Vec<WikiArticleView>> {
        let log = parse_id(chat)?;
        let channel = self.resolve_channel(&log, channel)?;
        self.inner
            .store()
            .wiki(&log, &channel, &self.inner.me, query)
    }

    /// Un artículo con su texto entero.
    pub fn wiki_article(&self, chat: &str, id: &str) -> Result<WikiArticleView> {
        let (log, id) = (parse_id(chat)?, parse_id(id)?);
        self.inner
            .store()
            .wiki_article(&log, &id, &self.inner.me)?
            .ok_or(Error::NotFound)
    }

    /// Título y texto de un artículo, ya limpios, o por qué no valen. El
    /// límite de una skill cuenta también los espacios de los extremos.
    fn wiki_text(title: &str, text: &str, skill: bool) -> Result<(String, String)> {
        let (title, body) = (title.trim().to_string(), text.trim().to_string());
        let counted = if skill { text } else { &body };
        if counted.chars().count() > MAX_WIKI_BODY_CHARS {
            return Err(Error::Invalid("el artículo es demasiado largo"));
        }
        if !valid_wiki(&title, &body) {
            return Err(Error::Invalid(
                "un artículo necesita un título de hasta 120 caracteres y algo de texto",
            ));
        }
        Ok((title, body))
    }

    /// Publica un artículo en la wiki de un canal o, con `skill`, un
    /// documento `.md` que se guarda exacto. Devuelve su identificador.
    pub fn wiki_add(
        &self,
        chat: &str,
        channel: Option<&str>,
        title: &str,
        text: &str,
        skill: bool,
    ) -> Result<String> {
        let log = parse_id(chat)?;
        let (title, body) = Self::wiki_text(title, text, skill)?;
        let channel = self.text_channel(&log, channel)?;
        if !self
            .inner
            .store()
            .artifacts(&log, &channel)?
            .iter()
            .any(|k| k == ARTIFACT_WIKI)
        {
            return Err(Error::NotFound);
        }
        let id = self.inner.publish_id(
            log,
            Payload::WikiAdd {
                channel,
                title,
                body,
            },
        )?;
        if skill {
            self.mark_skill(log, id, text)?;
        }
        Ok(hex(&id))
    }

    /// Dice que un artículo mío es una skill y qué espacios rodean su texto.
    fn mark_skill(&self, log: Id32, target: Id32, text: &str) -> Result<()> {
        let (lead, _, trail) = split_skill(text);
        self.inner.publish(
            log,
            Payload::WikiSkill {
                target,
                lead: lead.to_string(),
                trail: trail.to_string(),
            },
        )
    }

    /// Cambia un artículo mío. Lo que ya se había votado deja de contar.
    pub fn wiki_edit(&self, chat: &str, id: &str, title: &str, text: &str) -> Result<()> {
        let (log, target) = (parse_id(chat)?, parse_id(id)?);
        let article = self
            .inner
            .store()
            .wiki_info(&log, &target)?
            .ok_or(Error::NotFound)?;
        if article.author != self.inner.me {
            return Err(Error::Invalid("solo quien escribió el artículo puede cambiarlo"));
        }
        let (title, body) = Self::wiki_text(title, text, article.skill)?;
        let (lead, before, trail) = split_skill(&article.body);
        if article.title != title || before != body {
            self.inner.publish(
                log,
                Payload::WikiEdit {
                    target,
                    title,
                    body,
                },
            )?;
        }
        let (new_lead, _, new_trail) = split_skill(text);
        if article.skill && (lead, trail) != (new_lead, new_trail) {
            self.mark_skill(log, target, text)?;
        }
        Ok(())
    }

    /// Valida un artículo ("up"), lo marca como falso ("down") o retira lo
    /// que dije ("none").
    pub fn wiki_vote(&self, chat: &str, id: &str, kind: &str) -> Result<()> {
        let (log, target) = (parse_id(chat)?, parse_id(id)?);
        let vote = match kind {
            "up" => 1,
            "down" => -1,
            "none" => 0,
            _ => return Err(Error::Invalid("falta un argumento")),
        };
        let article = self
            .inner
            .store()
            .wiki_info(&log, &target)?
            .ok_or(Error::NotFound)?;
        if article.author == self.inner.me {
            return Err(Error::Invalid("no puedes validar tu propio artículo"));
        }
        self.inner.publish(
            log,
            Payload::WikiVote {
                target,
                rev: article.edited,
                vote,
            },
        )
    }

    /// Quita un artículo mío, o cualquiera si modero el servidor.
    pub fn wiki_delete(&self, chat: &str, id: &str) -> Result<()> {
        let (log, target) = (parse_id(chat)?, parse_id(id)?);
        let allowed = self
            .inner
            .store()
            .wiki_article(&log, &target, &self.inner.me)?
            .ok_or(Error::NotFound)?
            .can_delete;
        if !allowed {
            return Err(Error::Forbidden);
        }
        self.inner.publish(log, Payload::WikiDelete { target })
    }

    // ── Tareas ──────────────────────────────────────────────────────────

    /// Comprueba que el servidor es mío: solo su dueño lleva las tareas.
    fn require_task_owner(&self, log: &Id32) -> Result<()> {
        let info = self.inner.store().log_info(log)?.ok_or(Error::NotFound)?;
        if !info.is_server || info.owner != Some(self.inner.me) {
            return Err(Error::Invalid(
                "solo quien creó el servidor lleva la lista de tareas",
            ));
        }
        Ok(())
    }

    /// Activa la lista de tareas en un canal de un servidor mío.
    pub fn add_tasks(&self, chat: &str, channel: Option<&str>) -> Result<()> {
        let log = parse_id(chat)?;
        let channel = self.text_channel(&log, channel)?;
        self.require_task_owner(&log)?;
        if self
            .inner
            .store()
            .artifacts(&log, &channel)?
            .iter()
            .any(|k| k == ARTIFACT_TASKS)
        {
            return Ok(());
        }
        self.inner.publish(
            log,
            Payload::ArtifactAdd {
                channel,
                kind: ARTIFACT_TASKS.to_string(),
            },
        )
    }

    /// Las tareas de un canal.
    pub fn tasks(&self, chat: &str, channel: Option<&str>) -> Result<Vec<TaskView>> {
        let log = parse_id(chat)?;
        let channel = self.resolve_channel(&log, channel)?;
        self.inner.store().tasks(&log, &channel, &self.inner.me)
    }

    /// Crea una tarea para un miembro. Devuelve su identificador.
    pub fn task_add(
        &self,
        chat: &str,
        channel: Option<&str>,
        title: &str,
        note: &str,
        assignee: &str,
    ) -> Result<String> {
        let (log, assignee) = (parse_id(chat)?, parse_id(assignee)?);
        let (title, note) = (title.trim().to_string(), note.trim().to_string());
        if !valid_task(&title, &note) {
            return Err(Error::Invalid(
                "una tarea necesita un título de hasta 200 caracteres",
            ));
        }
        let channel = self.text_channel(&log, channel)?;
        self.require_task_owner(&log)?;
        if !self.inner.store().is_member(&log, &assignee)? {
            return Err(Error::Invalid("esa persona no está en el servidor"));
        }
        let id = self.inner.publish_id(
            log,
            Payload::TaskAdd {
                channel,
                title,
                note,
                assignee,
            },
        )?;
        Ok(hex(&id))
    }

    /// Cambia el texto de una tarea y, si hace falta, a quién le toca.
    pub fn task_edit(
        &self,
        chat: &str,
        id: &str,
        title: &str,
        note: &str,
        assignee: &str,
    ) -> Result<()> {
        let (log, target, assignee) = (parse_id(chat)?, parse_id(id)?, parse_id(assignee)?);
        let (title, note) = (title.trim().to_string(), note.trim().to_string());
        if !valid_task(&title, &note) {
            return Err(Error::Invalid(
                "una tarea necesita un título de hasta 200 caracteres",
            ));
        }
        self.require_task_owner(&log)?;
        let task = self
            .inner
            .store()
            .task_info(&log, &target)?
            .ok_or(Error::NotFound)?;
        if task.assignee != assignee && !self.inner.store().is_member(&log, &assignee)? {
            return Err(Error::Invalid("esa persona no está en el servidor"));
        }
        if task.title != title || task.note != note {
            self.inner.publish(
                log,
                Payload::TaskEdit {
                    target,
                    title,
                    note,
                },
            )?;
        }
        if task.assignee != assignee {
            self.inner
                .publish(log, Payload::TaskAssign { target, assignee })?;
        }
        Ok(())
    }

    /// Marca una tarea como hecha o por hacer: quien la tiene o quien la creó.
    pub fn task_done(&self, chat: &str, id: &str, done: bool) -> Result<()> {
        let (log, target) = (parse_id(chat)?, parse_id(id)?);
        let me = self.inner.me;
        {
            let store = self.inner.store();
            let task = store.task_info(&log, &target)?.ok_or(Error::NotFound)?;
            if task.assignee != me && task.author != me {
                return Err(Error::Invalid("esa tarea no es tuya"));
            }
            if store.silence(&log, &me, now_ms())?.0 {
                return Err(Error::Invalid("te han silenciado en este servidor"));
            }
            if task.done == done {
                return Ok(());
            }
        }
        self.inner.publish(log, Payload::TaskDone { target, done })
    }

    /// Quita una tarea y su conversación.
    pub fn task_delete(&self, chat: &str, id: &str) -> Result<()> {
        let (log, target) = (parse_id(chat)?, parse_id(id)?);
        self.require_task_owner(&log)?;
        if self.inner.store().task_info(&log, &target)?.is_none() {
            return Err(Error::NotFound);
        }
        self.inner.publish(log, Payload::TaskDelete { target })
    }

    /// Todo lo que hay en el tablero de un chat.
    pub fn board(&self, chat: &str, channel: Option<&str>) -> Result<Vec<BoardItemView>> {
        let log = parse_id(chat)?;
        let channel = self.resolve_channel(&log, channel)?;
        self.inner.store().board(&log, &channel, None)
    }

    /// Pone o sustituye elementos del tablero: pares de identificador y JSON.
    pub fn board_put(
        &self,
        chat: &str,
        channel: Option<&str>,
        items: Vec<(String, String)>,
    ) -> Result<()> {
        let log = parse_id(chat)?;
        let channel = self.text_channel(&log, channel)?;
        let items = items
            .into_iter()
            .map(|(id, data)| Ok((board_id(&id)?, data)))
            .collect::<Result<Vec<_>>>()?;
        if !valid_board_put(&items) {
            return Err(Error::Invalid("ese cambio del tablero es demasiado grande"));
        }
        self.inner
            .publish(log, Payload::BoardPut { channel, items })
    }

    /// Quita elementos del tablero.
    pub fn board_del(&self, chat: &str, channel: Option<&str>, ids: Vec<String>) -> Result<()> {
        let log = parse_id(chat)?;
        let channel = self.text_channel(&log, channel)?;
        let ids = ids
            .iter()
            .map(|id| board_id(id))
            .collect::<Result<Vec<_>>>()?;
        if ids.is_empty() || ids.len() > MAX_BOARD_ITEMS {
            return Err(Error::Invalid("ese cambio del tablero es demasiado grande"));
        }
        self.inner.publish(log, Payload::BoardDel { channel, ids })
    }

    /// Envía algo pasajero (el cursor, un trazo a medias) a quienes están
    /// conectados en ese chat. No se guarda en ningún sitio.
    pub fn board_live(&self, chat: &str, channel: Option<&str>, data: String) -> Result<()> {
        if data.len() > MAX_BOARD_LIVE_BYTES {
            return Err(Error::Invalid("aviso demasiado grande"));
        }
        let log = parse_id(chat)?;
        let channel = self.resolve_channel(&log, channel)?;
        let peers = self.inner.store().recipients(&log, &self.inner.me)?;
        for peer in peers {
            self.inner.send_to(
                &peer,
                Msg::BoardLive {
                    log,
                    channel,
                    data: data.clone(),
                },
            );
        }
        Ok(())
    }

    // ── Voz ─────────────────────────────────────────────────────────────

    /// Entra en un canal de voz, saliendo antes del que hubiera.
    pub fn voice_join(&self, server: &str, channel: &str) -> Result<()> {
        let log = parse_id(server)?;
        let channel = unhex::<16>(channel).ok_or(Error::Invalid("canal no válido"))?;
        let (input, output) = {
            let store = self.inner.store();
            if !store.is_voice_channel(&log, &channel)? {
                return Err(Error::NotFound);
            }
            if store.silence(&log, &self.inner.me, now_ms())?.0 {
                return Err(Error::Invalid("te han silenciado en este servidor"));
            }
            (store.setting(AUDIO_INPUT)?, store.setting(AUDIO_OUTPUT)?)
        };
        {
            let voice = self.inner.voice.lock().unwrap();
            if voice
                .current
                .as_ref()
                .is_some_and(|c| c.server == log && c.channel == channel)
            {
                return Ok(());
            }
            let inside = voice
                .peers
                .values()
                .filter(|p| p.server == log && p.channel == channel)
                .count();
            if inside + 1 > MAX_VOICE_MEMBERS {
                return Err(Error::Invalid("el canal de voz está lleno"));
            }
        }
        self.voice_leave()?;
        let engine = self.start_engine(input, output, false, false, false);
        {
            let mut voice = self.inner.voice.lock().unwrap();
            // La prueba de micrófono y la llamada no comparten dispositivo.
            voice.test = None;
            voice.current = Some(Call {
                server: log,
                channel,
                muted: false,
                deafened: false,
                error: None,
                engine,
            });
            self.inner.sync_engine(&voice);
        }
        self.inner.announce_voice(log)
    }

    pub fn voice_leave(&self) -> Result<()> {
        self.inner.leave_voice()
    }

    /// Silencia el micrófono o deja de oír a los demás.
    pub fn voice_set(&self, muted: Option<bool>, deafened: Option<bool>) -> Result<()> {
        let server = {
            let mut voice = self.inner.voice.lock().unwrap();
            let Some(call) = voice.current.as_mut() else {
                return Ok(());
            };
            if let Some(muted) = muted {
                call.muted = muted;
                // Quien vuelve a hablar quiere también oír.
                if !muted {
                    call.deafened = false;
                }
            }
            if let Some(deafened) = deafened {
                call.deafened = deafened;
            }
            call.engine.set_muted(call.muted);
            call.engine.set_deafened(call.deafened);
            let server = call.server;
            voice.speaking.remove(&self.inner.me);
            server
        };
        self.inner.announce_voice(server)
    }

    pub fn voice(&self) -> VoiceView {
        let voice = self.inner.voice.lock().unwrap();
        let participant = |id: &Id32, p: &PeerVoice| VoiceParticipant {
            server: hex(&p.server),
            channel: hex(&p.channel),
            id: hex(id),
            muted: p.muted,
            deafened: p.deafened,
            speaking: voice.speaking.contains(id),
        };
        let mut participants: Vec<_> = voice
            .peers
            .iter()
            .map(|(id, p)| participant(id, p))
            .collect();
        if let Some(call) = &voice.current {
            participants.push(participant(&self.inner.me, &call.state()));
        }
        participants.sort_by(|a, b| a.id.cmp(&b.id));
        VoiceView {
            current: voice.current.as_ref().map(|c| VoiceCurrent {
                server: hex(&c.server),
                channel: hex(&c.channel),
                muted: c.muted,
                deafened: c.deafened,
                error: c.error.clone(),
                video: self.inner.camera.lock().unwrap().is_some(),
                video_error: self.inner.camera_error.lock().unwrap().clone(),
                screen: self.inner.screen.lock().unwrap().is_some(),
                screen_error: self.inner.screen_error.lock().unwrap().clone(),
            }),
            participants,
        }
    }

    /// Enciende o apaga mi cámara en la llamada. Usa la elegida en
    /// Ajustes, o la primera del equipo; `device` fuerza otra.
    pub fn video_set(&self, on: bool, device: Option<&str>) -> Result<()> {
        self.inner.capture_off(false);
        *self.inner.camera_error.lock().unwrap() = None;
        if on {
            if self.inner.voice.lock().unwrap().current.is_none() {
                return Err(Error::Invalid("entra antes en un canal de voz"));
            }
            let device = match device {
                Some(device) => Some(device.to_string()),
                None => {
                    let chosen = self.inner.store().setting(VIDEO_INPUT)?;
                    let cameras = video::cameras();
                    // Si la elegida ya no está conectada, vale la primera.
                    cameras
                        .iter()
                        .find(|(name, _)| Some(name) == chosen.as_ref())
                        .or(cameras.first())
                        .map(|(_, device)| device.clone())
                }
            };
            self.capture_start(Feed::Camera(device))?;
        }
        self.inner.emit(NodeEvent::Voice);
        Ok(())
    }

    /// Las pantallas de este equipo que se pueden compartir.
    pub fn screens(&self) -> Result<Vec<ScreenView>> {
        Ok(video::screens()?
            .into_iter()
            .map(|s| ScreenView {
                name: s.name,
                width: s.width,
                height: s.height,
                primary: s.primary,
            })
            .collect())
    }

    /// Empieza a compartir mi pantalla en la llamada, o deja de hacerlo.
    /// `screen` es el nombre de la que se quiere; sin él, la principal.
    pub fn screen_set(&self, on: bool, screen: Option<&str>) -> Result<()> {
        self.inner.capture_off(true);
        *self.inner.screen_error.lock().unwrap() = None;
        if on {
            if self.inner.voice.lock().unwrap().current.is_none() {
                return Err(Error::Invalid("entra antes en un canal de voz"));
            }
            self.capture_start(Feed::Screen(screen.map(str::to_string)))?;
        }
        self.inner.emit(NodeEvent::Voice);
        Ok(())
    }

    /// Pone en marcha mi cámara o mi pantalla y la deja en su sitio.
    fn capture_start(&self, feed: Feed) -> Result<()> {
        let screen = feed.is_screen();
        let (sender, watcher) = (Arc::downgrade(&self.inner), Arc::downgrade(&self.inner));
        let capture = Camera::start(
            feed,
            move |frame| {
                if let Some(inner) = sender.upgrade() {
                    inner.video_send(frame);
                }
            },
            move |error| {
                if let Some(inner) = watcher.upgrade() {
                    *inner.capture_error(screen).lock().unwrap() = Some(error);
                    inner.capture_off(screen);
                }
            },
        )?;
        *self.inner.capture(screen).lock().unwrap() = Some(capture);
        Ok(())
    }

    /// Una imagen de mi cámara o mi pantalla que comprimió la página, en el
    /// navegador. Devuelve si la siguiente ha de ser completa.
    #[cfg(target_family = "wasm")]
    pub fn web_video_frame(
        &self,
        screen: bool,
        key: bool,
        width: u16,
        height: u16,
        data: Vec<u8>,
    ) -> bool {
        // Se suelta el cerrojo antes de enviar: el envío lo vuelve a tomar.
        let frame = match self.inner.capture(screen).lock().unwrap().as_ref() {
            Some(capture) => capture.frame(key, width, height, data),
            None => return false,
        };
        self.inner.video_send(frame);
        self.inner
            .capture(screen)
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|c| c.wants_key())
    }

    pub fn video_devices(&self) -> Result<CamerasView> {
        Ok(CamerasView {
            cameras: video::cameras().into_iter().map(|(name, _)| name).collect(),
            camera: self.inner.store().setting(VIDEO_INPUT)?,
        })
    }

    /// Elige cámara (`None`: la primera del equipo). Si está encendida,
    /// sigue con la nueva.
    pub fn set_video_device(&self, camera: Option<&str>) -> Result<()> {
        self.inner.store().set_setting(VIDEO_INPUT, camera)?;
        if self.inner.camera.lock().unwrap().is_some() {
            self.video_set(true, None)?;
        }
        Ok(())
    }

    /// El vídeo de la llamada, imagen a imagen, para pintarlo.
    pub fn subscribe_video(&self) -> broadcast::Receiver<Arc<VideoFrame>> {
        self.inner.video_tx.subscribe()
    }

    pub fn audio_devices(&self) -> Result<AudioView> {
        let devices = self.inner.audio.devices();
        let store = self.inner.store();
        Ok(AudioView {
            inputs: devices.inputs,
            outputs: devices.outputs,
            input: store.setting(AUDIO_INPUT)?,
            output: store.setting(AUDIO_OUTPUT)?,
        })
    }

    /// Elige micrófono y altavoces (`None`: los del sistema). Si hay una
    /// llamada o una prueba en curso, sigue con los nuevos.
    pub fn set_audio_devices(&self, input: Option<&str>, output: Option<&str>) -> Result<()> {
        {
            let store = self.inner.store();
            store.set_setting(AUDIO_INPUT, input)?;
            store.set_setting(AUDIO_OUTPUT, output)?;
        }
        let (input, output) = (input.map(str::to_string), output.map(str::to_string));
        let mut voice = self.inner.voice.lock().unwrap();
        if voice.test.is_some() {
            voice.test = None;
            voice.test = Some(self.start_engine(input.clone(), output.clone(), true, false, false));
        }
        if let Some(call) = voice.current.as_mut() {
            call.error = None;
            call.engine = self.start_engine(input, output, false, call.muted, call.deafened);
            self.inner.sync_engine(&voice);
        }
        drop(voice);
        self.inner.emit(NodeEvent::Voice);
        Ok(())
    }

    /// Empieza o termina la prueba de micrófono, que solo mide su nivel.
    pub fn mic_test(&self, on: bool) -> Result<()> {
        let (input, in_call) = {
            let input = self.inner.store().setting(AUDIO_INPUT)?;
            (input, self.inner.voice.lock().unwrap().current.is_some())
        };
        if on && in_call {
            return Err(Error::Invalid(
                "sal del canal de voz para probar el micrófono",
            ));
        }
        let engine = on.then(|| self.start_engine(input, None, true, false, false));
        self.inner.voice.lock().unwrap().test = engine;
        Ok(())
    }

    fn start_engine(
        &self,
        input: Option<String>,
        output: Option<String>,
        test: bool,
        muted: bool,
        deafened: bool,
    ) -> Engine {
        let sender = Arc::downgrade(&self.inner);
        let listener = sender.clone();
        Engine::start(EngineConfig {
            host: self.inner.audio.clone(),
            input,
            output,
            test,
            muted,
            deafened,
            send: Box::new(move |seq, data| {
                if let Some(inner) = sender.upgrade() {
                    inner.voice_send(seq, data);
                }
            }),
            events: Box::new(move |event| {
                if let Some(inner) = listener.upgrade() {
                    inner.voice_event(event, test);
                }
            }),
        })
    }

    // ── Archivos adjuntos ───────────────────────────────────────────────

    /// Empieza a entregar un archivo para enviarlo. Devuelve el
    /// identificador con el que seguir.
    pub fn upload_begin(&self) -> Result<String> {
        let mut uploads = self.inner.uploads.lock().unwrap();
        if uploads.len() >= MAX_UPLOADS {
            return Err(Error::Invalid("demasiados archivos preparándose a la vez"));
        }
        let id = self.inner.next_upload.fetch_add(1, Ordering::Relaxed);
        uploads.insert(id, self.inner.files.upload()?);
        Ok(id.to_string())
    }

    pub fn upload_append(&self, upload: &str, data: &[u8]) -> Result<()> {
        let id = parse_upload(upload)?;
        let mut uploads = self.inner.uploads.lock().unwrap();
        let result = uploads.get_mut(&id).ok_or(Error::NotFound)?.push(data);
        if result.is_err() {
            uploads.remove(&id);
        }
        result
    }

    pub fn upload_cancel(&self, upload: &str) -> Result<()> {
        self.inner
            .uploads
            .lock()
            .unwrap()
            .remove(&parse_upload(upload)?);
        Ok(())
    }

    /// Envía un mensaje con el archivo ya entregado.
    pub fn send_file(
        &self,
        chat: &str,
        channel: Option<&str>,
        text: &str,
        reply_to: Option<&str>,
        thread: Option<&str>,
        attachment: Attachment,
    ) -> Result<()> {
        let log = parse_id(chat)?;
        let text = text.trim().to_string();
        if !text.is_empty() && !valid_text(&text) {
            return Err(Error::Invalid("el mensaje es demasiado largo"));
        }
        let channel = self.text_channel(&log, channel)?;
        let reply_to = reply_to.map(parse_id).transpose()?;
        let root = self.thread_of(&log, &channel, thread)?;
        let file = self.take_upload(attachment)?;
        let (limit, allowed) = {
            let store = self.inner.store();
            let now = now_ms();
            (store.file_limit(&log, now)?, store.can_send_files(&log, &self.inner.me, now)?)
        };
        if !allowed {
            self.inner.gc_files()?;
            return Err(Error::Invalid(
                "en este servidor solo el dueño y los administradores envían archivos",
            ));
        }
        if file.size > limit {
            self.inner.gc_files()?;
            if limit == DEFAULT_FILE_LIMIT {
                return Err(Error::Invalid("el archivo supera los 100 MB"));
            }
            return Err(Error::Invalid("el archivo supera el máximo de este servidor"));
        }
        let sent = self.inner.publish_id(
            log,
            threaded(
                root,
                Payload::File {
                    channel,
                    text: text.clone(),
                    reply_to,
                    file,
                },
            ),
        );
        match sent {
            Ok(id) => {
                self.preview_links(log, id, &text);
                Ok(())
            }
            Err(e) => {
                self.inner.gc_files()?;
                Err(e)
            }
        }
    }

    /// Cierra un archivo ya entregado y lo describe.
    fn take_upload(&self, attachment: Attachment) -> Result<FileRef> {
        let thumb = attachment.thumb.unwrap_or_default();
        if thumb.len() > MAX_THUMB_BYTES || (!thumb.is_empty() && image_mime(&thumb).is_none()) {
            return Err(Error::Invalid("miniatura no válida"));
        }
        let upload = self
            .inner
            .uploads
            .lock()
            .unwrap()
            .remove(&parse_upload(attachment.upload)?)
            .ok_or(Error::NotFound)?;
        let (id, key, size) = upload.finish()?;
        Ok(FileRef {
            id,
            key,
            name: clean_file_name(attachment.name),
            mime: attachment
                .mime
                .chars()
                .filter(|c| !c.is_control())
                .take(100)
                .collect(),
            size,
            thumb,
            width: attachment.width,
            height: attachment.height,
        })
    }

    // ── Stickers ────────────────────────────────────────────────────────

    /// Mis packs de stickers y los que he guardado.
    pub fn sticker_packs(&self) -> Result<Vec<StickerPackView>> {
        self.inner.store().packs()
    }

    /// Cierra las imágenes ya entregadas y comprueba que valen de sticker.
    fn take_stickers(&self, stickers: Vec<Attachment>) -> Result<Vec<FileRef>> {
        let mut out = Vec::new();
        let mut failed = None;
        for attachment in stickers {
            // Se cierran todas aunque alguna falle, para no dejarlas a medias.
            match self.take_upload(Attachment {
                thumb: None,
                ..attachment
            }) {
                Ok(file) if file.kind() == "image" && file.size <= MAX_STICKER_BYTES => {
                    out.push(file)
                }
                Ok(_) => {
                    failed = Some(Error::Invalid(
                        "un sticker tiene que ser una imagen (PNG, WebP, GIF o JPEG) de 2 MB como mucho",
                    ))
                }
                Err(e) => failed = Some(e),
            }
        }
        match failed {
            None => Ok(out),
            Some(e) => {
                self.inner.gc_files()?;
                Err(e)
            }
        }
    }

    /// Crea un pack con esas imágenes; devuelve su identificador.
    pub fn sticker_pack_create(&self, name: &str, stickers: Vec<Attachment>) -> Result<String> {
        let files = self.take_stickers(stickers)?;
        self.inner.write_pack(name, &files, None).map(|id| hex(&id))
    }

    /// Cambia un pack mío: su nombre, stickers nuevos o stickers que se
    /// quitan. Sin stickers, el pack desaparece. Devuelve el identificador
    /// con el que queda (cambia con cada cambio) o vacío si desapareció.
    pub fn sticker_pack_edit(
        &self,
        pack: &str,
        name: Option<&str>,
        add: Vec<Attachment>,
        remove: &[String],
    ) -> Result<String> {
        let id = parse_id(pack)?;
        let remove: Vec<Id32> = remove.iter().map(|r| parse_id(r)).collect::<Result<_>>()?;
        let new = self.take_stickers(add)?;
        let (old, mut files) = {
            let store = self.inner.store();
            match store.pack(&id)? {
                Some((old, true, _)) => (old, store.pack_files(&id)?),
                Some(_) => return Err(Error::Invalid("ese pack no es tuyo")),
                None => return Err(Error::NotFound),
            }
        };
        files.retain(|f| !remove.contains(&f.id));
        for file in new {
            if !files.iter().any(|f| f.id == file.id) {
                files.push(file);
            }
        }
        if files.is_empty() {
            self.sticker_pack_delete(pack)?;
            return Ok(String::new());
        }
        self.inner
            .write_pack(name.unwrap_or(&old.name), &files, Some(&id))
            .map(|id| hex(&id))
    }

    /// Quita un pack de los míos (creado o guardado).
    pub fn sticker_pack_delete(&self, pack: &str) -> Result<()> {
        self.inner.store().delete_pack(&parse_id(pack)?)?;
        self.inner.gc_files()?;
        self.inner.emit(NodeEvent::Stickers);
        Ok(())
    }

    /// Guarda el pack del sticker de un mensaje: se piden su lista y sus
    /// imágenes a quien lo envió o a otro miembro del chat.
    pub fn sticker_pack_save(&self, chat: &str, message: &str) -> Result<()> {
        let (log, message) = (parse_id(chat)?, parse_id(message)?);
        let pack = {
            let mut store = self.inner.store();
            let pack = store.message_pack(&log, &message)?.ok_or(Error::NotFound)?;
            if store.pack(&pack.id)?.is_none() {
                store.put_pack(&pack, None, false, None, now_ms())?;
            }
            pack
        };
        self.inner.emit(NodeEvent::Stickers);
        self.inner.start_download(&pack.id, None)?;
        // Si ya lo tenía, se vuelve a pedir lo que le falte.
        let stickers = self.inner.store().pack_files(&pack.id)?;
        for sticker in stickers {
            let _ = self.inner.start_download(&sticker.id, None);
        }
        Ok(())
    }

    /// Envía un sticker de uno de mis packs.
    pub fn send_sticker(
        &self,
        chat: &str,
        channel: Option<&str>,
        reply_to: Option<&str>,
        thread: Option<&str>,
        pack: &str,
        sticker: &str,
    ) -> Result<()> {
        let log = parse_id(chat)?;
        let channel = self.text_channel(&log, channel)?;
        let reply_to = reply_to.map(parse_id).transpose()?;
        let (pack_id, file_id) = (parse_id(pack)?, parse_id(sticker)?);
        let (pack, file) = {
            let store = self.inner.store();
            let (pack, _, _) = store.pack(&pack_id)?.ok_or(Error::NotFound)?;
            let file = store
                .pack_files(&pack_id)?
                .into_iter()
                .find(|f| f.id == file_id)
                .ok_or(Error::NotFound)?;
            (pack, file)
        };
        if !self.inner.files.has(&file_id) || !self.inner.files.has(&pack_id) {
            return Err(Error::Invalid("ese sticker aún no se ha descargado"));
        }
        let root = self.thread_of(&log, &channel, thread)?;
        self.inner.publish(
            log,
            threaded(
                root,
                Payload::Sticker {
                    channel,
                    reply_to,
                    file,
                    pack,
                },
            ),
        )
    }

    // ── GIFs ────────────────────────────────────────────────────────────

    /// Mis GIFs favoritos y los últimos de mis chats.
    pub fn gifs(&self) -> Result<Vec<GifView>> {
        self.inner.store().gifs(MAX_GIFS)
    }

    /// Un GIF que tengo, por su huella.
    fn own_gif(&self, id: &str) -> Result<FileRef> {
        let file = self.inner.own_file(&parse_id(id)?)?;
        if !file.is_gif() {
            return Err(Error::Invalid("eso no es un GIF"));
        }
        Ok(file)
    }

    /// Guarda un GIF entre mis favoritos o lo quita.
    pub fn gif_favorite(&self, id: &str, on: bool) -> Result<()> {
        let file = self.own_gif(id)?;
        self.inner.store().set_gif_favorite(&file, on, now_ms())?;
        if !on {
            self.inner.gc_files()?;
        }
        Ok(())
    }

    /// Envía a un chat un GIF que ya tengo, sin volver a entregarlo.
    pub fn send_gif(
        &self,
        chat: &str,
        channel: Option<&str>,
        reply_to: Option<&str>,
        thread: Option<&str>,
        id: &str,
    ) -> Result<()> {
        let log = parse_id(chat)?;
        let channel = self.text_channel(&log, channel)?;
        let reply_to = reply_to.map(parse_id).transpose()?;
        let file = self.own_gif(id)?;
        if !self.inner.store().can_send_files(&log, &self.inner.me, now_ms())? {
            return Err(Error::Invalid(
                "en este servidor solo el dueño y los administradores envían archivos",
            ));
        }
        if !self.inner.files.has(&file.id) {
            return Err(Error::Invalid("ese GIF aún no se ha descargado"));
        }
        let root = self.thread_of(&log, &channel, thread)?;
        self.inner.publish(
            log,
            threaded(
                root,
                Payload::File {
                    channel,
                    text: String::new(),
                    reply_to,
                    file,
                },
            ),
        )
    }

    /// Empieza (o retoma) la descarga de un adjunto.
    pub fn download(&self, id: &str) -> Result<()> {
        self.inner.start_download(&parse_id(id)?, None)
    }

    /// Un tramo descifrado del archivo, para mostrarlo en la interfaz. Los
    /// tramos se numeran desde 0; todos miden lo mismo salvo el último.
    pub fn read_file(&self, id: &str, part: u64) -> Result<Vec<u8>> {
        let file = self.inner.own_file(&parse_id(id)?)?;
        self.inner
            .files
            .read_plain(&file, part * READ_BLOCKS, READ_BLOCKS)
    }

    /// Tamaño de un adjunto ya descargado y el tipo con el que se puede
    /// mostrar; lo que no es imagen ni vídeo va sin tipo, para que nada lo
    /// interprete.
    pub fn file_meta(&self, id: &str) -> Result<(u64, String)> {
        let id = parse_id(id)?;
        let file = self.inner.own_file(&id)?;
        if !self.inner.files.has(&id) {
            return Err(Error::NotFound);
        }
        let mime = match file.kind() {
            "file" => "application/octet-stream".to_string(),
            _ => file.mime,
        };
        Ok((file.size, mime))
    }

    /// Hasta `len` bytes del adjunto descifrado a partir de `start`. Solo se
    /// descifran los bloques que tocan ese tramo.
    pub fn read_range(&self, id: &str, start: u64, len: u64) -> Result<Vec<u8>> {
        let file = self.inner.own_file(&parse_id(id)?)?;
        if start >= file.size {
            return Err(Error::Invalid("fuera del archivo"));
        }
        let end = start.saturating_add(len).min(file.size);
        let block = BLOCK as u64;
        let from = start / block;
        let count = end.div_ceil(block) - from;
        let mut data = self.inner.files.read_plain(&file, from, count)?;
        let skip = (start - from * block) as usize;
        data.drain(..skip);
        data.truncate((end - start) as usize);
        Ok(data)
    }

    /// Guarda el archivo descifrado donde el usuario eligió.
    pub fn export_file(&self, id: &str, dest: &std::path::Path) -> Result<()> {
        let file = self.inner.own_file(&parse_id(id)?)?;
        self.inner.files.export(&file, dest)
    }

    /// Cambia el texto de un mensaje propio.
    pub fn edit_message(&self, chat: &str, id: &str, text: &str) -> Result<()> {
        self.edit_message_with(chat, id, text, &[])
    }

    /// Como `edit_message`, diciendo a quién menciona el texto nuevo.
    pub fn edit_message_with(
        &self,
        chat: &str,
        id: &str,
        text: &str,
        mentions: &[Mention],
    ) -> Result<()> {
        let (log, target) = (parse_id(chat)?, parse_id(id)?);
        let text = text.trim().to_string();
        if !valid_text(&text) {
            return Err(Error::Invalid("el mensaje está vacío o es demasiado largo"));
        }
        self.require_own(&log, &target)?;
        self.inner.publish(log, Payload::Edit { target, text: text.clone() })?;
        self.mention(log, target, &text, mentions)
    }

    /// Elimina un mensaje propio, también para los demás.
    pub fn delete_message(&self, chat: &str, id: &str) -> Result<()> {
        let (log, target) = (parse_id(chat)?, parse_id(id)?);
        let (author, info, manager) = {
            let store = self.inner.store();
            (
                store.message_author(&log, &target)?.ok_or(Error::NotFound)?,
                store.log_info(&log)?.ok_or(Error::NotFound)?,
                store.can_manage(&log, &self.inner.me)?,
            )
        };
        if author == self.inner.me {
            return self.inner.publish(log, Payload::Delete { target });
        }
        // Lo de otro solo lo quita quien modera el servidor, y lo del
        // dueño, nadie más que él.
        if !info.is_server || !manager || info.owner == Some(author) {
            return Err(Error::Forbidden);
        }
        self.inner.publish(log, Payload::MessageRemove { target })
    }

    /// Pone o quita una reacción mía en un mensaje.
    pub fn react(&self, chat: &str, id: &str, emoji: &str, on: bool) -> Result<()> {
        let (log, target) = (parse_id(chat)?, parse_id(id)?);
        if !valid_emoji(emoji) {
            return Err(Error::Invalid("reacción no válida"));
        }
        {
            let store = self.inner.store();
            if store.message_author(&log, &target)?.is_none() {
                return Err(Error::NotFound);
            }
            // Nada que hacer si ya está como se pide.
            if store.has_reacted(&target, &self.inner.me, emoji)? == on {
                return Ok(());
            }
        }
        self.inner.publish(
            log,
            Payload::React {
                target,
                emoji: emoji.to_string(),
                on,
            },
        )
    }

    // ── Encuestas ───────────────────────────────────────────────────────

    /// Envía una encuesta: una pregunta con de dos a diez opciones.
    pub fn send_poll(
        &self,
        chat: &str,
        channel: Option<&str>,
        question: &str,
        options: &[String],
        multiple: bool,
    ) -> Result<()> {
        let log = parse_id(chat)?;
        let question = question.trim().to_string();
        let options: Vec<String> = options
            .iter()
            .map(|o| o.trim().to_string())
            .filter(|o| !o.is_empty())
            .collect();
        if !valid_poll(&question, &options) {
            return Err(Error::Invalid(
                "una encuesta necesita una pregunta y de dos a diez opciones distintas",
            ));
        }
        let channel = self.text_channel(&log, channel)?;
        self.inner.publish(
            log,
            Payload::Poll {
                channel,
                question,
                options,
                multiple,
            },
        )
    }

    /// Vota en una encuesta las opciones dadas por su posición, en lugar
    /// de lo que hubiera votado antes. Sin opciones, retira el voto.
    pub fn vote_poll(&self, chat: &str, id: &str, options: &[u8]) -> Result<()> {
        let (log, target) = (parse_id(chat)?, parse_id(id)?);
        let (multiple, count, closed) = self
            .inner
            .store()
            .poll_info(&log, &target)?
            .ok_or(Error::NotFound)?;
        if closed {
            return Err(Error::Invalid("la encuesta está cerrada"));
        }
        if !valid_poll_vote(options)
            || options.iter().any(|o| *o as usize >= count)
            || (!multiple && options.len() > 1)
        {
            return Err(Error::Invalid("voto no válido"));
        }
        self.inner.publish(
            log,
            Payload::PollVote {
                target,
                options: options.to_vec(),
            },
        )
    }

    /// Cierra una encuesta mía: queda el resultado y ya no se vota.
    pub fn close_poll(&self, chat: &str, id: &str) -> Result<()> {
        let (log, target) = (parse_id(chat)?, parse_id(id)?);
        self.require_own(&log, &target)?;
        match self.inner.store().poll_info(&log, &target)? {
            None => return Err(Error::NotFound),
            Some((_, _, true)) => return Ok(()),
            Some(_) => {}
        }
        self.inner.publish(log, Payload::PollClose { target })
    }

    fn require_own(&self, log: &Id32, target: &Id32) -> Result<()> {
        match self.inner.store().message_author(log, target)? {
            Some(author) if author == self.inner.me => Ok(()),
            Some(_) => Err(Error::Forbidden),
            None => Err(Error::NotFound),
        }
    }

    pub fn messages(
        &self,
        chat: &str,
        channel: Option<&str>,
        before: Option<u64>,
        limit: u32,
    ) -> Result<Vec<MessageView>> {
        let log = parse_id(chat)?;
        let channel = self.resolve_channel(&log, channel)?;
        self.inner
            .store()
            .messages(&log, &channel, &self.inner.me, before, limit.min(500))
    }

    pub fn search(
        &self,
        chat: &str,
        channel: Option<&str>,
        query: &str,
        before: Option<u64>,
        limit: u32,
    ) -> Result<Vec<MessageView>> {
        let log = parse_id(chat)?;
        let channel = self.resolve_channel(&log, channel)?;
        self.inner.store().search(
            &log,
            &channel,
            &self.inner.me,
            query,
            before,
            limit.min(100),
        )
    }

    /// Adjuntos de un chat de un tipo (`image`, `video` o `file`), del más
    /// reciente al más antiguo y, si hay `query`, solo los que la contienen.
    pub fn media(
        &self,
        chat: &str,
        channel: Option<&str>,
        kind: &str,
        query: &str,
        before: Option<u64>,
        limit: u32,
    ) -> Result<Vec<MessageView>> {
        if !matches!(kind, "image" | "video" | "file") {
            return Err(Error::Invalid("tipo de adjunto desconocido"));
        }
        let log = parse_id(chat)?;
        let channel = self.resolve_channel(&log, channel)?;
        self.inner.store().media(
            &log,
            &channel,
            &self.inner.me,
            kind,
            query,
            before,
            limit.min(200),
        )
    }

    pub fn media_counts(&self, chat: &str, channel: Option<&str>) -> Result<MediaCounts> {
        let log = parse_id(chat)?;
        let channel = self.resolve_channel(&log, channel)?;
        self.inner.store().media_counts(&log, &channel)
    }

    /// El mensaje `id` con algo de lo anterior y todo lo posterior.
    pub fn messages_from(
        &self,
        chat: &str,
        channel: Option<&str>,
        id: &str,
        context: u32,
    ) -> Result<Vec<MessageView>> {
        let log = parse_id(chat)?;
        let channel = self.resolve_channel(&log, channel)?;
        self.inner.store().messages_from(
            &log,
            &channel,
            &self.inner.me,
            &parse_id(id)?,
            context.min(500),
        )
    }

    /// El canal donde se va a escribir, que no puede ser de voz.
    fn text_channel(&self, log: &Id32, channel: Option<&str>) -> Result<ChannelId> {
        let channel = self.resolve_channel(log, channel)?;
        let store = self.inner.store();
        if store.is_voice_channel(log, &channel)? {
            return Err(Error::Invalid("en un canal de voz no se escribe"));
        }
        if store.channel_deleted(log, &channel)? {
            return Err(Error::Invalid("ese canal ya no existe"));
        }
        if store.silence(log, &self.inner.me, now_ms())?.0 {
            return Err(Error::Invalid("te han silenciado en este servidor"));
        }
        Ok(channel)
    }

    fn resolve_channel(&self, log: &Id32, channel: Option<&str>) -> Result<ChannelId> {
        let info = self.inner.store().log_info(log)?.ok_or(Error::NotFound)?;
        if !info.is_server {
            return Ok(DM_CHANNEL);
        }
        channel
            .and_then(unhex::<16>)
            .ok_or(Error::Invalid("falta el canal"))
    }
}

fn parse_channel(channel: &str) -> Result<ChannelId> {
    unhex::<16>(channel).ok_or(Error::Invalid("canal no válido"))
}

impl Inner {
    fn store(&self) -> MutexGuard<'_, Store> {
        self.store.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn set_outdated(&self) {
        if !self.outdated.swap(true, Ordering::Relaxed) {
            self.emit(NodeEvent::Outdated);
        }
    }

    fn set_hidden(&self, log: &Id32, on: bool) -> Result<()> {
        self.store().set_server_hidden(log, on)?;
        let mut hidden = self.hidden.lock().unwrap();
        if on {
            hidden.insert(hex(log));
        } else {
            hidden.remove(&hex(log));
        }
        Ok(())
    }

    fn emit(&self, event: NodeEvent) {
        // De lo que he quitado de mi lista no se avisa.
        let quiet = match &event {
            NodeEvent::Message { chat, .. }
            | NodeEvent::Mentioned { chat, .. }
            | NodeEvent::CalendarInvited { chat, .. }
            | NodeEvent::TaskAssigned { chat, .. }
            | NodeEvent::TaskCompleted { chat, .. } => Some(chat),
            NodeEvent::HandleAssigned { server, .. }
            | NodeEvent::ServerDeleted { server, .. }
            | NodeEvent::Expelled { server, .. } => Some(server),
            _ => None,
        };
        if quiet.is_some_and(|id| self.hidden.lock().unwrap().contains(id)) {
            return;
        }
        let _ = self.events.send(event);
    }

    fn is_online(&self, peer: &Id32) -> bool {
        self.conns.lock().unwrap().contains_key(peer)
    }

    fn send_to(&self, peer: &Id32, msg: Msg) -> bool {
        match self.conns.lock().unwrap().get(peer).and_then(|c| c.first()) {
            Some(link) => link.out.send(msg).is_ok(),
            None => false,
        }
    }

    /// Apunta el juego detectado y, si cambia lo que ven los demás, lo cuenta.
    fn found_game(&self, found: Option<Playing>) -> Result<()> {
        {
            let mut playing = self.playing.lock().unwrap();
            let same = playing.as_ref().map(|p| &p.name) == found.as_ref().map(|p| &p.name);
            // Mientras siga el mismo juego, cuenta desde que se vio abrir.
            if !same {
                *playing = found;
            }
        }
        self.sync_activity()
    }

    /// Lo que los demás pueden ver de a qué juego: nada si lo tengo apagado
    /// o estoy invisible.
    fn sync_activity(&self) -> Result<()> {
        let hidden = {
            let store = self.store();
            store.flag(NO_GAME_ACTIVITY)?
                || store.own_profile(&self.me)?.status == STATUS_INVISIBLE
        };
        let now = if hidden { None } else { self.playing.lock().unwrap().clone() };
        {
            let mut shared = self.shared.lock().unwrap();
            if *shared == now {
                return Ok(());
            }
            *shared = now.clone();
        }
        let msg = activity_msg(now.as_ref());
        let peers: Vec<Id32> = self
            .versions
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, v)| **v >= ACTIVITY_VERSION)
            .map(|(peer, _)| *peer)
            .collect();
        for peer in peers {
            self.send_to(&peer, msg.clone());
        }
        self.emit(NodeEvent::Changed);
        Ok(())
    }

    fn send_all(&self, msg: Msg) {
        for conns in self.conns.lock().unwrap().values() {
            if let Some(link) = conns.first() {
                let _ = link.out.send(msg.clone());
            }
        }
    }

    /// Mi dirección, esperando un momento a tener relay si la red es pública.
    async fn dialable_addr(&self) -> EndpointAddr {
        if self.network == Network::Public {
            let _ = rt::timeout(ONLINE_WAIT, self.endpoint.online()).await;
        }
        self.endpoint.addr()
    }

    /// Aplica un cambio a mi perfil, lo firma, lo guarda y lo difunde. Todo
    /// con el cerrojo tomado, para que la limpieza de imágenes sin uso no
    /// borre una foto recién guardada.
    fn update_profile(
        &self,
        change: impl FnOnce(&mut Store, &mut OwnProfile) -> Result<()>,
    ) -> Result<()> {
        let profile = {
            let mut store = self.store();
            let mut own = store.own_profile(&self.me)?;
            change(&mut store, &mut own)?;
            if !valid_name(&own.name) {
                return Err(Error::Invalid("elige antes un nombre"));
            }
            let profile = SignedProfile::create(
                &self.sk,
                &self.pq,
                own.name,
                own.avatar,
                own.status,
                own.status_text,
                now_ms(),
            );
            store.upsert_profile(&profile)?;
            store.gc_blobs()?;
            profile
        };
        self.emit(NodeEvent::Profile {
            peer: hex(&self.me),
            name: profile.name.clone(),
        });
        self.send_all(Msg::Profiles(vec![profile]));
        Ok(())
    }

    /// Pide a `peer` las imágenes en uso que aún no tengo y que no le haya
    /// pedido ya en esta conexión.
    fn request_blobs(&self, peer: &Id32) -> Result<()> {
        let missing = self.store().missing_blobs()?;
        let mut asked = self.asked.lock().unwrap();
        let new: Vec<Id32> = missing
            .into_iter()
            .filter(|hash| asked.insert((*peer, *hash)))
            .take(64)
            .collect();
        drop(asked);
        if !new.is_empty() {
            self.send_to(peer, Msg::BlobRequest(new));
        }
        Ok(())
    }

    // ── Voz ─────────────────────────────────────────────────────────────

    /// Dice al motor quién está en el canal conmigo.
    fn sync_engine(&self, voice: &Voice) {
        if let Some(call) = &voice.current {
            let peers = voice
                .peers
                .iter()
                .filter(|(_, p)| p.server == call.server && p.channel == call.channel)
                .map(|(id, _)| *id)
                .collect();
            call.engine.set_peers(peers);
        }
    }

    /// Cuenta a los miembros conectados de `server` en qué canal estoy.
    fn announce_voice(&self, server: Id32) -> Result<()> {
        let msg = self.voice_msg(server);
        for peer in self.store().recipients(&server, &self.me)? {
            self.send_to(&peer, msg.clone());
        }
        self.emit(NodeEvent::Voice);
        Ok(())
    }

    fn voice_msg(&self, server: Id32) -> Msg {
        let voice = self.voice.lock().unwrap();
        match voice.current.as_ref().filter(|c| c.server == server) {
            Some(call) => {
                let state = call.state();
                Msg::VoiceState {
                    server,
                    channel: Some(state.channel),
                    muted: state.muted,
                    deafened: state.deafened,
                }
            }
            None => Msg::VoiceState {
                server,
                channel: None,
                muted: false,
                deafened: false,
            },
        }
    }

    /// Si estoy en un canal de un servidor que comparto con `peer`, se lo
    /// digo: acaba de conectarse o de entrar en el servidor.
    fn voice_hello(&self, peer: &Id32) -> Result<()> {
        let Some(server) = self
            .voice
            .lock()
            .unwrap()
            .current
            .as_ref()
            .map(|c| c.server)
        else {
            return Ok(());
        };
        if self.store().shared_logs(peer)?.contains(&server) {
            self.send_to(peer, self.voice_msg(server));
        }
        Ok(())
    }

    fn voice_state(
        &self,
        peer: &Id32,
        server: Id32,
        channel: Option<ChannelId>,
        muted: bool,
        deafened: bool,
    ) -> Result<()> {
        let state = match channel {
            Some(channel) => {
                let store = self.store();
                (store.shared_logs(peer)?.contains(&server)
                    && store.is_voice_channel(&server, &channel)?)
                .then_some(PeerVoice {
                    server,
                    channel,
                    muted,
                    deafened,
                })
            }
            None => None,
        };
        let mut voice = self.voice.lock().unwrap();
        let changed = match state {
            Some(state) => voice.peers.insert(*peer, state) != Some(state),
            // Solo cuenta si sale del servidor donde lo teníamos.
            None => {
                let here = voice.peers.get(peer).is_some_and(|p| p.server == server);
                here && voice.peers.remove(peer).is_some()
            }
        };
        if changed {
            if state.is_none() {
                voice.speaking.remove(peer);
            }
            let together = voice.current.as_ref().is_some_and(|call| {
                state.is_some_and(|p| p.server == call.server && p.channel == call.channel)
            });
            self.sync_engine(&voice);
            drop(voice);
            if together {
                // Acaba de llegar: su vídeo empieza por una imagen completa.
                if let Some(links) = self.conns.lock().unwrap().get(peer) {
                    for link in links {
                        for skip in &link.video_skip {
                            skip.store(true, Ordering::Relaxed);
                        }
                    }
                }
            } else {
                self.video_gone(peer);
            }
            self.emit(NodeEvent::Voice);
            // Quien acaba de entrar no siempre sabe quién estaba ya (pudo
            // perderse el aviso, por ejemplo con una pestaña dormida): le
            // digo dónde estoy. Su respuesta ya no cambia nada, así que no
            // hay vuelta.
            if state.is_some() {
                self.voice_hello(peer)?;
            }
        }
        Ok(())
    }

    /// `peer` se desconectó: ya no está en ningún canal.
    fn voice_gone(&self, peer: &Id32) {
        let mut voice = self.voice.lock().unwrap();
        if voice.peers.remove(peer).is_some() {
            voice.speaking.remove(peer);
            self.sync_engine(&voice);
            drop(voice);
            self.video_gone(peer);
            self.emit(NodeEvent::Voice);
        }
    }

    /// Dónde se guarda mi cámara encendida, o mi pantalla compartida.
    fn capture(&self, screen: bool) -> &Mutex<Option<Camera>> {
        if screen { &self.screen } else { &self.camera }
    }

    fn capture_error(&self, screen: bool) -> &Mutex<Option<String>> {
        if screen { &self.screen_error } else { &self.camera_error }
    }

    /// Apaga mi cámara (o deja de compartir mi pantalla), si estaba
    /// encendida, y avisa a quien la veía.
    fn capture_off(&self, screen: bool) {
        // Se suelta fuera del cerrojo: parar espera a su hilo, que puede
        // estar entregando una imagen.
        let capture = self.capture(screen).lock().unwrap().take();
        if capture.is_none() {
            return;
        }
        drop(capture);
        self.video_send(VideoFrame {
            peer: [0; 32],
            seq: 0,
            key: false,
            end: true,
            screen,
            width: 0,
            height: 0,
            data: Vec::new(),
        });
        self.emit(NodeEvent::Voice);
    }

    /// Envía una imagen de mi cámara o de mi pantalla a cada persona del
    /// canal. Cada imagen va por un flujo propio: llega entera o se
    /// reintenta sola, y una que se retrasa no frena a las demás.
    fn video_send(&self, mut frame: VideoFrame) {
        frame.peer = self.me;
        let (key, end, screen) = (frame.key, frame.end, frame.screen);
        let mut plain = vec![if screen { STREAM_SCREEN } else { STREAM_VIDEO }];
        plain.extend(frame.to_wire());
        // Yo también me veo, con lo mismo que reciben los demás. Mi pantalla
        // no: ya la tengo delante, y verla dentro de sí misma marea.
        if !screen {
            let _ = self.video_tx.send(Arc::new(frame));
        }
        let needed = if screen { SCREEN_VERSION } else { VIDEO_VERSION };

        let targets: Vec<Id32> = {
            let voice = self.voice.lock().unwrap();
            let Some(call) = &voice.current else {
                return;
            };
            let versions = self.versions.lock().unwrap();
            voice
                .peers
                .iter()
                .filter(|(id, p)| {
                    p.server == call.server
                        && p.channel == call.channel
                        && versions.get(*id).is_some_and(|v| *v >= needed)
                })
                .map(|(id, _)| *id)
                .collect()
        };
        let mut want_key = false;
        {
            let conns = self.conns.lock().unwrap();
            for peer in targets {
                let Some(link) = conns.get(&peer).and_then(|c| c.first()) else {
                    continue;
                };
                let pending = link.video_pending.load(Ordering::Relaxed);
                let skip = &link.video_skip[screen as usize];
                if !end {
                    if skip.load(Ordering::Relaxed) {
                        if key && pending <= VIDEO_RESUME {
                            skip.store(false, Ordering::Relaxed);
                        } else {
                            want_key |= pending <= VIDEO_RESUME;
                            continue;
                        }
                    } else if pending >= VIDEO_MAX_PENDING {
                        skip.store(true, Ordering::Relaxed);
                        continue;
                    }
                }
                let counter = link.sent.fetch_add(1, Ordering::Relaxed);
                let packet = crypto::seal_datagram(&link.voice_tx, counter, &plain);
                link.video_pending.fetch_add(1, Ordering::Relaxed);
                let link = link.clone();
                self.runtime.spawn(async move {
                    if let Ok(mut stream) = link.conn.open_uni().await
                        && stream.write_all(&packet).await.is_ok()
                    {
                        let _ = stream.finish();
                    }
                    link.video_pending.fetch_sub(1, Ordering::Relaxed);
                });
            }
        }
        if want_key && let Some(capture) = self.capture(screen).lock().unwrap().as_ref() {
            capture.request_key();
        }
    }

    /// Una imagen de vídeo ya descifrada que llegó de `peer`.
    fn video_packet(&self, peer: &Id32, plain: &[u8]) {
        let (screen, wire) = match plain.split_first() {
            Some((&STREAM_VIDEO, wire)) => (false, wire),
            Some((&STREAM_SCREEN, wire)) => (true, wire),
            _ => return,
        };
        let Some(frame) = VideoFrame::from_wire(*peer, screen, wire) else {
            return;
        };
        {
            let voice = self.voice.lock().unwrap();
            let together = voice.current.as_ref().is_some_and(|call| {
                voice
                    .peers
                    .get(peer)
                    .is_some_and(|p| p.server == call.server && p.channel == call.channel)
            });
            if !together {
                return;
            }
        }
        let ready = self
            .video_in
            .lock()
            .unwrap()
            .entry((*peer, screen))
            .or_default()
            .push(frame);
        for frame in ready {
            let _ = self.video_tx.send(Arc::new(frame));
        }
    }

    /// Salgo de la llamada: se acaba el vídeo de todos.
    fn video_clear(&self) {
        let peers: HashSet<Id32> = self.video_in.lock().unwrap().keys().map(|k| k.0).collect();
        for peer in peers {
            self.video_gone(&peer);
        }
    }

    /// `peer` ya no está en la llamada conmigo: su vídeo se acaba.
    fn video_gone(&self, peer: &Id32) {
        for screen in [false, true] {
            if self.video_in.lock().unwrap().remove(&(*peer, screen)).is_some() {
                let _ = self.video_tx.send(Arc::new(VideoFrame {
                    peer: *peer,
                    seq: 0,
                    key: false,
                    end: true,
                    screen,
                    width: 0,
                    height: 0,
                    data: Vec::new(),
                }));
            }
        }
    }

    /// Envía un paquete de mi voz a cada persona del canal.
    fn voice_send(&self, seq: u32, data: &[u8]) {
        let targets: Vec<Id32> = {
            let voice = self.voice.lock().unwrap();
            let Some(call) = &voice.current else {
                return;
            };
            voice
                .peers
                .iter()
                .filter(|(_, p)| p.server == call.server && p.channel == call.channel)
                .map(|(id, _)| *id)
                .collect()
        };
        if targets.is_empty() {
            return;
        }
        let mut plain = seq.to_le_bytes().to_vec();
        plain.extend_from_slice(data);
        let conns = self.conns.lock().unwrap();
        for peer in targets {
            if let Some(link) = conns.get(&peer).and_then(|c| c.first()) {
                let counter = link.sent.fetch_add(1, Ordering::Relaxed);
                let packet = crypto::seal_datagram(&link.voice_tx, counter, &plain);
                // Si no cabe o la red va saturada, ese paquete se pierde.
                let _ = link.conn.send_datagram(packet.into());
            }
        }
    }

    /// Un paquete de voz ya descifrado que llegó de `peer`.
    fn voice_packet(&self, peer: &Id32, plain: &[u8]) {
        let Some((seq, data)) = plain.split_first_chunk::<4>() else {
            return;
        };
        let voice = self.voice.lock().unwrap();
        if let Some(call) = &voice.current
            && voice
                .peers
                .get(peer)
                .is_some_and(|p| p.server == call.server && p.channel == call.channel)
        {
            call.engine
                .packet(*peer, u32::from_le_bytes(*seq), data.to_vec());
        }
    }

    fn voice_event(&self, event: EngineEvent, test: bool) {
        match event {
            EngineEvent::Speaking { peer, on } => {
                let peer = peer.unwrap_or(self.me);
                let mut voice = self.voice.lock().unwrap();
                let in_call = voice.current.is_some();
                let changed = if on && in_call {
                    voice.speaking.insert(peer)
                } else {
                    voice.speaking.remove(&peer)
                };
                drop(voice);
                if changed {
                    self.emit(NodeEvent::Speaking {
                        peer: hex(&peer),
                        on: on && in_call,
                    });
                }
            }
            EngineEvent::Level(level) => self.emit(NodeEvent::MicLevel { level }),
            EngineEvent::Error(error) => {
                if test {
                    warn!("prueba de micrófono: {error}");
                    return;
                }
                if let Some(call) = self.voice.lock().unwrap().current.as_mut() {
                    call.error = Some(error);
                }
                self.emit(NodeEvent::Voice);
            }
        }
    }

    /// Un adjunto de alguno de mis registros.
    fn own_file(&self, id: &Id32) -> Result<FileRef> {
        Ok(self.store().file_for(id, None)?.ok_or(Error::NotFound)?.1)
    }

    /// Sale del canal de voz en el que esté.
    fn leave_voice(&self) -> Result<()> {
        for screen in [false, true] {
            self.capture_off(screen);
            *self.capture_error(screen).lock().unwrap() = None;
        }
        self.video_clear();
        let left = {
            let mut voice = self.voice.lock().unwrap();
            voice.speaking.clear();
            voice.current.take().map(|c| c.server)
        };
        match left {
            Some(server) => self.announce_voice(server),
            None => Ok(()),
        }
    }

    /// Dónde estoy hablando ahora: servidor y canal.
    fn voice_place(&self) -> Option<(Id32, ChannelId)> {
        let voice = self.voice.lock().unwrap();
        voice.current.as_ref().map(|c| (c.server, c.channel))
    }

    /// Guarda un pack mío con esos stickers: su lista va a un archivo
    /// cifrado, como cualquier adjunto, y su huella identifica al pack.
    fn write_pack(&self, name: &str, stickers: &[FileRef], replaces: Option<&Id32>) -> Result<Id32> {
        let name = name.trim();
        let problem = if !valid_pack_name(name) {
            Some("el pack necesita un nombre de 40 letras como mucho")
        } else if stickers.is_empty() {
            Some("el pack necesita al menos un sticker")
        } else if stickers.len() > MAX_PACK_STICKERS {
            Some("en un pack caben 80 stickers como mucho")
        } else {
            None
        };
        if let Some(problem) = problem {
            self.gc_files()?;
            return Err(Error::Invalid(problem));
        }
        let mut list = self.files.upload()?;
        list.push(&pack_list(stickers))?;
        let (id, key, size) = list.finish()?;
        let pack = PackRef {
            id,
            key,
            size,
            name: name.to_string(),
        };
        self.store()
            .put_pack(&pack, Some(stickers), true, replaces, now_ms())?;
        self.gc_files()?;
        self.emit(NodeEvent::Stickers);
        Ok(id)
    }

    /// Acaba de llegar un archivo: si es la lista de un pack que estoy
    /// guardando, se lee y se piden sus stickers.
    fn pack_arrived(&self, id: &Id32) -> Result<()> {
        let pack = match self.store().pack(id)? {
            Some((pack, _, false)) => pack,
            _ => return Ok(()),
        };
        let stickers = self
            .files
            .read_plain(&pack.file(), 0, 2)
            .ok()
            .and_then(|raw| read_pack_list(&raw));
        match stickers {
            Some(stickers) => {
                self.store()
                    .put_pack(&pack, Some(&stickers), false, None, now_ms())?;
                self.emit(NodeEvent::Stickers);
                for sticker in &stickers {
                    // Los que no se puedan pedir ahora se piden al reconectar.
                    let _ = self.start_download(&sticker.id, None);
                }
            }
            // No era un pack: no se guarda.
            None => {
                self.store().delete_pack(id)?;
                self.gc_files()?;
                self.emit(NodeEvent::Stickers);
            }
        }
        Ok(())
    }

    /// Borra del disco los adjuntos de mensajes que ya no existen.
    fn gc_files(&self) -> Result<()> {
        let keep = self.store().file_ids()?;
        self.downloads
            .lock()
            .unwrap()
            .retain(|id, _| keep.contains(id));
        self.files.gc(&keep)
    }

    fn emit_file(&self, id: &Id32, done: u64, size: u64, state: &'static str) {
        self.emit(NodeEvent::File {
            id: hex(id),
            done,
            size,
            state,
        });
    }

    /// Empieza a descargar un adjunto, si no está ya o en ello.
    fn start_download(&self, id: &Id32, prefer: Option<Id32>) -> Result<()> {
        let (log, file) = self.store().file_for(id, None)?.ok_or(Error::NotFound)?;
        let size = file.cipher_size();
        if self.files.has(id) {
            self.emit_file(id, size, size, "ready");
            return self.pack_arrived(id);
        }
        {
            let mut downloads = self.downloads.lock().unwrap();
            if downloads.contains_key(id) {
                return Ok(());
            }
            let (part, done) = self.files.open_part(id)?;
            downloads.insert(
                *id,
                Download {
                    log,
                    size,
                    done: done.min(size),
                    part,
                    peer: prefer,
                    tried: HashSet::new(),
                    last: Instant::now(),
                },
            );
        }
        self.request_file(id)
    }

    /// Pide el siguiente tramo de una descarga a quien lo esté sirviendo o,
    /// si ya no puede, a otro miembro conectado. Sin nadie a quien pedirlo,
    /// la descarga se da por fallida (lo ya recibido se conserva).
    fn request_file(&self, id: &Id32) -> Result<()> {
        let Some(log) = self.downloads.lock().unwrap().get(id).map(|d| d.log) else {
            return Ok(());
        };
        let members = self.store().recipients(&log, &self.me)?;
        let mut downloads = self.downloads.lock().unwrap();
        let Some(d) = downloads.get_mut(id) else {
            return Ok(());
        };
        if d.done >= d.size {
            let (done, size) = (d.done, d.size);
            downloads.remove(id);
            drop(downloads);
            let ok = done == size && self.files.finish_part(id)?;
            if !ok {
                self.files.remove_part(id);
            }
            self.emit_file(
                id,
                if ok { size } else { 0 },
                size,
                if ok { "ready" } else { "failed" },
            );
            if ok {
                self.pack_arrived(id)?;
            }
            return Ok(());
        }
        let usable = |d: &Download, p: &Id32| !d.tried.contains(p) && self.is_online(p);
        if !d.peer.is_some_and(|p| usable(d, &p)) {
            d.peer = members.into_iter().find(|p| usable(d, p));
        }
        match d.peer {
            Some(peer) => {
                d.last = Instant::now();
                let offset = d.done;
                drop(downloads);
                self.send_to(&peer, Msg::FileRequest { id: *id, offset });
            }
            None => {
                let (done, size) = (d.done, d.size);
                downloads.remove(id);
                drop(downloads);
                self.emit_file(id, done, size, "failed");
            }
        }
        Ok(())
    }

    /// Quien servía la descarga no puede seguir: se prueba con otro.
    fn file_unavailable(&self, id: &Id32, peer: &Id32) -> Result<()> {
        {
            let mut downloads = self.downloads.lock().unwrap();
            match downloads.get_mut(id) {
                Some(d) if d.peer == Some(*peer) => {
                    d.tried.insert(*peer);
                    d.peer = None;
                }
                _ => return Ok(()),
            }
        }
        self.request_file(id)
    }

    fn file_chunk(&self, peer: &Id32, id: Id32, offset: u64, data: Vec<u8>) -> Result<()> {
        use std::io::Write;
        let progress = {
            let mut downloads = self.downloads.lock().unwrap();
            let Some(d) = downloads.get_mut(&id) else {
                return Ok(());
            };
            let fits = !data.is_empty()
                && data.len() <= WIRE_CHUNK
                && d.done + data.len() as u64 <= d.size;
            if d.peer != Some(*peer) || offset != d.done {
                return Ok(());
            }
            if !fits {
                None
            } else {
                d.part.write_all(&data)?;
                d.done += data.len() as u64;
                d.last = Instant::now();
                Some((d.done, d.size))
            }
        };
        match progress {
            None => self.file_unavailable(&id, peer),
            Some((done, size)) => {
                if done < size {
                    self.emit_file(&id, done, size, "downloading");
                }
                self.request_file(&id)
            }
        }
    }

    /// Reintenta las descargas que `peer` servía o que llevan mucho paradas.
    fn check_downloads(&self, gone: Option<&Id32>) {
        let stuck: Vec<(Id32, Id32)> = self
            .downloads
            .lock()
            .unwrap()
            .iter()
            .filter_map(|(id, d)| {
                let peer = d.peer?;
                let stalled = match gone {
                    Some(g) => peer == *g,
                    None => d.last.elapsed() > DOWNLOAD_STALL,
                };
                stalled.then_some((*id, peer))
            })
            .collect();
        for (id, peer) in stuck {
            if let Err(e) = self.file_unavailable(&id, &peer) {
                warn!("error retomando una descarga: {e}");
            }
        }
    }

    /// Descarga las imágenes recientes que faltan de los registros que
    /// comparto con `peer`, que acaba de conectarse.
    fn fetch_wanted(&self, peer: &Id32) -> Result<()> {
        let wanted: Vec<Id32> = {
            let store = self.store();
            let mut all = Vec::new();
            for log in store.shared_logs(peer)? {
                let all_files = store.host_of(&log)? == Some(self.me);
                all.extend(store.wanted_files(&log, all_files, &self.me, now_ms())?);
            }
            all
        };
        for id in wanted {
            self.start_download(&id, Some(*peer))?;
        }
        Ok(())
    }

    /// Crea un evento propio, lo guarda y lo difunde.
    /// Crea un evento mío, lo guarda y lo reparte.
    fn publish(&self, log: Id32, payload: Payload) -> Result<()> {
        self.publish_id(log, payload).map(|_| ())
    }

    fn publish_id(&self, log: Id32, payload: Payload) -> Result<Id32> {
        // Mi @ va por delante de lo primero que escriba en cada sitio.
        if !matches!(payload, Payload::Handle { .. }) {
            self.bring_handle(log, true);
        }
        let (event, applied) = self
            .store()
            .append(&self.sk, &self.pq, log, payload, now_ms())?;
        self.after_applied(&event, &applied, None)?;
        Ok(event.id)
    }

    /// Si este equipo aloja ese servidor.
    fn hosts(&self, log: &Id32) -> bool {
        self.store().host_of(log).ok().flatten() == Some(self.me)
    }

    /// Le dice al equipo que aloja un servidor qué invitaciones mías valen.
    fn share_invites(&self, log: &Id32) -> Result<()> {
        let (host, invites) = {
            let store = self.store();
            match store.host_of(log)? {
                Some(host) if host != self.me => (host, store.invites_to_share(log, now_ms())?),
                _ => return Ok(()),
            }
        };
        self.send_to(
            &host,
            Msg::Invites {
                server: *log,
                invites,
            },
        );
        Ok(())
    }

    /// Quien aún no tiene @ se queda con el que sale de su nombre y lo dice
    /// donde ya esté.
    fn claim_handle(&self) -> Result<()> {
        let logs = {
            let store = self.store();
            if !store.claim_handle(&self.me)? {
                return Ok(());
            }
            store.open_logs()?
        };
        for log in logs {
            self.bring_handle(log, false);
        }
        Ok(())
    }

    /// Dice mi @ en `log` si lo elegí y allí aún no consta. Si no se
    /// puede, no pasa nada: se volverá a intentar con lo siguiente que
    /// escriba.
    fn bring_handle(&self, log: Id32, sending: bool) {
        let stale = self.store().stale_handle(&log, &self.me, sending);
        if let Ok(Some(handle)) = stale
            && let Err(e) = self.publish(log, Payload::Handle { handle })
        {
            debug!("no se pudo decir el @ en {}: {e}", hex(&log));
        }
    }

    /// Todo lo que ocurre tras incorporar un evento nuevo: avisar a la
    /// interfaz y reenviarlo a quien corresponda.
    fn after_applied(&self, ev: &Event, applied: &Applied, source: Option<Id32>) -> Result<()> {
        let b = &ev.body;
        if applied.unknown {
            self.set_outdated();
        }
        let recipients = {
            let store = self.store();
            if applied.effective {
                // Si iba cifrado, lo que cuenta es el contenido ya en claro.
                let payload = applied.content.as_ref().unwrap_or(&b.payload);
                self.notify(&store, &b.log, &ev.id, payload)?;
            }
            if applied.new_log {
                self.emit(NodeEvent::Changed);
            }
            store.recipients(&b.log, &self.me)?
        };

        // Una clave recién creada llega a cada miembro antes que el primer
        // evento cifrado con ella.
        if let Some(key) = applied.new_epoch {
            for peer in &recipients {
                self.send_to(
                    peer,
                    Msg::Keys {
                        log: b.log,
                        keys: vec![key],
                    },
                );
            }
        }
        if let (Some(epoch), Some(peer)) = (applied.pending_epoch, &source) {
            self.request_keys(peer, b.log, vec![epoch]);
        }
        // Lo reservado que no puedo leer se lo pido a todos los que estén
        // conectados, no solo a quien me lo trajo, que puede no tener la
        // clave: quien la tenga me la da si es para mí.
        if source.is_some() {
            let wanted = self.store().wanted_secrets(&b.log)?;
            if !wanted.is_empty() {
                for peer in recipients.iter().filter(|peer| self.is_online(peer)) {
                    self.request_secrets(peer, b.log, wanted.clone());
                }
            }
        }

        for peer in recipients {
            if Some(peer) != source && peer != b.author {
                self.send_to(&peer, Msg::Push(ev.raw.clone()));
            }
        }

        if let Payload::MemberAdd { member } = &b.payload
            && applied.effective
            && *member != self.me
        {
            // Puede que ya estuviéramos conectados antes de saber que era
            // miembro: le digo qué tengo para ponernos al día mutuamente.
            let clock = self.store().clock(&b.log)?;
            self.send_to(
                member,
                Msg::Summary {
                    full: false,
                    logs: vec![clock],
                },
            );
            self.voice_hello(member)?;
        }
        if let Payload::MemberAdd { member } = &b.payload
            && applied.effective
            && *member == self.me
        {
            // Acabo de entrar: digo cuál es mi @.
            self.bring_handle(b.log, false);
        }
        if let Payload::MemberHandle { member, handle } = &b.payload
            && applied.effective
            && *member == self.me
            && b.author != self.me
        {
            let name = self.store().server_name(&b.log)?.unwrap_or_default();
            self.emit(NodeEvent::HandleAssigned {
                server: hex(&b.log),
                name,
                handle: handle.clone(),
            });
        }
        // Con un máximo o un permiso nuevos puede valer algún archivo que
        // estaba esperando.
        if let Payload::ServerFileLimit { .. } | Payload::ServerFilePolicy { .. } = &b.payload
            && applied.effective
        {
            let waiting = self.store().apply_pending(&b.log, now_ms())?;
            let store = self.store();
            for (id, body) in &waiting {
                self.notify(&store, &b.log, id, &body.payload)?;
            }
        }
        if let Payload::ServerDelete = &b.payload
            && applied.effective
        {
            if self.voice_place().is_some_and(|(s, _)| s == b.log) {
                self.leave_voice()?;
            }
            // Sus adjuntos ya no los usa ningún mensaje.
            self.gc_files()?;
            if b.author != self.me {
                let name = self.store().server_name(&b.log)?.unwrap_or_default();
                self.emit(NodeEvent::ServerDeleted {
                    server: hex(&b.log),
                    name,
                });
            }
        }
        if let Payload::MemberRemove { member } | Payload::MemberBan { member, on: true } =
            &b.payload
            && applied.effective
        {
            if *member == self.me {
                if self.voice_place().is_some_and(|(s, _)| s == b.log) {
                    self.leave_voice()?;
                }
                let name = self.store().server_name(&b.log)?.unwrap_or_default();
                self.emit(NodeEvent::Expelled {
                    server: hex(&b.log),
                    name,
                });
            } else {
                // Ya no está entre los destinatarios: se le dice aparte.
                if Some(*member) != source {
                    self.send_to(member, Msg::Push(ev.raw.clone()));
                }
                self.voice_left(member, &b.log);
            }
        }
        if let Payload::MemberLeave = &b.payload
            && applied.effective
            && b.author != self.me
        {
            self.voice_left(&b.author, &b.log);
        }
        if let Payload::ServerIcon { .. } = &b.payload
            && applied.effective
        {
            self.store().gc_blobs()?;
            if let Some(peer) = &source {
                self.request_blobs(peer)?;
            }
        }
        if applied.new_log || matches!(b.payload, Payload::MemberAdd { .. }) {
            self.kick.notify_one();
        }
        if applied.effective {
            match applied.content.as_ref().unwrap_or(&b.payload).flat() {
                // Al eliminar un mensaje desaparece también su archivo.
                Payload::Delete { .. } => self.gc_files()?,
                Payload::ChannelDelete { channel } => {
                    self.gc_files()?;
                    // Si estaba hablando en ese canal, la llamada se acaba.
                    if self.voice_place() == Some((b.log, *channel)) {
                        self.leave_voice()?;
                    }
                }
                Payload::File { file, .. } if b.author != self.me => {
                    // Lo aloje o no, una imagen solo llega sola si viene
                    // de alguien de quien se aceptan.
                    let wanted = self.hosts(&b.log)
                        || (file.auto_download()
                            && self.store().trusts_images(&b.log, &b.author, &self.me, now_ms())?);
                    if wanted {
                        self.start_download(&file.id, source)?;
                    }
                }
                Payload::Sticker { file, .. } if b.author != self.me => {
                    self.start_download(&file.id, source)?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Quien deja de ser miembro deja también el canal de voz de ese
    /// servidor, si estaba en uno.
    fn voice_left(&self, peer: &Id32, server: &Id32) {
        let here = {
            let voice = self.voice.lock().unwrap();
            voice.peers.get(peer).is_some_and(|p| p.server == *server)
        };
        if here {
            self.voice_gone(peer);
        }
    }

    /// Avisa a la interfaz de un evento que acaba de tener efecto.
    fn notify(&self, store: &Store, log: &Id32, id: &Id32, payload: &Payload) -> Result<()> {
        let chat = hex(log);
        // Lo de una conversación llega como un mensaje más, y además cambia
        // el resumen del mensaje del que cuelga.
        let root = match payload {
            Payload::Thread { root, .. } => Some(root),
            _ => None,
        };
        match payload.flat() {
            Payload::Message { channel, .. }
            | Payload::Reply { channel, .. }
            | Payload::File { channel, .. }
            | Payload::Sticker { channel, .. }
            | Payload::Poll { channel, .. } => {
                if let Some(message) = store.message_view(log, id, &self.me)? {
                    self.emit(NodeEvent::Message {
                        chat: chat.clone(),
                        channel: hex(channel),
                        message,
                    });
                }
                if let Some(root) = root {
                    if let Some(message) = store.message_view(log, root, &self.me)? {
                        self.emit(NodeEvent::MessageUpdated { chat, message });
                    } else if let Some(task) = store.task_info(log, root)? {
                        self.emit(NodeEvent::Tasks {
                            chat,
                            channel: hex(&task.channel),
                        });
                    } else if let Some(article) = store.wiki_info(log, root)? {
                        self.emit(NodeEvent::Wiki {
                            chat,
                            channel: hex(&article.channel),
                        });
                    }
                }
            }
            Payload::TaskAdd { channel, .. } => {
                // A quien le toca se le avisa, salvo que se la ponga a sí mismo.
                if let Some(task) = store.task_info(log, id)?
                    && task.assignee == self.me
                    && task.author != self.me
                {
                    self.emit(NodeEvent::TaskAssigned {
                        chat: chat.clone(),
                        channel: hex(channel),
                        task: hex(id),
                        title: task.title,
                        by: store.peer_name(&task.author)?,
                    });
                }
                self.emit(NodeEvent::Tasks {
                    chat,
                    channel: hex(channel),
                });
            }
            Payload::TaskEdit { target, .. }
            | Payload::TaskAssign { target, .. }
            | Payload::TaskDone { target, .. } => {
                let Some(task) = store.task_info(log, target)? else {
                    return Ok(());
                };
                let channel = hex(&task.channel);
                match payload {
                    Payload::TaskAssign { .. }
                        if task.assignee == self.me && task.author != self.me =>
                    {
                        self.emit(NodeEvent::TaskAssigned {
                            chat: chat.clone(),
                            channel: channel.clone(),
                            task: hex(target),
                            title: task.title,
                            by: store.peer_name(&task.author)?,
                        });
                    }
                    // A quien la creó se le avisa cuando otro la completa.
                    Payload::TaskDone { done: true, .. }
                        if task.author == self.me
                            && task.done
                            && task.marked_by.is_some_and(|who| who != self.me) =>
                    {
                        self.emit(NodeEvent::TaskCompleted {
                            chat: chat.clone(),
                            channel: channel.clone(),
                            task: hex(target),
                            title: task.title,
                            by: store.peer_name(&task.assignee)?,
                        });
                    }
                    _ => {}
                }
                self.emit(NodeEvent::Tasks { chat, channel });
            }
            Payload::CalendarPut { .. } | Payload::CalendarDelete { .. } => {
                self.emit(NodeEvent::Calendar { chat })
            }
            Payload::WikiAdd { channel, .. } => self.emit(NodeEvent::Wiki {
                chat,
                channel: hex(channel),
            }),
            Payload::WikiEdit { target, .. }
            | Payload::WikiVote { target, .. }
            | Payload::WikiSkill { target, .. } => {
                if let Some(article) = store.wiki_info(log, target)? {
                    self.emit(NodeEvent::Wiki {
                        chat,
                        channel: hex(&article.channel),
                    });
                }
            }
            // El artículo ya no está: la interfaz vuelve a pedir la lista.
            Payload::WikiDelete { .. } => self.emit(NodeEvent::WikiGone { chat }),
            Payload::Private { .. } => self.notify_calendar(store, log, id)?,
            // La tarea ya no está: la interfaz vuelve a pedir la lista.
            Payload::TaskDelete { .. } => self.emit(NodeEvent::TasksGone { chat }),
            Payload::Edit { target, .. }
            | Payload::React { target, .. }
            | Payload::Links { target, .. }
            | Payload::PollVote { target, .. }
            | Payload::PollClose { target } => {
                if let Some(message) = store.message_view(log, target, &self.me)? {
                    self.emit(NodeEvent::MessageUpdated { chat, message });
                }
            }
            Payload::Mentions { target, .. } => {
                if let Some(message) = store.message_view(log, target, &self.me)? {
                    if message.mentions_me
                        && let Some(channel) = store.message_channel(log, target)?
                    {
                        self.emit(NodeEvent::Mentioned {
                            chat: chat.clone(),
                            channel: hex(&channel),
                            message: message.clone(),
                        });
                    }
                    self.emit(NodeEvent::MessageUpdated { chat, message });
                }
            }
            Payload::Delete { target } | Payload::MessageRemove { target } => self.emit(NodeEvent::MessageDeleted {
                chat,
                id: hex(target),
            }),
            Payload::ArtifactAdd { channel, .. } => self.emit(NodeEvent::Artifacts {
                chat,
                channel: hex(channel),
            }),
            Payload::BoardPut { channel, items } => {
                let ids: Vec<BoardItemId> = items.iter().map(|(id, _)| *id).collect();
                self.emit(NodeEvent::Board {
                    chat,
                    channel: hex(channel),
                    items: store.board(log, channel, Some(&ids))?,
                });
            }
            Payload::BoardDel { channel, ids } => self.emit(NodeEvent::Board {
                chat,
                channel: hex(channel),
                items: store.board(log, channel, Some(ids))?,
            }),
            _ => self.emit(NodeEvent::Changed),
        }
        Ok(())
    }

    /// Pide a `peer` claves de contenidos reservados que aún no le haya
    /// pedido.
    fn request_secrets(&self, peer: &Id32, log: Id32, ids: Vec<EpochId>) {
        let mut asked = self.asked_keys.lock().unwrap();
        let ids: Vec<EpochId> = ids
            .into_iter()
            .filter(|id| asked.insert((*peer, *id)))
            .collect();
        drop(asked);
        if !ids.is_empty() {
            self.send_to(peer, Msg::SecretRequest { log, ids });
        }
    }

    /// Guarda claves de contenidos reservados y aplica lo que las esperaba.
    fn learn_secrets(&self, log: Id32, keys: Vec<Key>) -> Result<()> {
        for key in keys.into_iter().take(256) {
            let applied = self.store().add_secret(&log, &key, now_ms())?;
            let store = self.store();
            for event in &applied {
                self.notify_calendar(&store, &log, event)?;
            }
        }
        Ok(())
    }

    /// Avisa de que cambió el calendario y, si el evento `event` del
    /// registro creó uno reservado en el que estoy, de que me incluyeron.
    fn notify_calendar(&self, store: &Store, log: &Id32, event: &Id32) -> Result<()> {
        let chat = hex(log);
        if let Some(info) = store.calendar_created_by(log, event)?
            && info.secret.is_some()
            && info.author != self.me
            && info.audience.contains(&self.me)
        {
            self.emit(NodeEvent::CalendarInvited {
                chat: chat.clone(),
                channel: hex(&info.channel),
                title: info.title,
                start: info.start,
                all_day: info.all_day,
                by: store.peer_name(&info.author)?,
            });
        }
        self.emit(NodeEvent::Calendar { chat });
        Ok(())
    }

    /// Pide a `peer` claves de época que aún no le haya pedido.
    fn request_keys(&self, peer: &Id32, log: Id32, epochs: Vec<EpochId>) {
        let mut asked = self.asked_keys.lock().unwrap();
        let epochs: Vec<EpochId> = epochs
            .into_iter()
            .filter(|epoch| asked.insert((*peer, *epoch)))
            .collect();
        drop(asked);
        if !epochs.is_empty() {
            self.send_to(peer, Msg::KeyRequest { log, epochs });
        }
    }

    /// Guarda claves de época recibidas, aplica lo que estaba esperándolas
    /// y las pasa a quien me las había pedido.
    fn learn_keys(&self, log: Id32, keys: Vec<Key>) -> Result<()> {
        let now = now_ms();
        let (applied, new): (Vec<(Id32, EventBody)>, Vec<Key>) = {
            let mut store = self.store();
            let mut new = Vec::new();
            for key in keys.into_iter().take(256) {
                if store.add_epoch(&log, &key, now)? {
                    new.push(key);
                }
            }
            if new.is_empty() {
                return Ok(());
            }
            (store.apply_pending(&log, now)?, new)
        };
        {
            let store = self.store();
            for (id, body) in &applied {
                self.notify(&store, &log, id, &body.payload)?;
            }
        }
        for key in new {
            let waiters = self
                .key_waiting
                .lock()
                .unwrap()
                .remove(&(log, epoch_id(&key)));
            for waiter in waiters.into_iter().flatten() {
                self.send_to(
                    &waiter,
                    Msg::Keys {
                        log,
                        keys: vec![key],
                    },
                );
            }
        }
        Ok(())
    }

    /// Primeras tramas de una conexión, tras el `Hello`.
    fn greet(&self, peer: &Id32, out: &Outbox) -> Result<()> {
        let store = self.store();
        send_profiles(out, store.profiles_for(peer, &self.me)?);
        self.send_addrs(&store, peer, out)?;
        let shared = store.shared_logs(peer)?;
        let logs = shared
            .iter()
            .map(|log| store.clock(log))
            .collect::<Result<Vec<_>>>()?;
        let _ = out.send(Msg::Summary { full: true, logs });
        for (server, token) in store.pending_joins_for(peer)? {
            let _ = out.send(Msg::Join { server, token });
        }
        // A quien aloja un servidor, mis invitaciones: las atiende por mí.
        for log in &shared {
            if store.host_of(log)? == Some(*peer) {
                let _ = out.send(Msg::Invites {
                    server: *log,
                    invites: store.invites_to_share(log, now_ms())?,
                });
            }
        }
        let missing = store.missing_blobs()?;
        if !missing.is_empty() {
            let _ = out.send(Msg::BlobRequest(missing.into_iter().take(64).collect()));
        }
        // Claves que me faltan para leer lo que ya tengo guardado.
        for log in shared {
            let epochs = store.pending_epochs(&log)?;
            if !epochs.is_empty() {
                let _ = out.send(Msg::KeyRequest { log, epochs });
            }
            // Y las de lo reservado: quien las tenga me da las que sean
            // para mí.
            let ids = store.wanted_secrets(&log)?;
            if !ids.is_empty() {
                let _ = out.send(Msg::SecretRequest { log, ids });
            }
        }
        Ok(())
    }

    fn send_addrs(&self, store: &Store, peer: &Id32, out: &Outbox) -> Result<()> {
        let addrs: Vec<EndpointAddr> = store
            .addrs_for(peer, &self.me)?
            .iter()
            .filter_map(|bytes| postcard::from_bytes(bytes).ok())
            .collect();
        if !addrs.is_empty() {
            let _ = out.send(Msg::Addrs(addrs));
        }
        Ok(())
    }

    fn handle(&self, peer: &Id32, msg: Msg, out: &Outbox) -> Result<()> {
        match msg {
            Msg::Hello { addr } => {
                if addr.id.as_bytes() == peer {
                    self.store().set_addr(peer, &encode_addr(&addr), true)?;
                }
            }
            Msg::Version(theirs) => {
                self.versions.lock().unwrap().insert(*peer, theirs);
                if theirs > PROTO_VERSION {
                    self.set_outdated();
                }
                // Las versiones anteriores no sabrían qué hacer con esto.
                if theirs >= ACTIVITY_VERSION {
                    if let Some(playing) = self.shared.lock().unwrap().as_ref() {
                        let _ = out.send(activity_msg(Some(playing)));
                    }
                }
            }
            Msg::Activity { game, since } => {
                let playing = game.as_deref().and_then(games::clean_name).map(|name| Playing {
                    name,
                    since: since.min(now_ms()),
                });
                let mut activity = self.activity.lock().unwrap();
                let changed = activity.get(peer) != playing.as_ref();
                match playing {
                    Some(playing) => activity.insert(*peer, playing),
                    None => activity.remove(peer),
                };
                drop(activity);
                if changed {
                    self.emit(NodeEvent::Changed);
                }
            }
            Msg::Unknown => self.set_outdated(),
            Msg::Profiles(profiles) => {
                let mut changed = false;
                let mut new_key = false;
                for p in profiles {
                    if p.id == self.me || !p.is_valid() {
                        continue;
                    }
                    let (saved, key) = self.store().upsert_profile(&p)?;
                    new_key |= key;
                    if saved {
                        changed = true;
                        self.emit(NodeEvent::Profile {
                            peer: hex(&p.id),
                            name: p.name,
                        });
                    }
                }
                if changed {
                    // Quien cambió o quitó su foto: la anterior se borra.
                    self.store().gc_blobs()?;
                    self.request_blobs(peer)?;
                }
                if new_key {
                    // Ya puedo comprobar firmas que antes no: pido lo que
                    // tuve que dejar pasar.
                    let store = self.store();
                    let logs = store
                        .shared_logs(peer)?
                        .iter()
                        .map(|log| store.clock(log))
                        .collect::<Result<Vec<_>>>()?;
                    let _ = out.send(Msg::Summary { full: false, logs });
                }
            }
            Msg::ProfileRequest(ids) => {
                let profiles = self.store().profiles_for(peer, &self.me)?;
                send_profiles(
                    out,
                    profiles
                        .into_iter()
                        .filter(|p| ids.contains(&p.id))
                        .collect(),
                );
            }
            Msg::KeyRequest { log, epochs } => {
                // Solo para miembros del registro.
                let store = self.store();
                if store.shared_logs(peer)?.contains(&log) {
                    let epochs: Vec<EpochId> = epochs.into_iter().take(256).collect();
                    let keys = store.epoch_keys(&log, &epochs)?;
                    let mut waiting = self.key_waiting.lock().unwrap();
                    for epoch in &epochs {
                        if !keys.iter().any(|k| epoch_id(k) == *epoch) && waiting.len() < 4096 {
                            waiting.entry((log, *epoch)).or_default().insert(*peer);
                        }
                    }
                    drop(waiting);
                    if !keys.is_empty() {
                        let _ = out.send(Msg::Keys { log, keys });
                    }
                }
            }
            Msg::Keys { log, keys } => {
                if self.store().shared_logs(peer)?.contains(&log) {
                    self.learn_keys(log, keys)?;
                }
            }
            Msg::SecretRequest { log, ids } => {
                // Solo a miembros del registro, y a cada uno solo las de lo
                // que va dirigido a él.
                let store = self.store();
                if store.shared_logs(peer)?.contains(&log) {
                    let ids: Vec<EpochId> = ids.into_iter().take(256).collect();
                    let keys = store.secrets_for(&log, &ids, peer)?;
                    if !keys.is_empty() {
                        let _ = out.send(Msg::Secrets { log, keys });
                    }
                }
            }
            Msg::Secrets { log, keys } => {
                if self.store().shared_logs(peer)?.contains(&log) {
                    self.learn_secrets(log, keys)?;
                }
            }
            Msg::VoiceState {
                server,
                channel,
                muted,
                deafened,
            } => self.voice_state(peer, server, channel, muted, deafened)?,
            Msg::BoardLive { log, channel, data } => {
                // Solo de quien comparte ese chat conmigo.
                if data.len() <= MAX_BOARD_LIVE_BYTES
                    && self.store().recipients(&log, &self.me)?.contains(peer)
                {
                    self.emit(NodeEvent::BoardLive {
                        chat: hex(&log),
                        channel: hex(&channel),
                        peer: hex(peer),
                        data,
                    });
                }
            }
            Msg::FileRequest { id, offset } => {
                // Solo para miembros de un registro donde se envió.
                let allowed = self.store().file_for(&id, Some(peer))?.is_some();
                let chunk = if allowed {
                    self.files.read_cipher(&id, offset)?
                } else {
                    None
                };
                let _ = out.send(match chunk {
                    Some(data) => Msg::FileChunk { id, offset, data },
                    None => Msg::FileMissing(id),
                });
            }
            Msg::FileChunk { id, offset, data } => self.file_chunk(peer, id, offset, data)?,
            Msg::FileMissing(id) => self.file_unavailable(&id, peer)?,
            Msg::BlobRequest(hashes) => {
                let store = self.store();
                for hash in hashes.iter().take(64) {
                    match store.blob(hash)? {
                        Some(data) => {
                            let _ = out.send(Msg::Blob(data));
                        }
                        None => {
                            let mut waiting = self.waiting.lock().unwrap();
                            if waiting.len() < 1024 {
                                waiting.entry(*hash).or_default().insert(*peer);
                            }
                        }
                    }
                }
            }
            Msg::Blob(data) => {
                // Solo se guarda si es una imagen válida que estoy esperando.
                let hash = blob_hash(&data);
                if image_mime(&data).is_some() {
                    let mut store = self.store();
                    if store.missing_blobs()?.contains(&hash) {
                        store.put_blob(&hash, &data)?;
                        drop(store);
                        self.emit(NodeEvent::Changed);
                        let waiters = self.waiting.lock().unwrap().remove(&hash);
                        for waiter in waiters.into_iter().flatten() {
                            self.send_to(&waiter, Msg::Blob(data.clone()));
                        }
                    }
                }
            }
            Msg::Addrs(addrs) => {
                let mut store = self.store();
                for addr in addrs {
                    let id = *addr.id.as_bytes();
                    if id != self.me {
                        store.set_addr(&id, &encode_addr(&addr), false)?;
                    }
                }
                drop(store);
                self.kick.notify_one();
            }
            Msg::Summary { full, logs } => {
                let mut events = Vec::new();
                let mut ask_back = Vec::new();
                {
                    let store = self.store();
                    let mut pending: HashSet<Id32> = store.shared_logs(peer)?.into_iter().collect();
                    for theirs in logs {
                        if !pending.remove(&theirs.log) {
                            // Lo expulsaron estando desconectado: que se entere.
                            events.extend(store.kick_events(&theirs.log, peer, &theirs.clock)?);
                            continue;
                        }
                        events.extend(store.events_after(&theirs.log, &theirs.clock)?);
                        if !full && store.is_behind(&theirs.log, &theirs.clock)? {
                            ask_back.push(store.clock(&theirs.log)?);
                        }
                    }
                    if full {
                        // Registros compartidos de los que el otro no sabe nada.
                        for log in pending {
                            events.extend(store.events_after(&log, &[])?);
                        }
                    }
                }
                send_events(out, events);
                if !ask_back.is_empty() {
                    let _ = out.send(Msg::Summary {
                        full: false,
                        logs: ask_back,
                    });
                }
            }
            Msg::Events(events) => {
                for raw in events {
                    self.ingest_remote(peer, raw, false, out)?;
                }
            }
            Msg::Push(raw) => self.ingest_remote(peer, raw, true, out)?,
            Msg::Join { server, token } => self.handle_join(peer, server, token, out)?,
            Msg::Invites { server, invites } => {
                let mut store = self.store();
                if store.host_of(&server)? == Some(self.me) && store.is_member(&server, peer)? {
                    let invites: Vec<_> = invites.into_iter().take(100).collect();
                    store.set_member_invites(&server, peer, &invites, now_ms())?;
                }
            }
            Msg::JoinDenied { server } => {
                let mut store = self.store();
                let mine = store
                    .pending_joins_for(peer)?
                    .iter()
                    .any(|(log, _)| *log == server);
                if mine {
                    store.remove_pending_join(&server)?;
                    store.hide_if_outside(&server, &self.me)?;
                    drop(store);
                    self.emit(NodeEvent::JoinDenied {
                        server: hex(&server),
                    });
                }
            }
        }
        Ok(())
    }

    fn ingest_remote(&self, peer: &Id32, raw: SignedEvent, live: bool, out: &Outbox) -> Result<()> {
        let Some(event) = Event::verify(raw) else {
            debug!("evento con firma no válida de {}", hex(peer));
            return Ok(());
        };
        // La firma post-cuántica se comprueba con la clave que el autor
        // publicó en su perfil. Si aún no la conozco, pido el perfil y el
        // evento volverá a llegar al sincronizar.
        match self.store().pq_key(&event.body.author)? {
            Some(key) => {
                if !event.pq_ok(&key) {
                    debug!("evento con firma post-cuántica no válida de {}", hex(peer));
                    return Ok(());
                }
            }
            None => {
                let author = event.body.author;
                if self.asked_profiles.lock().unwrap().insert((*peer, author)) {
                    let _ = out.send(Msg::ProfileRequest(vec![author]));
                }
                return Ok(());
            }
        }
        let result = self.store().ingest(&event, &self.me, now_ms())?;
        match result {
            Ingest::Applied(applied) => self.after_applied(&event, &applied, Some(*peer))?,
            // Solo se pide ponerse al día ante un evento en vivo; así una
            // respuesta de sincronización nunca provoca otra en bucle.
            Ingest::NotReady if live => {
                let clock = self.store().clock(&event.body.log)?;
                let _ = out.send(Msg::Summary {
                    full: false,
                    logs: vec![clock],
                });
            }
            _ => {}
        }
        Ok(())
    }

    fn handle_join(&self, peer: &Id32, server: Id32, token: [u8; 16], out: &Outbox) -> Result<()> {
        let (allowed, is_member) = {
            let store = self.store();
            (
                store.invite_ok(&server, &token, now_ms())?
                    && store.is_member(&server, &self.me)?
                    && !store.is_banned(&server, peer)?
                    // A quien la hizo le pudieron quitar el permiso después.
                    && (!store.invites_closed(&server)?
                        || store.can_manage(&server, &store.invite_by(&token)?.unwrap_or(self.me))?)
                    && store
                        .invite_by(&token)?
                        .is_none_or(|by| store.is_member(&server, &by).unwrap_or(false)),
                store.is_member(&server, peer)?,
            )
        };
        if !allowed && !is_member {
            let _ = out.send(Msg::JoinDenied { server });
            return Ok(());
        }
        if !is_member {
            self.store().invite_used(&token)?;
            self.publish(server, Payload::MemberAdd { member: *peer })?;
        }
        let store = self.store();
        send_profiles(out, store.profiles_for(peer, &self.me)?);
        self.send_addrs(&store, peer, out)?;
        send_events(out, store.events_after(&server, &[])?);
        Ok(())
    }

    fn register(&self, peer: Id32, link: Arc<Link>) {
        let mut conns = self.conns.lock().unwrap();
        let list = conns.entry(peer).or_default();
        let first = list.is_empty();
        // La más reciente va delante, que es por donde se envía: si la otra
        // parte se reinició (o se recargó su pestaña), la vieja ya no lleva
        // a nadie aunque aún no haya caducado.
        list.insert(0, link);
        drop(conns);
        if first {
            self.emit(NodeEvent::PeerStatus {
                peer: hex(&peer),
                online: true,
            });
        }
    }

    fn unregister(&self, peer: &Id32, id: u64) {
        let mut conns = self.conns.lock().unwrap();
        let Some(list) = conns.get_mut(peer) else {
            return;
        };
        list.retain(|l| l.id != id);
        let last = list.is_empty();
        if last {
            conns.remove(peer);
            self.versions.lock().unwrap().remove(peer);
            self.activity.lock().unwrap().remove(peer);
            self.asked.lock().unwrap().retain(|(p, _)| p != peer);
            self.asked_keys.lock().unwrap().retain(|(p, _)| p != peer);
            self.asked_profiles
                .lock()
                .unwrap()
                .retain(|(p, _)| p != peer);
        }
        drop(conns);
        if last {
            self.emit(NodeEvent::PeerStatus {
                peer: hex(peer),
                online: false,
            });
            self.check_downloads(Some(peer));
            self.voice_gone(peer);
        }
    }
}

/// Envía perfiles en lotes: con sus claves y firmas post-cuánticas ocupan
/// varios kilobytes cada uno.
fn send_profiles(out: &Outbox, profiles: Vec<SignedProfile>) {
    for batch in profiles.chunks(32) {
        let _ = out.send(Msg::Profiles(batch.to_vec()));
    }
}

/// Envía eventos troceados en lotes de tamaño razonable.
fn send_events(out: &Outbox, events: Vec<SignedEvent>) {
    let mut batch = Vec::new();
    let mut size = 0;
    for ev in events {
        size += ev.body.len() + ev.sig.len() + ev.pq_sig.len();
        batch.push(ev);
        if size >= BATCH_BYTES {
            let _ = out.send(Msg::Events(std::mem::take(&mut batch)));
            size = 0;
        }
    }
    if !batch.is_empty() {
        let _ = out.send(Msg::Events(batch));
    }
}

async fn accept_loop(inner: Arc<Inner>) {
    while let Some(incoming) = inner.endpoint.accept().await {
        let inner = inner.clone();
        rt::spawn(async move {
            match incoming.await {
                Ok(conn) => run_conn(inner, conn, false).await,
                Err(e) => debug!("conexión entrante fallida: {e}"),
            }
        });
    }
}

/// Mantiene conexión con todos los usuarios conocidos, reintentando cada
/// cierto tiempo con los que no están.
fn activity_view(playing: &Playing) -> ActivityView {
    ActivityView {
        name: playing.name.clone(),
        since: playing.since,
    }
}

fn activity_msg(playing: Option<&Playing>) -> Msg {
    Msg::Activity {
        game: playing.map(|p| p.name.clone()),
        since: playing.map_or(0, |p| p.since),
    }
}

fn manual_games(store: &Store) -> Result<Vec<ManualGame>> {
    let saved = store.setting(MANUAL_GAMES)?;
    Ok(saved
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default())
}

fn save_manual_games(store: &Store, list: &[ManualGame]) -> Result<()> {
    let json = serde_json::to_string(list).map_err(|e| Error::Net(e.to_string()))?;
    store.set_setting(MANUAL_GAMES, Some(&json))
}

/// Mira cada poco qué programas hay abiertos por si alguno es un juego.
async fn games_loop(inner: Arc<Inner>) {
    let mut watcher = games::Watcher::default();
    let mut installed = Vec::new();
    let mut round = 0;
    while !inner.endpoint.is_closed() {
        let state = {
            let store = inner.store();
            store
                .flag(NO_GAME_ACTIVITY)
                .and_then(|off| Ok((off, manual_games(&store)?)))
        };
        if let Ok((false, manual)) = state {
            let reload = round % GAMES_RELOAD == 0;
            round += 1;
            // Leer el disco y la lista de programas no debe parar la red.
            let (w, i, found) = rt::blocking(move || {
                if reload {
                    installed = games::installed();
                }
                let found = games::detect(&installed, &manual, &watcher.procs());
                (watcher, installed, found)
            })
            .await;
            (watcher, installed) = (w, i);
            inner.games_known.store(installed.len() as u64, Ordering::Relaxed);
            let found = found.map(|p| Playing {
                since: p.since.min(now_ms()),
                ..p
            });
            if let Err(e) = inner.found_game(found) {
                warn!("no se pudo apuntar el juego en marcha: {e}");
            }
        }
        tokio::select! {
            _ = inner.games_kick.notified() => {}
            _ = rt::sleep(GAMES_EVERY) => {}
        }
    }
}

async fn connect_loop(inner: Arc<Inner>) {
    while !inner.endpoint.is_closed() {
        let peers = inner.store().known_peers(&inner.me).unwrap_or_default();
        for peer in peers {
            if inner.is_online(&peer) || !inner.dialing.lock().unwrap().insert(peer) {
                continue;
            }
            let inner = inner.clone();
            rt::spawn(async move {
                dial(&inner, peer).await;
                inner.dialing.lock().unwrap().remove(&peer);
            });
        }
        inner.check_downloads(None);
        tokio::select! {
            _ = inner.kick.notified() => {}
            _ = rt::sleep(RECONNECT_EVERY) => {}
        }
    }
}

async fn dial(inner: &Arc<Inner>, peer: Id32) {
    let stored = inner.store().addr(&peer).ok().flatten();
    let addr = match stored.and_then(|b| postcard::from_bytes::<EndpointAddr>(&b).ok()) {
        Some(addr) => addr,
        None => match PublicKey::from_bytes(&peer) {
            Ok(id) => EndpointAddr::new(id),
            Err(_) => return,
        },
    };
    match rt::timeout(DIAL_TIMEOUT, inner.endpoint.connect(addr, ALPN)).await {
        Ok(Ok(conn)) => run_conn(inner.clone(), conn, true).await,
        Ok(Err(e)) => debug!("no se pudo conectar con {}: {e}", hex(&peer)),
        Err(_) => debug!("tiempo agotado conectando con {}", hex(&peer)),
    }
}

/// Atiende una conexión hasta que se cierra.
async fn run_conn(inner: Arc<Inner>, conn: Connection, dialer: bool) {
    let peer = *conn.remote_id().as_bytes();
    if peer == inner.me {
        return;
    }
    let (out, mut outbox) = mpsc::unbounded_channel::<Msg>();
    let _ = out.send(Msg::Hello {
        addr: inner.endpoint.addr(),
    });
    let _ = out.send(Msg::Version(PROTO_VERSION));

    // Quien llama abre el stream; el otro lo acepta al recibir el `Hello`.
    let streams = if dialer {
        conn.open_bi().await
    } else {
        conn.accept_bi().await
    };
    let (mut send, mut recv) = match streams {
        Ok(s) => s,
        Err(e) => {
            debug!("no se pudo abrir el stream con {}: {e}", hex(&peer));
            return;
        }
    };

    let keys = rt::timeout(
        HANDSHAKE_TIMEOUT,
        handshake(&mut send, &mut recv, dialer, &inner.me, &peer),
    )
    .await;
    let crate::proto::Channel {
        mut seal,
        mut open,
        voice_tx,
        voice_rx,
    } = match keys {
        Ok(Ok(keys)) => keys,
        Ok(Err(e)) => {
            debug!("acuerdo de claves fallido con {}: {e}", hex(&peer));
            return;
        }
        Err(_) => {
            debug!("tiempo agotado acordando claves con {}", hex(&peer));
            return;
        }
    };

    let writer = rt::spawn(async move {
        while let Some(msg) = outbox.recv().await {
            if write_msg(&mut send, &mut seal, &msg).await.is_err() {
                break;
            }
        }
        let _ = send.finish();
    });

    let id = inner.next_conn.fetch_add(1, Ordering::Relaxed);
    if let Err(e) = inner.greet(&peer, &out) {
        warn!("error preparando la conexión con {}: {e}", hex(&peer));
    }
    inner.register(
        peer,
        Arc::new(Link {
            id,
            out: out.clone(),
            conn: conn.clone(),
            voice_tx,
            sent: AtomicU64::new(0),
            video_pending: AtomicUsize::new(0),
            video_skip: [AtomicBool::new(true), AtomicBool::new(true)],
        }),
    );
    if let Err(e) = inner
        .fetch_wanted(&peer)
        .and_then(|_| inner.voice_hello(&peer))
    {
        warn!("error preparando la conexión con {}: {e}", hex(&peer));
    }

    // La voz llega en paquetes sueltos, fuera del stream de mensajes.
    let voice_reader = {
        let (inner, conn) = (inner.clone(), conn.clone());
        rt::spawn(async move {
            while let Ok(packet) = conn.read_datagram().await {
                if let Some(plain) = crypto::open_datagram(&voice_rx, &packet) {
                    inner.voice_packet(&peer, &plain);
                }
            }
        })
    };

    // Cada imagen de vídeo llega por un flujo propio.
    let video_reader = {
        let (inner, conn) = (inner.clone(), conn.clone());
        rt::spawn(async move {
            while let Ok(mut stream) = conn.accept_uni().await {
                let inner = inner.clone();
                rt::spawn(async move {
                    if let Ok(packet) = stream.read_to_end(MAX_FRAME_BYTES + 64).await
                        && let Some(plain) = crypto::open_datagram(&voice_rx, &packet)
                    {
                        inner.video_packet(&peer, &plain);
                    }
                });
            }
        })
    };

    loop {
        match read_msg(&mut recv, &mut open).await {
            Ok(Some(msg)) => {
                if let Err(e) = inner.handle(&peer, msg, &out) {
                    warn!("error atendiendo a {}: {e}", hex(&peer));
                }
            }
            Ok(None) => break,
            Err(e) => {
                debug!("conexión con {} interrumpida: {e}", hex(&peer));
                break;
            }
        }
    }

    inner.unregister(&peer, id);
    voice_reader.abort();
    video_reader.abort();
    writer.abort();
    conn.close(0u32.into(), b"bye");
}

/// Comprueba que una imagen es admisible y devuelve su huella.
fn check_image(data: &[u8]) -> Result<Id32> {
    if image_mime(data).is_none() {
        return Err(Error::Invalid(
            "la imagen debe ser JPEG, PNG o WebP y pesar menos de 128 KB",
        ));
    }
    Ok(blob_hash(data))
}

fn encode_addr(addr: &EndpointAddr) -> Vec<u8> {
    postcard::to_stdvec(addr).expect("serializar dirección")
}

impl Call {
    /// Mi estado tal como lo ven los demás.
    fn state(&self) -> PeerVoice {
        PeerVoice {
            server: self.server,
            channel: self.channel,
            // Quien no oye tampoco habla.
            muted: self.muted || self.deafened,
            deafened: self.deafened,
        }
    }
}

/// Audio del equipo si esta compilación lo incluye; si no, silencio.
fn default_audio() -> Arc<dyn AudioHost> {
    #[cfg(feature = "audio")]
    {
        Arc::new(crate::audio::SystemAudio)
    }
    #[cfg(not(feature = "audio"))]
    {
        Arc::new(crate::voice::SilentHost)
    }
}

fn parse_upload(s: &str) -> Result<u64> {
    s.parse().map_err(|_| Error::Invalid("envío no válido"))
}

fn board_id(s: &str) -> Result<BoardItemId> {
    unhex::<16>(s).ok_or(Error::Invalid("elemento no válido"))
}

/// Un @ tal como se escribe, sin la arroba ni mayúsculas.
fn clean_handle(text: &str) -> String {
    text.trim().trim_start_matches('@').to_lowercase()
}

/// Mete un mensaje en la conversación que cuelga de `root`, si hay una.
fn threaded(root: Option<Id32>, payload: Payload) -> Payload {
    match root {
        Some(root) => Payload::Thread {
            root,
            inner: Box::new(payload),
        },
        None => payload,
    }
}

fn parse_id(s: &str) -> Result<Id32> {
    unhex::<32>(s).ok_or(Error::Invalid("identificador no válido"))
}

fn net(e: impl std::fmt::Display) -> Error {
    Error::Net(e.to_string())
}
