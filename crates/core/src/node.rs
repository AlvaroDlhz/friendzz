//! El nodo: mantiene conexiones con los demás, sincroniza los registros y
//! ofrece la API que usa la interfaz.

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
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
        ChannelId, DM_CHANNEL, EpochId, Event, EventBody, Id32, Payload, SignedEvent,
        SignedProfile, blob_hash, epoch_id, hex, image_mime, now_ms, parse_status, pq_pin,
        status_name, unhex, valid_emoji, valid_name, valid_status, valid_text,
    },
    files::{
        FileRef, FileStore, MAX_THUMB_BYTES, READ_BLOCKS, Upload, WIRE_CHUNK, clean_file_name,
    },
    proto::{ALPN, BATCH_BYTES, Msg, PROTO_VERSION, handshake, read_msg, write_msg},
    store::{Applied, Ingest, OwnProfile, Store},
    views::{
        AudioView, ChannelView, ContactView, Me, MemberView, MessageView, NodeEvent, Security,
        ServerView, VoiceCurrent, VoiceParticipant, VoiceView,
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
}

impl DbKey {
    /// Clave guardada en un archivo de la carpeta del perfil.
    pub fn from_file(data_dir: &std::path::Path) -> Result<DbKey> {
        std::fs::create_dir_all(data_dir)?;
        Ok(DbKey {
            key: crate::store::file_key(data_dir)?,
            store: KeyStore::File,
        })
    }

    /// Si el perfil ya tiene una base cifrada, cuya clave no se puede perder.
    pub fn needed(data_dir: &std::path::Path) -> Result<bool> {
        crate::store::has_encrypted_db(data_dir)
    }
}

/// Ajuste guardado: no usar conexiones directas.
const RELAY_ONLY: &str = "relay_only";

type Outbox = mpsc::UnboundedSender<Msg>;

/// Una conexión abierta con otro usuario.
struct Link {
    id: u64,
    out: Outbox,
    conn: Connection,
    /// Clave de los paquetes de voz que envío por ella.
    voice_tx: Key,
    /// Paquetes de voz enviados: ninguno repite número.
    sent: AtomicU64,
}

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
    files: FileStore,
    /// Archivos que la interfaz está entregando para enviarlos.
    uploads: Mutex<HashMap<u64, Upload>>,
    next_upload: AtomicU64,
    downloads: Mutex<HashMap<Id32, Download>>,
}

/// Descarga en curso de un archivo adjunto.
struct Download {
    log: Id32,
    /// Tamaño del archivo cifrado.
    size: u64,
    done: u64,
    part: std::fs::File,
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
        std::fs::create_dir_all(&config.data_dir)?;
        let mut store = Store::open(
            &config.data_dir.join("friendzz.db"),
            config.db_key.as_ref().map(|k| &k.key),
        )?;
        let key_store = config.db_key.as_ref().map(|k| k.store);
        // Sin transportes IP todo pasa por el relay y nadie ve mi dirección.
        let relay_only = config.network == Network::Public && store.flag(RELAY_ONLY)?;
        let sk = store.secret_key()?;
        let pq = PqSigner::from_seed(&store.pq_seed()?);
        let me = *sk.public().as_bytes();
        store.resign_own(&me, &pq)?;
        // Tras actualizar, lo que la versión anterior no entendía se aplica.
        store.retry_unknown(&me, now_ms())?;
        let outdated = store.has_unknown()?;
        store.gc_blobs()?;
        let files = FileStore::open(config.data_dir.join("files"))?;
        files.gc(&store.file_ids()?)?;
        store.set_files(files.clone());
        // Un perfil anterior a las firmas post-cuánticas se vuelve a firmar.
        let stale_profile =
            valid_name(&store.own_profile(&me)?.name) && store.pq_key(&me)?.is_none();

