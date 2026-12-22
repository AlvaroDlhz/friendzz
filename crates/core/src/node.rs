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
    endpoint::{Connection, RecvStream, presets},
};
use tokio::sync::{Notify, broadcast, mpsc};
use tracing::{debug, warn};

use crate::{
    account::{Act, CLAIMS_BATCH, Claim, Root, ServerAct, SignedClaim, Signer},
    codes::{Card, FriendCode, MAX_VIA, ServerInvite, Who},
    crypto::{self, Key, PqSigner, Stream},
    error::{Error, Result},
    event::{
        ARTIFACT_BOARD, ARTIFACT_CALENDAR, ARTIFACT_CONVERTER, ARTIFACT_TASKS, ARTIFACT_WIKI, By, MAX_WIKI_BODY_CHARS, split_skill, valid_wiki, seal_private, valid_calendar, valid_task, AuthorId, BoardItemId, ChannelId, DeviceId, DeviceProfile, DM_CHANNEL, ProfileBody, EpochId, Event, EventBody, Id32,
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
    phrase::{Lang, Phrase},
    proto::{
        ACTIVITY_VERSION, ALPN, BATCH_BYTES, CLAIMS_VERSION, KEYS_VERSION, LogClock, Msg, PROTO_VERSION, SCREEN_VERSION, VIDEO_VERSION,
        handshake, read_msg,
        write_msg,
    },
    store::{AUTO_IMAGES, AUTO_IMAGES_MODES, Applied, BatchDone, Changes, DraftPlace, Ingest, Learned, OwnProfile, Store, is_order},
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
/// Tiempo sin que un equipo me dé eventos tras el que se da por acabado lo que
/// me estaba mandando. Por el repetidor, entre dos tandas pasan unos dos segundos.
const QUIET: Duration = Duration::from_secs(4);
/// Lo que se espera antes de mandar un servidor entero a quien no lo menciona.
/// Si es que me han echado y aún no lo sé, la expulsión llega antes.
const OWED_WAIT: Duration = Duration::from_secs(3);
/// Personas de las que se apunta que se dejó pasar algo. Nadie puede llenar la
/// memoria inventándose autores.
const MAX_SKIPPED: usize = 4096;
/// Veces que se repite a un equipo, en una conexión, qué equipos tiene alguien.
const TELL_TIMES: u8 = 3;
/// Cuánto tiempo después de una baja se pasa a los demás el perfil nuevo de
/// esa persona. Siempre sería demasiado en un servidor grande.
const GONE_NEWS_MS: u64 = 10 * 60 * 1000;
/// Perfiles en cada mensaje: con sus firmas ocupan varios kilobytes cada uno.
const PROFILE_BATCH: usize = 32;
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

/// El otro extremo de una conexión: qué equipo es y de quién. Los permisos
/// se miran siempre con `person`; lo que es de la conexión, con `device`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Peer {
    device: DeviceId,
    person: Id32,
}

impl Peer {
    /// Si no es el primer equipo de su persona, sino uno con certificado.
    fn certified(&self) -> bool {
        self.device != DeviceId::first_of(&self.person)
    }
}

/// Una conexión abierta con otro equipo.
struct Link {
    id: u64,
    /// De quién es ese equipo. Se guarda aquí para no tener que tomar el
    /// almacén al mirar quién está conectado.
    person: Id32,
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
    /// Con cuál de sus equipos está en la llamada.
    device: DeviceId,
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
    /// Las palabras que se están enseñando, aún sin confirmar.
    phrase: Mutex<Option<Phrase>>,
    sk: SecretKey,
    /// Clave de firma post-cuántica, que acompaña a la de `sk`.
    pq: PqSigner,
    key_store: Option<KeyStore>,
    /// Si este arranque se hizo sin conexiones directas.
    relay_only: bool,
    /// Alguien con quien hablo usa una versión más nueva que esta.
    outdated: AtomicBool,
    /// Quién soy.
    me: Id32,
    /// Este equipo: con qué clave firma y cómo se le encuentra en la red.
    device: DeviceId,
    network: Network,
    store: Mutex<Store>,
    /// Conexiones abiertas con cada equipo.
    conns: Mutex<HashMap<DeviceId, Vec<Arc<Link>>>>,
    /// Equipos a los que estoy llamando o con los que mantengo una conexión
    /// iniciada por mí.
    dialing: Mutex<HashSet<DeviceId>>,
    events: broadcast::Sender<NodeEvent>,
    next_conn: AtomicU64,
    /// Despierta al bucle de reconexión.
    kick: Notify,
    /// Imágenes ya pedidas a cada equipo en su conexión actual.
    asked: Mutex<HashSet<(DeviceId, Id32)>>,
    /// Quién me pidió cada imagen que yo aún no tenía, para enviársela
    /// cuando me llegue.
    waiting: Mutex<HashMap<Id32, HashSet<DeviceId>>>,
    /// Claves de época y perfiles ya pedidos a cada equipo en su conexión
    /// actual.
    asked_keys: Mutex<HashSet<(DeviceId, EpochId)>>,
    asked_profiles: Mutex<HashSet<(DeviceId, Id32)>>,
    /// Cuándo me dio eventos por última vez cada equipo conectado, o se los pedí.
    given: Mutex<HashMap<DeviceId, Instant>>,
    /// Hasta dónde sé que me falta de cada autor en un servidor, por algo que
    /// un equipo me dio en vivo mientras aún me mandaba lo anterior. Se le
    /// pide cuando acabe, si no ha llegado ya: ver `late_due`. Con el máximo,
    /// se le dice en todo caso por dónde voy.
    late: Mutex<HashMap<(DeviceId, Id32), HashMap<AuthorId, u64>>>,
    late_kick: Notify,
    /// Servidores de los que un equipo no me dijo nada estando yo dentro, y
    /// desde cuándo: ver `owed_due`.
    owed: Mutex<HashMap<(DeviceId, Id32), (Id32, Instant)>>,
    /// De quién dejé pasar algún evento por no tener su clave, o tener otra.
    unread_keys: Mutex<HashSet<Id32>>,
    /// Hasta dónde dijo tener un servidor cada equipo conectado, por si luego
    /// pide entrar: ver `ask_join`.
    offered: Mutex<HashMap<(DeviceId, Id32), Offered>>,
    /// Servidores en los que, en la tanda que estoy atendiendo, se ha hecho
    /// sitio en la espera: al acabarla, si se rechazó algo por no caber, se
    /// vuelve a pedir a quien me la dio.
    room: Mutex<HashSet<Id32>>,
    /// Quién ha dado de baja un equipo hace poco, y cuándo lo supe.
    recent_gone: Mutex<HashMap<Id32, u64>>,
    /// Quién me pidió una clave de época que yo aún no tenía.
    key_waiting: Mutex<HashMap<(Id32, EpochId), HashSet<DeviceId>>>,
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
    /// Versión del protocolo que habla cada equipo conectado.
    versions: Mutex<HashMap<DeviceId, u32>>,
    /// Servidores con los que este equipo aún no se ha puesto al día: lo
    /// último que me dijo tener cada equipo conectado. Ver `check_caught_up`.
    catching: Mutex<HashMap<Id32, HashMap<DeviceId, Vec<(AuthorId, u64)>>>>,
    /// De quién le he contado ya las declaraciones a cada equipo, al pedirlas.
    told: Mutex<HashMap<(DeviceId, Id32), u8>>,
    /// Eventos de equipos dados de baja, aún sin comprobar: quién me los da,
    /// de qué registro y equipo son, y desde qué número van.
    held: Mutex<HashMap<(DeviceId, Id32, AuthorId), (u64, Vec<Id32>)>>,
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
    /// A qué se juega en cada equipo conectado, y de quién es.
    activity: Mutex<HashMap<DeviceId, (Id32, Playing)>>,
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
    peer: Option<DeviceId>,
    /// Qué equipos ya dijeron que no lo tienen.
    tried: HashSet<DeviceId>,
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
        let device = DeviceId(*sk.public().as_bytes());
        let me = store.own_person(&device)?;
        // El perfil lo firma la clave que da nombre a la persona.
        if me == device.0 {
            store.resign_own(&device, &pq)?;
        }
        // Se cerró entre confirmar las palabras y borrarlas.
        if store.root_pin(&me)?.is_some() {
            if let Some((_, lang)) = store.pending_phrase()? {
                store.forget_phrase(&lang)?;
            }
        }
        // Tras actualizar, lo que la versión anterior no entendía se aplica.
        store.retry_unknown(&me, now_ms())?;
        // Las expulsiones de antes de las listas, en mis servidores, se
        // vuelven a firmar con lo que conozco: desde ahí retiran lo suyo.
        if let Err(e) = store.resign_stale(&sk, &pq, now_ms()) {
            warn!("no se pudieron volver a firmar las expulsiones antiguas: {e}");
        }
        // Con las palabras apuntadas, mi `OwnerRoot` en los servidores que creé.
        let device = DeviceId(*sk.public().as_bytes());
        for log in store.owner_roots_due(&device)? {
            if let Some(claim) = store.root_claim(&me)? {
                store.append(&sk, &pq, log, Payload::OwnerRoot { claim }, now_ms())?;
            }
        }
        // Lo escondido sin palabras hace más de 30 días se borra de verdad.
        store.purge_hidden(now_ms())?;
        // El chat de notas privadas existe siempre.
        store.ensure_dm(&me, &me, now_ms())?;
        let outdated = store.has_unknown()?;
        let hidden = store.hidden_marks()?;
        // El reloj puede haber cambiado desde la última vez.
        store.show_due_profiles(now_ms())?;
        store.gc_blobs(&me)?;
        let files = FileStore::open(config.data_dir.join("files"))?;
        files.gc(&store.file_ids()?)?;
        store.set_files(files.clone());
        // Un perfil anterior a las firmas post-cuánticas se vuelve a firmar.
        let stale_profile = me == device.0
            && valid_name(&store.own_profile(&me)?.name) && store.pq_key(&me)?.is_none();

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
            device,
            endpoint,
            phrase: Mutex::new(None),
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
            given: Mutex::new(HashMap::new()),
            late: Mutex::new(HashMap::new()),
            owed: Mutex::new(HashMap::new()),
            late_kick: Notify::new(),
            unread_keys: Mutex::new(HashSet::new()),
            offered: Mutex::new(HashMap::new()),
            room: Mutex::new(HashSet::new()),
            recent_gone: Mutex::new(HashMap::new()),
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
            catching: Mutex::new(HashMap::new()),
            held: Mutex::new(HashMap::new()),
            told: Mutex::new(HashMap::new()),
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
        inner.settle_profile()?;
        // Quien viene de una versión sin @ se queda con el de su nombre.
        inner.claim_handle()?;

        rt::spawn(accept_loop(inner.clone()));
        rt::spawn(connect_loop(inner.clone()));
        rt::spawn(redo_loop(inner.clone()));
        rt::spawn(late_loop(inner.clone()));
        if config.games {
            rt::spawn(games_loop(inner.clone()));
        }
        Ok(Node { inner })
    }

    /// Cierra las conexiones avisando a los demás nodos.
    pub async fn shutdown(&self) {
        self.inner.endpoint.close().await;
        self.inner.kick.notify_one();
        self.inner.late_kick.notify_one();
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
                let hosted = store.host_of(&log)? == Some(self.inner.device);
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
            // Una vez cada persona, aunque juegue en dos equipos.
            let people: HashSet<Id32> = activity.values().map(|(who, _)| *who).collect();
            people
                .into_iter()
                .filter_map(|who| Some((who, playing_of(&activity, &who)?.clone())))
                .collect()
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

    // ── Las 12 palabras de la cuenta ────────────────────────────────────
    //
    // Nada de esto está aún en `api`: la pantalla no las enseña hasta que
    // sirvan para añadir un dispositivo.

    /// En qué punto están: `none`, `pending` (por apuntar) o `done`.
    pub fn phrase_state(&self) -> Result<&'static str> {
        let store = self.inner.store();
        Ok(if store.root_pin(&self.inner.me)?.is_some() {
            "done"
        } else if store.pending_phrase()?.is_some() {
            "pending"
        } else {
            "none"
        })
    }

    /// Idioma de las palabras de la cuenta.
    pub fn phrase_lang(&self) -> Result<Option<String>> {
        self.inner.store().phrase_lang()
    }

    /// Las palabras, para enseñarlas, en el idioma de la interfaz. Con
    /// `keep` (cuentas que ya existían) se guardan hasta que las confirme, y
    /// son las mismas cada vez que se piden; sin él, solo están en memoria.
    pub fn phrase_show(&self, ui_lang: &str, keep: bool) -> Result<Vec<String>> {
        let lang = Lang::for_ui(ui_lang);
        let mut store = self.inner.store();
        if store.root_pin(&self.inner.me)?.is_some() {
            return Err(Error::Forbidden);
        }
        let mut draft = self.inner.phrase.lock().unwrap();
        let saved = store
            .pending_phrase()?
            .filter(|(_, saved)| saved == lang.code())
            .map(|(entropy, _)| Phrase::from_entropy(lang, &entropy));
        let phrase = match saved.or_else(|| draft.take().filter(|p| p.lang() == lang)) {
            Some(phrase) => phrase,
            None => Phrase::generate(lang),
        };
        if keep {
            store.set_pending_phrase(&phrase.entropy(), lang.code())?;
        }
        let words = phrase.words();
        *draft = Some(phrase);
        Ok(words)
    }

    /// Comprueba que las tiene apuntadas con unas cuantas, por su posición
    /// desde 0. Si aciertan, la cuenta pasa a tener clave principal y las
    /// palabras se borran: no se pueden volver a enseñar.
    pub fn phrase_confirm(&self, words: &[(usize, String)]) -> Result<bool> {
        // Las últimas que se enseñaron; si se recargó la página, las guardadas.
        let shown = self.inner.phrase.lock().unwrap().take();
        let phrase = match shown {
            Some(phrase) => phrase,
            None => match self.inner.store().pending_phrase()? {
                Some((entropy, lang)) => Phrase::from_entropy(Lang::for_ui(&lang), &entropy),
                None => return Ok(false),
            },
        };
        if !phrase.confirms(words) {
            *self.inner.phrase.lock().unwrap() = Some(phrase);
            return Ok(false);
        }
        if let Err(e) = self.inner.adopt_root(&phrase.root()) {
            *self.inner.phrase.lock().unwrap() = Some(phrase);
            return Err(e);
        }
        self.inner.store().forget_phrase(phrase.lang().code())?;
        Ok(true)
    }

    /// Si estas son las palabras de mi cuenta. No hace falta decir el idioma:
    /// de los que valgan, solo uno da mi clave.
    pub fn phrase_check(&self, text: &str) -> Result<bool> {
        let Some(pin) = self.inner.store().root_pin(&self.inner.me)? else {
            return Ok(false);
        };
        Ok(Lang::ALL
            .into_iter()
            .filter_map(|lang| Phrase::read(text, Some(lang)).ok())
            .any(|phrase| phrase.root().pin() == pin))
    }

    /// Huella de la principal que conozco de alguien. Para pruebas.
    #[doc(hidden)]
    pub fn root_of(&self, person: &str) -> Result<Option<String>> {
        Ok(self.inner.store().root_pin(&parse_id(person)?)?.map(|pin| hex(&pin)))
    }

    /// Imagen guardada (foto de perfil o icono) y su tipo MIME.
    pub fn blob(&self, hash: &str) -> Result<Option<(&'static str, Vec<u8>)>> {
        let data = self.inner.store().blob(&parse_id(hash)?)?;
        Ok(data.and_then(|d| image_mime(&d).map(|mime| (mime, d))))
    }

    /// Código que otra persona pega para añadirme como contacto.
    pub async fn friend_code(&self) -> String {
        FriendCode(self.inner.my_code().await).encode()
    }

    // ── Contactos y mensajes directos ───────────────────────────────────

    /// Añade un contacto a partir de su código y devuelve su identificador.
    pub fn add_contact(&self, code: &str) -> Result<String> {
        let FriendCode(who) = FriendCode::decode(code)?;
        let peer = who.person;
        if peer == self.inner.me {
            return Err(Error::Invalid("ese es tu propio código"));
        }
        {
            let mut store = self.inner.store();
            if !self.inner.learn_code(&mut store, &who)? {
                return Err(Error::Invalid(
                    "ese código no coincide con la clave que ya conocías de esa persona",
                ));
            }
            store.ensure_dm(&self.inner.me, &peer, now_ms())?;
        }
        self.inner.ask_themselves(&peer);
        self.inner.emit(NodeEvent::Changed);
        self.inner.kick.notify_one();
        Ok(hex(&peer))
    }

    pub fn contacts(&self) -> Result<Vec<ContactView>> {
        let inner = &self.inner;
        let mut list = inner.store().contacts(&inner.me, |id| inner.is_online(id))?;
        let activity = inner.activity.lock().unwrap();
        for contact in list.iter_mut().filter(|c| c.online) {
            contact.activity = playing_of(&activity, &contact.raw).map(activity_view);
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
        // Lo que hubiera pedido ya no lo quiero: si no, al conectar con quien
        // me invitó volvería a entrar solo.
        self.inner.store().remove_pending_join(&log)?;
        if self.inner.store().is_member(&log, &self.inner.me)? {
            self.inner.publish(log, Payload::MemberLeave)?;
        } else {
            // Lo veo sin estar dentro (pedí volver): no hay nada que firmar.
            self.inner.store().hide_if_outside(&log, &self.inner.me)?;
        }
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
        // Pierde el cargo también si ya había salido: si no, al volver lo
        // tendría.
        if self.inner.store().is_admin(&log, &member)? {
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
    /// puede deshacer. Si ya apuntó sus palabras, hacen falta:
    /// `delete_server_with_words`. Sin ellas solo se esconde 30 días.
    pub fn delete_server(&self, server: &str) -> Result<()> {
        let log = parse_id(server)?;
        self.require_owner(&log)?;
        if self.inner.store().has_owner_root(&log, &self.inner.me)? {
            return Err(Error::Invalid("para eliminarlo hacen falta tus 12 palabras"));
        }
        self.inner.publish(log, Payload::ServerDelete)
    }

    /// Elimina un servidor con las palabras del dueño, desde el equipo con
    /// la pluma. Detrás va un `ServerDelete` para las versiones anteriores.
    pub fn delete_server_with_words(&self, server: &str, words: &str) -> Result<()> {
        let log = parse_id(server)?;
        self.require_owner(&log)?;
        let root = self.words_root(words)?;
        self.inner.ensure_owner_root(&log)?;
        let act = self.server_act(&log, Act::Delete)?;
        let signed = act.sign(&root);
        self.inner.publish(log, Payload::ServerAct { body: signed.body, sig: signed.sig, pq_sig: signed.pq_sig })?;
        self.inner.publish(log, Payload::ServerDelete)
    }

    /// Propone ceder el servidor a un miembro, o retira la propuesta.
    pub fn offer_server(&self, server: &str, to: Option<&str>) -> Result<()> {
        let log = parse_id(server)?;
        self.require_owner(&log)?;
        let to = to.map(parse_id).transpose()?;
        if let Some(to) = &to
            && (*to == self.inner.me || !self.inner.store().is_member(&log, to)?)
        {
            return Err(Error::NotFound);
        }
        self.inner.publish(log, Payload::OwnerOffer { to })
    }

    /// Acepta la propuesta de quedarse con un servidor, con mi declaración
    /// `Root`, o me retiro.
    pub fn answer_server_offer(&self, server: &str, accept: bool) -> Result<()> {
        let log = parse_id(server)?;
        let (offer, to) = self.inner.store().owner_offer(&log)?.ok_or(Error::NotFound)?;
        if to != self.inner.me {
            return Err(Error::NotFound);
        }
        let claim = if accept {
            Some(
                self.inner
                    .store()
                    .root_claim(&self.inner.me)?
                    .ok_or(Error::Invalid("antes de aceptar, apunta tus 12 palabras"))?,
            )
        } else {
            None
        };
        self.inner.publish(log, Payload::OwnerAnswer { offer, claim })
    }

    /// Cede el servidor a quien aceptó la propuesta, con las palabras del
    /// dueño y desde el equipo con la pluma.
    pub fn pass_server(&self, server: &str, words: &str) -> Result<()> {
        let log = parse_id(server)?;
        self.require_owner(&log)?;
        let root = self.words_root(words)?;
        self.inner.ensure_owner_root(&log)?;
        let (offer, to) = self.inner.store().owner_offer(&log)?.ok_or(Error::NotFound)?;
        let answer = self
            .inner
            .store()
            .owner_answer(&log, &offer, &to)?
            .ok_or(Error::Invalid("aún no ha aceptado"))?;
        let last = self.inner.store().last_of(&log, &self.inner.me)?;
        let act = self.server_act(&log, Act::Pass { to, answer, last })?;
        let signed = act.sign(&root);
        self.inner.publish(log, Payload::ServerAct { body: signed.body, sig: signed.sig, pq_sig: signed.pq_sig })
    }

    /// Lo que decide el dueño de ahora, si este equipo tiene la pluma.
    fn server_act(&self, log: &Id32, act: Act) -> Result<ServerAct> {
        let (turn, pen, prev) = self.inner.store().owner_turn(log)?.ok_or(Error::NotFound)?;
        if pen != self.inner.author() {
            return Err(Error::Invalid("hazlo desde el equipo con el que tienes el servidor"));
        }
        Ok(ServerAct { server: *log, owner: self.inner.me, turn, pen, prev, act })
    }

    /// Mi clave principal a partir de mis palabras, si son las mías.
    fn words_root(&self, words: &str) -> Result<Root> {
        let pin = self.inner.store().root_pin(&self.inner.me)?.ok_or(Error::Invalid("aún no has apuntado tus 12 palabras"))?;
        Lang::ALL
            .into_iter()
            .filter_map(|lang| Phrase::read(words, Some(lang)).ok())
            .map(|phrase| phrase.root())
            .find(|root| root.pin() == pin)
            .ok_or(Error::Invalid("esas no son tus 12 palabras"))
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
        let seq = self
            .inner
            .store()
            .author_seq(&log, &AuthorId::first_of(&member))?;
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
                host.mine = host.raw == self.inner.device;
                host.online = host.mine || self.inner.device_online(&host.raw);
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
        self.inner.store().hidden_servers(&self.inner.me, &self.inner.device)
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
            if (on && host == Some(self.inner.device)) || (!on && host.is_none()) {
                return Ok(());
            }
        }
        self.inner.publish(
            log,
            Payload::ServerHost {
                host: on.then_some(self.inner.device),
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
            let playing = if member.is_me { mine.as_ref() } else { playing_of(&activity, &member.raw) };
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
        let host = {
            let store = self.inner.store();
            let owner = store.log_info(&server).ok().flatten().and_then(|i| i.owner);
            let host = store.host_of(&server).ok().flatten();
            owner.zip(host.filter(|host| *host != self.inner.device))
        };
        let mine = self.inner.dialable_addr().await;
        let who = host
            .and_then(|(owner, host)| self.inner.who(&owner, host, &mine))
            .filter(|_| host.is_some_and(|(_, h)| matches!(self.inner.store().addr(&h), Ok(Some(_)))));
        let who = match who {
            Some(who) => who,
            None => self.inner.my_code().await,
        };
        ServerInvite { server, token, who }.encode()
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
                voided: row.voided,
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
        // Se le pide a una persona, en el equipo suyo que conteste.
        let inviter = invite.who.person;
        let first = invite.who.first.is_some();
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
            // Tenerlo guardado no es estar dentro: tras pedir volver se ve en
            // la lista desde antes de que llegue mi alta, o puede que la que
            // llegó no cuente. Entonces otra invitación vuelve a pedirlo.
            back = store.left_server(&invite.server)?
                || (store.log_info(&invite.server)?.is_some()
                    && !store.is_member(&invite.server, &self.inner.me)?);
            if !back && store.log_info(&invite.server)?.is_some() {
                return Ok(server);
            }
            if !self.inner.learn_code(&mut store, &invite.who)? {
                return Err(Error::Invalid(
                    "esa invitación no coincide con la clave que ya conocías de quien invita",
                ));
            }
            let devices: Vec<DeviceId> =
                invite.who.addrs().map(|a| DeviceId(*a.id.as_bytes())).collect();
            store.add_pending_join(&invite.server, &invite.token, &inviter, first, &devices)?;
        }
        // Si ya hay conexión, se pide ahora; si no, se pedirá al conectar.
        for (peer, out) in self.inner.links_of(&inviter) {
            if first || peer.certified() {
                let store = self.inner.store();
                ask_join(&store, invite.server, invite.token, &out)?;
            }
        }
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
            for device in audience.iter().flat_map(|p| self.inner.online_devices(p)) {
                if self.inner.keys_for(&log, &device)? {
                    self.inner.send_device(&device, Msg::Secrets { log, keys: vec![key] });
                }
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
            participants.push(participant(&self.inner.me, &call.state(self.inner.device)));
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

    /// Si esa persona tiene algún equipo conectado.
    fn is_online(&self, person: &Id32) -> bool {
        self.conns
            .lock()
            .unwrap()
            .values()
            .flatten()
            .any(|link| link.person == *person)
    }

    fn device_online(&self, device: &DeviceId) -> bool {
        self.conns.lock().unwrap().contains_key(device)
    }

    /// Los equipos conectados de una persona.
    fn online_devices(&self, person: &Id32) -> Vec<DeviceId> {
        self.conns
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, links)| links.iter().any(|link| link.person == *person))
            .map(|(device, _)| *device)
            .collect()
    }

    /// Envía algo a todos los equipos conectados de una persona.
    fn send_to(&self, person: &Id32, msg: Msg) -> bool {
        let mut sent = false;
        for device in self.online_devices(person) {
            sent |= self.send_device(&device, msg.clone());
        }
        sent
    }

    /// Envía algo a un equipo concreto: lo que responde a algo suyo o forma
    /// parte de su conexión.
    fn send_device(&self, device: &DeviceId, msg: Msg) -> bool {
        match self.conns.lock().unwrap().get(device).and_then(|c| c.first()) {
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
        let peers: Vec<DeviceId> = self
            .versions
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, v)| **v >= ACTIVITY_VERSION)
            .map(|(peer, _)| *peer)
            .collect();
        for peer in peers {
            self.send_device(&peer, msg.clone());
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
        {
            let mut store = self.store();
            let mut own = store.own_profile(&self.me)?;
            change(&mut store, &mut own)?;
            if !valid_name(&own.name) {
                return Err(Error::Invalid("elige antes un nombre"));
            }
            self.sign_profile(&mut store, own)?;
            store.gc_blobs(&self.me)?;
        }
        self.tell_profile()
    }

    /// Firma un cambio de mi perfil con la clave de este equipo y lo guarda.
    fn sign_profile(&self, store: &mut Store, own: OwnProfile) -> Result<()> {
        let now = now_ms();
        if !store.many_devices(&self.me)? {
            // Solo queda fuera si este equipo ya no es de la cuenta.
            return if self.me == self.device.0 {
                store.upsert_profile(&self.first_profile(own, now))?;
                Ok(())
            } else {
                Err(Error::Forbidden)
            };
        }
        store.show_due_profiles(now)?;
        let ts = store.next_profile_ts(&self.me, &self.device, now)?;
        let saved = store.upsert_device_profile(&self.device_profile(own, ts), now)?;
        if saved.is_none() {
            return Err(Error::Forbidden);
        }
        self.mirror_profile(store)?;
        Ok(())
    }

    fn first_profile(&self, own: OwnProfile, ts: u64) -> SignedProfile {
        let OwnProfile { name, avatar, status, status_text } = own;
        SignedProfile::create(&self.sk, &self.pq, name, avatar, status, status_text, ts)
    }

    fn device_profile(&self, own: OwnProfile, ts: u64) -> DeviceProfile {
        let OwnProfile { name, avatar, status, status_text } = own;
        let body = ProfileBody {
            person: self.me,
            device: self.device,
            pin: pq_pin(self.pq.public()),
            ts,
            name,
            avatar,
            status,
            status_text,
        };
        DeviceProfile::create(&self.sk, &self.pq, &body)
    }

    /// Pone al día lo que firma mi primer equipo cuando la cuenta tiene otros:
    /// su primer `DeviceProfile`, con lo que ya tenía, y el `SignedProfile` de
    /// las versiones publicadas. Devuelve si firmó algo.
    fn mirror_profile(&self, store: &mut Store) -> Result<bool> {
        if self.me != self.device.0 {
            return Ok(false);
        }
        let now = now_ms();
        let mut signed = false;
        if let Some((own, ts)) = store.unsigned_first(&self.me)? {
            let p = self.device_profile(own, ts.min(now));
            signed |= store.upsert_device_profile(&p, now)?.is_some();
        }
        if let Some((own, ts)) = store.mirror(&self.me, now)? {
            signed |= store.upsert_profile(&self.first_profile(own, ts))?.0;
        }
        Ok(signed)
    }

    /// Han cambiado mis equipos, o mi perfil desde otro de ellos.
    fn settle_profile(&self) -> Result<()> {
        let signed = self.mirror_profile(&mut self.store())?;
        if signed {
            self.tell_profile()?;
        }
        Ok(())
    }

    /// Envía mi perfil a todos los conectados, cada firma a quien la entienda.
    fn tell_profile(&self) -> Result<()> {
        let (name, first, devices) = {
            let store = self.store();
            let mut first = store.profiles_for(&self.me, &self.me)?;
            first.retain(|p| p.id == self.me);
            let mut devices = store.device_profiles_for(&self.me, &self.me)?;
            devices.retain(|(person, _)| *person == self.me);
            let devices: Vec<DeviceProfile> = devices.into_iter().map(|(_, p)| p).collect();
            (store.own_profile(&self.me)?.name, first, devices)
        };
        self.emit(NodeEvent::Profile {
            peer: hex(&self.me),
            name,
        });
        if !devices.is_empty() {
            let peers: Vec<DeviceId> = self.conns.lock().unwrap().keys().copied().collect();
            for peer in peers.iter().filter(|d| self.knows_claims(d)) {
                for batch in devices.chunks(PROFILE_BATCH) {
                    self.send_device(peer, Msg::DeviceProfiles(batch.to_vec()));
                }
            }
        }
        if !first.is_empty() {
            self.send_all(Msg::Profiles(first));
        }
        Ok(())
    }

    /// Tras dar de baja un equipo desde este: firma otra vez el perfil con el
    /// que me quedo, para que nadie siga viendo el que firmó aquel. Antes hay
    /// que enseñarlo y, si es dudoso (`kept_profile`), preguntar.
    #[cfg_attr(not(test), expect(dead_code, reason = "lo usará «quitar un equipo»"))]
    fn renew_profile(&self) -> Result<()> {
        let kept = self.store().kept_profile(&self.me)?;
        let Some((kept, _)) = kept else {
            return Ok(());
        };
        self.update_profile(|_, own| {
            *own = kept;
            Ok(())
        })
    }

    /// Pide a `peer` las imágenes en uso que aún no tengo y que no le haya
    /// pedido ya en esta conexión.
    fn request_blobs(&self, peer: &DeviceId) -> Result<()> {
        let missing = self.store().missing_blobs(&self.me)?;
        let mut asked = self.asked.lock().unwrap();
        let new: Vec<Id32> = missing
            .into_iter()
            .filter(|hash| asked.insert((*peer, *hash)))
            .take(64)
            .collect();
        drop(asked);
        if !new.is_empty() {
            self.send_device(peer, Msg::BlobRequest(new));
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
                let state = call.state(self.device);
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
    fn voice_hello(&self, peer: &Peer) -> Result<()> {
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
        if self.store().shared_logs(&peer.person)?.contains(&server) {
            self.send_device(&peer.device, self.voice_msg(server));
        }
        Ok(())
    }

    fn voice_state(
        &self,
        peer: &Peer,
        server: Id32,
        channel: Option<ChannelId>,
        muted: bool,
        deafened: bool,
    ) -> Result<()> {
        let state = match channel {
            Some(channel) => {
                let store = self.store();
                (store.shared_logs(&peer.person)?.contains(&server)
                    && store.is_voice_channel(&server, &channel)?)
                .then_some(PeerVoice {
                    device: peer.device,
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
            Some(state) => voice.peers.insert(peer.person, state) != Some(state),
            // Solo cuenta si sale del servidor donde lo teníamos, y lo dice
            // el equipo con el que estaba.
            None => {
                let here = voice
                    .peers
                    .get(&peer.person)
                    .is_some_and(|p| p.server == server && p.device == peer.device);
                here && voice.peers.remove(&peer.person).is_some()
            }
        };
        if changed {
            if state.is_none() {
                voice.speaking.remove(&peer.person);
            }
            let together = voice.current.as_ref().is_some_and(|call| {
                state.is_some_and(|p| p.server == call.server && p.channel == call.channel)
            });
            self.sync_engine(&voice);
            drop(voice);
            if together {
                // Acaba de llegar: su vídeo empieza por una imagen completa.
                if let Some(links) = self.conns.lock().unwrap().get(&peer.device) {
                    for link in links {
                        for skip in &link.video_skip {
                            skip.store(true, Ordering::Relaxed);
                        }
                    }
                }
            } else {
                self.video_gone(&peer.person);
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

    /// Esa persona ya no está en ningún canal.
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

        let targets: Vec<DeviceId> = {
            let voice = self.voice.lock().unwrap();
            let Some(call) = &voice.current else {
                return;
            };
            let versions = self.versions.lock().unwrap();
            voice
                .peers
                .values()
                .filter(|p| {
                    p.server == call.server
                        && p.channel == call.channel
                        && versions.get(&p.device).is_some_and(|v| *v >= needed)
                })
                .map(|p| p.device)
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
    fn video_packet(&self, peer: &Peer, plain: &[u8]) {
        let (screen, wire) = match plain.split_first() {
            Some((&STREAM_VIDEO, wire)) => (false, wire),
            Some((&STREAM_SCREEN, wire)) => (true, wire),
            _ => return,
        };
        let Some(frame) = VideoFrame::from_wire(peer.person, screen, wire) else {
            return;
        };
        {
            let voice = self.voice.lock().unwrap();
            let together = voice.current.as_ref().is_some_and(|call| {
                voice
                    .peers
                    .get(&peer.person)
                    .is_some_and(|p| {
                        p.device == peer.device
                            && p.server == call.server
                            && p.channel == call.channel
                    })
            });
            if !together {
                return;
            }
        }
        let ready = self
            .video_in
            .lock()
            .unwrap()
            .entry((peer.person, screen))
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
        let targets: Vec<DeviceId> = {
            let voice = self.voice.lock().unwrap();
            let Some(call) = &voice.current else {
                return;
            };
            voice
                .peers
                .values()
                .filter(|p| p.server == call.server && p.channel == call.channel)
                .map(|p| p.device)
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
    fn voice_packet(&self, peer: &Peer, plain: &[u8]) {
        let Some((seq, data)) = plain.split_first_chunk::<4>() else {
            return;
        };
        let voice = self.voice.lock().unwrap();
        if let Some(call) = &voice.current
            && voice
                .peers
                .get(&peer.person)
                .is_some_and(|p| {
                    p.device == peer.device
                        && p.server == call.server
                        && p.channel == call.channel
                })
        {
            call.engine
                .packet(peer.person, u32::from_le_bytes(*seq), data.to_vec());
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
    fn start_download(&self, id: &Id32, prefer: Option<DeviceId>) -> Result<()> {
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
        let usable = |d: &Download, p: &DeviceId| !d.tried.contains(p) && self.device_online(p);
        if !d.peer.is_some_and(|p| usable(d, &p)) {
            d.peer = members
                .iter()
                .flat_map(|person| self.online_devices(person))
                .find(|p| usable(d, p));
        }
        match d.peer {
            Some(peer) => {
                d.last = Instant::now();
                let offset = d.done;
                drop(downloads);
                self.send_device(&peer, Msg::FileRequest { id: *id, offset });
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
    fn file_unavailable(&self, id: &Id32, peer: &DeviceId) -> Result<()> {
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

    fn file_chunk(&self, peer: &DeviceId, id: Id32, offset: u64, data: Vec<u8>) -> Result<()> {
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
    fn check_downloads(&self, gone: Option<&DeviceId>) {
        let stuck: Vec<(Id32, DeviceId)> = self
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
    fn fetch_wanted(&self, peer: &Peer) -> Result<()> {
        let wanted: Vec<Id32> = {
            let store = self.store();
            let mut all = Vec::new();
            for log in store.shared_logs(&peer.person)? {
                let all_files = store.host_of(&log)? == Some(self.device);
                all.extend(store.wanted_files(&log, all_files, &self.me, now_ms())?);
            }
            all
        };
        for id in wanted {
            self.start_download(&id, Some(peer.device))?;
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
        self.store().host_of(log).ok().flatten() == Some(self.device)
    }

    /// Le dice al equipo que aloja un servidor qué invitaciones mías valen.
    fn share_invites(&self, log: &Id32) -> Result<()> {
        let (host, invites) = {
            let store = self.store();
            match store.host_of(log)? {
                Some(host) if host != self.device => (host, store.invites_to_share(log, now_ms())?),
                _ => return Ok(()),
            }
        };
        self.send_device(
            &host,
            Msg::Invites {
                server: *log,
                invites,
            },
        );
        Ok(())
    }

    /// Lo mismo, en todos los servidores.
    fn share_all_invites(&self) -> Result<()> {
        let logs = self.store().open_logs()?;
        for log in logs {
            self.share_invites(&log)?;
        }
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
    fn after_applied(&self, ev: &Event, applied: &Applied, source: Option<DeviceId>) -> Result<()> {
        let b = &ev.body;
        if applied.unknown {
            self.set_outdated();
        }
        let (author, recipients, reading) = {
            let store = self.store();
            let author = ev.person();
            if applied.effective && !is_order(&b.payload) {
                // Si iba cifrado, lo que cuenta es el contenido ya en claro.
                let payload = applied.content.as_ref().unwrap_or(&b.payload);
                self.notify(&store, &b.log, &ev.id, payload)?;
            }
            if applied.new_log {
                self.emit(NodeEvent::Changed);
            }
            // Lo de un servidor en el que aún no estoy: leo su historial para
            // entrar. Los demás ya lo tienen; reenviárselo es repetirlo
            // entero, y todo lo que les diga espera detrás.
            let reading = source.is_some()
                && store.log_info(&b.log)?.is_some_and(|i| i.is_server)
                && !store.is_member(&b.log, &self.me)?;
            (author, store.recipients(&b.log, &self.me)?, reading)
        };

        // Una clave recién creada llega a cada miembro antes que el primer
        // evento cifrado con ella.
        if let Some(key) = applied.new_epoch {
            for device in recipients.iter().flat_map(|p| self.online_devices(p)) {
                if self.keys_for(&b.log, &device)? {
                    self.send_device(
                        &device,
                        Msg::Keys {
                            log: b.log,
                            keys: vec![key],
                        },
                    );
                }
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
                for peer in recipients.iter().flat_map(|p| self.online_devices(p)) {
                    self.request_secrets(&peer, b.log, wanted.clone());
                }
            }
        }

        for peer in recipients.iter().flat_map(|p| self.online_devices(p)) {
            if !reading && Some(peer) != source && peer != ev.device() {
                self.send_device(&peer, Msg::Push(ev.raw.clone()));
            }
        }

        if is_order(&b.payload) && applied.effective {
            self.order_applied(ev, source)?;
        }
        if let Some(changes) = &applied.changes {
            self.after_changes(b.log, changes, source)?;
        }
        // Al llegar un canal, o al expulsar o vetar a alguien (aunque ya se
        // hubiera ido), se hace sitio en la espera: lo que se rechazó por no
        // caber se vuelve a pedir ya, y no al reconectar. Lo que llega de
        // otro se pide al acabar la tanda, una vez y solo a quien la trajo;
        // lo mío, a un solo equipo conectado.
        let room = match &b.payload {
            Payload::ChannelCreate { .. } | Payload::VoiceChannelCreate { .. } => {
                applied.effective || applied.deferred
            }
            Payload::MemberRemove { .. } | Payload::MemberBan { on: true, .. } => true,
            _ => false,
        };
        if room {
            if source.is_some() {
                self.room.lock().unwrap().insert(b.log);
            } else if self.store().take_refused(&b.log) {
                let one = recipients.iter().flat_map(|p| self.online_devices(p)).next();
                if let Some(peer) = one {
                    let clock = self.store().clock(&b.log)?;
                    self.send_device(
                        &peer,
                        Msg::Summary {
                            full: false,
                            logs: vec![clock],
                        },
                    );
                }
            }
        }
        // Quien sale por una expulsión ya no está entre los destinatarios:
        // se le dice aparte.
        if let Payload::MemberRemove { member } | Payload::MemberBan { member, on: true } = &b.payload
            && *member != self.me
            && (applied.effective || applied.deferred)
        {
            for device in self.online_devices(member) {
                if Some(device) != source {
                    self.send_device(&device, Msg::Push(ev.raw.clone()));
                }
            }
        }
        if applied.new_log || matches!(b.payload, Payload::MemberAdd { .. }) {
            self.kick.notify_one();
        }
        if applied.effective {
            match applied.content.as_ref().unwrap_or(&b.payload).flat() {
                // Al eliminar un mensaje desaparece también su archivo.
                Payload::Delete { .. } => self.gc_files()?,
                Payload::File { file, .. } if author != self.me => {
                    // Lo aloje o no, una imagen solo llega sola si viene
                    // de alguien de quien se aceptan.
                    let wanted = self.hosts(&b.log)
                        || (file.auto_download()
                            && self.store().trusts_images(&b.log, &author, &self.me, now_ms())?);
                    if wanted {
                        self.start_download(&file.id, source)?;
                    }
                }
                Payload::Sticker { file, .. } if author != self.me => {
                    self.start_download(&file.id, source)?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Una orden que vale, al llegar o al acabar su tanda.
    fn order_applied(&self, ev: &Event, source: Option<DeviceId>) -> Result<()> {
        let b = &ev.body;
        let author = ev.person();
        {
            let store = self.store();
            self.notify(&store, &b.log, &ev.id, &b.payload)?;
        }
        match &b.payload {
            Payload::MemberHandle { member, handle } if *member == self.me && author != self.me => {
                let name = self.store().server_name(&b.log)?.unwrap_or_default();
                self.emit(NodeEvent::HandleAssigned {
                    server: hex(&b.log),
                    name,
                    handle: handle.clone(),
                });
            }
            Payload::ServerIcon { .. } => {
                self.store().gc_blobs(&self.me)?;
                if let Some(peer) = &source {
                    self.request_blobs(peer)?;
                }
            }
            Payload::ServerDelete if author != self.me => {
                let name = self.store().server_name(&b.log)?.unwrap_or_default();
                self.emit(NodeEvent::ServerDeleted {
                    server: hex(&b.log),
                    name,
                });
            }
            _ => {}
        }
        Ok(())
    }

    /// Acabo de entrar: a los que ya estaban conectados, qué tengo, y así cada
    /// uno pide o manda lo que falte. A quien me está mandando el historial
    /// desde que saludó, cuando acabe: ahora empezaría otra vez.
    fn tell_inside(&self, log: &Id32, source: Option<DeviceId>) -> Result<()> {
        let (clock, people) = {
            let store = self.store();
            (store.clock(log)?, store.recipients(log, &self.me)?)
        };
        for device in people.iter().flat_map(|p| self.online_devices(p)) {
            if Some(device) == source {
                continue;
            }
            if self.busy_giving(&device) {
                let mut late = self.late.lock().unwrap();
                late.entry((device, *log)).or_default().insert(AuthorId(self.device.0), u64::MAX);
                self.late_kick.notify_one();
            } else {
                self.send_device(&device, Msg::Summary { full: false, logs: vec![clock.clone()] });
            }
        }
        Ok(())
    }

    /// Lo que hago cuando cambia quién está o qué vale en un servidor, lo
    /// cambie el evento que sea. `source`: quién me lo trajo, si no es mío.
    fn after_changes(&self, log: Id32, changes: &Changes, source: Option<DeviceId>) -> Result<()> {
        let inside = self.store().is_member(&log, &self.me)?;
        for member in &changes.joined {
            // Puede que ya estuviéramos conectados antes de saber que era
            // miembro: le digo qué tengo para ponernos al día mutuamente. Si
            // estoy leyendo el historial, al entrar.
            if inside && changes.me != Some(true) {
                let clock = self.store().clock(&log)?;
                self.send_to(member, Msg::Summary { full: false, logs: vec![clock] });
            }
            for device in self.online_devices(member) {
                self.voice_hello(&Peer { device, person: *member })?;
            }
        }
        for member in &changes.left {
            self.voice_left(member, &log);
        }
        let here = self.voice_place();
        let out = changes.deleted || changes.me == Some(false);
        if here.is_some_and(|(s, c)| s == log && (out || changes.channels_gone.contains(&c))) {
            self.leave_voice()?;
        }
        match changes.me {
            Some(true) => {
                self.tell_inside(&log, source)?;
                // Acabo de entrar: digo cuál es mi @.
                self.bring_handle(log, false);
            }
            Some(false) if changes.expelled => {
                let name = self.store().server_name(&log)?.unwrap_or_default();
                self.emit(NodeEvent::Expelled { server: hex(&log), name });
            }
            _ => {}
        }
        // Me lo acaban de ceder: una orden con lista que conozca la cesión
        // dice desde dónde mando en este equipo. Retirar una propuesta que no
        // hay no cambia nada más.
        if changes.owner == Some(self.me) && !changes.deleted {
            self.publish(log, Payload::OwnerOffer { to: None })?;
        }
        // Solo un servidor eliminado de verdad suelta sus adjuntos. Un canal
        // que deja de valer, o un servidor escondido, puede volver (lo que lo
        // quitó era provisional): sus adjuntos se quedan en el disco, como
        // los eventos (ver `kept_files`).
        if changes.erased {
            self.gc_files()?;
        }
        // Con un canal, un máximo o un permiso nuevos puede valer algo que
        // esperaba.
        let waiting = self.store().apply_pending(&log, now_ms())?;
        let store = self.store();
        for (id, body) in &waiting {
            self.notify(&store, &log, id, &body.payload)?;
        }
        drop(store);
        self.emit(NodeEvent::Changed);
        Ok(())
    }

    /// Aplica lo que esperaba a su hora (llegó con más de 48 horas de
    /// adelanto) y ya le ha llegado. Si por estar llena esa espera se rechazó
    /// algo, ahora hay sitio: se vuelve a pedir a un equipo conectado.
    /// Devuelve cuándo vence lo siguiente que espera, si hay algo.
    ///
    /// Se llama al arrancar y cada vuelta de `connect_loop`, que se despierta
    /// a esa hora; y al conectar con alguien, por si la pestaña estuvo
    /// dormida y el temporizador no saltó.
    fn wake_due(&self) -> Result<Option<u64>> {
        let now = now_ms();
        let logs = self.store().due_logs(now)?;
        for log in logs {
            let applied = self.store().apply_pending(&log, now)?;
            {
                let store = self.store();
                for (id, body) in &applied {
                    self.notify(&store, &log, id, &body.payload)?;
                }
            }
            if self.store().take_refused(&log) {
                let recipients = self.store().recipients(&log, &self.me)?;
                let one = recipients.iter().flat_map(|p| self.online_devices(p)).next();
                if let Some(peer) = one {
                    let clock = self.store().clock(&log)?;
                    self.send_device(&peer, Msg::Summary { full: false, logs: vec![clock] });
                }
            }
            self.emit(NodeEvent::Changed);
        }
        self.store().next_due(now_ms())
    }

    /// Lo que dejó una tanda: las órdenes que valen y lo que cambió.
    fn after_batch(&self, done: Vec<BatchDone>, source: DeviceId) -> Result<()> {
        for d in done {
            for ev in &d.valid {
                self.order_applied(ev, Some(source))?;
            }
            if let Some(changes) = &d.changes {
                self.after_changes(d.log, changes, Some(source))?;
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
    fn request_secrets(&self, peer: &DeviceId, log: Id32, ids: Vec<EpochId>) {
        let mut asked = self.asked_keys.lock().unwrap();
        let ids: Vec<EpochId> = ids
            .into_iter()
            .filter(|id| asked.insert((*peer, *id)))
            .collect();
        drop(asked);
        if !ids.is_empty() {
            self.send_device(peer, Msg::SecretRequest { log, ids });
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
    fn request_keys(&self, peer: &DeviceId, log: Id32, epochs: Vec<EpochId>) {
        let mut asked = self.asked_keys.lock().unwrap();
        let epochs: Vec<EpochId> = epochs
            .into_iter()
            .filter(|epoch| asked.insert((*peer, *epoch)))
            .collect();
        drop(asked);
        if !epochs.is_empty() {
            self.send_device(peer, Msg::KeyRequest { log, epochs });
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
                // Desde que la pidió pudo salir del servidor o dejar de hablar
                // por quien decía ser.
                if !self.may_read(&waiter, &log)? || !self.keys_for(&log, &waiter)? {
                    continue;
                }
                self.send_device(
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

    /// Si un equipo conectado habla ahora por alguien que está en ese registro.
    fn may_read(&self, device: &DeviceId, log: &Id32) -> Result<bool> {
        let person = {
            let conns = self.conns.lock().unwrap();
            conns.get(device).and_then(|links| links.first()).map(|l| l.person)
        };
        let Some(person) = person else { return Ok(false) };
        let store = self.store();
        Ok(store.speaks_for(device, &person)? && store.shared_logs(&person)?.contains(log))
    }

    /// Primeras tramas de una conexión, tras el `Hello`.
    fn greet(&self, peer: &Peer, out: &Outbox) -> Result<()> {
        let mut store = self.store();
        send_profiles(out, store.profiles_for(&peer.person, &self.me)?);
        self.send_addrs(&store, peer, out)?;
        let shared = store.shared_logs(&peer.person)?;
        let logs = shared
            .iter()
            .map(|log| store.clock(log))
            .collect::<Result<Vec<_>>>()?;
        let _ = out.send(Msg::Summary { full: true, logs });
        self.given.lock().unwrap().insert(peer.device, Instant::now());
        for (server, token) in store.pending_joins_for(&peer.person, peer.certified())? {
            // Ya estoy dentro: pedirlo otra vez traería el servidor entero, y
            // si luego salgo me volvería a meter.
            if store.is_member(&server, &self.me)? {
                store.remove_pending_join(&server)?;
                continue;
            }
            ask_join(&store, server, token, out)?;
        }
        let missing = store.missing_blobs(&self.me)?;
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

    /// A quien aloja un servidor, mis invitaciones: las atiende por mí. Se
    /// llama con su resumen completo, que va detrás de todas sus
    /// declaraciones: así nunca le doy una que debería estar anulada.
    fn give_invites(&self, peer: &Peer, out: &Outbox) -> Result<()> {
        let store = self.store();
        for log in store.shared_logs(&peer.person)? {
            if store.host_of(&log)? == Some(peer.device) {
                let _ = out.send(Msg::Invites {
                    server: log,
                    invites: store.invites_to_share(&log, now_ms())?,
                });
            }
        }
        Ok(())
    }

    fn send_addrs(&self, store: &Store, peer: &Peer, out: &Outbox) -> Result<()> {
        let addrs: Vec<EndpointAddr> = store
            .addrs_for(&peer.person, &self.me)?
            .iter()
            .filter_map(|bytes| postcard::from_bytes(bytes).ok())
            .collect();
        if !addrs.is_empty() {
            let _ = out.send(Msg::Addrs(addrs));
        }
        Ok(())
    }

    fn handle(&self, peer: &Peer, msg: Msg, out: &Outbox) -> Result<()> {
        match msg {
            Msg::Hello { addr } => {
                if *addr.id.as_bytes() == peer.device.0 {
                    self.store().set_addr(&peer.device, &encode_addr(&addr), true)?;
                }
            }
            Msg::Version(theirs) => {
                self.versions.lock().unwrap().insert(peer.device, theirs);
                if theirs > PROTO_VERSION {
                    self.set_outdated();
                }
                // Llega antes que su resumen, así que va por delante de los
                // eventos, que no se entienden sin saber de quién es cada equipo.
                if theirs >= CLAIMS_VERSION {
                    let store = self.store();
                    send_claims(out, store.claims_for(&peer.person, &self.me)?);
                    send_device_profiles(out, store.device_profiles_for(&peer.person, &self.me)?);
                    drop(store);
                    // Al conocer una baja mía, quien aloja borra mis
                    // invitaciones: van otra vez las que valen, por si las
                    // recibió antes.
                    if self.store().has_revoked(&self.me)? {
                        self.share_all_invites()?;
                    }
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
                let changed = activity.get(&peer.device).map(|(_, p)| p) != playing.as_ref();
                match playing {
                    Some(playing) => activity.insert(peer.device, (peer.person, playing)),
                    None => activity.remove(&peer.device),
                };
                drop(activity);
                if changed {
                    self.emit(NodeEvent::Changed);
                }
            }
            Msg::Claims(claims) => self.learn_claims(peer, claims, out)?,
            // Solo vale antes que la versión: ver `identify`.
            Msg::Iam { .. } => {}
            Msg::Unknown => self.set_outdated(),
            Msg::Profiles(profiles) => {
                let mut changed = false;
                let mut new_key = false;
                for p in profiles {
                    // El mío lo firmo yo; en otro equipo, el de mi primero.
                    if p.id == self.device.0 || !p.is_valid() {
                        continue;
                    }
                    let (saved, key) = self.store().upsert_profile(&p)?;
                    // Sin nada suyo pendiente no hay que pedir otra vez lo que
                    // quizá ya está llegando: puede ser el historial entero.
                    new_key |= key && self.had_skipped(&p.id);
                    if saved {
                        changed = true;
                        let name = self.store().own_profile(&p.id)?.name;
                        self.emit(NodeEvent::Profile {
                            peer: hex(&p.id),
                            name,
                        });
                    }
                }
                if changed {
                    // Quien cambió o quitó su foto: la anterior se borra.
                    self.store().gc_blobs(&self.me)?;
                    self.request_blobs(&peer.device)?;
                }
                if new_key {
                    // Ya puedo comprobar firmas que antes no: pido lo que
                    // tuve que dejar pasar.
                    self.catch_up(peer, out)?;
                }
            }
            Msg::DeviceProfiles(profiles) => {
                let (mut changed, mut mine) = (false, false);
                for p in profiles.into_iter().take(PROFILE_BATCH) {
                    // El de este equipo también: si lo firmé con el reloj mal,
                    // así vuelve el último que aceptaron los demás.
                    let (person, name) = {
                        let mut store = self.store();
                        let Some(person) = store.upsert_device_profile(&p, now_ms())? else {
                            continue;
                        };
                        (person, store.own_profile(&person)?.name)
                    };
                    changed = true;
                    mine |= person == self.me;
                    self.emit(NodeEvent::Profile { peer: hex(&person), name });
                    self.pass_profile(&person, &p, &peer.device)?;
                }
                if changed {
                    self.store().gc_blobs(&self.me)?;
                    self.request_blobs(&peer.device)?;
                }
                if mine {
                    self.settle_profile()?;
                }
            }
            Msg::ProfileRequest(ids) => {
                let store = self.store();
                // De quien no puedo contarle nada, ni lo apunto.
                let mut people: HashSet<Id32> =
                    store.people_for(&peer.person, &self.me)?.into_iter().collect();
                let ids: HashSet<Id32> = ids.into_iter().take(256).collect();
                people.retain(|p| ids.contains(p));
                if people.is_empty() {
                    return Ok(());
                }
                let mut profiles = store.profiles_for(&peer.person, &self.me)?;
                profiles.retain(|p| people.contains(&p.id));
                // Delante, qué equipos tienen: sin saberlo, el perfil podría
                // no ser el que vale. Pocas veces por conexión: lo que
                // cambie después ya se lo cuento sin que lo pida, y solo hay
                // que repetirlo si lo descartó por no conocer a esa persona.
                if self.knows_claims(&peer.device) {
                    let mut told = self.told.lock().unwrap();
                    let fresh: HashSet<Id32> = people
                        .into_iter()
                        .filter(|p| {
                            let n = told.entry((peer.device, *p)).or_default();
                            *n = n.saturating_add(1);
                            *n <= TELL_TIMES
                        })
                        .collect();
                    drop(told);
                    if !fresh.is_empty() {
                        let about: Vec<Id32> = fresh.iter().copied().collect();
                        send_claims(out, store.claims_about(&about, &peer.person, &self.me)?);
                        let mut profiles = store.device_profiles_for(&peer.person, &self.me)?;
                        profiles.retain(|(person, _)| fresh.contains(person));
                        send_device_profiles(out, profiles);
                    }
                }
                send_profiles(out, profiles);
            }
            Msg::KeyRequest { log, epochs } => {
                if !self.keys_for(&log, &peer.device)? {
                    return Ok(());
                }
                // Solo para miembros del registro.
                let store = self.store();
                if store.shared_logs(&peer.person)?.contains(&log) {
                    let epochs: Vec<EpochId> = epochs.into_iter().take(256).collect();
                    let keys = store.epoch_keys(&log, &epochs)?;
                    let mut waiting = self.key_waiting.lock().unwrap();
                    for epoch in &epochs {
                        if !keys.iter().any(|k| epoch_id(k) == *epoch) && waiting.len() < 4096 {
                            waiting.entry((log, *epoch)).or_default().insert(peer.device);
                        }
                    }
                    drop(waiting);
                    if !keys.is_empty() {
                        let _ = out.send(Msg::Keys { log, keys });
                    }
                }
            }
            Msg::Keys { log, keys } => {
                if self.store().shared_logs(&peer.person)?.contains(&log) {
                    self.learn_keys(log, keys)?;
                }
            }
            Msg::SecretRequest { log, ids } => {
                if !self.keys_for(&log, &peer.device)? {
                    return Ok(());
                }
                // Solo a miembros del registro, y a cada uno solo las de lo
                // que va dirigido a él.
                let store = self.store();
                if store.shared_logs(&peer.person)?.contains(&log) {
                    let ids: Vec<EpochId> = ids.into_iter().take(256).collect();
                    let keys = store.secrets_for(&log, &ids, &peer.person)?;
                    if !keys.is_empty() {
                        let _ = out.send(Msg::Secrets { log, keys });
                    }
                }
            }
            Msg::Secrets { log, keys } => {
                if self.store().shared_logs(&peer.person)?.contains(&log) {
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
                    && self.store().recipients(&log, &self.me)?.contains(&peer.person)
                {
                    self.emit(NodeEvent::BoardLive {
                        chat: hex(&log),
                        channel: hex(&channel),
                        peer: hex(&peer.person),
                        data,
                    });
                }
            }
            Msg::FileRequest { id, offset } => {
                // Solo para miembros de un registro donde se envió.
                let allowed = self.store().file_for(&id, Some(&peer.person))?.is_some();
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
            Msg::FileChunk { id, offset, data } => self.file_chunk(&peer.device, id, offset, data)?,
            Msg::FileMissing(id) => self.file_unavailable(&id, &peer.device)?,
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
                                waiting.entry(*hash).or_default().insert(peer.device);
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
                    if store.missing_blobs(&self.me)?.contains(&hash) {
                        store.put_blob(&hash, &data)?;
                        drop(store);
                        // Si se borra y vuelve a hacer falta (alguien vuelve a
                        // una foto anterior), se puede pedir otra vez.
                        self.asked.lock().unwrap().retain(|(_, h)| *h != hash);
                        self.emit(NodeEvent::Changed);
                        let waiters = self.waiting.lock().unwrap().remove(&hash);
                        for waiter in waiters.into_iter().flatten() {
                            self.send_device(&waiter, Msg::Blob(data.clone()));
                        }
                    }
                }
            }
            Msg::Addrs(addrs) => {
                let mut store = self.store();
                for addr in addrs {
                    let id = DeviceId(*addr.id.as_bytes());
                    if id != self.device {
                        store.set_addr(&id, &encode_addr(&addr), false)?;
                    }
                }
                drop(store);
                self.kick.notify_one();
            }
            Msg::Summary { full, logs } => {
                let mut events = Vec::new();
                let mut ask_back = Vec::new();
                // Lo que dice tener de los servidores con los que aún no estoy
                // al día.
                let mut told: Vec<(Id32, Vec<(AuthorId, u64)>)> = Vec::new();
                {
                    let store = self.store();
                    let mut pending: HashSet<Id32> = store.shared_logs(&peer.person)?.into_iter().collect();
                    for theirs in logs {
                        // Lo tiene: basta con lo que le falte.
                        self.owed.lock().unwrap().remove(&(peer.device, theirs.log));
                        // Si pide entrar, irá justo detrás (`ask_join`).
                        if !full && store.log_info(&theirs.log)?.is_some() {
                            let key = (peer.device, theirs.log);
                            let offered = Offered { member: false, clock: theirs.clock.clone() };
                            self.offered.lock().unwrap().insert(key, offered);
                        }
                        if !pending.remove(&theirs.log) {
                            // Lo expulsaron estando desconectado: que se entere.
                            events.extend(store.kick_events(&theirs.log, &peer.person, &theirs.clock)?);
                            continue;
                        }
                        events.extend(store.events_after(&theirs.log, &theirs.clock)?);
                        // Quien volvió con una versión anterior pide entrar en
                        // cada conexión, justo detrás de esto: con lo que le
                        // mando ahora ya lo tiene todo.
                        if full {
                            let key = (peer.device, theirs.log);
                            let offered = Offered { member: true, clock: store.clock(&theirs.log)?.clock };
                            self.offered.lock().unwrap().insert(key, offered);
                        }
                        let behind = store.is_behind(&theirs.log, &theirs.clock)?;
                        if !store.is_caught_up(&theirs.log)? {
                            told.push((theirs.log, theirs.clock.clone()));
                        }
                        if !full && behind {
                            ask_back.push(store.clock(&theirs.log)?);
                        }
                    }
                    if full {
                        // Registros compartidos de los que el otro no sabe nada:
                        // no tiene nada que yo no tenga.
                        for log in pending {
                            if !store.is_caught_up(&log)? {
                                told.push((log, Vec::new()));
                            }
                            // De un servidor del que estoy fuera no me lo dice:
                            // lo normal es que lo tenga y sepa que salí.
                            // Mandárselo entero ocupa la conexión minutos.
                            if store.log_info(&log)?.is_some_and(|i| i.is_server) {
                                // Y si creo estar dentro, puede que me acabe
                                // de echar: se le manda si al rato sigo.
                                if store.is_member(&log, &self.me)? {
                                    let owed = (peer.person, Instant::now());
                                    self.owed.lock().unwrap().insert((peer.device, log), owed);
                                    self.late_kick.notify_one();
                                }
                                continue;
                            }
                            events.extend(store.events_after(&log, &[])?);
                        }
                    }
                }
                send_events(out, events);
                if !told.is_empty() {
                    let logs: Vec<Id32> = told.iter().map(|(log, _)| *log).collect();
                    {
                        let mut catching = self.catching.lock().unwrap();
                        for (log, clock) in told {
                            catching.entry(log).or_default().insert(peer.device, clock);
                        }
                    }
                    if self.check_caught_up(&logs)? {
                        self.write_owner_roots()?;
                    }
                }
                if !ask_back.is_empty() {
                    let _ = out.send(Msg::Summary {
                        full: false,
                        logs: ask_back,
                    });
                }
                // Ese resumen va detrás de todas sus declaraciones: si otro
                // equipo suyo no ha dicho ya que el primero está de baja, es
                // que no lo está.
                if full && peer.certified() && self.store().first_cleared(&peer.person)? {
                    self.catch_up(peer, out)?;
                    self.kick.notify_one();
                }
                if full {
                    self.give_invites(peer, out)?;
                }
            }
            Msg::Events(events) => {
                self.given.lock().unwrap().insert(peer.device, Instant::now());
                self.ingest_all(peer, events, false, out)?;
                self.given.lock().unwrap().insert(peer.device, Instant::now());
                // Si ya tengo lo que los equipos conectados me dijeron tener,
                // me he puesto al día con ese servidor: ya puedo dar órdenes
                // en él.
                let logs: Vec<Id32> = self.catching.lock().unwrap().keys().copied().collect();
                if !logs.is_empty() && self.check_caught_up(&logs)? {
                    self.write_owner_roots()?;
                }
            }
            Msg::Push(raw) => self.ingest_all(peer, vec![raw], true, out)?,
            Msg::Join { server, token } => self.handle_join(peer, server, token, out)?,
            Msg::Invites { server, invites } => {
                let mut store = self.store();
                if store.host_of(&server)? == Some(self.device) && store.is_member(&server, &peer.person)? {
                    let invites: Vec<_> = invites.into_iter().take(100).collect();
                    store.set_member_invites(&server, &peer.person, &peer.device, &invites, now_ms())?;
                }
            }
            Msg::JoinDenied { server } => {
                let mut store = self.store();
                if store.join_denied(&server, &peer.person, &peer.device)? {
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

    /// Si entiende las declaraciones de cuentas. A una versión anterior no se
    /// le envían: las tomaría por un mensaje desconocido.
    fn knows_claims(&self, device: &DeviceId) -> bool {
        let versions = self.versions.lock().unwrap();
        versions.get(device).is_some_and(|v| *v >= CLAIMS_VERSION)
    }

    /// Si la versión de ese equipo sirve para recibir claves de ese registro:
    /// donde alguien ha cambiado de equipos, desde `KEYS_VERSION`. Toma el
    /// almacén.
    fn keys_for(&self, log: &Id32, device: &DeviceId) -> Result<bool> {
        if self.versions.lock().unwrap().get(device).is_some_and(|v| *v >= KEYS_VERSION) {
            return Ok(true);
        }
        let store = self.store();
        let mut people = store.recipients(log, &self.me)?;
        people.push(self.me);
        for person in &people {
            if store.has_revoked(person)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Guarda lo que otros dicen de qué equipos son de quién, y se lo pasa a
    /// quien le interese.
    fn learn_claims(&self, peer: &Peer, claims: Vec<SignedClaim>, out: &Outbox) -> Result<()> {
        let mut new = Vec::new();
        let mut moved = Vec::new();
        let mut mine = false;
        // Si me faltaba una clave para leer algo de lo que me dio este equipo.
        let mut missed = false;
        let online = self.people_online();
        for claim in claims.into_iter().take(CLAIMS_BATCH) {
            let Some(body) = claim.claim() else { continue };
            let person = *body.person();
            let learned = {
                let mut store = self.store();
                if !store.claims_welcome(&body, &peer.person, &self.me, &online)? {
                    continue;
                }
                store.learn_claim(&claim, &self.me, &peer.person)?
            };
            match learned {
                Learned::New { gone, author } => {
                    mine |= person == self.me;
                    let asked = self.asked_profiles.lock().unwrap();
                    missed |= asked.contains(&(peer.device, person))
                        || author.is_some_and(|a| asked.contains(&(peer.device, a.0)));
                    drop(asked);
                    new.push(claim.id());
                    // Se corta con el equipo que esa persona da de baja. Si
                    // se presentó como de otra, no es asunto suyo.
                    if let Some(device) = gone {
                        let now = now_ms();
                        let mut gone = self.recent_gone.lock().unwrap();
                        gone.retain(|_, at| now.saturating_sub(*at) < GONE_NEWS_MS);
                        gone.insert(person, now);
                        drop(gone);
                        self.cut_off(&person, &device);
                        moved.push((person, device));
                    }
                }
                Learned::Conflict if person == self.me => {
                    warn!("alguien con mis claves presentó otra clave principal para mi cuenta");
                }
                Learned::Conflict => warn!("otra clave principal para alguien que ya tenía una"),
                _ => {}
            }
        }
        if new.is_empty() {
            return Ok(());
        }
        if missed {
            self.catch_up(peer, out)?;
        }
        self.share_claims(&new, &moved, Some(peer.device))?;
        if mine || !moved.is_empty() {
            self.share_all_invites()?;
        }
        if mine {
            self.settle_profile()?;
        }
        if !moved.is_empty() {
            self.ask_invites(&moved)?;
            // Si otro equipo suyo no la sabía, lo del primero quedó esperando.
            for (person, device) in &moved {
                if *device == DeviceId::first_of(person) && self.store().wary(person)? {
                    for (peer, out) in self.links_of(person) {
                        self.catch_up(&peer, &out)?;
                    }
                }
            }
            // De quien se vuelve a ver un perfil anterior, su foto.
            self.request_blobs(&peer.device)?;
        }
        self.emit(NodeEvent::Changed);
        Ok(())
    }

    /// He olvidado las invitaciones que conocía un equipo dado de baja, y
    /// puede que algún miembro ya me hubiera dado las buenas. Con un resumen
    /// completo, detrás de la baja que acabo de pasarles, me las dan otra vez.
    fn ask_invites(&self, moved: &[(Id32, DeviceId)]) -> Result<()> {
        if !moved.iter().any(|(person, _)| *person == self.me) {
            return Ok(());
        }
        let peers: Vec<Peer> = self
            .conns
            .lock()
            .unwrap()
            .iter()
            .filter_map(|(device, links)| {
                Some(Peer {
                    device: *device,
                    person: links.first()?.person,
                })
            })
            .collect();
        for peer in peers {
            let store = self.store();
            let mut hosts = false;
            let mut logs = Vec::new();
            for log in store.shared_logs(&peer.person)? {
                hosts |= store.host_of(&log)? == Some(self.device);
                logs.push(store.clock(&log)?);
            }
            drop(store);
            if hosts {
                self.send_device(&peer.device, Msg::Summary { full: true, logs });
            }
        }
        Ok(())
    }

    /// Pasa declaraciones recién conocidas a quien le interesen.
    fn share_claims(
        &self,
        new: &[Id32],
        moved: &[(Id32, DeviceId)],
        from: Option<DeviceId>,
    ) -> Result<()> {
        let others: Vec<Peer> = self
            .conns
            .lock()
            .unwrap()
            .iter()
            .filter_map(|(device, links)| {
                Some(Peer {
                    device: *device,
                    person: links.first()?.person,
                })
            })
            .filter(|p| Some(p.device) != from && !moved.contains(&(p.person, p.device)))
            .collect();
        for other in others {
            if self.knows_claims(&other.device) {
                let mut claims = self.store().claims_for(&other.person, &self.me)?;
                claims.retain(|c| new.contains(&c.id()));
                for batch in claims.chunks(CLAIMS_BATCH) {
                    self.send_device(&other.device, Msg::Claims(batch.to_vec()));
                }
                // Con la baja deja de verse el perfil de ese equipo: va detrás
                // el que vale, si ya lo tengo.
                if !claims.is_empty() && !moved.is_empty() {
                    let mut profiles = self.store().device_profiles_for(&other.person, &self.me)?;
                    profiles.retain(|(person, _)| moved.iter().any(|(p, _)| p == person));
                    let profiles: Vec<_> = profiles.into_iter().map(|(_, p)| p).collect();
                    for batch in profiles.chunks(PROFILE_BATCH) {
                        self.send_device(&other.device, Msg::DeviceProfiles(batch.to_vec()));
                    }
                }
            }
        }
        Ok(())
    }

    /// Pasa el perfil nuevo de alguien a sus otros equipos, que no siempre
    /// están conectados entre sí. Si acaba de dar uno de baja, también a quien
    /// comparta algo con él: puede que se haya quedado sin ver su nombre.
    fn pass_profile(&self, person: &Id32, p: &DeviceProfile, from: &DeviceId) -> Result<()> {
        let news = self
            .recent_gone
            .lock()
            .unwrap()
            .get(person)
            .is_some_and(|at| now_ms().saturating_sub(*at) < GONE_NEWS_MS);
        let others: Vec<Peer> = {
            let conns = self.conns.lock().unwrap();
            conns
                .iter()
                .filter_map(|(device, links)| Some(Peer { device: *device, person: links.first()?.person }))
                .filter(|o| o.device != *from && (news || o.person == *person))
                .collect()
        };
        for other in others {
            if self.knows_claims(&other.device)
                && (other.person == *person
                    || self.store().people_for(&other.person, &self.me)?.contains(person))
            {
                self.send_device(&other.device, Msg::DeviceProfiles(vec![p.clone()]));
            }
        }
        Ok(())
    }

    /// Da a mi cuenta su clave principal y lo cuenta a los demás. La cuenta
    /// sigue llamándose igual, y este equipo firma como siempre.
    fn adopt_root(&self, root: &Root) -> Result<()> {
        if self.me != self.device.0 {
            return Err(Error::Forbidden);
        }
        let me = Signer {
            sk: &self.sk,
            pq: &self.pq,
        };
        let claim = SignedClaim::root(me, root);
        match self.store().adopt_claim(&claim, &self.me)? {
            Learned::New { .. } => {}
            Learned::Known => return Ok(()),
            _ => return Err(Error::Forbidden),
        }
        self.share_claims(&[claim.id()], &[], None)?;
        self.write_owner_roots()
    }

    /// Mi autor en los registros: el de este equipo.
    fn author(&self) -> AuthorId {
        By::new(&self.me, self.device, self.pq.public()).map_or(AuthorId::first_of(&self.me), |by| by.author())
    }

    /// Marca como al día los servidores de `logs` en los que ya lo estoy:
    /// todos los equipos conectados que los comparten me han dicho qué
    /// tienen, ninguno tiene algo que yo no tenga y al menos uno tiene algo.
    /// Fiarse de uno solo dejaría que uno atrasado, o uno que miente con un
    /// resumen vacío, me diera por al día: con el paso 7, un equipo nuevo del
    /// dueño podría dar órdenes sin conocer lo de los demás. Devuelve si marcó
    /// alguno.
    fn check_caught_up(&self, logs: &[Id32]) -> Result<bool> {
        let online: Vec<(DeviceId, Id32)> = {
            let conns = self.conns.lock().unwrap();
            conns.iter().filter_map(|(device, links)| links.first().map(|l| (*device, l.person))).collect()
        };
        // Los que ya están al día (salen de la lista) y, de ellos, los que
        // marco ahora.
        let mut done = Vec::new();
        let mut marked = false;
        {
            let store = self.store();
            // Qué comparte conmigo cada persona conectada, una vez.
            let mut shares: HashMap<Id32, Vec<Id32>> = HashMap::new();
            for (_, person) in &online {
                if let std::collections::hash_map::Entry::Vacant(slot) = shares.entry(*person) {
                    slot.insert(store.shared_logs(person)?);
                }
            }
            for log in logs {
                if store.is_caught_up(log)? {
                    done.push(*log);
                    continue;
                }
                let told = self.catching.lock().unwrap().get(log).cloned().unwrap_or_default();
                let mut reports = Vec::new();
                for (device, person) in &online {
                    if !shares.get(person).is_some_and(|l| l.contains(log)) {
                        continue;
                    }
                    reports.push(match told.get(device) {
                        None => None,
                        Some(clock) => Some((store.is_behind(log, clock)?, !clock.is_empty())),
                    });
                }
                if caught_up_with(&reports) {
                    store.mark_caught_up(log)?;
                    done.push(*log);
                    marked = true;
                }
            }
        }
        if !done.is_empty() {
            let mut catching = self.catching.lock().unwrap();
            for log in &done {
                catching.remove(log);
            }
        }
        Ok(marked)
    }

    /// En cada servidor que creé, mi `OwnerRoot`, una vez: desde ahí borrar
    /// y ceder piden las palabras.
    fn write_owner_roots(&self) -> Result<()> {
        let due = self.store().owner_roots_due(&self.device)?;
        for log in due {
            self.ensure_owner_root(&log)?;
        }
        // Al ponerse al día, también las expulsiones sin lista de la versión
        // anterior: cuanto antes lleven lista, antes deja de contar lo que el
        // expulsado firme con la hora atrasada.
        let stale = self.store().stale_to_resign(&self.me)?;
        for (log, payload) in stale {
            if let Err(e) = self.publish(log, payload) {
                warn!("no se pudo volver a firmar una expulsión de {}: {e}", hex(&log));
            }
        }
        Ok(())
    }

    fn ensure_owner_root(&self, log: &Id32) -> Result<()> {
        if self.store().has_owner_root(log, &self.me)? {
            return Ok(());
        }
        let claim = self.store().root_claim(&self.me)?.ok_or(Error::Invalid("aún no has apuntado tus 12 palabras"))?;
        self.publish(*log, Payload::OwnerRoot { claim })
    }

    /// Personas con algún equipo conectado.
    fn people_online(&self) -> HashSet<Id32> {
        let conns = self.conns.lock().unwrap();
        conns.values().flatten().map(|l| l.person).collect()
    }

    /// Vuelve a preguntar qué equipos tiene alguien y cuáles ha dado de baja.
    /// Lo que me dijeran cuando no teníamos nada que ver pudo descartarse.
    fn ask_about(&self, people: &[Id32], peer: &Peer, out: &Outbox) {
        if self.knows_claims(&peer.device) {
            for batch in people.chunks(256) {
                let _ = out.send(Msg::ProfileRequest(batch.to_vec()));
            }
        }
    }

    /// Lo mismo, a los equipos de esa persona que estén conectados.
    fn ask_themselves(&self, person: &Id32) {
        for (peer, out) in self.links_of(person) {
            self.ask_about(&[*person], &peer, &out);
        }
    }

    /// Los equipos conectados de una persona.
    fn links_of(&self, person: &Id32) -> Vec<(Peer, Outbox)> {
        let conns = self.conns.lock().unwrap();
        conns
            .iter()
            .filter_map(|(device, links)| {
                let link = links.first().filter(|l| l.person == *person)?;
                Some((Peer { device: *device, person: *person }, link.out.clone()))
            })
            .collect()
    }

    /// Corta con un equipo que ya no habla por esa persona.
    fn cut_off(&self, person: &Id32, device: &DeviceId) {
        let conns = self.conns.lock().unwrap();
        for link in conns.get(device).into_iter().flatten() {
            if link.person == *person {
                link.conn.close(0u32.into(), b"equipo");
            }
        }
    }

    /// Si ese equipo me ha dado eventos hace muy poco, o se los acabo de pedir.
    fn busy_giving(&self, device: &DeviceId) -> bool {
        self.given.lock().unwrap().get(device).is_some_and(|t| t.elapsed() < QUIET)
    }

    /// A quién toca pedirle lo que falta: lleva `quiet` sin mandarme nada y lo
    /// que me dio en vivo sigue sin entrar.
    fn late_due(&self, quiet: Duration) -> Result<Vec<(DeviceId, LogClock)>> {
        let due: Vec<_> = {
            let (mut late, given) = (self.late.lock().unwrap(), self.given.lock().unwrap());
            late.extract_if(|(device, _), _| given.get(device).is_none_or(|t| t.elapsed() >= quiet)).collect()
        };
        let store = self.store();
        let mut out = Vec::new();
        for ((device, log), seqs) in due {
            for (author, seq) in seqs {
                if store.author_seq(&log, &author)? < seq {
                    out.push((device, store.clock(&log)?));
                    break;
                }
            }
        }
        Ok(out)
    }

    /// A quién mandar entero un servidor que no mencionó: han pasado `wait`
    /// desde entonces y los dos seguimos dentro.
    fn owed_due(&self, wait: Duration) -> Result<Vec<(DeviceId, Vec<SignedEvent>)>> {
        let due: Vec<_> = self.owed.lock().unwrap().extract_if(|_, (_, since)| since.elapsed() >= wait).collect();
        let store = self.store();
        let mut out = Vec::new();
        for ((device, log), (person, _)) in due {
            let both = store.is_member(&log, &self.me)? && store.is_member(&log, &person)?;
            if both && store.speaks_for(&device, &person)? {
                out.push((device, store.events_after(&log, &[])?));
            }
        }
        Ok(out)
    }

    /// Apunta que dejé pasar un evento de esa persona por no tener su clave.
    fn skipped(&self, author: Id32) {
        let mut authors = self.unread_keys.lock().unwrap();
        if authors.len() < MAX_SKIPPED {
            authors.insert(author);
        }
    }

    /// Si pude dejar pasar algo de esa persona. Con la lista llena no se sabe:
    /// entonces, sí.
    fn had_skipped(&self, author: &Id32) -> bool {
        let mut authors = self.unread_keys.lock().unwrap();
        let full = authors.len() >= MAX_SKIPPED;
        authors.remove(author) || full
    }

    /// Pide otra vez lo que me falta de lo que compartimos.
    fn catch_up(&self, peer: &Peer, out: &Outbox) -> Result<()> {
        let store = self.store();
        let logs = store
            .shared_logs(&peer.person)?
            .iter()
            .map(|log| store.clock(log))
            .collect::<Result<Vec<_>>>()?;
        let _ = out.send(Msg::Summary { full: false, logs });
        Ok(())
    }

    /// Con qué me presento: nada si este equipo es el primero de mi cuenta.
    fn introduction(&self) -> Result<Option<Msg>> {
        if self.me == self.device.0 {
            return Ok(None);
        }
        let claims = self.store().claims_for(&self.me, &self.me)?;
        let find = |ok: &dyn Fn(&Claim) -> bool| {
            claims.iter().find(|c| c.claim().is_some_and(|c| *c.person() == self.me && ok(&c)))
        };
        let root = find(&|c| matches!(c, Claim::Root { .. }));
        let device =
            find(&|c| matches!(c, Claim::Device { device, .. } if *device == self.device));
        Ok(root.zip(device).map(|(root, device)| Msg::Iam {
            person: self.me,
            root: root.clone(),
            device: device.clone(),
        }))
    }

    /// Lo que lleva un código que nombra a `person`: sus equipos, empezando
    /// por `lead`. `mine` es mi dirección.
    fn who(&self, person: &Id32, lead: DeviceId, mine: &EndpointAddr) -> Option<Who> {
        let store = self.store();
        let pq = if *person == self.device.0 {
            pq_pin(self.pq.public())
        } else {
            pq_pin(&store.pq_key(person).ok()??)
        };
        let mut devices = store.devices_of(person).ok()?;
        devices.sort_by_key(|d| *d != lead);
        let addr = |device: &DeviceId| {
            if *device == self.device {
                return Some(mine.clone());
            }
            let saved = store.addr(device).ok()??;
            postcard::from_bytes::<EndpointAddr>(&saved).ok()
        };
        let first = DeviceId::first_of(person);
        let mut who = Who {
            person: *person,
            pq,
            first: None,
            card: store.card(person).ok()?.map(|(root, sig)| Card { root, sig }),
            via: Vec::new(),
            gone: store.gone(person).ok()?,
        };
        for device in devices {
            if device == first {
                // Aunque no sepa dónde está: sin él, otros creerían que ya
                // no es suyo.
                who.first = addr(&device)
                    .or_else(|| Some(EndpointAddr::new(PublicKey::from_bytes(person).ok()?)));
            } else if who.via.len() < MAX_VIA {
                who.via.extend(addr(&device));
            }
        }
        Some(who)
    }

    /// Lo que llevan mis códigos.
    async fn my_code(&self) -> Who {
        let mine = self.dialable_addr().await;
        self.who(&self.me, self.device, &mine).unwrap_or_else(|| Who {
            person: self.me,
            pq: pq_pin(self.pq.public()),
            first: Some(mine),
            card: None,
            via: Vec::new(),
            gone: None,
        })
    }

    /// Apunta lo que dice un código de una persona. Falso si contradice lo
    /// que ya sabía de ella.
    fn learn_code(&self, store: &mut Store, who: &Who) -> Result<bool> {
        if !store.set_pq_pin(&who.person, &who.pq)? {
            return Ok(false);
        }
        // Antes que la principal: con ella ya no sería una desconocida.
        if who.first.is_none() {
            store.beware_first(&who.person, who.gone.as_ref(), &self.me)?;
        }
        if let Some(card) = &who.card
            && !store.set_root_pin(&who.person, &card.root)?
        {
            return Ok(false);
        }
        // Las direcciones van aparte de las que ya sé y no las sustituyen: un
        // código puede ser viejo, o llevar alguna que no es suya.
        let addrs: Vec<_> = who
            .addrs()
            .map(|a| (DeviceId(*a.id.as_bytes()), encode_addr(a)))
            .collect();
        store.set_hints(&who.person, &addrs)?;
        Ok(true)
    }

    /// Atiende unos eventos que me da alguien. `met` son las personas con las
    /// que por ellos empiezo a tener algo que ver.
    fn ingest_all(
        &self,
        peer: &Peer,
        events: Vec<SignedEvent>,
        live: bool,
        out: &Outbox,
    ) -> Result<()> {
        let mut met = Vec::new();
        // Las órdenes de la tanda se recalculan una vez, al acabarla.
        self.store().begin_batch();
        let done = events
            .into_iter()
            .try_for_each(|raw| self.ingest_remote(peer, raw, live, &mut met, out));
        let batch = self.store().end_batch(&self.me);
        self.after_batch(batch, peer.device)?;
        met.retain(|who| self.store().related(who, &self.me).unwrap_or(false));
        self.ask_met(&met, peer, out);
        // Donde se hizo sitio y antes no cupo algo, se le vuelve a pedir.
        let room: Vec<Id32> = self.room.lock().unwrap().drain().collect();
        for log in room {
            if self.store().take_refused(&log) {
                let clock = self.store().clock(&log)?;
                let _ = out.send(Msg::Summary {
                    full: false,
                    logs: vec![clock],
                });
            }
        }
        done
    }

    /// Pregunta por gente con la que acabo de empezar a tener algo que ver por
    /// lo que me contó `peer`.
    fn ask_met(&self, met: &[Id32], peer: &Peer, out: &Outbox) {
        if self.knows_claims(&peer.device) {
            self.ask_about(met, peer, out);
        } else if !met.is_empty() {
            // Él no sabe nada de equipos ni de bajas: a todos los demás.
            let links: Vec<_> = {
                let conns = self.conns.lock().unwrap();
                let first = |(device, links): (&DeviceId, &Vec<Arc<Link>>)| {
                    let link = links.first()?;
                    Some((Peer { device: *device, person: link.person }, link.out.clone()))
                };
                conns.iter().filter_map(first).collect()
            };
            for (other, out) in links {
                self.ask_about(met, &other, &out);
            }
        }
    }

    fn ingest_remote(
        &self,
        peer: &Peer,
        raw: SignedEvent,
        live: bool,
        met: &mut Vec<Id32>,
        out: &Outbox,
    ) -> Result<()> {
        let Some(event) = Event::verify(raw) else {
            debug!("evento con firma no válida de {}", hex(&peer.person));
            return Ok(());
        };
        // La firma post-cuántica se comprueba con la clave que el autor
        // publicó en su perfil. Si aún no la conozco, pido el perfil y el
        // evento volverá a llegar al sincronizar.
        let author = event.person();
        let key = self.store().event_pq_key(&event)?;
        match key {
            Some(key) => {
                if !event.pq_ok(&key) {
                    self.skipped(event.body.author.0);
                    debug!("evento con firma post-cuántica no válida de {}", hex(&peer.person));
                    return Ok(());
                }
            }
            None => {
                self.skipped(event.body.author.0);
                if self.asked_profiles.lock().unwrap().insert((peer.device, event.body.author.0)) {
                    let _ = out.send(Msg::ProfileRequest(vec![author]));
                }
                return Ok(());
            }
        }
        // Con quién puede empezar aquí mi relación: quien entra en un
        // servidor o quien me escribe por primera vez.
        let who = match &event.body.payload {
            Payload::MemberAdd { member } => *member,
            _ => author,
        };
        let (result, stranger) = {
            let mut store = self.store();
            let stranger = !store.related(&who, &self.me)?;
            let result = store.ingest(&event, &self.me, now_ms())?;
            if matches!(result, Ingest::Applied(_)) && live && peer.device == event.device() {
                store.note_late(&event.id, &event.body.log, event.body.ts)?;
            }
            (result, stranger)
        };
        match result {
            Ingest::Applied(applied) => {
                self.after_applied(&event, &applied, Some(peer.device))?;
                // También al ponerme al día: sus declaraciones llegan antes
                // que los eventos, cuando aún no la conocía. Si ya tengo
                // relación se mira al acabar la tanda, con las órdenes ya
                // recalculadas.
                if stranger && !met.contains(&who) {
                    met.push(who);
                }
            }
            // Solo se pide ponerse al día ante un evento en vivo; así una
            // respuesta de sincronización nunca provoca otra en bucle.
            Ingest::Held { last } => self.hold(peer, &event, last, out)?,
            // Si aún me está mandando lo de antes, pedírselo sería recibirlo
            // todo otra vez: se mira cuando acabe.
            Ingest::NotReady if live && self.busy_giving(&peer.device) => {
                let b = &event.body;
                let mut late = self.late.lock().unwrap();
                let seqs = late.entry((peer.device, b.log)).or_default();
                let seq = seqs.entry(b.author).or_default();
                *seq = b.seq.max(*seq);
                self.late_kick.notify_one();
            }
            Ingest::NotReady if live => {
                self.given.lock().unwrap().insert(peer.device, Instant::now());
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

    /// Aparta un evento de un equipo dado de baja hasta tener, de quien me lo
    /// da, todos los que faltan hasta el corte. Si cuadran con la huella, se
    /// los vuelvo a pedir y ya entran; si no, se olvidan. Cada cual responde
    /// de lo que da: uno que mienta no estropea lo que dé otro.
    fn hold(&self, peer: &Peer, event: &Event, last: u64, out: &Outbox) -> Result<()> {
        let b = &event.body;
        let key = (peer.device, b.log, b.author);
        let run = {
            // En este orden: con el almacén tomado se miran las conexiones, y
            // con ellas tomadas se toca `held`.
            let mut store = self.store();
            let mut held = self.held.lock().unwrap();
            let next = store.author_seq(&b.log, &b.author)? + 1;
            if b.seq == next {
                held.insert(key, (next, Vec::new()));
            }
            let Some((first, ids)) = held.get_mut(&key) else {
                return Ok(());
            };
            if *first != next || b.seq != next + ids.len() as u64 {
                return Ok(());
            }
            ids.push(event.id);
            if b.seq < last {
                return Ok(());
            }
            let ids = held.remove(&key).map(|(_, ids)| ids).unwrap_or_default();
            store.vouch(event, &ids)?
        };
        if run {
            let clock = self.store().clock(&b.log)?;
            let _ = out.send(Msg::Summary {
                full: false,
                logs: vec![clock],
            });
        } else {
            warn!("lo que da {} de un equipo de baja no cuadra", hex(&peer.person));
        }
        Ok(())
    }

    fn handle_join(&self, peer: &Peer, server: Id32, token: [u8; 16], out: &Outbox) -> Result<()> {
        let (allowed, is_member) = {
            let store = self.store();
            (
                store.invite_ok(&server, &token, now_ms())?
                    && store.is_member(&server, &self.me)?
                    && !store.is_banned(&server, &peer.person)?
                    // A quien la hizo le pudieron quitar el permiso después.
                    && (!store.invites_closed(&server)?
                        || store.can_manage(&server, &store.invite_by(&token)?.unwrap_or(self.me))?)
                    && store
                        .invite_by(&token)?
                        .is_none_or(|by| store.is_member(&server, &by).unwrap_or(false)),
                store.is_member(&server, &peer.person)?,
            )
        };
        if !allowed && !is_member {
            let _ = out.send(Msg::JoinDenied { server });
            return Ok(());
        }
        if !is_member {
            self.store().invite_used(&token)?;
            self.publish(server, Payload::MemberAdd { member: peer.person })?;
        }
        let store = self.store();
        if self.knows_claims(&peer.device) {
            send_claims(out, store.claims_for(&peer.person, &self.me)?);
            send_device_profiles(out, store.device_profiles_for(&peer.person, &self.me)?);
        }
        send_profiles(out, store.profiles_for(&peer.person, &self.me)?);
        self.send_addrs(&store, peer, out)?;
        // Quien vuelve dijo antes hasta dónde tiene: solo lo que le falta.
        let theirs = self.offered.lock().unwrap().remove(&(peer.device, server));
        let theirs = theirs.filter(|o| is_member || !o.member).map(|o| o.clock).unwrap_or_default();
        send_events(out, store.events_after(&server, &theirs)?);
        // Detrás, lo que tengo: al recibirlo con todo lo anterior ya
        // guardado, quien entra sabe que se ha puesto al día.
        let _ = out.send(Msg::Summary { full: false, logs: vec![store.clock(&server)?] });
        Ok(())
    }

    /// Apunta la conexión, si ese equipo sigue siendo de quien era al
    /// empezar a saludar y no está de baja. Todo con el almacén tomado: o la
    /// baja se ve aquí, o quien la aprenda ve la conexión y la corta.
    fn register(&self, peer: Peer, link: Arc<Link>) -> bool {
        let store = self.store();
        if !allowed(&store, &peer) {
            return false;
        }
        let mut conns = self.conns.lock().unwrap();
        // Se avisa de que llega la persona, no cada uno de sus equipos.
        let first = !conns.values().flatten().any(|l| l.person == peer.person);
        // Un equipo es de una persona a la vez: si antes se presentó como de
        // otra, aquello se acabó.
        if let Some(links) = conns.get_mut(&peer.device) {
            links.retain(|l| {
                let same = l.person == peer.person;
                if !same {
                    l.conn.close(0u32.into(), b"equipo");
                }
                same
            });
            if links.is_empty() {
                self.forget_device(&peer.device);
            }
        }
        // La más reciente va delante, que es por donde se envía: si la otra
        // parte se reinició (o se recargó su pestaña), la vieja ya no lleva
        // a nadie aunque aún no haya caducado.
        conns.entry(peer.device).or_default().insert(0, link);
        drop(conns);
        drop(store);
        if first {
            self.emit(NodeEvent::PeerStatus {
                peer: hex(&peer.person),
                online: true,
            });
        }
        true
    }

    /// Si ese equipo sigue siendo de quien era al conectar y no está de baja.
    fn still(&self, peer: &Peer) -> bool {
        allowed(&self.store(), peer)
    }

    fn unregister(&self, peer: &Peer, id: u64) {
        let device = &peer.device;
        let mut conns = self.conns.lock().unwrap();
        let Some(list) = conns.get_mut(device) else {
            return;
        };
        list.retain(|l| l.id != id);
        let last = list.is_empty();
        let left = !list.iter().any(|l| l.person == peer.person);
        if last {
            conns.remove(device);
            self.forget_device(device);
        }
        let online = conns.values().flatten().any(|l| l.person == peer.person);
        drop(conns);
        if !online {
            self.emit(NodeEvent::PeerStatus {
                peer: hex(&peer.person),
                online: false,
            });
        }
        if last {
            self.check_downloads(Some(device));
        }
        // Si hablaba con otro de sus equipos, sigue en la llamada.
        let here = left && {
            let voice = self.voice.lock().unwrap();
            voice
                .peers
                .get(&peer.person)
                .is_some_and(|p| p.device == *device)
        };
        if here {
            self.voice_gone(&peer.person);
        }
    }

    /// Lo que apunté de un equipo mientras estaba conectado.
    fn forget_device(&self, device: &DeviceId) {
        self.versions.lock().unwrap().remove(device);
        // Lo que me dijo tener ya no cuenta para saber si estoy al día.
        self.catching.lock().unwrap().retain(|_, told| {
            told.remove(device);
            !told.is_empty()
        });
        self.held.lock().unwrap().retain(|(from, ..), _| from != device);
        self.told.lock().unwrap().retain(|(to, _), _| to != device);
        // Si vuelve, quizá sea en nombre de otro: que pida otra vez.
        self.key_waiting.lock().unwrap().retain(|_, waiters| {
            waiters.remove(device);
            !waiters.is_empty()
        });
        self.waiting.lock().unwrap().retain(|_, waiters| {
            waiters.retain(|w| w != device);
            !waiters.is_empty()
        });
        self.activity.lock().unwrap().remove(device);
        self.asked.lock().unwrap().retain(|(p, _)| p != device);
        self.asked_keys.lock().unwrap().retain(|(p, _)| p != device);
        self.asked_profiles.lock().unwrap().retain(|(p, _)| p != device);
        self.offered.lock().unwrap().retain(|(p, _), _| p != device);
        self.given.lock().unwrap().remove(device);
        self.late.lock().unwrap().retain(|(p, _), _| p != device);
        self.owed.lock().unwrap().retain(|(p, _), _| p != device);
    }
}

/// Envía perfiles en lotes: con sus claves y firmas post-cuánticas ocupan
/// varios kilobytes cada uno.
fn send_profiles(out: &Outbox, profiles: Vec<SignedProfile>) {
    for batch in profiles.chunks(PROFILE_BATCH) {
        let _ = out.send(Msg::Profiles(batch.to_vec()));
    }
}

fn send_device_profiles(out: &Outbox, profiles: Vec<(Id32, DeviceProfile)>) {
    let profiles: Vec<DeviceProfile> = profiles.into_iter().map(|(_, p)| p).collect();
    for batch in profiles.chunks(PROFILE_BATCH) {
        let _ = out.send(Msg::DeviceProfiles(batch.to_vec()));
    }
}

fn allowed(store: &Store, peer: &Peer) -> bool {
    store.speaks_for(&peer.device, &peer.person).unwrap_or(false)
}

fn send_claims(out: &Outbox, claims: Vec<SignedClaim>) {
    for batch in claims.chunks(CLAIMS_BATCH) {
        let _ = out.send(Msg::Claims(batch.to_vec()));
    }
}

/// Hasta dónde tiene un servidor un equipo que puede pedir entrar en él.
struct Offered {
    /// Era miembro y lo dijo al saludar: solo vale mientras lo siga siendo.
    member: bool,
    clock: Vec<(AuthorId, u64)>,
}

/// Pide entrar en un servidor. Si ya estuve y lo tengo guardado, delante va
/// hasta dónde: quien me deja entrar me manda solo lo que falta, en vez del
/// historial entero, que puede tardar minutos y retrasa todo lo demás. Las
/// versiones que no lo esperan no hacen caso y lo mandan entero.
fn ask_join(store: &Store, server: Id32, token: [u8; 16], out: &Outbox) -> Result<()> {
    if store.log_info(&server)?.is_some() {
        let _ = out.send(Msg::Summary { full: false, logs: vec![store.clock(&server)?] });
    }
    let _ = out.send(Msg::Join { server, token });
    Ok(())
}

/// Envía eventos troceados en lotes de tamaño razonable.
/// Si estoy al día con un servidor según lo que me han dicho los equipos
/// conectados que lo comparten. De cada uno: `None` si aún no me ha dicho
/// nada; si no, si va por delante de mí y si tiene algo. Hace falta que todos
/// lo hayan dicho, que ninguno vaya por delante y que alguno tenga algo.
fn caught_up_with(reports: &[Option<(bool, bool)>]) -> bool {
    reports.iter().all(|r| matches!(r, Some((false, _)))) && reports.iter().any(|r| matches!(r, Some((_, true))))
}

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
                Ok(conn) => run_conn(inner, conn, None).await,
                Err(e) => debug!("conexión entrante fallida: {e}"),
            }
        });
    }
}

/// Mantiene conexión con todos los usuarios conocidos, reintentando cada
/// cierto tiempo con los que no están.
/// A qué juega una persona, en el equipo que sea.
fn playing_of<'a>(
    activity: &'a HashMap<DeviceId, (Id32, Playing)>,
    person: &Id32,
) -> Option<&'a Playing> {
    activity
        .values()
        .filter(|(who, _)| who == person)
        .map(|(_, playing)| playing)
        .max_by_key(|playing| playing.since)
}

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

/// Tras actualizar, rehace el contenido de antes con la regla nueva, por
/// tandas y soltando el almacén entre una y otra.
async fn redo_loop(inner: Arc<Inner>) {
    // Que antes se vea la lista: compiten por el mismo almacén.
    rt::sleep(Duration::from_secs(3)).await;
    let mut skip = HashSet::new();
    let mut some = false;
    while !inner.endpoint.is_closed() {
        let more = inner.store().redo_step(&mut skip);
        match more {
            Ok(true) => some = true,
            Ok(false) => break,
            Err(e) => {
                warn!("no se pudo rehacer el contenido de antes: {e}");
                break;
            }
        }
        rt::sleep(Duration::from_millis(50)).await;
    }
    if some {
        inner.emit(NodeEvent::Changed);
    }
}

/// Pide lo que falta a quien ya acabó de mandarme lo anterior, y manda los
/// servidores enteros que se dejaron para cuando se supiera si sigo en ellos.
async fn late_loop(inner: Arc<Inner>) {
    while !inner.endpoint.is_closed() {
        let waiting = !inner.late.lock().unwrap().is_empty() || !inner.owed.lock().unwrap().is_empty();
        if waiting {
            rt::sleep(Duration::from_secs(1)).await;
            match inner.late_due(QUIET) {
                Ok(due) => {
                    for (device, clock) in due {
                        inner.given.lock().unwrap().insert(device, Instant::now());
                        inner.send_device(&device, Msg::Summary { full: false, logs: vec![clock] });
                    }
                }
                Err(e) => warn!("no se pudo mirar qué falta por llegar: {e}"),
            }
            match inner.owed_due(OWED_WAIT) {
                Ok(due) => {
                    for (device, events) in due {
                        let link = inner.conns.lock().unwrap().get(&device).and_then(|c| c.first().cloned());
                        if let Some(link) = link {
                            send_events(&link.out, events);
                        }
                    }
                }
                Err(e) => warn!("no se pudo mandar un servidor que faltaba: {e}"),
            }
        } else {
            tokio::select! {
                _ = inner.late_kick.notified() => {}
                _ = rt::sleep(RECONNECT_EVERY) => {}
            }
        }
    }
}

async fn connect_loop(inner: Arc<Inner>) {
    while !inner.endpoint.is_closed() {
        let known = inner.store().known_peers(&inner.me).unwrap_or_default();
        // Un mismo equipo lo pueden dar por suyo varias personas: vale que
        // conteste como cualquiera de ellas.
        let mut devices: HashMap<DeviceId, Vec<Id32>> = HashMap::new();
        for (person, device) in known {
            if device != inner.device {
                devices.entry(device).or_default().push(person);
            }
        }
        for (device, people) in devices {
            if inner.device_online(&device) || !inner.dialing.lock().unwrap().insert(device) {
                continue;
            }
            let inner = inner.clone();
            rt::spawn(async move {
                dial(&inner, device, people).await;
                inner.dialing.lock().unwrap().remove(&device);
            });
        }
        inner.check_downloads(None);
        let due = inner.store().show_due_profiles(now_ms());
        match due {
            Ok(people) if people.is_empty() => {}
            Ok(people) => {
                if people.contains(&inner.me)
                    && let Err(e) = inner.settle_profile()
                {
                    warn!("no se pudo poner al día mi perfil: {e}");
                }
                inner.emit(NodeEvent::Changed);
            }
            Err(e) => warn!("no se pudo mirar qué perfiles toca enseñar: {e}"),
        }
        // Lo que esperaba a su hora y ya le ha llegado. Si lo siguiente
        // vence antes de la próxima vuelta, se despierta entonces.
        let wait = match inner.wake_due() {
            Ok(Some(due)) => {
                // Al menos un segundo: no da vueltas sin parar.
                Duration::from_millis(due.saturating_sub(now_ms())).clamp(Duration::from_secs(1), RECONNECT_EVERY)
            }
            Ok(None) => RECONNECT_EVERY,
            Err(e) => {
                warn!("no se pudo aplicar lo que esperaba a su hora: {e}");
                RECONNECT_EVERY
            }
        };
        tokio::select! {
            _ = inner.kick.notified() => {}
            _ = rt::sleep(wait) => {}
        }
    }
}

/// Llama a un equipo que creo de alguna de esas personas, a la vez donde lo
/// vi la última vez y donde decían sus códigos. Conteste donde conteste, la
/// conexión demuestra que tiene esa clave.
async fn dial(inner: &Arc<Inner>, peer: DeviceId, people: Vec<Id32>) {
    let Ok(id) = PublicKey::from_bytes(&peer.0) else {
        return;
    };
    let mut addr = EndpointAddr::new(id);
    {
        let store = inner.store();
        let saved = store.addr(&peer).ok().flatten();
        let hints = people.iter().filter_map(|p| store.hint(p, &peer).ok().flatten());
        for data in saved.into_iter().chain(hints) {
            if let Ok(other) = postcard::from_bytes::<EndpointAddr>(&data)
                && other.id == id
            {
                addr.addrs.extend(other.addrs);
            }
        }
    }
    match rt::timeout(DIAL_TIMEOUT, inner.endpoint.connect(addr, ALPN)).await {
        Ok(Ok(conn)) => run_conn(inner.clone(), conn, Some(people)).await,
        Ok(Err(e)) => debug!("no se pudo conectar con {peer:?}: {e}"),
        Err(_) => debug!("tiempo agotado conectando con {peer:?}"),
    }
}

/// Lo primero que dice quien conecta, hasta su versión incluida.
struct Opening {
    person: Id32,
    /// Lo que hay que atender en cuanto quede apuntada la conexión.
    msgs: Vec<Msg>,
}

/// Averigua de quién es el equipo con el que hablo. `None` si hay que colgar.
/// Hasta entonces no se le cuenta ni se le admite nada más.
async fn identify(
    inner: &Inner,
    device: &DeviceId,
    recv: &mut RecvStream,
    open: &mut Stream,
) -> Option<Opening> {
    let mut msgs = Vec::new();
    let mut iam = None;
    loop {
        match read_msg(recv, open).await {
            Ok(Some(Msg::Iam { person, root, device })) if iam.is_none() => {
                iam = Some((person, root, device));
            }
            Ok(Some(Msg::Iam { .. })) => return None,
            Ok(Some(msg @ Msg::Hello { .. })) if msgs.is_empty() => msgs.push(msg),
            Ok(Some(msg @ Msg::Version(_))) => {
                msgs.push(msg);
                break;
            }
            // Todas las versiones publicadas dicen la suya. Quien no, es la
            // persona de su clave y no entiende nada nuevo.
            Ok(Some(msg)) => {
                msgs.extend([Msg::Version(0), msg]);
                break;
            }
            _ => return None,
        }
    }
    let Some((person, root, cert)) = iam else {
        return Some(Opening { person: device.0, msgs });
    };
    let online = inner.people_online();
    let known = inner.store().introduce(&person, &root, &cert, device, &inner.me, &online);
    match known {
        Ok(true) => Some(Opening { person, msgs }),
        Ok(false) => {
            debug!("{device:?} dice ser de alguien y no lo demuestra");
            None
        }
        Err(e) => {
            warn!("no se pudo mirar de quién es {device:?}: {e}");
            None
        }
    }
}

/// Atiende una conexión hasta que se cierra.
///
/// `expected`: si la abro yo, las personas a las que llamo.
async fn run_conn(inner: Arc<Inner>, conn: Connection, expected: Option<Vec<Id32>>) {
    let dialer = expected.is_some();
    let device = DeviceId(*conn.remote_id().as_bytes());
    if device == inner.device {
        return;
    }
    let introduction = match inner.introduction() {
        Ok(introduction) => introduction,
        Err(e) => {
            warn!("no puedo presentarme a {device:?}: {e}");
            return;
        }
    };
    let (out, mut outbox) = mpsc::unbounded_channel::<Msg>();
    let _ = out.send(Msg::Hello {
        addr: inner.endpoint.addr(),
    });
    if let Some(iam) = introduction {
        let _ = out.send(iam);
    }
    let _ = out.send(Msg::Version(PROTO_VERSION));

    // Quien llama abre el stream; el otro lo acepta al recibir el `Hello`.
    let streams = rt::timeout(HANDSHAKE_TIMEOUT, async {
        if dialer {
            conn.open_bi().await
        } else {
            conn.accept_bi().await
        }
    })
    .await;
    let (mut send, mut recv) = match streams {
        Ok(Ok(s)) => s,
        Ok(Err(e)) => {
            debug!("no se pudo abrir el stream con {device:?}: {e}");
            return;
        }
        Err(_) => {
            debug!("tiempo agotado esperando el stream de {device:?}");
            conn.close(0u32.into(), b"tarde");
            return;
        }
    };

    let keys = rt::timeout(
        HANDSHAKE_TIMEOUT,
        handshake(&mut send, &mut recv, dialer, &inner.device, &device),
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
            debug!("acuerdo de claves fallido con {device:?}: {e}");
            return;
        }
        Err(_) => {
            debug!("tiempo agotado acordando claves con {device:?}");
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

    let opening = rt::timeout(HANDSHAKE_TIMEOUT, identify(&inner, &device, &mut recv, &mut open));
    let Ok(Some(Opening { person, msgs })) = opening.await else {
        writer.abort();
        conn.close(0u32.into(), b"quien");
        return;
    };
    let peer = Peer { device, person };
    if let Some(expected) = expected {
        // Un código decía que aquí estaba alguien que no está.
        for other in expected.iter().filter(|p| **p != person) {
            if let Err(e) = inner.store().drop_hint(other, &device) {
                warn!("no se pudo olvidar una dirección: {e}");
            }
        }
        if !expected.contains(&person) {
            writer.abort();
            conn.close(0u32.into(), b"quien");
            return;
        }
    }

    let id = inner.next_conn.fetch_add(1, Ordering::Relaxed);
    let registered = inner.register(
        peer,
        Arc::new(Link {
            id,
            person,
            out: out.clone(),
            conn: conn.clone(),
            voice_tx,
            sent: AtomicU64::new(0),
            video_pending: AtomicUsize::new(0),
            video_skip: [AtomicBool::new(true), AtomicBool::new(true)],
        }),
    );
    // Un equipo dado de baja no entra: ni recibe ni da nada.
    if !registered {
        writer.abort();
        conn.close(0u32.into(), b"baja");
        return;
    }
    // Puede ser la primera vez que este equipo sabe que no es el único mío.
    if person == inner.me
        && let Err(e) = inner.settle_profile()
    {
        warn!("no se pudo poner al día mi perfil: {e}");
    }
    // Al volver a conectar, lo que esperaba a su hora y ya le llegó: la
    // pestaña pudo estar dormida y el temporizador no saltar.
    if let Err(e) = inner.wake_due() {
        warn!("no se pudo aplicar lo que esperaba a su hora: {e}");
    }
    // Su versión va delante: con ella salen las cuentas que le interesan,
    // sin las que no entendería lo demás.
    for msg in msgs.iter().filter(|m| matches!(m, Msg::Hello { .. } | Msg::Version(_))) {
        if let Err(e) = inner.handle(&peer, msg.clone(), &out) {
            warn!("error atendiendo a {device:?}: {e}");
        }
    }
    if let Err(e) = inner.greet(&peer, &out) {
        warn!("error preparando la conexión con {device:?}: {e}");
    }
    if let Err(e) = inner
        .fetch_wanted(&peer)
        .and_then(|_| inner.voice_hello(&peer))
    {
        warn!("error preparando la conexión con {device:?}: {e}");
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

    for msg in msgs {
        if !matches!(msg, Msg::Hello { .. } | Msg::Version(_))
            && let Err(e) = inner.handle(&peer, msg, &out)
        {
            warn!("error atendiendo a {device:?}: {e}");
        }
    }
    loop {
        match read_msg(&mut recv, &mut open).await {
            Ok(Some(msg)) => {
                // Cortar la conexión no deshace lo que ya había llegado.
                if !inner.still(&peer) {
                    break;
                }
                match msg {
                    // La versión se dice una vez: responder cuesta mucho más
                    // que repetirla.
                    Msg::Version(_) => continue,
                    // Ya sé con quién hablo, y eso no cambia.
                    Msg::Iam { .. } => break,
                    _ => {}
                }
                if let Err(e) = inner.handle(&peer, msg, &out) {
                    warn!("error atendiendo a {device:?}: {e}");
                }
            }
            Ok(None) => break,
            Err(e) => {
                debug!("conexión con {device:?} interrumpida: {e}");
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
    fn state(&self, device: DeviceId) -> PeerVoice {
        PeerVoice {
            device,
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

#[cfg(test)]
mod baja_tests {
    use super::*;
    use crate::{account::Root, event::Event};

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
        node.set_name(name).unwrap();
        node
    }

    async fn eventually(what: &str, check: impl Fn() -> bool) {
        for _ in 0..300 {
            if check() {
                return;
            }
            rt::sleep(Duration::from_millis(50)).await;
        }
        panic!("no se cumplió a tiempo: {what}");
    }

    /// Versiones mezcladas: Carla sale con la nueva y Beto, con la
    /// publicada, la readmite sin lista después: vuelve para todos. Y puede
    /// salir y volver otra vez.
    #[tokio::test(flavor = "multi_thread")]
    async fn vuelve_con_un_alta_de_la_publicada() {
        let dirs: Vec<_> = (0..3).map(|_| tempfile::TempDir::new().unwrap()).collect();
        let a = start(&dirs[0], "Ana").await;
        let b = start(&dirs[1], "Beto").await;
        let c = start(&dirs[2], "Carla").await;
        let server = a.create_server("Amikos").unwrap();
        let log = parse_id(&server).unwrap();
        for n in [&b, &c] {
            n.join_server(&a.create_invite(&server, None, None).await.unwrap()).await.unwrap();
        }
        let carla = c.inner.me;
        let inside = |n: &Node| n.inner.store().is_member(&log, &carla).unwrap();
        eventually("todos ven a Carla", || [&a, &b, &c].iter().all(|n| inside(n))).await;
        c.leave_server(&server).unwrap();
        eventually("Carla sale", || [&a, &b, &c].iter().all(|n| !inside(n))).await;

        // El alta de la publicada: sin lista, como la firmaba.
        let author = AuthorId(b.inner.me);
        let seq = b.inner.store().author_seq(&log, &author).unwrap() + 1;
        let body = EventBody { log, author, seq, ts: now_ms(), payload: Payload::MemberAdd { member: carla } };
        let old = Event::create(&b.inner.sk, &b.inner.pq, None, body);
        c.inner
            .store()
            .add_pending_join(&log, &[0; 16], &b.inner.me, true, &[b.inner.device])
            .unwrap();
        for n in [&b, &a, &c] {
            let me = n.inner.me;
            n.inner.store().ingest(&old, &me, now_ms()).unwrap();
        }
        assert!([&a, &b, &c].iter().all(|n| inside(n)), "el alta sin lista cuenta para todos");
        assert_eq!(c.servers().unwrap().len(), 1);

        // Ya con todos en la nueva, sale y vuelve otra vez.
        c.leave_server(&server).unwrap();
        eventually("Carla sale otra vez", || [&a, &b, &c].iter().all(|n| !inside(n))).await;
        c.join_server(&b.create_invite(&server, None, None).await.unwrap()).await.unwrap();
        eventually("Carla vuelve para todos", || [&a, &b, &c].iter().all(|n| inside(n))).await;
        for n in [a, b, c] {
            n.shutdown().await;
        }
    }

    /// Lo que me escriben en vivo estando dentro cuenta como no leído aunque su
    /// hora sea anterior a mi entrada; el historial, no.
    #[tokio::test(flavor = "multi_thread")]
    async fn cuenta_lo_recien_escrito_aunque_su_hora_sea_anterior() {
        let dirs: Vec<_> = (0..2).map(|_| tempfile::TempDir::new().unwrap()).collect();
        let a = start(&dirs[0], "Ana").await;
        let b = start(&dirs[1], "Beto").await;
        let server = a.create_server("Amikos").unwrap();
        let log = parse_id(&server).unwrap();
        let channel = a.channels(&server).unwrap()[0].id.clone();
        for n in 0..3 {
            a.send_message(&server, Some(&channel), &format!("historial {n}"), None).unwrap();
        }
        b.join_server(&a.create_invite(&server, None, None).await.unwrap()).await.unwrap();
        let count = || b.messages(&server, Some(&channel), None, 100).map_or(0, |m| m.len());
        let unread = || b.inbox().unwrap().iter().filter(|i| i.chat == server).map(|i| i.unread).sum::<u32>();
        eventually("Beto está dentro y tiene el historial", || {
            b.inner.store().is_member(&log, &b.inner.me).unwrap() && count() == 3
        })
        .await;
        assert_eq!(unread(), 0, "el historial no cuenta");

        // Desde aquí se entrega a mano: Ana ya no está conectada.
        a.shutdown().await;
        let ana = a.inner.device;
        eventually("Ana se va", || !b.inner.device_online(&ana)).await;
        let deliver = |device: DeviceId, live: bool, text: &str| {
            let payload = Payload::Message { channel: unhex(&channel).unwrap(), text: text.into() };
            let ev = a.inner.store().append(&a.inner.sk, &a.inner.pq, log, payload, 1).unwrap().0;
            let from = Peer { device, person: a.inner.me };
            b.inner.ingest_all(&from, vec![ev.raw], live, &mpsc::unbounded_channel().0).unwrap();
        };
        deliver(ana, true, "con el reloj atrasado");
        assert_eq!((count(), unread()), (4, 1));
        deliver(DeviceId([5; 32]), true, "historial reenviado");
        deliver(ana, false, "historial en tanda");
        assert_eq!((count(), unread()), (6, 1));
        b.mark_read(&server, Some(&channel)).unwrap();
        assert_eq!(unread(), 0);
        b.shutdown().await;
    }

    /// Si falta algo mientras aún me mandan lo anterior, no se pide otra vez
    /// todo: se espera a que acabe y solo si sigue faltando.
    #[tokio::test(flavor = "multi_thread")]
    async fn lo_que_aun_esta_llegando_no_se_pide_otra_vez() {
        let dirs: Vec<_> = (0..2).map(|_| tempfile::TempDir::new().unwrap()).collect();
        let a = start(&dirs[0], "Ana").await;
        let b = start(&dirs[1], "Beto").await;
        let server = a.create_server("Amikos").unwrap();
        let log = parse_id(&server).unwrap();
        let channel = a.channels(&server).unwrap()[0].id.clone();
        b.join_server(&a.create_invite(&server, None, None).await.unwrap()).await.unwrap();
        eventually("Beto entra", || {
            b.inner.store().is_member(&log, &b.inner.me).unwrap() && b.channels(&server).is_ok_and(|c| !c.is_empty())
        })
        .await;
        // Desde aquí se entrega a mano: Ana ya no está conectada.
        a.shutdown().await;
        let ana = Peer { device: a.inner.device, person: a.inner.me };
        eventually("Ana se va", || !b.inner.device_online(&ana.device)).await;
        let write = |text: &str| {
            let payload = Payload::Message { channel: unhex(&channel).unwrap(), text: text.into() };
            a.inner.store().append(&a.inner.sk, &a.inner.pq, log, payload, now_ms()).unwrap().0.raw
        };
        let asks = |msg: Msg| {
            let (out, mut got) = mpsc::unbounded_channel();
            b.inner.handle(&ana, msg, &out).unwrap();
            let mut n = 0;
            while let Ok(msg) = got.try_recv() {
                n += usize::from(matches!(msg, Msg::Summary { .. }));
            }
            n
        };
        let (one, two) = (write("uno"), write("dos"));
        assert_eq!(asks(Msg::Push(two.clone())), 1, "no me estaba mandando nada: se pide ya");
        assert_eq!(asks(Msg::Push(two.clone())), 0, "ya está pedido");
        assert!(b.inner.late_due(QUIET).unwrap().is_empty(), "aún puede estar llegando");
        let due = b.inner.late_due(Duration::ZERO).unwrap();
        assert_eq!(due.len(), 1, "acabó y sigue faltando");
        assert_eq!((due[0].0, due[0].1.log), (ana.device, log));
        assert!(b.inner.late_due(Duration::ZERO).unwrap().is_empty(), "una sola vez");

        assert_eq!(asks(Msg::Push(two.clone())), 0);
        assert_eq!(asks(Msg::Events(vec![one, two])), 0);
        assert!(b.inner.late_due(Duration::ZERO).unwrap().is_empty(), "llegó entretanto");
        b.shutdown().await;
    }

    /// Quien entra no reenvía el historial que está leyendo. A quien ya se lo
    /// está mandando no le dice por dónde va hasta que acabe: volvería a
    /// mandarlo todo. Y si a uno le faltaba algo, le llega igual.
    #[tokio::test(flavor = "multi_thread")]
    async fn quien_entra_no_pide_otra_vez_a_quien_ya_le_manda() {
        for busy in [true, false] {
            let dirs: Vec<_> = (0..3).map(|_| tempfile::TempDir::new().unwrap()).collect();
            let a = start(&dirs[0], "Ana").await;
            let b = start(&dirs[1], "Beto").await;
            let c = start(&dirs[2], "Carla").await;
            b.add_contact(&c.friend_code().await).unwrap();
            c.add_contact(&b.friend_code().await).unwrap();
            let carla = c.inner.device;
            eventually("Beto y Carla conectan", || b.inner.device_online(&carla)).await;
            let log = parse_id(&a.create_server("Amikos").unwrap()).unwrap();
            let other = *SecretKey::from_bytes(&[41; 32]).public().as_bytes();
            a.inner.publish(log, Payload::MemberAdd { member: c.inner.me }).unwrap();
            let first = a.inner.store().events_after(&log, &[]).unwrap();
            for member in [other, b.inner.me] {
                a.inner.publish(log, Payload::MemberAdd { member }).unwrap();
            }
            let ana = Peer { device: a.inner.device, person: a.inner.me };
            let events = a.inner.store().events_after(&log, &[]).unwrap();
            let profiles = a.inner.store().profiles_for(&b.inner.me, &a.inner.me).unwrap();
            let out = mpsc::unbounded_channel().0;
            // Carla está en el servidor, pero le falta lo último de Ana.
            b.inner.store().add_pending_join(&log, &[1; 16], &ana.person, true, &[ana.device]).unwrap();
            c.inner.store().add_pending_join(&log, &[2; 16], &ana.person, true, &[ana.device]).unwrap();
            c.inner.handle(&ana, Msg::Profiles(profiles.clone()), &out).unwrap();
            c.inner.handle(&ana, Msg::Events(first), &out).unwrap();
            assert!(c.inner.store().is_member(&log, &c.inner.me).unwrap());
            b.inner.handle(&ana, Msg::Profiles(profiles), &out).unwrap();
            if busy {
                b.inner.given.lock().unwrap().insert(carla, Instant::now());
            } else {
                b.inner.given.lock().unwrap().remove(&carla);
            }
            b.inner.handle(&ana, Msg::Events(events), &out).unwrap();
            assert!(b.inner.store().is_member(&log, &b.inner.me).unwrap());
            assert_eq!(b.inner.late.lock().unwrap().contains_key(&(carla, log)), busy);
            if busy {
                let due = b.inner.late_due(Duration::ZERO).unwrap();
                assert_eq!(due.len(), 1, "se le dice al acabar");
                assert_eq!(due[0].1.clock, b.inner.store().clock(&log).unwrap().clock, "con todo lo que ya tiene");
                assert!(b.inner.late_due(Duration::ZERO).unwrap().is_empty(), "una sola vez");
            }
            eventually("a Carla le llega lo que le faltaba", || {
                let store = c.inner.store();
                store.is_member(&log, &other).unwrap() && store.is_member(&log, &b.inner.me).unwrap()
            })
            .await;
            for n in [a, b, c] {
                n.shutdown().await;
            }
        }
    }

    /// Al conocer la clave de alguien se pide otra vez lo suyo solo si antes se
    /// dejó pasar algo por no tenerla.
    #[tokio::test(flavor = "multi_thread")]
    async fn con_una_clave_nueva_solo_se_pide_lo_que_se_dejo_pasar() {
        let dirs: Vec<_> = (0..3).map(|_| tempfile::TempDir::new().unwrap()).collect();
        let a = start(&dirs[0], "Ana").await;
        let b = start(&dirs[1], "Beto").await;
        let c = start(&dirs[2], "Carla").await;
        let log = parse_id(&a.create_server("Amikos").unwrap()).unwrap();
        a.inner.publish(log, Payload::MemberAdd { member: b.inner.me }).unwrap();
        let ana = Peer { device: a.inner.device, person: a.inner.me };
        let events = a.inner.store().events_after(&log, &[]).unwrap();
        let profiles = a.inner.store().profiles_for(&b.inner.me, &a.inner.me).unwrap();
        assert!(profiles.iter().any(|p| p.id == a.inner.me));
        let asks = |n: &Node, msg: Msg| {
            let (out, mut got) = mpsc::unbounded_channel();
            n.inner.handle(&ana, msg, &out).unwrap();
            let mut n = 0;
            while let Ok(msg) = got.try_recv() {
                n += usize::from(matches!(msg, Msg::Summary { .. }));
            }
            n
        };
        assert_eq!(asks(&b, Msg::Profiles(profiles.clone())), 0, "no le faltaba nada");
        assert_eq!(asks(&c, Msg::Events(events)), 0);
        assert_eq!(asks(&c, Msg::Profiles(profiles.clone())), 1, "dejó pasar lo de Ana");
        assert_eq!(asks(&c, Msg::Profiles(profiles)), 0, "ya lo pidió");
        for n in [a, b, c] {
            n.shutdown().await;
        }
    }

    /// Quien salió de un servidor no se lo manda entero a los que siguen
    /// dentro, y ellos se enteran igual de que salió. A un miembro que pide
    /// entrar otra vez (una versión anterior, en cada conexión) tampoco.
    #[tokio::test(flavor = "multi_thread")]
    async fn no_se_manda_entero_lo_que_el_otro_ya_tiene() {
        let dirs: Vec<_> = (0..2).map(|_| tempfile::TempDir::new().unwrap()).collect();
        let a = start(&dirs[0], "Ana").await;
        let b = start(&dirs[1], "Beto").await;
        let server = a.create_server("Amikos").unwrap();
        let log = parse_id(&server).unwrap();
        let invite = a.create_invite(&server, None, None).await.unwrap();
        b.join_server(&invite).await.unwrap();
        let channel = a.channels(&server).unwrap()[0].id.clone();
        for n in 0..50 {
            a.send_message(&server, Some(&channel), &format!("mensaje {n}"), None).unwrap();
        }
        let count = || b.messages(&server, Some(&channel), None, 200).map_or(0, |m| m.len());
        eventually("Beto está dentro y lo tiene todo", || {
            b.inner.store().is_member(&log, &b.inner.me).unwrap()
                && count() == 50
                && a.inner.store().clock(&log).unwrap().clock == b.inner.store().clock(&log).unwrap().clock
        })
        .await;
        // Desde aquí se entrega a mano, como desde otra conexión.
        let sent = |n: &Node, peer: &Peer, msgs: Vec<Msg>| {
            let (out, mut got) = mpsc::unbounded_channel();
            for msg in msgs {
                n.inner.handle(peer, msg, &out).unwrap();
            }
            let mut n = 0;
            while let Ok(msg) = got.try_recv() {
                if let Msg::Events(evs) = msg {
                    n += evs.iter().filter(|e| crate::event::decode_body(&e.body).is_some_and(|b| b.log == log)).count();
                }
            }
            n
        };
        let beto = Peer { device: DeviceId([7; 32]), person: b.inner.me };
        let ana = Peer { device: DeviceId([8; 32]), person: a.inner.me };
        let token = ServerInvite::decode(&invite).unwrap().token;
        let join = || Msg::Join { server: log, token };
        let hello = |logs| Msg::Summary { full: true, logs };
        let clock = b.inner.store().clock(&log).unwrap();
        assert_eq!(sent(&a, &beto, vec![hello(vec![clock.clone()]), join()]), 0, "ya lo tiene");
        assert!(sent(&a, &beto, vec![hello(vec![]), join()]) > 50, "no tiene nada: todo");
        // Dentro, a quien no lo menciona, todo, pero no en el acto. Aquí, con
        // su equipo de verdad: a uno que no es suyo no se le debe nada.
        let real = Peer { device: a.inner.device, person: a.inner.me };
        let owed = || b.inner.owed_due(Duration::ZERO).unwrap().iter().map(|(_, e)| e.len()).sum::<usize>();
        assert_eq!(sent(&b, &real, vec![hello(vec![])]), 0, "puede que me acabe de echar");
        assert!(b.inner.owed_due(OWED_WAIT).unwrap().is_empty(), "aún no toca");
        assert!(owed() > 50, "sigue dentro: no lo tenía");
        assert_eq!(owed(), 0, "una sola vez");
        sent(&b, &real, vec![hello(vec![])]);
        let same = a.inner.store().clock(&log).unwrap();
        assert_eq!(sent(&b, &real, vec![Msg::Summary { full: false, logs: vec![same] }]), 0);
        assert_eq!(owed(), 0, "al final sí lo tenía");

        // Lo que dijo como miembro no vale si salió y vuelve a pedirlo.
        sent(&a, &beto, vec![hello(vec![clock.clone()])]);
        sent(&b, &real, vec![hello(vec![])]);
        b.leave_server(&server).unwrap();
        assert_eq!(owed(), 0, "dejó de estar dentro mientras esperaba");
        eventually("Ana lo ve salir", || !a.inner.store().is_member(&log, &b.inner.me).unwrap()).await;
        assert_eq!(sent(&b, &ana, vec![hello(vec![])]), 0, "fuera, a quien no se lo dice, nada");
        let left = sent(&b, &ana, vec![hello(vec![clock])]);
        assert!((1..10).contains(&left), "a quien aún lo cree dentro, su salida: {left}");
        assert!(sent(&a, &beto, vec![join()]) > 50);
        for n in [a, b] {
            n.shutdown().await;
        }
    }

    /// A quien está dentro y no tiene nada del servidor le llega entero de
    /// otro miembro, aunque quien lo metió no esté.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_quien_no_tiene_el_servidor_le_llega_de_otro() {
        let dirs: Vec<_> = (0..3).map(|_| tempfile::TempDir::new().unwrap()).collect();
        let a = start(&dirs[0], "Ana").await;
        let b = start(&dirs[1], "Beto").await;
        let c = start(&dirs[2], "Carla").await;
        let log = parse_id(&a.create_server("Amikos").unwrap()).unwrap();
        for member in [b.inner.me, c.inner.me] {
            a.inner.publish(log, Payload::MemberAdd { member }).unwrap();
        }
        let ana = Peer { device: a.inner.device, person: a.inner.me };
        let events = a.inner.store().events_after(&log, &[]).unwrap();
        let profiles = a.inner.store().profiles_for(&b.inner.me, &a.inner.me).unwrap();
        let out = mpsc::unbounded_channel().0;
        for n in [&b, &c] {
            n.inner.store().add_pending_join(&log, &[1; 16], &ana.person, true, &[ana.device]).unwrap();
            n.inner.handle(&ana, Msg::Profiles(profiles.clone()), &out).unwrap();
        }
        a.shutdown().await;
        b.inner.handle(&ana, Msg::Events(events), &out).unwrap();
        assert!(b.inner.store().is_member(&log, &c.inner.me).unwrap());
        assert!(c.inner.store().clock(&log).unwrap().clock.is_empty());
        b.add_contact(&c.friend_code().await).unwrap();
        c.add_contact(&b.friend_code().await).unwrap();
        eventually("a Carla le llega el servidor", || c.inner.store().is_member(&log, &c.inner.me).unwrap()).await;
        for n in [b, c] {
            n.shutdown().await;
        }
    }

    /// Quien vuelve a un servidor dice hasta dónde lo tiene y recibe solo lo
    /// que le falta. Quien no lo dice (una versión anterior), todo.
    #[tokio::test(flavor = "multi_thread")]
    async fn quien_vuelve_recibe_solo_lo_que_le_falta() {
        let dirs: Vec<_> = (0..2).map(|_| tempfile::TempDir::new().unwrap()).collect();
        let a = start(&dirs[0], "Ana").await;
        let b = start(&dirs[1], "Beto").await;
        let server = a.create_server("Amikos").unwrap();
        let log = parse_id(&server).unwrap();
        b.join_server(&a.create_invite(&server, None, None).await.unwrap()).await.unwrap();
        let channel = a.channels(&server).unwrap()[0].id.clone();
        let count = |n: &Node| {
            n.messages(&server, Some(&channel), None, 200).map_or(0, |m| m.len())
        };
        let inside = |n: &Node| n.inner.store().is_member(&log, &b.inner.me).unwrap();
        eventually("Beto entra", || inside(&b) && b.channels(&server).is_ok_and(|c| !c.is_empty())).await;
        for n in 0..100 {
            a.send_message(&server, Some(&channel), &format!("mensaje {n}"), None).unwrap();
        }
        eventually("Beto los tiene", || count(&b) == 100).await;
        b.leave_server(&server).unwrap();
        eventually("Ana lo ve salir", || !inside(&a)).await;
        a.send_message(&server, Some(&channel), "sin Beto", None).unwrap();
        let invite = a.create_invite(&server, None, None).await.unwrap();
        b.join_server(&invite).await.unwrap();
        eventually("Beto lo tiene todo", || inside(&b) && inside(&a) && count(&b) == 101).await;
        b.send_message(&server, Some(&channel), "de vuelta", None).unwrap();
        eventually("A Ana le llega", || count(&a) == 102).await;

        // Y ahora a mano, para contar lo que Ana le manda.
        b.leave_server(&server).unwrap();
        eventually("Ana lo ve salir otra vez", || !inside(&a)).await;
        let token = ServerInvite::decode(&invite).unwrap().token;
        let peer = Peer { device: DeviceId([7; 32]), person: b.inner.me };
        let clock = b.inner.store().clock(&log).unwrap();
        let sent = |says: bool| {
            let (out, mut got) = mpsc::unbounded_channel();
            if says {
                let logs = vec![clock.clone()];
                a.inner.handle(&peer, Msg::Summary { full: false, logs }, &out).unwrap();
            }
            a.inner.handle(&peer, Msg::Join { server: log, token }, &out).unwrap();
            let mut n = 0;
            while let Ok(msg) = got.try_recv() {
                if let Msg::Events(evs) = msg {
                    n += evs.len();
                }
            }
            n
        };
        let some = sent(true);
        assert!(inside(&a), "Ana le da el alta");
        assert!((1..10).contains(&some), "a quien lo dice, lo que falta: {some}");
        assert!(sent(false) > 100, "a quien no lo dice, todo");
        let again = sent(true);
        assert!(again < 10, "si repite la petición, tampoco entero: {again}");
        assert!(!a.inner.offered.lock().unwrap().contains_key(&(peer.device, log)));
        for n in [a, b] {
            n.shutdown().await;
        }
    }

    /// Beto escribe en un servidor y da de baja ese equipo. Quien entra
    /// después recibe lo que escribió antes, y nada de lo falso.
    #[tokio::test(flavor = "multi_thread")]
    async fn quien_entra_tras_una_baja_recibe_lo_bueno() {
        let dirs: Vec<_> = (0..3).map(|_| tempfile::TempDir::new().unwrap()).collect();
        let a = start(&dirs[0], "Ana").await;
        let b = start(&dirs[1], "Beto").await;
        let server = a.create_server("Amikos").unwrap();
        let log = parse_id(&server).unwrap();
        b.join_server(&a.create_invite(&server, None, None).await.unwrap()).await.unwrap();
        let channel = a.channels(&server).unwrap()[0].id.clone();
        let count = |n: &Node| {
            n.messages(&server, Some(&channel), None, 100).map_or(0, |m| m.len())
        };
        // Los canales llegan antes que su alta, y sin ella no puede escribir.
        eventually("Beto entra", || {
            b.inner.store().is_member(&log, &b.inner.me).unwrap()
                && b.channels(&server).is_ok_and(|c| !c.is_empty())
        })
        .await;
        for n in 0..5 {
            b.send_message(&server, Some(&channel), &format!("bueno {n}"), None).unwrap();
        }
        eventually("Ana los tiene", || count(&a) == 5).await;

        let root = Root::from_seed(&[8; 64]);
        b.inner.adopt_root(&root).unwrap();
        eventually("Ana conoce la principal", || {
            a.inner.store().root_pin(&b.inner.me).unwrap().is_some()
        })
        .await;
        let device = b.inner.device;
        let cut = a.inner.store().cut_here(&log, &AuthorId(device.0)).unwrap();
        let last = cut.seq;
        let baja = SignedClaim::revoke(&b.inner.me, root.signer(), device, Some(cut), now_ms());
        let from = Peer { device: a.inner.device, person: a.inner.me };
        a.inner.learn_claims(&from, vec![baja], &mpsc::unbounded_channel().0).unwrap();
        eventually("Ana corta con ese equipo", || !a.inner.device_online(&device)).await;

        let c = start(&dirs[2], "Carla").await;
        c.join_server(&a.create_invite(&server, None, None).await.unwrap()).await.unwrap();
        eventually("Carla recibe lo de antes", || count(&c) == 5).await;
        assert!(c.inner.store().is_revoked(&device.0, &device).unwrap());
        // Y fue comprobando la huella, no por llegar antes que la baja.
        assert_eq!(c.inner.store().vouched_count(), last as i64);

        // Lo que firme ahora, con un número nuevo o repetido, no entra.
        for seq in [last, last + 1] {
            let body = EventBody {
                log,
                author: AuthorId(device.0),
                seq,
                ts: 1,
                payload: Payload::MemberLeave,
            };
            let raw = Event::sign_raw(&b.inner.sk, &b.inner.pq, None, postcard::to_stdvec(&body).unwrap());
            let (out, _rx) = mpsc::unbounded_channel();
            c.inner.ingest_all(&from, vec![raw], true, &out).unwrap();
            assert_eq!(c.inner.store().author_seq(&log, &AuthorId(device.0)).unwrap(), last);
        }
        assert_eq!(c.members(&server).unwrap().len(), 3);
        for n in [a, b, c] {
            n.shutdown().await;
        }
    }

    /// Quien aloja borra las invitaciones de antes de la baja y se queda con
    /// las de después, aunque conozca la baja más tarde.
    #[tokio::test(flavor = "multi_thread")]
    async fn el_que_aloja_anula_las_invitaciones_de_antes() {
        let dirs: Vec<_> = (0..2).map(|_| tempfile::TempDir::new().unwrap()).collect();
        let a = start(&dirs[0], "Ana").await;
        let b = start(&dirs[1], "Beto").await;
        let server = a.create_server("Amikos").unwrap();
        let log = parse_id(&server).unwrap();
        a.set_server_hosted(&server, true).unwrap();
        b.join_server(&a.create_invite(&server, None, None).await.unwrap()).await.unwrap();
        // Los canales llegan antes que su alta, y sin ella no puede invitar.
        eventually("Beto entra", || {
            b.inner.store().is_member(&log, &b.inner.me).unwrap()
        })
        .await;
        let token = |code: &str| ServerInvite::decode(code).unwrap().token;
        let ok = |n: &Node, t: &[u8; 16]| n.inner.store().invite_ok(&log, t, now_ms()).unwrap();
        let old = token(&b.create_invite(&server, None, None).await.unwrap());
        eventually("la tiene quien aloja", || ok(&a, &old)).await;

        // Beto quita otro equipo suyo y hace una invitación nueva.
        let root = Root::from_seed(&[8; 64]);
        b.inner.adopt_root(&root).unwrap();
        let baja = SignedClaim::revoke(&b.inner.me, root.signer(), DeviceId([5; 32]), None, now_ms());
        let from = Peer { device: DeviceId([6; 32]), person: b.inner.me };
        b.inner.learn_claims(&from, vec![baja], &mpsc::unbounded_channel().0).unwrap();
        assert!(!ok(&b, &old));
        eventually("se anula", || !ok(&a, &old)).await;
        let new = token(&b.create_invite(&server, None, None).await.unwrap());
        eventually("la nueva vale", || ok(&a, &new)).await;
        for n in [a, b] {
            n.shutdown().await;
        }
    }

    // ── Revisión de seguridad ──
    /// El ladrón deja abierta una conexión sin terminar de saludar. Le dan de
    /// baja, y entonces la termina.
    #[tokio::test(flavor = "multi_thread")]
    async fn rev_conexion_a_medias_no_sobrevive_a_la_baja() {
        use crate::{event::open_payload, proto::{read_msg, write_msg}};
        let dirs: Vec<_> = (0..2).map(|_| tempfile::TempDir::new().unwrap()).collect();
        let a = start(&dirs[0], "Ana").await;
        let b = start(&dirs[1], "Beto").await;
        let server = a.create_server("Amikos").unwrap();
        let log = parse_id(&server).unwrap();
        b.join_server(&a.create_invite(&server, None, None).await.unwrap()).await.unwrap();
        let channel = a.channels(&server).unwrap()[0].id.clone();
        let root = Root::from_seed(&[8; 64]);
        b.inner.adopt_root(&root).unwrap();
        eventually("raíz", || a.inner.store().root_pin(&b.inner.me).unwrap().is_some()).await;

        // Su copia de la clave: los dos a la vez se quitarían los paquetes.
        b.shutdown().await;
        eventually("Beto se va", || !a.inner.device_online(&b.inner.device)).await;
        let ladron = Endpoint::builder(presets::Minimal)
            .secret_key(b.inner.sk.clone())
            .alpns(vec![ALPN.to_vec()])
            .bind()
            .await
            .unwrap();
        let conn = ladron.connect(a.inner.endpoint.addr(), ALPN).await.unwrap();
        rt::sleep(Duration::from_secs(1)).await;

        let device = b.inner.device;
        let cut = a.inner.store().cut_here(&log, &AuthorId(device.0)).unwrap();
        let baja = SignedClaim::revoke(&b.inner.me, root.signer(), device, Some(cut), now_ms());
        let from = Peer { device: a.inner.device, person: a.inner.me };
        a.inner.learn_claims(&from, vec![baja], &mpsc::unbounded_channel().0).unwrap();
        assert!(a.inner.store().is_revoked(&device.0, &device).unwrap());
        eventually("corta las que conocía", || !a.inner.device_online(&device)).await;
        a.send_message(&server, Some(&channel), "secreto posterior", None).unwrap();

        // Termina de saludar dentro del plazo: por tiempo no se le corta.
        let (mut send, mut recv) = conn.open_bi().await.unwrap();
        let Ok(mut ch) = handshake(&mut send, &mut recv, true, &device, &a.inner.device).await else {
            // Se le corta nada más saludar; si no, no habría probado nada.
            let why = conn.close_reason();
            assert!(
                matches!(&why, Some(iroh::endpoint::ConnectionError::ApplicationClosed(c)) if c.reason == "baja"),
                "{why:?}"
            );
            a.shutdown().await;
            return;
        };
        let _ = write_msg(&mut send, &mut ch.seal, &Msg::Version(PROTO_VERSION)).await;
        let _ = write_msg(&mut send, &mut ch.seal, &Msg::Summary { full: true, logs: vec![] }).await;
        let mut sealed = Vec::new();
        let mut leido = false;
        let end = Instant::now() + Duration::from_secs(20);
        while !leido && Instant::now() < end {
            let Ok(Ok(Some(msg))) = rt::timeout(Duration::from_secs(5), read_msg(&mut recv, &mut ch.open)).await else { break };
            match msg {
                Msg::Events(evs) => {
                    for e in evs {
                        let body = crate::event::decode_body(&e.body).unwrap();
                        if let Payload::Sealed { epoch, data } = body.payload {
                            let _ = write_msg(&mut send, &mut ch.seal, &Msg::KeyRequest { log, epochs: vec![epoch] }).await;
                            sealed.push((body.author, body.seq, data));
                        }
                    }
                }
                Msg::Keys { keys, .. } => {
                    for k in &keys {
                        for (author, seq, data) in &sealed {
                            if let Some(Payload::Message { text, .. }) = open_payload(k, &log, author, *seq, data) {
                                leido |= text == "secreto posterior";
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        assert!(!leido && sealed.is_empty());
        assert!(!a.inner.device_online(&device));

        // Y quien conecta y no dice nada no se queda colgado para siempre.
        let mudo = Endpoint::builder(presets::Minimal)
            .alpns(vec![ALPN.to_vec()])
            .bind()
            .await
            .unwrap();
        let conn = mudo.connect(a.inner.endpoint.addr(), ALPN).await.unwrap();
        let closed = rt::timeout(HANDSHAKE_TIMEOUT + Duration::from_secs(5), conn.closed());
        assert!(closed.await.is_ok());
        a.shutdown().await;
        b.shutdown().await;
    }

    /// Tras dar de baja el equipo que aloja, los códigos ya no llevan a él.
    #[tokio::test(flavor = "multi_thread")]
    async fn rev_las_invitaciones_no_llevan_al_equipo_robado() {
        let dirs: Vec<_> = (0..2).map(|_| tempfile::TempDir::new().unwrap()).collect();
        let a = start(&dirs[0], "Ana").await;
        let b = start(&dirs[1], "Beto").await;
        let server = a.create_server("Amikos").unwrap();
        let log = parse_id(&server).unwrap();
        a.set_server_hosted(&server, true).unwrap();
        b.join_server(&a.create_invite(&server, None, None).await.unwrap()).await.unwrap();
        eventually("aloja", || b.inner.store().host_of(&log).unwrap() == Some(a.inner.device)).await;
        let root = Root::from_seed(&[8; 64]);
        a.inner.adopt_root(&root).unwrap();
        eventually("raíz", || b.inner.store().root_pin(&a.inner.me).unwrap().is_some()).await;
        let robado = a.inner.device;
        let cut = b.inner.store().cut_here(&log, &AuthorId(robado.0)).unwrap();
        let baja = SignedClaim::revoke(&a.inner.me, root.signer(), robado, Some(cut), now_ms());
        let from = Peer { device: b.inner.device, person: b.inner.me };
        b.inner.learn_claims(&from, vec![baja], &mpsc::unbounded_channel().0).unwrap();
        assert!(b.inner.store().is_revoked(&robado.0, &robado).unwrap());
        let code = b.create_invite(&server, None, None).await.unwrap();
        let invite = ServerInvite::decode(&code).unwrap();
        assert_eq!((invite.who.person, invite.who.via.len()), (b.inner.me, 0));
        assert!(b.servers().unwrap()[0].host.is_none());
        assert!(b.inner.store().invite_ok(&log, &invite.token, now_ms()).unwrap());
        a.shutdown().await;
        b.shutdown().await;
    }

    /// Alguien con la clave copiada no puede darle a mi nodo otra principal.
    #[tokio::test(flavor = "multi_thread")]
    async fn rev_nadie_me_pone_otra_principal() {
        let dir = tempfile::TempDir::new().unwrap();
        let a = start(&dir, "Ana").await;
        let words = a.phrase_show("es", true).unwrap();
        assert_eq!(a.phrase_state().unwrap(), "pending");
        let me = Signer { sk: &a.inner.sk, pq: &a.inner.pq };
        let falsa = Root::from_seed(&[66; 64]);
        let claim = SignedClaim::root(me, &falsa);
        let from = Peer { device: DeviceId([1; 32]), person: [1; 32] };
        a.inner.learn_claims(&from, vec![claim], &mpsc::unbounded_channel().0).unwrap();
        assert_eq!(a.phrase_state().unwrap(), "pending");
        assert!(a.inner.store().root_conflict(&a.inner.me).unwrap());
        a.shutdown().await;
        drop(a);
        // Ni al reiniciar se pierden mis palabras, y siguen valiendo.
        let a = start(&dir, "Ana").await;
        let ask: Vec<_> = [0, 1, 2].iter().map(|n| (*n, words[*n].clone())).collect();
        a.phrase_confirm(&ask).unwrap();
        assert_eq!(a.phrase_state().unwrap(), "done");
        assert_ne!(a.inner.store().root_pin(&a.inner.me).unwrap(), Some(falsa.pin()));
        a.shutdown().await;
    }

    /// Quien pregunta por alguien recibe también sus declaraciones, unas pocas veces por conexión.
    #[tokio::test(flavor = "multi_thread")]
    async fn al_pedir_un_perfil_llegan_sus_equipos_y_bajas() {
        let dirs: Vec<_> = (0..2).map(|_| tempfile::TempDir::new().unwrap()).collect();
        let a = start(&dirs[0], "Ana").await;
        let b = start(&dirs[1], "Beto").await;
        let server = a.create_server("Amikos").unwrap();
        b.join_server(&a.create_invite(&server, None, None).await.unwrap()).await.unwrap();
        let root = Root::from_seed(&[8; 64]);
        b.inner.adopt_root(&root).unwrap();
        eventually("raíz", || a.inner.store().root_pin(&b.inner.me).unwrap().is_some()).await;
        let sk = SecretKey::from_bytes(&[5; 32]);
        let pq = PqSigner::from_seed(&[5; 32]);
        let other = DeviceId(*sk.public().as_bytes());
        let from = Peer { device: b.inner.device, person: b.inner.me };
        let signer = Signer { sk: &sk, pq: &pq };
        a.inner
            .learn_claims(&from, vec![
                SignedClaim::device(&b.inner.me, root.signer(), signer, 1),
                SignedClaim::revoke(&b.inner.me, root.signer(), other, None, 2),
            ], &mpsc::unbounded_channel().0)
            .unwrap();
        let (out, mut rx) = mpsc::unbounded_channel();
        let mut ask = || {
            a.inner.handle(&from, Msg::ProfileRequest(vec![b.inner.me]), &out).unwrap();
            let (mut profiles, mut claims) = (0, 0);
            while let Ok(msg) = rx.try_recv() {
                match msg {
                    Msg::Profiles(p) => profiles += p.len(),
                    Msg::Claims(c) => {
                        assert_eq!(profiles, 0, "las declaraciones van delante");
                        claims += c.len();
                    }
                    _ => {}
                }
            }
            (profiles, claims)
        };
        for _ in 0..TELL_TIMES {
            assert_eq!(ask(), (1, 3));
        }
        assert_eq!(ask(), (1, 0));
        a.shutdown().await;
        b.shutdown().await;
    }

    /// Decir la versión muchas veces no multiplica la respuesta.
    #[tokio::test(flavor = "multi_thread")]
    async fn la_version_se_atiende_una_vez() {
        use crate::proto::{read_msg, write_msg};
        let dir = tempfile::TempDir::new().unwrap();
        let a = start(&dir, "Ana").await;
        a.inner.adopt_root(&Root::from_seed(&[8; 64])).unwrap();
        let sk = SecretKey::from_bytes(&[5; 32]);
        let me = DeviceId(*sk.public().as_bytes());
        let other = Endpoint::builder(presets::Minimal)
            .secret_key(sk)
            .alpns(vec![ALPN.to_vec()])
            .bind()
            .await
            .unwrap();
        let conn = other.connect(a.inner.endpoint.addr(), ALPN).await.unwrap();
        let (mut send, mut recv) = conn.open_bi().await.unwrap();
        let mut ch = handshake(&mut send, &mut recv, true, &me, &a.inner.device).await.unwrap();
        for _ in 0..50 {
            write_msg(&mut send, &mut ch.seal, &Msg::Version(PROTO_VERSION)).await.unwrap();
        }
        let mut claims = 0;
        while let Ok(Ok(Some(msg))) =
            rt::timeout(Duration::from_secs(2), read_msg(&mut recv, &mut ch.open)).await
        {
            claims += usize::from(matches!(msg, Msg::Claims(_)));
        }
        assert_eq!(claims, 1);
        a.shutdown().await;
    }

    // ── Segunda revisión ──

    /// Carla entra en el servidor con Ana desconectada, y después se da de
    /// baja su equipo. Cuando Ana vuelve, Beto le cuenta la baja ANTES de que
    /// ella sepa que Carla es miembro: la descarta, y la pide al saberlo.
    #[tokio::test(flavor = "multi_thread")]
    async fn rev2_la_baja_llega_a_quien_estaba_desconectado() {
        let dirs: Vec<_> = (0..3).map(|_| tempfile::TempDir::new().unwrap()).collect();
        let a = start(&dirs[0], "Ana").await;
        let b = start(&dirs[1], "Beto").await;
        let server = b.create_server("Amikos").unwrap();
        let log = parse_id(&server).unwrap();
        a.join_server(&b.create_invite(&server, None, None).await.unwrap()).await.unwrap();
        eventually("Ana dentro", || a.inner.store().is_member(&log, &a.inner.me).unwrap()).await;
        // Beto la llamaría cada poco, y una segunda conexión repetiría las
        // declaraciones por suerte. Marcada como «ya llamando», no lo hace.
        assert!(b.inner.dialing.lock().unwrap().insert(a.inner.device));
        a.shutdown().await;
        drop(a);

        // Carla entra; su equipo se da de baja y Beto lo sabe.
        let c = start(&dirs[2], "Carla").await;
        c.join_server(&b.create_invite(&server, None, None).await.unwrap()).await.unwrap();
        let root = Root::from_seed(&[8; 64]);
        c.inner.adopt_root(&root).unwrap();
        eventually("raíz", || b.inner.store().root_pin(&c.inner.me).unwrap().is_some()).await;
        let robado = c.inner.device;
        eventually("Carla dentro", || c.inner.store().is_member(&log, &c.inner.me).unwrap()).await;
        rt::sleep(Duration::from_secs(1)).await;
        let cut = b.inner.store().cut_here(&log, &AuthorId(robado.0)).unwrap();
        let baja = SignedClaim::revoke(&c.inner.me, root.signer(), robado, Some(cut), now_ms());
        let from = Peer { device: DeviceId([1; 32]), person: c.inner.me };
        b.inner.learn_claims(&from, vec![baja], &mpsc::unbounded_channel().0).unwrap();
        eventually("Beto corta", || !b.inner.device_online(&robado)).await;

        // Vuelve Ana y se pone al día con Beto, que sigue conectado.
        let a = start(&dirs[0], "Ana").await;
        eventually("Ana sabe que Carla es miembro", || {
            a.inner.store().is_member(&log, &c.inner.me).unwrap()
        })
        .await;
        eventually("Ana conoce la baja", || a.inner.store().is_revoked(&robado.0, &robado).unwrap()).await;
        assert!(a.inner.device_online(&b.inner.device), "sin otra conexión con Beto");

        // El equipo robado no conecta con ella ni lee lo nuevo.
        let channel = a.channels(&server).unwrap()[0].id.clone();
        a.send_message(&server, Some(&channel), "secreto posterior", None).unwrap();
        rt::sleep(Duration::from_secs(12)).await;
        assert!(!a.inner.device_online(&robado));
        assert!(
            c.messages(&server, Some(&channel), None, 100)
                .unwrap()
                .iter()
                .all(|m| m.text != "secreto posterior")
        );
        for n in [a, b, c] {
            n.shutdown().await;
        }
    }

    /// Lo que conté siendo un desconocido pudo olvidarse. Al escribir por
    /// primera vez, en la misma conexión, me lo vuelven a preguntar.
    #[tokio::test(flavor = "multi_thread")]
    async fn lo_olvidado_se_pide_al_empezar_a_hablar() {
        let dirs: Vec<_> = (0..2).map(|_| tempfile::TempDir::new().unwrap()).collect();
        let a = start(&dirs[0], "Ana").await;
        let b = start(&dirs[1], "Beto").await;
        let root = Root::from_seed(&[8; 64]);
        b.inner.adopt_root(&root).unwrap();
        let otro = DeviceId([5; 32]);
        let baja = SignedClaim::revoke(&b.inner.me, root.signer(), otro, None, now_ms());
        b.inner.store().adopt_claim(&baja, &b.inner.me).unwrap();
        b.add_contact(&a.friend_code().await).unwrap();
        let beto = b.inner.me;
        eventually("la baja llega", || a.inner.store().has_revoked(&beto).unwrap()).await;
        assert!(!a.inner.store().related(&beto, &a.inner.me).unwrap());
        a.inner.store().forget(&beto);
        assert!(!a.inner.store().has_revoked(&beto).unwrap());
        b.send_message(&hex(&dm_log_id(&b.inner.me, &a.inner.me)), None, "hola", None).unwrap();
        eventually("llega otra vez", || a.inner.store().has_revoked(&beto).unwrap()).await;
        for n in [a, b] {
            n.shutdown().await;
        }
    }

    // ── Varios equipos ──

    async fn open(dir: &tempfile::TempDir) -> Node {
        Node::start(Config {
            data_dir: dir.path().to_path_buf(),
            network: Network::Local,
            db_key: None,
            audio: Some(Arc::new(crate::voice::SilentHost)),
            games: false,
        })
        .await
        .unwrap()
    }

    /// Otro equipo de la persona de `first`, como lo dejará «unir un equipo».
    async fn second(dir: &tempfile::TempDir, first: &Node, root: &Root) -> Node {
        let n = open(dir).await;
        let signer = Signer { sk: &n.inner.sk, pq: &n.inner.pq };
        let cert = SignedClaim::device(&first.inner.me, root.signer(), signer, 1);
        let mut claims = first.inner.store().claims_for(&first.inner.me, &first.inner.me).unwrap();
        claims.push(cert);
        for claim in &claims {
            n.inner.store().adopt_claim(claim, &first.inner.me).unwrap();
        }
        n.inner.store().set_own_person(&first.inner.me);
        n.shutdown().await;
        drop(n);
        let n = open(dir).await;
        assert_eq!(n.inner.me, first.inner.me);
        assert_ne!(n.inner.device, first.inner.device);
        n
    }

    /// Beto habla desde un segundo equipo y para todos es Beto. Después quita
    /// el primero, y quien recibe su código nunca habla con quien lo tiene.
    #[tokio::test(flavor = "multi_thread")]
    async fn el_segundo_equipo_se_presenta_y_su_codigo_no_lleva_al_primero() {
        let dirs: Vec<_> = (0..4).map(|_| tempfile::TempDir::new().unwrap()).collect();
        let a = start(&dirs[0], "Ana").await;
        let b = start(&dirs[1], "Beto").await;
        let root = Root::from_seed(&[8; 64]);
        b.inner.adopt_root(&root).unwrap();
        let beto = b.inner.me;
        let server = a.create_server("Amikos").unwrap();
        let log = parse_id(&server).unwrap();
        let channel = a.channels(&server).unwrap()[0].id.clone();
        b.join_server(&a.create_invite(&server, None, None).await.unwrap()).await.unwrap();
        eventually("Beto entra", || a.inner.store().is_member(&log, &beto).unwrap()).await;
        let b2 = second(&dirs[2], &b, &root).await;
        b2.join_server(&a.create_invite(&server, None, None).await.unwrap()).await.unwrap();
        eventually("sus dos equipos", || a.inner.links_of(&beto).len() == 2).await;
        assert_eq!(a.members(&server).unwrap().len(), 2, "es la misma persona");
        // Los canales llegan antes que su alta, y sin ella no puede escribir.
        eventually("se ve dentro", || b2.inner.store().is_member(&log, &beto).unwrap()).await;
        b2.send_message(&server, Some(&channel), "desde el portátil", None).unwrap();
        let ve = |n: &Node, text: &str| {
            n.messages(&server, Some(&channel), None, 100)
                .is_ok_and(|l| l.iter().any(|m| m.text == text && m.author == hex(&beto)))
        };
        eventually("Ana lo lee", || ve(&a, "desde el portátil")).await;
        eventually("y su primer equipo", || ve(&b, "desde el portátil")).await;
        b2.set_name("Otro").unwrap();
        let nombre = |n: &Node, id: &Id32| n.inner.store().own_profile(id).unwrap().name;
        eventually("Ana ve el nombre nuevo", || nombre(&a, &beto) == "Otro").await;
        eventually("y su primer equipo", || b.me().unwrap().name == "Otro").await;

        // Da de baja el primero. Ana se entera por el segundo.
        let robado = b.inner.device;
        let cut = a.inner.store().cut_here(&log, &AuthorId(beto)).unwrap();
        let baja = |cut| SignedClaim::revoke(&beto, root.signer(), robado, cut, now_ms());
        let yo = Peer { device: robado, person: beto };
        b2.inner.learn_claims(&yo, vec![baja(None), baja(Some(cut))], &mpsc::unbounded_channel().0).unwrap();
        eventually("Ana corta con él", || !a.inner.device_online(&robado)).await;
        assert!(a.inner.device_online(&b2.inner.device));

        // Su código ya no nombra ese equipo, y Carla, que no conoce a nadie,
        // no deja entrar a quien lo tiene aunque llame él primero.
        let code = b2.friend_code().await;
        assert!(code.starts_with("fzu2_"));
        let c = start(&dirs[3], "Carla").await;
        // Con el portátil apagado nadie le puede contar la baja a Carla.
        b2.shutdown().await;
        drop(b2);
        c.add_contact(&code).unwrap();
        b.add_contact(&c.friend_code().await).unwrap();
        rt::sleep(Duration::from_secs(3)).await;
        assert!(!c.inner.device_online(&robado));
        assert!(!c.inner.store().is_revoked(&beto, &robado).unwrap());
        let b2 = open(&dirs[2]).await;
        b2.add_contact(&c.friend_code().await).unwrap();
        eventually("Carla habla con Beto", || c.inner.device_online(&b2.inner.device)).await;
        eventually("y sabe la baja", || c.inner.store().is_revoked(&beto, &robado).unwrap()).await;
        rt::sleep(Duration::from_secs(3)).await;
        assert!(!c.inner.device_online(&robado));
        assert_eq!(c.contacts().unwrap()[0].id, hex(&beto));
        // Y con su invitación se entra por él.
        let invite = b2.create_invite(&server, None, None).await.unwrap();
        assert!(invite.starts_with("fzs2_"));
        c.join_server(&invite).await.unwrap();
        for n in [a, b, b2, c] {
            n.shutdown().await;
        }
    }

    /// Beto cambia su perfil desde el segundo equipo. Con él en manos de un
    /// ladrón, lo quita desde el primero y vuelve lo que él había elegido. Con
    /// el primero robado, queda el último del otro, y quien conoce a Beto
    /// después lo ve igual, con su foto.
    #[tokio::test]
    async fn el_perfil_se_cambia_desde_cualquier_equipo() {
        let foto = |n: u8| {
            let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
            png.extend([n; 40]);
            png
        };
        for roban_el_primero in [false, true] {
            let dirs: Vec<_> = (0..4).map(|_| tempfile::TempDir::new().unwrap()).collect();
            let a = start(&dirs[0], "Ana").await;
            let b = start(&dirs[1], "Beto").await;
            b.set_avatar(Some(&foto(1))).unwrap();
            let root = Root::from_seed(&[8; 64]);
            b.inner.adopt_root(&root).unwrap();
            let beto = b.inner.me;
            let server = a.create_server("Amikos").unwrap();
            let log = parse_id(&server).unwrap();
            b.join_server(&a.create_invite(&server, None, None).await.unwrap()).await.unwrap();
            eventually("Beto entra", || a.inner.store().is_member(&log, &beto).unwrap()).await;
            let b2 = second(&dirs[2], &b, &root).await;
            b2.join_server(&a.create_invite(&server, None, None).await.unwrap()).await.unwrap();
            b2.add_contact(&b.friend_code().await).ok();
            let ve = |n: &Node, name: &str, n_foto: u8| {
                let store = n.inner.store();
                let own = store.own_profile(&beto).unwrap();
                own.name == name
                    && own.avatar == Some(blob_hash(&foto(n_foto)))
                    && !store.missing_blobs(&n.inner.me).unwrap().contains(&own.avatar.unwrap())
            };
            eventually("el segundo recibe el perfil", || ve(&b2, "Beto", 1)).await;
            b2.set_name("Beto del portátil").unwrap();
            b2.set_avatar(Some(&foto(2))).unwrap();
            for n in [&a, &b, &b2] {
                eventually("todos lo ven", || ve(n, "Beto del portátil", 2)).await;
            }
            // El primero lo firma también para las versiones publicadas, y
            // conserva aparte lo que él había elegido.
            let mine = b.inner.store().profiles_for(&beto, &beto).unwrap();
            let copy = mine.iter().find(|p| p.id == beto).unwrap();
            assert_eq!(copy.name, "Beto del portátil");
            eventually("cada equipo tiene el de los dos", || {
                [&a, &b, &b2].iter().all(|n| n.inner.store().device_profiles_for(&beto, &beto).unwrap().len() == 2)
            })
            .await;

            let (robado, queda) = if roban_el_primero { (&b, &b2) } else { (&b2, &b) };
            let baja = SignedClaim::revoke(&beto, root.signer(), robado.inner.device, None, now_ms());
            let otro = Peer { device: robado.inner.device, person: beto };
            queda.inner.learn_claims(&otro, vec![baja], &mpsc::unbounded_channel().0).unwrap();
            queda.inner.renew_profile().unwrap();
            let (name, n_foto) =
                if roban_el_primero { ("Beto del portátil", 2) } else { ("Beto", 1) };
            eventually("queda el bueno", || ve(queda, name, n_foto)).await;
            eventually("Ana lo ve", || ve(&a, name, n_foto)).await;
            // Lo que cambie el ladrón ya no llega a nadie.
            let _ = robado.set_name("Ladrón");
            robado.shutdown().await;

            // Carla conoce a Beto ahora.
            let c = start(&dirs[3], "Carla").await;
            c.join_server(&a.create_invite(&server, None, None).await.unwrap()).await.unwrap();
            eventually("Carla lo ve", || ve(&c, name, n_foto)).await;
            assert!(ve(&a, name, n_foto));
            // Y sigue pudiendo cambiarlo.
            queda.set_name("Beto otra vez").unwrap();
            for n in [&a, &c] {
                eventually("el cambio llega", || ve(n, "Beto otra vez", n_foto)).await;
            }
            for n in [a, queda.clone(), c] {
                n.shutdown().await;
            }
        }
    }

    /// Ana aloja su servidor en un equipo y se lo roban. Lo quita desde el
    /// otro, que pasa a alojarlo: la invitación de Beto que conocía el robado
    /// ya no vale en ningún sitio, aunque Beto se entere tarde. Beto lo ve, y
    /// la que hace después sí vale.
    #[tokio::test]
    async fn la_baja_del_que_aloja_anula_las_de_los_miembros() {
        for beto_apagado in [false, true] {
            let dirs: Vec<_> = (0..4).map(|_| tempfile::TempDir::new().unwrap()).collect();
            let a = start(&dirs[0], "Ana").await;
            let b = start(&dirs[1], "Beto").await;
            let root = Root::from_seed(&[8; 64]);
            a.inner.adopt_root(&root).unwrap();
            let ana = a.inner.me;
            let server = a.create_server("Amikos").unwrap();
            let log = parse_id(&server).unwrap();
            b.join_server(&a.create_invite(&server, None, None).await.unwrap()).await.unwrap();
            let beto = b.inner.me;
            eventually("Beto entra", || b.inner.store().is_member(&log, &beto).unwrap()).await;
            let a2 = second(&dirs[2], &a, &root).await;
            a2.join_server(&b.create_invite(&server, None, None).await.unwrap()).await.unwrap();
            eventually("el segundo entra", || a2.inner.store().is_member(&log, &beto).unwrap()).await;
            let aloja = |n: &Node, quien: DeviceId| n.inner.store().host_of(&log).unwrap() == Some(quien);
            let token = |code: &str| ServerInvite::decode(code).unwrap().token;
            let ok = |n: &Node, t: &[u8; 16]| n.inner.store().invite_ok(&log, t, now_ms()).unwrap();

            let robado = a.inner.device;
            a.set_server_hosted(&server, true).unwrap();
            eventually("aloja el primero", || aloja(&b, robado) && aloja(&a2, robado)).await;
            let vieja = token(&b.create_invite(&server, None, None).await.unwrap());
            eventually("la conoce", || ok(&a, &vieja)).await;

            // Aloja el segundo, y también la conoce.
            a.set_server_hosted(&server, false).unwrap();
            eventually("ya no aloja", || a2.inner.store().host_of(&log).unwrap().is_none()).await;
            a2.set_server_hosted(&server, true).unwrap();
            let ahora = a2.inner.device;
            eventually("aloja el segundo", || aloja(&b, ahora)).await;
            b.inner.share_all_invites().unwrap();
            eventually("la conoce el segundo", || ok(&a2, &vieja)).await;
            let b = if beto_apagado {
                b.shutdown().await;
                drop(b);
                None
            } else {
                Some(b)
            };
            a.shutdown().await;

            let cut = a2.inner.store().cut_here(&log, &AuthorId(ana)).unwrap();
            let baja = |cut| SignedClaim::revoke(&ana, root.signer(), robado, cut, now_ms());
            let yo = Peer { device: robado, person: ana };
            // Si Beto lo supo antes que quien aloja y ya hizo otra, esa no se
            // pierde.
            let mut temprana = None;
            if let Some(b) = &b {
                b.inner.store().learn_claim(&baja(None), &beto, &ana).unwrap();
                let t = token(&b.create_invite(&server, None, None).await.unwrap());
                eventually("la temprana llega", || ok(&a2, &t)).await;
                temprana = Some(t);
            }
            a2.inner
                .learn_claims(&yo, vec![baja(None), baja(Some(cut))], &mpsc::unbounded_channel().0)
                .unwrap();
            if let Some(t) = temprana {
                eventually("la temprana vale", || ok(&a2, &t)).await;
            }
            assert!(!ok(&a2, &vieja), "no espera a Beto");
            let b = match b {
                Some(b) => b,
                None => open(&dirs[1]).await,
            };
            eventually("Beto se entera", || b.inner.store().is_revoked(&ana, &robado).unwrap()).await;
            rt::sleep(Duration::from_secs(1)).await;
            assert!(!ok(&b, &vieja) && !ok(&a2, &vieja), "no la ha vuelto a dar");
            let lista = b.invites(&server).await.unwrap();
            assert!(lista.iter().any(|i| i.id == hex(&vieja) && i.voided));

            // Hecha con quien aloja apagado, le llega al volver.
            a2.shutdown().await;
            drop(a2);
            let nueva = b.create_invite(&server, None, None).await.unwrap();
            let a2 = open(&dirs[2]).await;
            eventually("la nueva vale", || ok(&a2, &token(&nueva))).await;
            assert_eq!(b.members(&server).unwrap().len(), 2, "quien estaba dentro, sigue");
            let c = start(&dirs[3], "Carla").await;
            // Su código lleva la dirección de quien aloja, que ha cambiado.
            let ahora = a2.inner.dialable_addr().await;
            let guardada = || {
                let data = b.inner.store().addr(&a2.inner.device).unwrap().unwrap();
                postcard::from_bytes::<EndpointAddr>(&data).unwrap()
            };
            eventually("Beto sabe dónde está", || guardada().addrs == ahora.addrs).await;
            let lista = b.invites(&server).await.unwrap();
            let nueva = lista.iter().find(|i| i.id == hex(&token(&nueva))).unwrap();
            c.join_server(&nueva.code).await.unwrap();
            for n in [b, a2, c] {
                n.shutdown().await;
            }
        }
    }

    /// Conecta a `to` con esa clave y le dice `msgs`. Devuelve la conexión.
    async fn llama(to: &Node, seed: u8, msgs: &[Msg]) -> (Endpoint, Connection) {
        use crate::proto::write_msg;
        let sk = SecretKey::from_bytes(&[seed; 32]);
        let me = DeviceId(*sk.public().as_bytes());
        let ep = Endpoint::builder(presets::Minimal)
            .secret_key(sk)
            .alpns(vec![ALPN.to_vec()])
            .bind()
            .await
            .unwrap();
        let conn = ep.connect(to.inner.endpoint.addr(), ALPN).await.unwrap();
        let (mut send, mut recv) = conn.open_bi().await.unwrap();
        let mut ch = handshake(&mut send, &mut recv, true, &me, &to.inner.device).await.unwrap();
        for msg in msgs {
            write_msg(&mut send, &mut ch.seal, msg).await.unwrap();
        }
        // Si se sueltan, se cierra el flujo.
        rt::spawn(async move {
            let _keep = (send, ch);
            while crate::proto::read_frame(&mut recv).await.is_ok_and(|f| f.is_some()) {}
        });
        (ep, conn)
    }

    /// Las declaraciones pueden venir en muchos lotes: hasta el último no se
    /// admite al primer equipo de quien me dieron un código sin él.
    #[tokio::test(flavor = "multi_thread")]
    async fn no_me_fio_del_primero_hasta_oirlo_todo() {
        let dir = tempfile::TempDir::new().unwrap();
        let a = start(&dir, "Ana").await;
        let (sk, pq) = (SecretKey::from_bytes(&[21; 32]), PqSigner::from_seed(&[21; 32]));
        let (sk2, pq2) = (SecretKey::from_bytes(&[23; 32]), PqSigner::from_seed(&[23; 32]));
        let beto = *sk.public().as_bytes();
        let root = Root::from_seed(&[8; 64]);
        let first = DeviceId(beto);
        let otro = Peer { device: DeviceId(*sk2.public().as_bytes()), person: beto };
        let who = Who {
            person: beto,
            pq: pq_pin(pq.public()),
            first: None,
            card: None,
            via: vec![EndpointAddr::new(sk2.public())],
            gone: None,
        };
        a.add_contact(&FriendCode(who).encode()).unwrap();
        let (out, _rx) = mpsc::unbounded_channel();
        let oye = |msg| a.inner.handle(&otro, msg, &out).unwrap();
        oye(Msg::Claims(vec![
            SignedClaim::root(Signer { sk: &sk, pq: &pq }, &root),
            SignedClaim::device(&beto, root.signer(), Signer { sk: &sk2, pq: &pq2 }, 1),
        ]));
        let vale = || a.inner.store().speaks_for(&first, &beto).unwrap();
        assert!(!vale());
        oye(Msg::Summary { full: false, logs: vec![] });
        assert!(!vale());
        oye(Msg::Claims(vec![SignedClaim::revoke(&beto, root.signer(), DeviceId([5; 32]), None, 2)]));
        assert!(!vale());
        oye(Msg::Summary { full: true, logs: vec![] });
        assert!(vale(), "nadie ha dicho que esté de baja");
        a.shutdown().await;
    }

    /// Nadie entra en nombre de otro, y nadie cambia de nombre a medias.
    #[tokio::test(flavor = "multi_thread")]
    async fn solo_se_presenta_quien_puede() {
        let dir = tempfile::TempDir::new().unwrap();
        let a = start(&dir, "Ana").await;
        let keys = |n: u8| (SecretKey::from_bytes(&[n; 32]), PqSigner::from_seed(&[n; 32]));
        let (beto, malo, equipo) = (keys(21), keys(22), keys(23));
        fn de(k: &(SecretKey, PqSigner)) -> Signer<'_> {
            Signer { sk: &k.0, pq: &k.1 }
        }
        let id = |k: &(SecretKey, PqSigner)| *k.0.public().as_bytes();
        let (rb, rm) = (Root::from_seed(&[8; 64]), Root::from_seed(&[9; 64]));
        let iam = |p: &(SecretKey, PqSigner), r: &Root, d: &(SecretKey, PqSigner)| Msg::Iam {
            person: id(p),
            root: SignedClaim::root(de(p), r),
            device: SignedClaim::device(&id(p), r.signer(), de(d), 1),
        };
        let version = || Msg::Version(PROTO_VERSION);
        let d = DeviceId(id(&equipo));
        let quien = |a: &Node| a.inner.conns.lock().unwrap().get(&d).and_then(|l| l.first().map(|l| l.person));

        let bueno = iam(&beto, &rb, &equipo);
        let (_e1, c1) = llama(&a, 23, &[bueno.clone(), version()]).await;
        eventually("entra como Beto", || quien(&a) == Some(id(&beto))).await;
        // El certificado de otro equipo, o en nombre de otra persona, no vale.
        let Msg::Iam { root, device, .. } = bueno.clone() else { panic!() };
        let ajeno = Msg::Iam { person: id(&malo), root, device };
        for (seed, msgs) in [
            (22, vec![bueno.clone(), version()]),
            (23, vec![ajeno, version()]),
            (23, vec![bueno.clone(), bueno.clone(), version()]),
            // Beto ya tiene otra principal: esta no vale.
            (23, vec![iam(&beto, &rm, &equipo), version()]),
        ] {
            let (_e, c) = llama(&a, seed, &msgs).await;
            assert!(rt::timeout(Duration::from_secs(5), c.closed()).await.is_ok());
        }
        assert_eq!(quien(&a), Some(id(&beto)));
        // Presentarse tarde corta, y como otra persona sustituye lo anterior.
        let (_e2, c2) = llama(&a, 23, &[version(), bueno.clone()]).await;
        assert!(rt::timeout(Duration::from_secs(5), c2.closed()).await.is_ok());
        let (_e3, _c3) = llama(&a, 23, &[iam(&malo, &rm, &equipo), version()]).await;
        eventually("ahora es de Malo", || quien(&a) == Some(id(&malo))).await;
        assert!(rt::timeout(Duration::from_secs(5), c1.closed()).await.is_ok());
        eventually("y ya no de Beto", || !a.inner.is_online(&id(&beto))).await;
        // De baja para Beto no entra como Beto, y como Malo sigue.
        let from = Peer { device: DeviceId([1; 32]), person: id(&beto) };
        let baja = SignedClaim::revoke(&id(&beto), rb.signer(), d, None, 9);
        a.inner.learn_claims(&from, vec![baja], &mpsc::unbounded_channel().0).unwrap();
        let (_e4, c4) = llama(&a, 23, &[bueno, version()]).await;
        assert!(rt::timeout(Duration::from_secs(5), c4.closed()).await.is_ok());
        assert!(a.inner.store().speaks_for(&d, &id(&malo)).unwrap());
        a.shutdown().await;
    }

    // ── Tercera revisión ──

    /// Si quien me presenta a alguien no sabe nada de bajas, pregunto a los
    /// demás que estén conectados.
    #[tokio::test(flavor = "multi_thread")]
    async fn si_uno_no_sabe_de_bajas_pregunto_a_los_demas() {
        let dir = tempfile::TempDir::new().unwrap();
        let a = start(&dir, "Ana").await;
        let (_e, _c, mut rx) = llama_y_oye(&a, 23, &[Msg::Version(PROTO_VERSION)]).await;
        let d = DeviceId(*SecretKey::from_bytes(&[23; 32]).public().as_bytes());
        eventually("conecta uno nuevo", || a.inner.device_online(&d) && a.inner.knows_claims(&d)).await;
        let antiguo = Peer { device: DeviceId([4; 32]), person: [4; 32] };
        a.inner.ask_met(&[[7; 32]], &antiguo, &mpsc::unbounded_channel().0);
        let pregunta = rt::timeout(Duration::from_secs(5), async {
            while let Some(msg) = rx.recv().await {
                if matches!(&msg, Msg::ProfileRequest(ids) if ids.contains(&[7; 32])) {
                    return true;
                }
            }
            false
        });
        assert_eq!(pregunta.await.ok(), Some(true));
        a.shutdown().await;
    }

    /// Como `llama`, pero además entrega lo que contesta.
    async fn llama_y_oye(to: &Node, seed: u8, msgs: &[Msg]) -> (Endpoint, Connection, mpsc::UnboundedReceiver<Msg>) {
        use crate::proto::{read_msg, write_msg};
        let sk = SecretKey::from_bytes(&[seed; 32]);
        let me = DeviceId(*sk.public().as_bytes());
        let ep = Endpoint::builder(presets::Minimal)
            .secret_key(sk)
            .alpns(vec![ALPN.to_vec()])
            .bind()
            .await
            .unwrap();
        let conn = ep.connect(to.inner.endpoint.addr(), ALPN).await.unwrap();
        let (mut send, mut recv) = conn.open_bi().await.unwrap();
        let mut ch = handshake(&mut send, &mut recv, true, &me, &to.inner.device).await.unwrap();
        for msg in msgs {
            write_msg(&mut send, &mut ch.seal, msg).await.unwrap();
        }
        let (tx, rx) = mpsc::unbounded_channel();
        rt::spawn(async move {
            let _keep = send;
            while let Ok(Some(msg)) = read_msg(&mut recv, &mut ch.open).await {
                let _ = tx.send(msg);
            }
        });
        (ep, conn, rx)
    }

    /// El portátil robado de Beto pidió una clave que Ana aún no tenía. Lo dan
    /// de baja, vuelve a conectar sin decir de quién es, y cuando a Ana le
    /// llega la clave, se la manda.
    #[tokio::test(flavor = "multi_thread")]
    async fn una_clave_pedida_antes_de_la_baja_no_llega_despues() {
        use crate::event::epoch_id;
        let dir = tempfile::TempDir::new().unwrap();
        let a = start(&dir, "Ana").await;
        let (sk, pq) = (SecretKey::from_bytes(&[21; 32]), PqSigner::from_seed(&[21; 32]));
        let (sk2, pq2) = (SecretKey::from_bytes(&[23; 32]), PqSigner::from_seed(&[23; 32]));
        let beto = *sk.public().as_bytes();
        let d = DeviceId(*sk2.public().as_bytes());
        let root = Root::from_seed(&[8; 64]);
        let server = a.create_server("Amikos").unwrap();
        let log = parse_id(&server).unwrap();
        a.inner.publish(log, Payload::MemberAdd { member: beto }).unwrap();
        let iam = Msg::Iam {
            person: beto,
            root: SignedClaim::root(Signer { sk: &sk, pq: &pq }, &root),
            device: SignedClaim::device(&beto, root.signer(), Signer { sk: &sk2, pq: &pq2 }, 1),
        };
        let key: crate::crypto::Key = [77; 32];
        let epoch = epoch_id(&key);
        let pide = Msg::KeyRequest { log, epochs: vec![epoch] };
        let (_e1, c1, _rx1) = llama_y_oye(&a, 23, &[iam.clone(), Msg::Version(PROTO_VERSION), pide]).await;
        eventually("apunta la petición", || a.inner.key_waiting.lock().unwrap().contains_key(&(log, epoch))).await;

        let baja = SignedClaim::revoke(&beto, root.signer(), d, None, 9);
        let from = Peer { device: DeviceId([1; 32]), person: beto };
        a.inner.learn_claims(&from, vec![baja], &mpsc::unbounded_channel().0).unwrap();
        assert!(rt::timeout(Duration::from_secs(5), c1.closed()).await.is_ok());
        eventually("fuera", || !a.inner.device_online(&d)).await;
        // Como Beto ya no entra; como «la persona de esa clave», sí.
        let (_e2, _c2, mut rx) = llama_y_oye(&a, 23, &[Msg::Version(PROTO_VERSION)]).await;
        eventually("vuelve como un desconocido", || a.inner.device_online(&d)).await;
        assert!(!a.inner.store().is_member(&log, &d.0).unwrap());

        a.inner.learn_keys(log, vec![key]).unwrap();
        let llega = rt::timeout(Duration::from_secs(5), async {
            while let Some(msg) = rx.recv().await {
                if matches!(&msg, Msg::Keys { log: l, keys } if *l == log && keys.contains(&key)) {
                    return true;
                }
            }
            false
        })
        .await;
        assert_ne!(llega.ok(), Some(true), "el equipo de baja recibe la clave");
        a.shutdown().await;
    }

    /// Qué versiones reciben claves, por todos los caminos: la recién creada,
    /// la que se pidió antes de tenerla, la que se pide teniéndola ya, y las de
    /// lo reservado, al crearlo y al pedirlas.
    #[tokio::test(flavor = "multi_thread")]
    async fn las_claves_van_a_versiones_que_las_reciben() {
        for (version, changed, gets) in
            [(KEYS_VERSION - 1, false, true), (KEYS_VERSION - 1, true, false), (KEYS_VERSION, true, true)]
        {
            claves_segun_version(version, changed, gets).await;
        }
    }

    async fn claves_segun_version(version: u32, changed: bool, gets: bool) {
        use crate::event::epoch_id;
        let case = format!("versión {version}, con cambios {changed}");
        let dir = tempfile::TempDir::new().unwrap();
        let a = start(&dir, "Ana").await;
        let (sk, pq) = (SecretKey::from_bytes(&[21; 32]), PqSigner::from_seed(&[21; 32]));
        let (sk2, pq2) = (SecretKey::from_bytes(&[23; 32]), PqSigner::from_seed(&[23; 32]));
        let beto = *sk.public().as_bytes();
        let carla = DeviceId(*SecretKey::from_bytes(&[31; 32]).public().as_bytes());
        let server = a.create_server("Amikos").unwrap();
        let log = parse_id(&server).unwrap();
        let channel = a.channels(&server).unwrap()[0].id.clone();
        let other = *SecretKey::from_bytes(&[41; 32]).public().as_bytes();
        for member in [beto, carla.0, other] {
            a.inner.publish(log, Payload::MemberAdd { member }).unwrap();
        }
        let key: crate::crypto::Key = [77; 32];
        let ask = Msg::KeyRequest { log, epochs: vec![epoch_id(&key)] };
        let (_e1, _c1, mut rx) = llama_y_oye(&a, 31, &[Msg::Version(version), ask.clone()]).await;
        eventually("apunta la petición", || {
            a.inner.key_waiting.lock().unwrap().contains_key(&(log, epoch_id(&key)))
        })
        .await;
        if changed {
            let root = Root::from_seed(&[8; 64]);
            let device = DeviceId(*sk2.public().as_bytes());
            let claims = vec![
                SignedClaim::root(Signer { sk: &sk, pq: &pq }, &root),
                SignedClaim::device(&beto, root.signer(), Signer { sk: &sk2, pq: &pq2 }, 1),
                SignedClaim::revoke(&beto, root.signer(), device, None, 9),
            ];
            let from = Peer { device: DeviceId([1; 32]), person: beto };
            a.inner.learn_claims(&from, claims, &mpsc::unbounded_channel().0).unwrap();
            assert!(a.inner.store().has_revoked(&beto).unwrap());
        }

        // Al salir alguien, lo siguiente que escriba Ana estrena clave.
        a.inner.publish(log, Payload::MemberRemove { member: other }).unwrap();

        // Lo que llega hasta el siguiente evento: las claves van delante.
        async fn keys_before(
            rx: &mut mpsc::UnboundedReceiver<Msg>,
            end: impl Fn(&Msg) -> bool,
        ) -> Vec<crate::crypto::Key> {
            rt::timeout(Duration::from_secs(20), async {
                let mut all = Vec::new();
                while let Some(msg) = rx.recv().await {
                    if end(&msg) {
                        return all;
                    }
                    if let Msg::Keys { keys, .. } | Msg::Secrets { keys, .. } = msg {
                        all.extend(keys);
                    }
                }
                panic!("se cortó la conexión");
            })
            .await
            .expect("no llega el evento")
        }
        // Lo último que ha escrito Ana: delante puede ir su @, sin clave.
        let last = || {
            let clock = a.inner.store().clock(&log).unwrap().clock;
            let seq = clock.iter().find(|(author, _)| author.0 == a.inner.me).unwrap().1;
            move |m: &Msg| matches!(m, Msg::Push(raw) if Event::verify(raw.clone()).unwrap().body.seq == seq)
        };
        a.send_message(&server, Some(&channel), "uno", None).unwrap();
        assert_eq!(!keys_before(&mut rx, last()).await.is_empty(), gets, "recién creada: {case}");
        a.inner.learn_keys(log, vec![key]).unwrap();
        a.send_message(&server, Some(&channel), "dos", None).unwrap();
        assert_eq!(keys_before(&mut rx, last()).await.contains(&key), gets, "pedida antes: {case}");
        let who = [hex(&carla.0)];
        let id = a.calendar_put(&server, Some(&channel), None, "cita", "", 1_000, 2_000, false, 2, &who).unwrap();
        let secret = a.inner.store().calendar_event(&log, &parse_id(&id).unwrap()).unwrap().unwrap().secret.unwrap();
        let reserved = a.inner.store().private_key(&log, &secret).unwrap().unwrap();
        assert_eq!(keys_before(&mut rx, last()).await.contains(&reserved), gets, "reservada al crearla: {case}");

        let all = Msg::Summary { full: false, logs: vec![crate::proto::LogClock { log, clock: vec![] }] };
        let ask_reserved = Msg::SecretRequest { log, ids: vec![secret] };
        let (_e2, _c2, mut rx) = llama_y_oye(&a, 31, &[Msg::Version(version), ask, ask_reserved, all]).await;
        let events = |m: &Msg| matches!(m, Msg::Events(_));
        let got = keys_before(&mut rx, events).await;
        assert_eq!(got.contains(&key), gets, "pedida después: {case}");
        assert_eq!(got.contains(&reserved), gets, "reservada al pedirla: {case}");
        a.shutdown().await;
    }

    /// El código demuestra que el primer equipo está de baja. Un tercer equipo
    /// de Beto que estuvo apagado y no lo sabe conecta antes: no basta para
    /// volver a fiarse del robado. Sin prueba, o con una falsa, sí.
    #[tokio::test(flavor = "multi_thread")]
    async fn un_equipo_desactualizado_no_levanta_la_desconfianza() {
        desactualizado(true).await;
        desactualizado(false).await;
    }

    async fn desactualizado(firma_buena: bool) {
        let dir = tempfile::TempDir::new().unwrap();
        let a = start(&dir, "Ana").await;
        let (sk, pq) = (SecretKey::from_bytes(&[21; 32]), PqSigner::from_seed(&[21; 32]));
        let (sk3, pq3) = (SecretKey::from_bytes(&[25; 32]), PqSigner::from_seed(&[25; 32]));
        let beto = *sk.public().as_bytes();
        let root = Root::from_seed(&[8; 64]);
        let is_root = SignedClaim::root(Signer { sk: &sk, pq: &pq }, &root);
        let Some(Claim::Root { card, .. }) = is_root.claim() else { panic!() };
        // La de otro equipo no vale.
        let baja = SignedClaim::revoke(&beto, root.signer(), DeviceId(beto), None, 9);
        let mut prueba = crate::account::Gone::of(&baja).unwrap();
        prueba.ts += u64::from(!firma_buena);
        let who = Who {
            person: beto,
            pq: pq_pin(pq.public()),
            first: None,
            card: Some(Card { root: root.pin(), sig: card }),
            via: vec![EndpointAddr::new(SecretKey::from_bytes(&[23; 32]).public())],
            gone: Some(prueba),
        };
        let FriendCode(leido) = FriendCode::decode(&FriendCode(who.clone()).encode()).unwrap();
        assert_eq!(leido, who);
        a.add_contact(&FriendCode(who).encode()).unwrap();
        let robado = DeviceId(beto);
        let entra = |a: &Node| a.inner.store().speaks_for(&robado, &beto).unwrap();
        assert!(!entra(&a));
        let iam = Msg::Iam {
            person: beto,
            root: is_root,
            device: SignedClaim::device(&beto, root.signer(), Signer { sk: &sk3, pq: &pq3 }, 1),
        };
        let resumen = Msg::Summary { full: true, logs: vec![] };
        let (_e, _c) = llama(&a, 25, &[iam, Msg::Version(PROTO_VERSION), resumen]).await;
        if !firma_buena {
            eventually("nada demuestra que esté de baja", || entra(&a)).await;
            a.shutdown().await;
            return;
        }
        let d3 = DeviceId(*sk3.public().as_bytes());
        eventually("conecta el tercero", || a.inner.device_online(&d3)).await;
        rt::sleep(Duration::from_secs(1)).await;
        assert!(!entra(&a));
        // Cuando llega la baja, ya no hace falta desconfiar por el código.
        let tercero = Peer { device: d3, person: beto };
        let (out, _rx) = mpsc::unbounded_channel();
        a.inner.learn_claims(&tercero, vec![baja], &out).unwrap();
        a.inner.handle(&tercero, Msg::Summary { full: true, logs: vec![] }, &out).unwrap();
        assert!(!a.inner.store().wary(&beto).unwrap());
        assert!(!entra(&a));
        a.shutdown().await;
    }

    /// Pedir perfiles de gente que no existe no se apunta ni cuesta nada.
    #[tokio::test(flavor = "multi_thread")]
    async fn pedir_perfiles_inventados_no_llena_la_memoria() {
        let dir = tempfile::TempDir::new().unwrap();
        let a = start(&dir, "Ana").await;
        let (_e, _c) = llama(&a, 23, &[Msg::Version(PROTO_VERSION)]).await;
        let d = DeviceId(*SecretKey::from_bytes(&[23; 32]).public().as_bytes());
        eventually("conecta un desconocido", || a.inner.device_online(&d) && a.inner.knows_claims(&d)).await;
        let peer = Peer { device: d, person: d.0 };
        let (out, _rx) = mpsc::unbounded_channel();
        for _ in 0..200 {
            let ids = (0..256).map(|_| rand::random()).collect();
            a.inner.handle(&peer, Msg::ProfileRequest(ids), &out).unwrap();
        }
        assert_eq!(a.inner.told.lock().unwrap().len(), 0);
        a.inner.handle(&peer, Msg::ProfileRequest(vec![a.inner.me]), &out).unwrap();
        assert_eq!(a.inner.told.lock().unwrap().len(), 1);
        a.shutdown().await;
    }

    /// Lo mismo que `un_miembro_no_tapa_la_baja_de_otro`, con nodos reales: Ana
    /// entra en el servidor, se entera de la baja y al ladrón no le da nada.
    #[tokio::test(flavor = "multi_thread")]
    async fn un_miembro_no_tapa_la_baja_con_nodos() {
        let dirs: Vec<_> = (0..2).map(|_| tempfile::TempDir::new().unwrap()).collect();
        let b = start(&dirs[0], "Beto").await;
        let keys = |n: u8| (SecretKey::from_bytes(&[n; 32]), PqSigner::from_seed(&[n; 32]));
        fn de(k: &(SecretKey, PqSigner)) -> Signer<'_> {
            Signer { sk: &k.0, pq: &k.1 }
        }
        let id = |k: &(SecretKey, PqSigner)| *k.0.public().as_bytes();
        let (carla, malo, robado) = (keys(21), keys(22), keys(23));
        let (rc, rm) = (Root::from_seed(&[8; 64]), Root::from_seed(&[9; 64]));
        let server = b.create_server("Amikos").unwrap();
        let log = parse_id(&server).unwrap();
        for m in [&carla, &malo] {
            b.inner.publish(log, Payload::MemberAdd { member: id(m) }).unwrap();
        }
        let a_medida = |person: Id32, r: &Root, device: DeviceId, alta: bool, ts: &mut u64| loop {
            *ts += 1;
            let root = *r.signer().sk.public().as_bytes();
            let claim = Claim::Revoke { person, root, device, cut: None, ts: *ts };
            let huella = blake3::hash(&postcard::to_stdvec(&claim).unwrap());
            if (huella.as_bytes()[0] >= 16) == alta {
                break SignedClaim::create(&claim, &[r.signer()]);
            }
        };
        let cuenta = |quien: Id32, claims: Vec<SignedClaim>| {
            let from = Peer { device: DeviceId(quien), person: quien };
            for lote in claims.chunks(CLAIMS_BATCH) {
                b.inner.learn_claims(&from, lote.to_vec(), &mpsc::unbounded_channel().0).unwrap();
            }
        };
        let d = DeviceId(id(&robado));
        let is_root = SignedClaim::root(de(&carla), &rc);
        let cert = SignedClaim::device(&id(&carla), rc.signer(), de(&robado), 1);
        let baja = a_medida(id(&carla), &rc, d, true, &mut 0);
        cuenta(id(&carla), vec![is_root.clone(), cert.clone(), baja]);
        let mut ts = 0;
        let mut basura = vec![SignedClaim::root(de(&malo), &rm)];
        for i in 0..4095u32 {
            let mut x = [0xEE; 32];
            x[..4].copy_from_slice(&i.to_le_bytes());
            basura.push(a_medida(id(&malo), &rm, DeviceId(x), false, &mut ts));
        }
        cuenta(id(&malo), basura);
        assert!(b.inner.store().is_revoked(&id(&carla), &d).unwrap());

        let a = start(&dirs[1], "Ana").await;
        // Con tanto que comprobar, la entrada puede pasarse de su plazo.
        let entrada = a.join_server(&b.create_invite(&server, None, None).await.unwrap()).await;
        assert!(entrada.is_ok());
        for _ in 0..240 {
            if a.inner.store().is_member(&log, &a.inner.me).unwrap() { break; }
            rt::sleep(Duration::from_millis(500)).await;
        }
        eventually("se entera de la baja", || a.inner.store().is_revoked(&id(&carla), &d).unwrap()).await;
        assert!(a.inner.store().is_member(&log, &id(&carla)).unwrap());

        let iam = Msg::Iam { person: id(&carla), root: is_root, device: cert };
        let (_e, _c, mut rx) = llama_y_oye(&a, 23, &[iam, Msg::Version(PROTO_VERSION)]).await;
        // Se le cuelga, o se le trata como a un desconocido; nunca como a Carla.
        let channel = a.channels(&server).unwrap()[0].id.clone();
        a.send_message(&server, Some(&channel), "secreto posterior", None).unwrap();
        let oye = rt::timeout(Duration::from_secs(5), async {
            while let Some(msg) = rx.recv().await {
                if matches!(msg, Msg::Keys { .. } | Msg::Push(_) | Msg::Events(_)) {
                    return true;
                }
            }
            false
        });
        assert_ne!(oye.await.ok(), Some(true), "el equipo de baja recibe algo");
        assert!(!a.inner.is_online(&id(&carla)));
        for n in [a, b] {
            n.shutdown().await;
        }
    }

    // ── Cuarta revisión ──

    /// Ana entra en el servidor de Beto con su cupo ya gastado. Al
    /// conocer a Carla vuelve a preguntar, y la baja le llega.
    #[tokio::test(flavor = "multi_thread")]
    async fn al_entrar_con_el_cupo_gastado_llega_la_baja() {
        let dirs: Vec<_> = (0..2).map(|_| tempfile::TempDir::new().unwrap()).collect();
        let b = start(&dirs[0], "Beto").await;
        let a = start(&dirs[1], "Ana").await;
        let keys = |n: u8| (SecretKey::from_bytes(&[n; 32]), PqSigner::from_seed(&[n; 32]));
        let (carla, robado) = (keys(21), keys(23));
        let id = *carla.0.public().as_bytes();
        let d = DeviceId(*robado.0.public().as_bytes());
        let root = Root::from_seed(&[8; 64]);
        let server = b.create_server("Amikos").unwrap();
        b.inner.publish(parse_id(&server).unwrap(), Payload::MemberAdd { member: id }).unwrap();
        let claims = vec![
            SignedClaim::root(Signer { sk: &carla.0, pq: &carla.1 }, &root),
            SignedClaim::device(&id, root.signer(), Signer { sk: &robado.0, pq: &robado.1 }, 1),
            SignedClaim::revoke(&id, root.signer(), d, None, 9),
        ];
        let from = Peer { device: DeviceId(id), person: id };
        b.inner.learn_claims(&from, claims, &mpsc::unbounded_channel().0).unwrap();
        a.inner.store().gasta_cupo(&[6; 32], &b.inner.me);
        a.join_server(&b.create_invite(&server, None, None).await.unwrap()).await.unwrap();
        eventually("llega la baja", || a.inner.store().is_revoked(&id, &d).unwrap()).await;
        for n in [a, b] {
            n.shutdown().await;
        }
    }

    /// Quien se entera por un tercero de la baja del primer equipo recibe de él
    /// también el perfil que firma el que la da, sin volver a conectar. Da
    /// igual si al tercero le llega antes la baja o el perfil.
    #[tokio::test(flavor = "multi_thread")]
    async fn con_la_baja_se_reenvia_el_perfil() {
        reenvia(false).await;
        reenvia(true).await;
    }

    async fn reenvia(perfil_antes: bool) {
        let dirs: Vec<_> = (0..2).map(|_| tempfile::TempDir::new().unwrap()).collect();
        let b = start(&dirs[0], "Beto").await;
        let a = start(&dirs[1], "Ana").await;
        let keys = |n: u8| (SecretKey::from_bytes(&[n; 32]), PqSigner::from_seed(&[n; 32]));
        let (primero, segundo) = (keys(21), keys(23));
        let id = *primero.0.public().as_bytes();
        let d = DeviceId(*segundo.0.public().as_bytes());
        let root = Root::from_seed(&[8; 64]);
        let server = b.create_server("Amikos").unwrap();
        b.inner.publish(parse_id(&server).unwrap(), Payload::MemberAdd { member: id }).unwrap();
        let carla = Peer { device: d, person: id };
        let (out, _rx) = mpsc::unbounded_channel();
        let viejo = SignedProfile::create(&primero.0, &primero.1, "Carla".into(), None, 0, String::new(), 5);
        b.inner.handle(&carla, Msg::Profiles(vec![viejo]), &out).unwrap();
        b.inner.learn_claims(&carla, vec![
            SignedClaim::root(Signer { sk: &primero.0, pq: &primero.1 }, &root),
            SignedClaim::device(&id, root.signer(), Signer { sk: &segundo.0, pq: &segundo.1 }, 1),
        ], &out).unwrap();
        a.join_server(&b.create_invite(&server, None, None).await.unwrap()).await.unwrap();
        let nombre = |n: &Node| n.inner.store().own_profile(&id).unwrap().name;
        eventually("Ana la conoce", || nombre(&a) == "Carla").await;
        // Que acabe de preguntar por ella, como hace al entrar.
        eventually("ya es miembro", || a.inner.store().is_member(&parse_id(&server).unwrap(), &id).unwrap()).await;
        rt::sleep(Duration::from_secs(3)).await;
        // El segundo quita el primero y firma el perfil; solo está con Beto.
        let baja = SignedClaim::revoke(&id, root.signer(), DeviceId(id), None, 9);
        let body = ProfileBody {
            person: id,
            device: d,
            pin: pq_pin(segundo.1.public()),
            ts: now_ms(),
            name: "Carla nueva".into(),
            avatar: None,
            status: 0,
            status_text: String::new(),
        };
        let nuevo = crate::event::DeviceProfile::create(&segundo.0, &segundo.1, &body);
        let perfil = Msg::DeviceProfiles(vec![nuevo]);
        if perfil_antes {
            b.inner.handle(&carla, perfil, &out).unwrap();
            b.inner.learn_claims(&carla, vec![baja], &out).unwrap();
        } else {
            b.inner.learn_claims(&carla, vec![baja], &out).unwrap();
            b.inner.handle(&carla, perfil, &out).unwrap();
        }
        assert_eq!(nombre(&b), "Carla nueva");
        eventually("a Ana le llega la baja", || a.inner.store().is_revoked(&id, &DeviceId(id)).unwrap()).await;
        eventually("y el nombre", || nombre(&a) == "Carla nueva").await;
        assert!(a.inner.device_online(&b.inner.device));
        for n in [a, b] {
            n.shutdown().await;
        }
    }
}

#[cfg(test)]
mod arreglo_e_tests {
    use super::caught_up_with;

    /// Un solo compañero no basta si hay otros conectados que aún no han
    /// dicho qué tienen, o si alguno va por delante; un resumen vacío no da
    /// a nadie por al día.
    #[test]
    fn al_dia_con_todos_los_conectados() {
        // Nadie conectado comparte el servidor: no hay con quién comparar.
        assert!(!caught_up_with(&[]));
        // Uno con algo y no va por delante: al día.
        assert!(caught_up_with(&[Some((false, true))]));
        // Uno solo, con un resumen vacío: no basta.
        assert!(!caught_up_with(&[Some((false, false))]));
        // Otro conectado aún no ha dicho nada.
        assert!(!caught_up_with(&[Some((false, true)), None]));
        // Otro va por delante, aunque el primero no.
        assert!(!caught_up_with(&[Some((false, true)), Some((true, true))]));
        // Uno vacío y otro con algo, ninguno por delante: al día.
        assert!(caught_up_with(&[Some((false, false)), Some((false, true))]));
    }
}

/// Lo que llega de quien ya está fuera. Los nodos no se conectan: se les
/// entrega a mano, así el orden es siempre el mismo.
#[cfg(test)]
mod llegada_tests {
    use super::*;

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
        node.set_name(name).unwrap();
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

    /// `x` le da a `y` todo lo que le falta, sin que `y` le conteste.
    fn da(x: &Node, y: &Node, log: &Id32) {
        let clock = y.inner.store().clock(log).unwrap().clock;
        let events = x.inner.store().events_after(log, &clock).unwrap();
        let _ = y.inner.handle(&peer(x), Msg::Events(events), &mpsc::unbounded_channel().0);
    }

    async fn pausa() {
        rt::sleep(Duration::from_millis(20)).await;
    }

    /// Lo que alguien firma después de quedar fuera no cuenta, tampoco si
    /// luego lo vetan: ni sus mensajes ni a quien haya dado de alta. Da igual
    /// si no lo sabía (1), si llega directo (2) y si entre medias la dueña
    /// firma otra orden (3).
    #[tokio::test(flavor = "multi_thread")]
    async fn vetar_a_quien_ya_esta_fuera_no_cuenta_lo_de_despues() {
        let mut mal = Vec::new();
        for caso in 1..=3 {
            let dirs: Vec<_> = (0..3).map(|_| tempfile::TempDir::new().unwrap()).collect();
            let a = start(&dirs[0], "Ana").await;
            let b = start(&dirs[1], "Beto").await;
            let c = start(&dirs[2], "Carla").await;
            let x = *SecretKey::from_bytes(&[41; 32]).public().as_bytes();
            let server = a.create_server("Amikos").unwrap();
            let log = parse_id(&server).unwrap();
            let channel = a.channels(&server).unwrap()[0].id.clone();
            for n in [&b, &c] {
                let code = a.create_invite(&server, None, None).await.unwrap();
                let token = ServerInvite::decode(&code).unwrap().token;
                n.inner.store().add_pending_join(&log, &token, &a.inner.me, true, &[a.inner.device]).unwrap();
                junta(n, &a);
                assert!(n.inner.store().is_member(&log, &n.inner.me).unwrap(), "entra");
                // Sin conexión de verdad no se apunta solo.
                n.inner.store().mark_caught_up(&log).unwrap();
            }
            junta(&a, &b);
            b.send_message(&server, Some(&channel), "antes", None).unwrap();
            junta(&a, &b);
            junta(&b, &c);
            junta(&a, &c);
            pausa().await;
            a.expel_member(&server, &hex(&b.inner.me)).unwrap();
            pausa().await;
            b.inner.publish(log, Payload::MemberAdd { member: x }).unwrap();
            for n in 0..3 {
                b.send_message(&server, Some(&channel), &format!("después {n}"), None).unwrap();
            }
            if caso == 1 {
                junta(&b, &c);
            } else {
                da(&b, &a, &log);
            }
            junta(&a, &c);
            let mira = |cuando: &str, mal: &mut Vec<String>| {
                for n in [&a, &c] {
                    let ve: Vec<_> = n.messages(&server, Some(&channel), None, 200).unwrap().into_iter().map(|m| m.text).collect();
                    let dentro = n.inner.store().is_member(&log, &x).unwrap();
                    if ve != ["antes"] || dentro {
                        mal.push(format!("caso {caso}, {cuando}: {ve:?}, alta {dentro}"));
                    }
                }
            };
            mira("fuera", &mut mal);
            let tiene = a.inner.store().clock(&log).unwrap().clock.iter().find(|(p, _)| *p == AuthorId::first_of(&b.inner.me)).unwrap().1;
            assert!(tiene > 3, "la dueña lo tiene guardado: {tiene}");
            if caso == 3 {
                a.create_channel(&server, "otro", ChannelKind::Text).unwrap();
                junta(&a, &c);
                mira("otra orden", &mut mal);
            }
            a.ban_member(&server, &hex(&b.inner.me)).unwrap();
            junta(&a, &c);
            mira("vetado", &mut mal);
            for n in [a, b, c] {
                n.shutdown().await;
            }
        }
        assert!(mal.is_empty(), "{mal:#?}");
    }
}

/// Los perfiles de `REABRE_DIR`, hechos y cortados con la versión de antes: al
/// abrirlos con esta se ve lo que esperaba. Lo pasa `reabre.mjs`.
#[cfg(test)]
mod reabre_tests {
    use super::*;

    #[tokio::test(flavor = "multi_thread")]
    async fn mide_reabrir() {
        let Ok(dir) = std::env::var("REABRE_DIR") else { return };
        let mut mal = Vec::new();
        for caso in ["canal", "clave"] {
            let dir = std::path::Path::new(&dir).join(caso);
            let sitio = std::fs::read_to_string(dir.join("sitio")).unwrap();
            let (server, canal) = sitio.split_once(' ').unwrap();
            for vez in 1..=2 {
                let n = Node::start(Config {
                    data_dir: dir.clone(),
                    network: Network::Local,
                    db_key: None,
                    audio: Some(Arc::new(crate::voice::SilentHost)),
                    games: false,
                })
                .await
                .unwrap();
                let ve = || -> Vec<String> {
                    n.messages(server, Some(canal), None, 200).unwrap().into_iter().map(|m| m.text).collect()
                };
                let nada_mas = ve();
                rt::sleep(Duration::from_secs(5)).await;
                let luego = ve();
                println!("caso {caso}, apertura {vez}: {nada_mas:?}, a los 5 s {luego:?}");
                if nada_mas != ["uno"] || luego != ["uno"] {
                    mal.push(format!("caso {caso}, apertura {vez}"));
                }
                n.shutdown().await;
                drop(n);
                rt::sleep(Duration::from_millis(300)).await;
            }
        }
        assert!(mal.is_empty(), "no se ve: {mal:?}");
    }
}