        let builder = match config.network {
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
            files,
            uploads: Mutex::new(HashMap::new()),
            next_upload: AtomicU64::new(1),
            downloads: Mutex::new(HashMap::new()),
        });
        if stale_profile {
            inner.update_profile(|_, _| Ok(()))?;
        }

        tokio::spawn(accept_loop(inner.clone()));
        tokio::spawn(connect_loop(inner.clone()));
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
        Ok(Me {
            id: hex(&self.inner.me),
            name: profile.name,
            avatar: store.own_avatar_view(&self.inner.me)?,
            status: status_name(profile.status),
            status_text: profile.status_text,
        })
    }

    // ── Seguridad ───────────────────────────────────────────────────────

    pub fn security(&self) -> Result<Security> {
        Ok(Security {
            key_store: match self.inner.key_store {
                Some(KeyStore::Keyring) => "keyring",
                Some(KeyStore::File) => "file",
                None => "none",
            },
            relay_only: self.inner.store().flag(RELAY_ONLY)?,
            relay_only_active: self.inner.relay_only,
            public_network: self.inner.network == Network::Public,
        })
    }

    /// Hay algo que esta versión no entiende: conviene actualizar.
    pub fn outdated(&self) -> bool {
        self.inner.outdated.load(Ordering::Relaxed)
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
        })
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
        })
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
        inner.store().contacts(|id| inner.is_online(id))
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

    pub fn servers(&self) -> Result<Vec<ServerView>> {
        self.inner.store().servers(&self.inner.me)
    }

    pub fn create_channel(&self, server: &str, name: &str, voice: bool) -> Result<String> {
        let log = parse_id(server)?;
        let name = name.trim().to_string();
        if !valid_name(&name) {
            return Err(Error::Invalid(
                "el nombre debe tener entre 1 y 64 caracteres",
            ));
        }
        let info = self
            .inner
            .store()
            .log_info(&log)?
            .filter(|i| i.is_server)
            .ok_or(Error::NotFound)?;
        if info.owner != Some(self.inner.me) {
            return Err(Error::Forbidden);
        }
        let channel: ChannelId = rand::random();
        let payload = if voice {
            Payload::VoiceChannelCreate { channel, name }
        } else {
            Payload::ChannelCreate { channel, name }
        };
        self.inner.publish(log, payload)?;
        Ok(hex(&channel))
    }

    pub fn channels(&self, server: &str) -> Result<Vec<ChannelView>> {
        self.inner.store().channels(&parse_id(server)?)
    }

    pub fn members(&self, server: &str) -> Result<Vec<MemberView>> {
        let inner = &self.inner;
        inner
            .store()
            .members(&parse_id(server)?, &inner.me, |id| inner.is_online(id))
    }

    /// Genera un código de invitación. Quien lo use entra a través de mí,
    /// así que tengo que estar en línea en ese momento.
    pub async fn create_invite(&self, server: &str) -> Result<String> {
        let log = parse_id(server)?;
        let token: [u8; 16] = rand::random();
        {
            let mut store = self.inner.store();
            if !store.is_member(&log, &self.inner.me)? {
                return Err(Error::NotFound);
            }
            store.create_invite(&log, &token)?;
        }
        Ok(ServerInvite {
            server: log,
            token,
            inviter: self.inner.dialable_addr().await,
            inviter_pq: pq_pin(self.inner.pq.public()),
        }
        .encode())
    }

    /// Entra en un servidor con un código de invitación.
    pub async fn join_server(&self, code: &str) -> Result<String> {
        let invite = ServerInvite::decode(code)?;
        let inviter = *invite.inviter.id.as_bytes();
        let server = hex(&invite.server);
        if inviter == self.inner.me {
            return Err(Error::Invalid("esa invitación la creaste tú"));
        }
        let mut updates = self.subscribe();
        {
            let mut store = self.inner.store();
            if store.log_info(&invite.server)?.is_some() {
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
                if self.inner.store().log_info(&invite.server)?.is_some() {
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
        tokio::time::timeout(JOIN_WAIT, wait)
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
        let log = parse_id(chat)?;
        let text = text.trim().to_string();
        if !valid_text(&text) {
            return Err(Error::Invalid("el mensaje está vacío o es demasiado largo"));
        }
        let channel = self.text_channel(&log, channel)?;
        let payload = match reply_to {
            Some(id) => Payload::Reply {
                channel,
                text,
                reply_to: parse_id(id)?,
            },
            None => Payload::Message { channel, text },
        };
        self.inner.publish(log, payload)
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
        let left = {
            let mut voice = self.inner.voice.lock().unwrap();
            voice.speaking.clear();
            voice.current.take().map(|c| c.server)
        };
        match left {
            Some(server) => self.inner.announce_voice(server),
            None => Ok(()),
        }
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
            }),
            participants,
        }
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
        attachment: Attachment,
    ) -> Result<()> {
        let log = parse_id(chat)?;
        let text = text.trim().to_string();
        if !text.is_empty() && !valid_text(&text) {
            return Err(Error::Invalid("el mensaje es demasiado largo"));
        }
        let channel = self.text_channel(&log, channel)?;
        let reply_to = reply_to.map(parse_id).transpose()?;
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
        let file = FileRef {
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
        };
        let sent = self.inner.publish(
            log,
            Payload::File {
                channel,
                text,
                reply_to,
                file,
            },
        );
        if sent.is_err() {
            self.inner.gc_files()?;
        }
        sent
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

    /// Guarda el archivo descifrado donde el usuario eligió.
    pub fn export_file(&self, id: &str, dest: &std::path::Path) -> Result<()> {
        let file = self.inner.own_file(&parse_id(id)?)?;
        self.inner.files.export(&file, dest)
    }

    /// Cambia el texto de un mensaje propio.
    pub fn edit_message(&self, chat: &str, id: &str, text: &str) -> Result<()> {
        let (log, target) = (parse_id(chat)?, parse_id(id)?);
        let text = text.trim().to_string();
        if !valid_text(&text) {
            return Err(Error::Invalid("el mensaje está vacío o es demasiado largo"));
        }
        self.require_own(&log, &target)?;
        self.inner.publish(log, Payload::Edit { target, text })
    }

    /// Elimina un mensaje propio, también para los demás.
    pub fn delete_message(&self, chat: &str, id: &str) -> Result<()> {
        let (log, target) = (parse_id(chat)?, parse_id(id)?);
        self.require_own(&log, &target)?;
        self.inner.publish(log, Payload::Delete { target })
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

    /// El canal donde se va a escribir, que no puede ser de voz.
    fn text_channel(&self, log: &Id32, channel: Option<&str>) -> Result<ChannelId> {
        let channel = self.resolve_channel(log, channel)?;
        if self.inner.store().is_voice_channel(log, &channel)? {
            return Err(Error::Invalid("en un canal de voz no se escribe"));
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

impl Inner {
    fn store(&self) -> MutexGuard<'_, Store> {
        self.store.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn set_outdated(&self) {
        if !self.outdated.swap(true, Ordering::Relaxed) {
            self.emit(NodeEvent::Outdated);
        }
    }

    fn emit(&self, event: NodeEvent) {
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
            let _ = tokio::time::timeout(ONLINE_WAIT, self.endpoint.online()).await;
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
            self.sync_engine(&voice);
            drop(voice);
            self.emit(NodeEvent::Voice);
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
            self.emit(NodeEvent::Voice);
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
            return Ok(());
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
                all.extend(store.wanted_files(&log)?);
            }
            all
        };
        for id in wanted {
            self.start_download(&id, Some(*peer))?;
        }
        Ok(())
    }

    /// Crea un evento propio, lo guarda y lo difunde.
    fn publish(&self, log: Id32, payload: Payload) -> Result<()> {
        let (event, applied) = self
            .store()
            .append(&self.sk, &self.pq, log, payload, now_ms())?;
        self.after_applied(&event, &applied, None)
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
            match applied.content.as_ref().unwrap_or(&b.payload) {
                // Al eliminar un mensaje desaparece también su archivo.
                Payload::Delete { .. } => self.gc_files()?,
                Payload::File { file, .. } if b.author != self.me && file.auto_download() => {
                    self.start_download(&file.id, source)?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Avisa a la interfaz de un evento que acaba de tener efecto.
    fn notify(&self, store: &Store, log: &Id32, id: &Id32, payload: &Payload) -> Result<()> {
        let chat = hex(log);
        match payload {
            Payload::Message { channel, .. }
            | Payload::Reply { channel, .. }
            | Payload::File { channel, .. } => {
                if let Some(message) = store.message_view(log, id, &self.me)? {
                    self.emit(NodeEvent::Message {
                        chat,
                        channel: hex(channel),
                        message,
                    });
                }
            }
            Payload::Edit { target, .. } | Payload::React { target, .. } => {
                if let Some(message) = store.message_view(log, target, &self.me)? {
                    self.emit(NodeEvent::MessageUpdated { chat, message });
                }
            }
            Payload::Delete { target } => self.emit(NodeEvent::MessageDeleted {
                chat,
                id: hex(target),
            }),
            _ => self.emit(NodeEvent::Changed),
        }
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
                if theirs > PROTO_VERSION {
                    self.set_outdated();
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
            Msg::VoiceState {
                server,
                channel,
                muted,
                deafened,
            } => self.voice_state(peer, server, channel, muted, deafened)?,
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
            Msg::JoinDenied { server } => {
                let mut store = self.store();
                let mine = store
                    .pending_joins_for(peer)?
                    .iter()
                    .any(|(log, _)| *log == server);
                if mine {
                    store.remove_pending_join(&server)?;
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
                store.invite_ok(&server, &token)?,
                store.is_member(&server, peer)?,
            )
        };
        if !allowed && !is_member {
            let _ = out.send(Msg::JoinDenied { server });
            return Ok(());
        }
        if !is_member {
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
        list.push(link);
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
        tokio::spawn(async move {
            match incoming.await {
                Ok(conn) => run_conn(inner, conn, false).await,
                Err(e) => debug!("conexión entrante fallida: {e}"),
            }
        });
    }
}

/// Mantiene conexión con todos los usuarios conocidos, reintentando cada
/// cierto tiempo con los que no están.
async fn connect_loop(inner: Arc<Inner>) {
    while !inner.endpoint.is_closed() {
        let peers = inner.store().known_peers(&inner.me).unwrap_or_default();
        for peer in peers {
            if inner.is_online(&peer) || !inner.dialing.lock().unwrap().insert(peer) {
                continue;
            }
            let inner = inner.clone();
            tokio::spawn(async move {
                dial(&inner, peer).await;
                inner.dialing.lock().unwrap().remove(&peer);
            });
        }
        inner.check_downloads(None);
        tokio::select! {
            _ = inner.kick.notified() => {}
            _ = tokio::time::sleep(RECONNECT_EVERY) => {}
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
    match tokio::time::timeout(DIAL_TIMEOUT, inner.endpoint.connect(addr, ALPN)).await {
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

    let keys = tokio::time::timeout(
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

    let writer = tokio::spawn(async move {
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
        tokio::spawn(async move {
            while let Ok(packet) = conn.read_datagram().await {
                if let Some(plain) = crypto::open_datagram(&voice_rx, &packet) {
                    inner.voice_packet(&peer, &plain);
                }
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

fn parse_id(s: &str) -> Result<Id32> {
    unhex::<32>(s).ok_or(Error::Invalid("identificador no válido"))
}

fn net(e: impl std::fmt::Display) -> Error {
    Error::Net(e.to_string())
}
