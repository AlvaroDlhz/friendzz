//! Almacenamiento local en SQLite y reglas de validación de eventos.

use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

use data_encoding::BASE64;
use iroh::SecretKey;
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use zeroize::Zeroizing;

use crate::{
    crypto::{self, Key, PqSigner},
    error::{Error, Result},
    event::{
        BoardItemId, ChannelId, DM_CHANNEL, EpochId, Event, EventBody, Id32,
        MAX_BOARD_ITEMS,
        Payload, STATUS_INVISIBLE, SignedEvent, SignedProfile, decode_body, dm_log_id, epoch_id,
        hex, open_payload, pq_sign_event, seal_payload, server_log_id, status_name, valid_artifact,
        valid_board_put, valid_description, valid_emoji, valid_name, valid_poll,
        valid_poll_vote, valid_text, MAX_CHANNELS, handle_from_name, handle_suffix, valid_handle,
        valid_mentions, valid_task, valid_skill_edges, valid_wiki, wiki_votes_needed, now_ms, open_private, valid_calendar,
    },
    files::{
        DEFAULT_FILE_LIMIT, FILE_LIMITS, FileRef, FileStore, PackRef, thumb_mime, valid_sticker,
    },
    links::{self, LinkPreview},
    proto::LogClock,
    views::{
        BoardItemView, CalendarEventView, CalendarPersonView, DraftView, TaskView, WikiArticleView, ChannelView, ContactView, FileView, InboxView, LinkItem, LinkView,
        MediaCounts, PreviewView,
        BanView, GifView, MemberView, MessageView, PollOptionView, PollView, ReactionView, ReplyView,
        ServerView, StickerPackView,
        StickerRefView, StickerView, MentionView, PersonView, ThreadView, HostView,
    },
};

/// Ajuste: de quién se descargan solas las imágenes.
pub const AUTO_IMAGES: &str = "auto_images";
pub const AUTO_IMAGES_MODES: [&str; 3] = ["all", "contacts", "none"];
/// Cuánto tiempo es «recién llegado» quien entra a un servidor.
pub const NEWCOMER_MS: u64 = 3 * 24 * 3600 * 1000;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS meta(
    key TEXT PRIMARY KEY,
    value BLOB NOT NULL
);
CREATE TABLE IF NOT EXISTS peers(
    id BLOB PRIMARY KEY,
    name TEXT,
    profile_ts INTEGER NOT NULL DEFAULT 0,
    profile_sig BLOB,
    addr BLOB,
    avatar BLOB,
    status INTEGER NOT NULL DEFAULT 0,
    status_text TEXT NOT NULL DEFAULT '',
    pq_key BLOB,
    pq_pin BLOB,
    profile_pq_sig BLOB
);
-- Fotos de perfil e iconos de servidor, por huella.
CREATE TABLE IF NOT EXISTS blobs(
    hash BLOB PRIMARY KEY,
    data BLOB NOT NULL
);
-- kind: 0 = conversación directa, 1 = servidor
CREATE TABLE IF NOT EXISTS logs(
    id BLOB PRIMARY KEY,
    kind INTEGER NOT NULL,
    name TEXT,
    owner BLOB,
    peer BLOB,
    created INTEGER NOT NULL,
    icon BLOB,
    description TEXT NOT NULL DEFAULT '',
    -- Salí de este servidor: sigue guardado, pero no se enseña ni recibe.
    gone INTEGER NOT NULL DEFAULT 0,
    -- Solo el dueño y los administradores pueden invitar, y desde cuándo.
    invites_closed INTEGER NOT NULL DEFAULT 0,
    invites_ts INTEGER NOT NULL DEFAULT 0
);
-- Cuándo se dio de alta y cuándo salió cada miembro, según los eventos: si
-- llegan desordenados, vale lo más reciente.
CREATE TABLE IF NOT EXISTS member_times(
    log BLOB NOT NULL,
    member BLOB NOT NULL,
    added INTEGER NOT NULL DEFAULT 0,
    gone INTEGER NOT NULL DEFAULT 0,
    -- El evento con el que el dueño lo expulsó, si salió así.
    kick BLOB,
    PRIMARY KEY(log, member)
) WITHOUT ROWID;
-- Nombramientos y ceses de administradores, en el orden en que los firmó el
-- dueño (`at`). Cada uno vale para los eventos del miembro posteriores a
-- `seq`, el último que el dueño le conocía al firmarlo.
CREATE TABLE IF NOT EXISTS roles(
    log BLOB NOT NULL,
    member BLOB NOT NULL,
    at INTEGER NOT NULL,
    seq INTEGER NOT NULL,
    admin INTEGER NOT NULL,
    PRIMARY KEY(log, member, at)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS events(
    n INTEGER PRIMARY KEY AUTOINCREMENT,
    id BLOB NOT NULL UNIQUE,
    log BLOB NOT NULL,
    author BLOB NOT NULL,
    seq INTEGER NOT NULL,
    body BLOB NOT NULL,
    sig BLOB NOT NULL,
    pq_sig BLOB,
    UNIQUE(log, author, seq)
);
CREATE TABLE IF NOT EXISTS members(
    log BLOB NOT NULL,
    member BLOB NOT NULL,
    PRIMARY KEY(log, member)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS channels(
    log BLOB NOT NULL,
    id BLOB NOT NULL,
    name TEXT NOT NULL,
    created INTEGER NOT NULL,
    kind INTEGER NOT NULL DEFAULT 0,
    -- Un canal de voz pensado para entrar con cámara.
    video INTEGER NOT NULL DEFAULT 0,
    -- Puesto en la lista, si el dueño los ha ordenado.
    pos INTEGER,
    -- Los eliminados se recuerdan para no aceptar nada más en ellos.
    deleted INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY(log, id)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS messages(
    id BLOB PRIMARY KEY,
    log BLOB NOT NULL,
    channel BLOB NOT NULL,
    author BLOB NOT NULL,
    ts INTEGER NOT NULL,
    text TEXT NOT NULL,
    reply_to BLOB,
    edited INTEGER NOT NULL DEFAULT 0,
    file BLOB,
    file_id BLOB,
    file_kind INTEGER,
    pack BLOB,
    pack_id BLOB,
    gif INTEGER
);
CREATE TABLE IF NOT EXISTS gif_favs(
    file_id BLOB PRIMARY KEY,
    file BLOB NOT NULL,
    ts INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS packs(
    id BLOB PRIMARY KEY,
    ref BLOB NOT NULL,
    mine INTEGER NOT NULL,
    ready INTEGER NOT NULL,
    ts INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS pack_files(
    pack BLOB NOT NULL,
    n INTEGER NOT NULL,
    file_id BLOB NOT NULL,
    file BLOB NOT NULL,
    PRIMARY KEY(pack, n)
);
CREATE INDEX IF NOT EXISTS pack_files_file ON pack_files(file_id);
CREATE TABLE IF NOT EXISTS links(
    message BLOB NOT NULL,
    n INTEGER NOT NULL,
    log BLOB NOT NULL,
    channel BLOB NOT NULL,
    ts INTEGER NOT NULL,
    url TEXT NOT NULL,
    title TEXT NOT NULL DEFAULT '',
    description TEXT NOT NULL DEFAULT '',
    site TEXT NOT NULL DEFAULT '',
    image BLOB,
    PRIMARY KEY(message, n)
);
CREATE INDEX IF NOT EXISTS links_chat ON links(log, channel, ts, message);
CREATE TABLE IF NOT EXISTS reactions(
    n INTEGER PRIMARY KEY AUTOINCREMENT,
    log BLOB NOT NULL,
    message BLOB NOT NULL,
    author BLOB NOT NULL,
    emoji TEXT NOT NULL,
    UNIQUE(message, author, emoji)
);
CREATE INDEX IF NOT EXISTS messages_chat ON messages(log, channel, ts);
CREATE TABLE IF NOT EXISTS invites(
    token BLOB PRIMARY KEY,
    log BLOB NOT NULL,
    created INTEGER NOT NULL DEFAULT 0,
    -- Sin fecha no caduca; sin máximo vale las veces que haga falta.
    expires INTEGER,
    max_uses INTEGER,
    uses INTEGER NOT NULL DEFAULT 0
);
-- Silencios que el dueño o un administrador ponen a un miembro: desde `at`
-- hasta `until` lo que escriba no cuenta. Vale el más reciente anterior a
-- cada mensaje; uno con `until` 0 levanta el silencio.
CREATE TABLE IF NOT EXISTS mutes(
    log BLOB NOT NULL,
    member BLOB NOT NULL,
    at INTEGER NOT NULL,
    until INTEGER NOT NULL,
    PRIMARY KEY(log, member, at)
) WITHOUT ROWID;
-- Cada cambio del tamaño máximo de los archivos de un servidor. Un archivo
-- se mide con el que valía cuando se envió.
CREATE TABLE IF NOT EXISTS file_limits(
    log BLOB NOT NULL,
    at INTEGER NOT NULL,
    bytes INTEGER NOT NULL,
    PRIMARY KEY(log, at)
) WITHOUT ROWID;
-- Cada cambio de quién puede enviar archivos a un servidor: cualquiera
-- (`open`) o solo el dueño y los administradores.
CREATE TABLE IF NOT EXISTS file_policies(
    log BLOB NOT NULL,
    at INTEGER NOT NULL,
    open INTEGER NOT NULL,
    PRIMARY KEY(log, at)
) WITHOUT ROWID;
-- Mensajes que quitó un moderador. Se recuerdan para no enseñarlos si
-- llegan después que la orden de quitarlos.
CREATE TABLE IF NOT EXISTS removed(
    log BLOB NOT NULL,
    message BLOB NOT NULL,
    by_owner INTEGER NOT NULL,
    PRIMARY KEY(log, message)
) WITHOUT ROWID;
-- Lo que vota cada persona en una encuesta: las posiciones de las opciones
-- que elige. Se guarda aunque la encuesta aún no haya llegado.
CREATE TABLE IF NOT EXISTS poll_votes(
    log BLOB NOT NULL,
    message BLOB NOT NULL,
    author BLOB NOT NULL,
    options BLOB NOT NULL,
    ts INTEGER NOT NULL,
    PRIMARY KEY(message, author)
) WITHOUT ROWID;
-- Hasta qué evento (`events.n`) he leído cada conversación o canal. Se
-- cuenta por orden de llegada y no por fecha: lo que alguien escribió sin
-- conexión llega tarde con fecha antigua, y sigue siendo nuevo para mí.
-- El @ que cada uno dice tener en cada registro, y desde cuándo.
CREATE TABLE IF NOT EXISTS handles(
    log BLOB NOT NULL,
    member BLOB NOT NULL,
    handle TEXT NOT NULL,
    ts INTEGER NOT NULL,
    PRIMARY KEY(log, member)
) WITHOUT ROWID;
-- El @ que el dueño de un servidor le puso a un miembro que lo tenía
-- repetido. Vale mientras sea posterior al que el miembro eligió.
CREATE TABLE IF NOT EXISTS handle_fixes(
    log BLOB NOT NULL,
    member BLOB NOT NULL,
    handle TEXT NOT NULL,
    ts INTEGER NOT NULL,
    PRIMARY KEY(log, member)
) WITHOUT ROWID;
-- Menciones de cada mensaje. `who` vacío es a todos.
CREATE TABLE IF NOT EXISTS mentions(
    message BLOB NOT NULL,
    start INTEGER NOT NULL,
    len INTEGER NOT NULL,
    who BLOB NOT NULL,
    log BLOB NOT NULL,
    PRIMARY KEY(message, start)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS reads(
    log BLOB NOT NULL,
    channel BLOB NOT NULL,
    n INTEGER NOT NULL,
    PRIMARY KEY(log, channel)
) WITHOUT ROWID;
-- Hasta dónde he leído cada conversación de un mensaje.
CREATE TABLE IF NOT EXISTS thread_reads(
    log BLOB NOT NULL,
    root BLOB NOT NULL,
    n INTEGER NOT NULL,
    PRIMARY KEY(log, root)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS pending_joins(
    log BLOB PRIMARY KEY,
    token BLOB NOT NULL,
    inviter BLOB NOT NULL
);
-- Claves con las que se cifra el contenido de cada registro. Cada autor
-- usa las suyas (mine = 1) y las cambia cada cierto tiempo.
CREATE TABLE IF NOT EXISTS epochs(
    log BLOB NOT NULL,
    id BLOB NOT NULL,
    key BLOB NOT NULL,
    created INTEGER NOT NULL,
    mine INTEGER NOT NULL DEFAULT 0,
    uses INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY(log, id)
) WITHOUT ROWID;
-- Eventos guardados cuyo contenido aún no se pudo aplicar: falta la clave
-- de su época (epoch) o dependen de otro que está en esa situación.
CREATE TABLE IF NOT EXISTS pending(
    n INTEGER PRIMARY KEY,
    log BLOB NOT NULL,
    epoch BLOB
);
-- Tareas de la lista de cada canal. `edited` y `assigned` son la hora del
-- último cambio de texto y de persona, para que quede el más reciente.
CREATE TABLE IF NOT EXISTS tasks(
    id BLOB PRIMARY KEY,
    log BLOB NOT NULL,
    channel BLOB NOT NULL,
    author BLOB NOT NULL,
    assignee BLOB NOT NULL,
    title TEXT NOT NULL,
    note TEXT NOT NULL,
    ts INTEGER NOT NULL,
    edited INTEGER NOT NULL,
    assigned INTEGER NOT NULL
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS tasks_place ON tasks(log, channel, ts);
-- Lo último que dijo cada uno de si una tarea está hecha. Se guarda aunque
-- la tarea aún no haya llegado; solo cuenta lo que diga quien la tiene
-- asignada o quien la creó.
CREATE TABLE IF NOT EXISTS task_marks(
    log BLOB NOT NULL,
    task BLOB NOT NULL,
    author BLOB NOT NULL,
    done INTEGER NOT NULL,
    ts INTEGER NOT NULL,
    PRIMARY KEY(task, author)
) WITHOUT ROWID;
-- Artículos de la wiki de cada canal. `edited` es la hora del texto actual:
-- distingue una redacción de la siguiente.
CREATE TABLE IF NOT EXISTS wiki(
    id BLOB PRIMARY KEY,
    log BLOB NOT NULL,
    channel BLOB NOT NULL,
    author BLOB NOT NULL,
    title TEXT NOT NULL,
    body TEXT NOT NULL,
    ts INTEGER NOT NULL,
    edited INTEGER NOT NULL,
    -- Una skill guarda aparte los espacios que rodean su texto.
    skill INTEGER NOT NULL DEFAULT 0,
    lead TEXT NOT NULL DEFAULT '',
    trail TEXT NOT NULL DEFAULT ''
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS wiki_place ON wiki(log, channel);
-- Lo último que opinó cada uno de un artículo (1 lo valida, -1 lo marca
-- como falso) y de qué redacción lo dijo. Se guarda aunque el artículo aún
-- no haya llegado.
CREATE TABLE IF NOT EXISTS wiki_votes(
    log BLOB NOT NULL,
    article BLOB NOT NULL,
    author BLOB NOT NULL,
    rev INTEGER NOT NULL,
    vote INTEGER NOT NULL,
    ts INTEGER NOT NULL,
    PRIMARY KEY(article, author)
) WITHOUT ROWID;
-- Eventos del calendario de cada canal. `secret` es la clave con la que
-- llegó, si es solo para unas personas; `first`, el evento que lo creó.
CREATE TABLE IF NOT EXISTS calendar(
    id BLOB PRIMARY KEY,
    log BLOB NOT NULL,
    channel BLOB NOT NULL,
    author BLOB NOT NULL,
    title TEXT NOT NULL,
    note TEXT NOT NULL,
    starts INTEGER NOT NULL,
    ends INTEGER NOT NULL,
    all_day INTEGER NOT NULL,
    color INTEGER NOT NULL,
    ts INTEGER NOT NULL,
    secret BLOB,
    first BLOB NOT NULL
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS calendar_place ON calendar(log, channel, starts);
-- Claves de contenidos reservados a unas personas (`Private`) que tengo.
CREATE TABLE IF NOT EXISTS secrets(
    log BLOB NOT NULL,
    id BLOB NOT NULL,
    key BLOB NOT NULL,
    PRIMARY KEY(log, id)
) WITHOUT ROWID;
-- A quién va dirigido lo cifrado con cada una: solo a ellos se les da.
CREATE TABLE IF NOT EXISTS secret_members(
    log BLOB NOT NULL,
    secret BLOB NOT NULL,
    member BLOB NOT NULL,
    PRIMARY KEY(log, secret, member)
) WITHOUT ROWID;
-- Contenidos reservados que tengo guardados sin su clave. Si no son para
-- mí, se quedan así.
CREATE TABLE IF NOT EXISTS private_waiting(
    log BLOB NOT NULL,
    event BLOB NOT NULL,
    secret BLOB NOT NULL,
    PRIMARY KEY(log, event)
) WITHOUT ROWID;
-- Artefactos activados en cada canal (el tablero, por ahora).
CREATE TABLE IF NOT EXISTS artifacts(
    log BLOB NOT NULL,
    channel BLOB NOT NULL,
    kind TEXT NOT NULL,
    PRIMARY KEY(log, channel, kind)
) WITHOUT ROWID;
-- Elementos del tablero de cada canal. De cada uno queda el último cambio,
-- también cuando ese cambio fue quitarlo.
CREATE TABLE IF NOT EXISTS board(
    log BLOB NOT NULL,
    channel BLOB NOT NULL,
    id BLOB NOT NULL,
    data TEXT NOT NULL,
    ts INTEGER NOT NULL,
    author BLOB NOT NULL,
    deleted INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY(log, channel, id)
) WITHOUT ROWID;
-- Lo que estoy escribiendo y aún no he enviado. No sale de aquí. Lo que no
-- tiene valor va vacío y no nulo: dos nulos no chocan en una clave.
CREATE TABLE IF NOT EXISTS drafts(
    log BLOB NOT NULL,
    channel BLOB NOT NULL,
    thread BLOB NOT NULL,
    kind TEXT NOT NULL,
    text TEXT NOT NULL,
    caret INTEGER NOT NULL,
    reply_to BLOB,
    PRIMARY KEY(log, channel, thread, kind)
);
-- Eventos guardados que esta versión no sabe leer; se reintentan al arrancar.
CREATE TABLE IF NOT EXISTS unknown(
    n INTEGER PRIMARY KEY,
    log BLOB NOT NULL
);
";

#[derive(Debug, Clone, Default)]
pub struct OwnProfile {
    pub name: String,
    pub avatar: Option<Id32>,
    pub status: u8,
    pub status_text: String,
}

/// Estado que se muestra de otra persona: quien no está conectado o eligió
/// ser invisible aparece desconectado y sin frase de estado.
fn presence(connected: bool, status: u8, text: String) -> (bool, &'static str, String) {
    if connected && status != STATUS_INVISIBLE {
        (true, status_name(status), text)
    } else {
        (false, "offline", String::new())
    }
}

/// Huellas de todas las imágenes en uso.
const REFERENCED_BLOBS: &str = "SELECT avatar AS hash FROM peers WHERE avatar IS NOT NULL
     UNION SELECT icon FROM logs WHERE icon IS NOT NULL";

/// Columna que da la huella de una imagen solo si ya está descargada.
fn if_present(column: &str) -> String {
    format!("(SELECT hash FROM blobs WHERE hash = {column})")
}

/// Cada cuánto cambia un autor la clave con la que cifra en un registro.
const EPOCH_MAX_AGE_MS: u64 = 7 * 24 * 60 * 60 * 1000;
const EPOCH_MAX_USES: i64 = 1000;

const KIND_DM: i64 = 0;
const KIND_SERVER: i64 = 1;

/// Resultado de intentar incorporar un evento.
#[derive(Debug)]
pub enum Ingest {
    Applied(Applied),
    /// Ya lo teníamos.
    Duplicate,
    /// Falta algo anterior (un hueco en la secuencia, el alta del autor como
    /// miembro o el canal). Conviene pedir una sincronización.
    NotReady,
    Rejected,
}

#[derive(Debug)]
pub struct Applied {
    /// El evento dio de alta un registro que no conocíamos.
    pub new_log: bool,
    /// Falso si se guardó pero su contenido no era válido y se ignoró, o
    /// si aún no se pudo descifrar.
    pub effective: bool,
    /// Contenido en claro, cuando el evento iba cifrado y se pudo leer.
    pub content: Option<Payload>,
    /// Época cuya clave hace falta para leer este evento.
    pub pending_epoch: Option<EpochId>,
    /// El evento es de una versión más nueva y no se pudo leer.
    pub unknown: bool,
    /// Clave de una época recién creada al escribir este evento; hay que
    /// dársela a los demás miembros.
    pub new_epoch: Option<Key>,
}

/// Desde cuándo cuenta un @ que nadie eligió: después de cualquier fecha.
const DERIVED_SINCE: i64 = 1 << 52;

/// Marca de que mi @ salió de mi nombre y no lo elegí yo.
const HANDLE_AUTO: &str = "handle_auto";
/// Ajuste donde se guarda el @ que elegí.
const OWN_HANDLE: &str = "handle";

/// Con qué @ se ve a alguien en un servidor.
#[derive(Debug, Clone)]
pub struct HandleInfo {
    /// El que eligió, o el que sale de su nombre.
    pub base: String,
    /// El que vale en el servidor: el suyo o el que le puso el dueño.
    pub handle: String,
    /// Otro miembro lo tenía antes.
    pub clash: bool,
    /// Se lo puso el dueño.
    pub fixed: bool,
}

impl HandleInfo {
    /// Como se enseña: con la marca de su clave si está repetido.
    pub fn shown(&self, id: &Id32) -> String {
        if self.clash {
            format!("{}#{}", self.handle, handle_suffix(id))
        } else {
            self.handle.clone()
        }
    }
}

/// Una tarea, para decidir qué se puede hacer con ella.
pub struct TaskInfo {
    pub channel: ChannelId,
    pub author: Id32,
    pub assignee: Id32,
    pub title: String,
    pub note: String,
    pub done: bool,
    /// Quién dijo lo último de si está hecha.
    pub marked_by: Option<Id32>,
}

/// Un artículo de la wiki, para decidir qué se puede hacer con él.
pub struct WikiInfo {
    pub channel: ChannelId,
    pub author: Id32,
    pub title: String,
    /// El texto entero; el de una skill, con los espacios de los extremos.
    pub body: String,
    pub skill: bool,
    /// La hora del texto actual: a esa redacción se refieren los votos.
    pub edited: u64,
}

/// Resultado de aplicar un evento de mensajería.
enum Outcome {
    Applied,
    /// No era válido o no cambió nada.
    Ignored,
    /// El mensaje al que se refiere no está.
    NoTarget,
    /// Falta algo anterior, como el canal.
    NotReady,
    /// Su archivo pasa del máximo que el servidor tenía entonces. Espera,
    /// por si el cambio que lo permite aún no ha llegado.
    TooBig,
}

/// Qué hacer con el contenido de un evento que se va a guardar.
enum Step {
    Done {
        effective: bool,
        content: Option<Payload>,
    },
    /// Se guarda, pero su contenido queda a la espera.
    Pending(Option<EpochId>),
    /// Se guarda sin leer: es de una versión más nueva.
    Unknown,
    NotReady,
}

/// Una invitación mía a un servidor.
#[derive(Debug, Clone)]
pub struct InviteRow {
    pub token: [u8; 16],
    pub created: u64,
    pub expires: Option<u64>,
    pub max_uses: Option<u32>,
    pub uses: u32,
}

/// Dónde se escribe un borrador. El perfil no tiene chat.
#[derive(Debug, Clone, Copy, Default)]
pub struct DraftPlace<'a> {
    pub log: Option<Id32>,
    pub channel: Option<ChannelId>,
    /// El mensaje, la tarea o el artículo del que cuelga.
    pub thread: Option<Id32>,
    /// Qué es, si no es un mensaje.
    pub kind: Option<&'a str>,
}

#[derive(Debug, Clone)]
/// Un evento del calendario, tal como está guardado.
pub struct CalendarInfo {
    pub id: Id32,
    pub channel: ChannelId,
    pub author: Id32,
    pub title: String,
    pub note: String,
    pub start: u64,
    pub end: u64,
    pub all_day: bool,
    pub color: u8,
    /// La clave con la que llegó, si es solo para unas personas.
    pub secret: Option<EpochId>,
    /// A quién va dirigido, con su autor; vacío si es para todos.
    pub audience: Vec<Id32>,
}

pub struct LogInfo {
    pub is_server: bool,
    pub owner: Option<Id32>,
    pub peer: Option<Id32>,
}

pub struct Store {
    db: Connection,
    files: Option<FileStore>,
}

/// Clave en el formato de SQLCipher para claves ya derivadas.
fn raw_key(key: &Key) -> Zeroizing<String> {
    Zeroizing::new(format!("x'{}'", hex(key)))
}

/// Si el archivo es una base SQLite sin cifrar.
#[cfg(not(target_family = "wasm"))]
fn is_plain_db(path: &Path) -> Result<bool> {
    use std::io::Read;
    let mut head = [0u8; 16];
    match std::fs::File::open(path) {
        Ok(mut file) => Ok(file.read_exact(&mut head).is_ok() && &head == b"SQLite format 3\0"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

/// Copia una base sin cifrar a una cifrada y la deja en su lugar.
#[cfg(not(target_family = "wasm"))]
fn encrypt_plain_db(path: &Path, key: &Key) -> Result<()> {
    let side = |suffix: &str| {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        std::path::PathBuf::from(name)
    };
    let tmp = side(".cifrando");
    let _ = std::fs::remove_file(&tmp);
    {
        let db = Connection::open(path)?;
        db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
        db.execute(
            "ATTACH DATABASE ?1 AS cifrada KEY ?2",
            params![tmp.to_string_lossy(), &*raw_key(key)],
        )?;
        db.query_row("SELECT sqlcipher_export('cifrada')", [], |_| Ok(()))?;
        db.execute_batch("DETACH DATABASE cifrada")?;
    }
    std::fs::rename(&tmp, path)?;
    let _ = std::fs::remove_file(side("-wal"));
    let _ = std::fs::remove_file(side("-shm"));
    Ok(())
}

/// Lee la clave de la base de un archivo de la carpeta del perfil, creándolo
/// en el primer arranque. Solo protege si esa carpeta no se copia entera;
/// es el recurso para cuando no hay un llavero del sistema.
#[cfg(not(target_family = "wasm"))]
pub fn file_key(dir: &Path) -> Result<Key> {
    let path = dir.join("db.key");
    match std::fs::read(&path) {
        Ok(bytes) => {
            return bytes
                .try_into()
                .map_err(|_| Error::Invalid("el archivo de la clave está dañado"));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    if has_encrypted_db(dir)? {
        return Err(Error::Invalid(
            "falta la clave de la base de datos de este perfil",
        ));
    }
    let key: Key = crypto::random();
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    use std::io::Write;
    options.open(&path)?.write_all(&key)?;
    Ok(key)
}

/// Si en la carpeta hay una base ya cifrada.
#[cfg(not(target_family = "wasm"))]
pub fn has_encrypted_db(dir: &Path) -> Result<bool> {
    let path = dir.join("friendzz.db");
    Ok(path.exists() && std::fs::metadata(&path)?.len() > 0 && !is_plain_db(&path)?)
}

impl Store {
    /// Abre la base. Con `key` queda cifrada en disco (SQLCipher); una base
    /// anterior sin cifrar se convierte en el momento.
    pub fn open(path: &Path, key: Option<&Key>) -> Result<Self> {
        // En el navegador no hay bases de versiones anteriores sin cifrar.
        #[cfg(not(target_family = "wasm"))]
        if let Some(key) = key
            && is_plain_db(path)?
        {
            encrypt_plain_db(path, key)?;
        }
        let db = Connection::open(path)?;
        if let Some(key) = key {
            db.pragma_update(None, "key", &*raw_key(key))?;
        }
        // La clave no se comprueba hasta la primera lectura.
        db.query_row("SELECT COUNT(*) FROM sqlite_master", [], |_| Ok(()))
            .map_err(|_| {
                Error::Invalid("no se pudo abrir la base de datos: la clave no coincide")
            })?;
        // El almacenamiento del navegador no admite WAL.
        db.pragma_update(
            None,
            "journal_mode",
            if cfg!(target_family = "wasm") { "TRUNCATE" } else { "WAL" },
        )?;
        db.pragma_update(None, "synchronous", "NORMAL")?;
        db.execute_batch(SCHEMA)?;
        // Bases creadas antes de que existieran las respuestas y la edición.
        let migrated: bool = db.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('messages') WHERE name = 'reply_to'",
            [],
            |r| Ok(r.get::<_, i64>(0)? > 0),
        )?;
        if !migrated {
            db.execute_batch(
                "ALTER TABLE messages ADD COLUMN reply_to BLOB;
                 ALTER TABLE messages ADD COLUMN edited INTEGER NOT NULL DEFAULT 0;",
            )?;
        }
        // Bases creadas antes de que existieran las fotos.
        let has_avatars: bool = db.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('peers') WHERE name = 'avatar'",
            [],
            |r| Ok(r.get::<_, i64>(0)? > 0),
        )?;
        if !has_avatars {
            db.execute_batch(
                "ALTER TABLE peers ADD COLUMN avatar BLOB;
                 ALTER TABLE logs ADD COLUMN icon BLOB;",
            )?;
        }
        // Bases creadas antes de que existieran los estados.
        let has_status: bool = db.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('peers') WHERE name = 'status'",
            [],
            |r| Ok(r.get::<_, i64>(0)? > 0),
        )?;
        if !has_status {
            db.execute_batch(
                "ALTER TABLE peers ADD COLUMN status INTEGER NOT NULL DEFAULT 0;
                 ALTER TABLE peers ADD COLUMN status_text TEXT NOT NULL DEFAULT '';",
            )?;
        }
        // Bases creadas antes de las firmas post-cuánticas.
        let has_pq: bool = db.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('peers') WHERE name = 'pq_key'",
            [],
            |r| Ok(r.get::<_, i64>(0)? > 0),
        )?;
        if !has_pq {
            db.execute_batch(
                "ALTER TABLE peers ADD COLUMN pq_key BLOB;
                 ALTER TABLE peers ADD COLUMN pq_pin BLOB;
                 ALTER TABLE peers ADD COLUMN profile_pq_sig BLOB;
                 ALTER TABLE events ADD COLUMN pq_sig BLOB;",
            )?;
        }
        // Bases creadas antes de los archivos adjuntos.
        let has_files: bool = db.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('messages') WHERE name = 'file'",
            [],
            |r| Ok(r.get::<_, i64>(0)? > 0),
        )?;
        if !has_files {
            db.execute_batch(
                "ALTER TABLE messages ADD COLUMN file BLOB;
                 ALTER TABLE messages ADD COLUMN file_id BLOB;",
            )?;
        }
        // Bases creadas antes de los canales de voz.
        let has_kinds: bool = db.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('channels') WHERE name = 'kind'",
            [],
            |r| Ok(r.get::<_, i64>(0)? > 0),
        )?;
        if !has_kinds {
            db.execute_batch("ALTER TABLE channels ADD COLUMN kind INTEGER NOT NULL DEFAULT 0;")?;
        }
        // Bases creadas antes de los canales de vídeo.
        let has_video: bool = db.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('channels') WHERE name = 'video'",
            [],
            |r| Ok(r.get::<_, i64>(0)? > 0),
        )?;
        if !has_video {
            db.execute_batch("ALTER TABLE channels ADD COLUMN video INTEGER NOT NULL DEFAULT 0;")?;
        }
        // Bases creadas antes de las skills de la wiki.
        let has_skills: bool = db.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('wiki') WHERE name = 'skill'",
            [],
            |r| Ok(r.get::<_, i64>(0)? > 0),
        )?;
        if !has_skills {
            db.execute_batch(
                "ALTER TABLE wiki ADD COLUMN skill INTEGER NOT NULL DEFAULT 0;
                 ALTER TABLE wiki ADD COLUMN lead TEXT NOT NULL DEFAULT '';
                 ALTER TABLE wiki ADD COLUMN trail TEXT NOT NULL DEFAULT '';",
            )?;
        }
        // Bases creadas antes de la vista de multimedia: el tipo de cada
        // adjunto se saca una vez de lo ya guardado.
        let has_file_kinds: bool = db.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('messages') WHERE name = 'file_kind'",
            [],
            |r| Ok(r.get::<_, i64>(0)? > 0),
        )?;
        if !has_file_kinds {
            db.execute_batch("ALTER TABLE messages ADD COLUMN file_kind INTEGER;")?;
            let tx = db.unchecked_transaction()?;
            {
                let mut q = tx.prepare("SELECT id, file FROM messages WHERE file IS NOT NULL")?;
                let mut set = tx.prepare("UPDATE messages SET file_kind = ?2 WHERE id = ?1")?;
                let mut rows = q.query([])?;
                while let Some(r) = rows.next()? {
                    let (id, raw): (Id32, Vec<u8>) = (r.get(0)?, r.get(1)?);
                    if let Ok(file) = postcard::from_bytes::<FileRef>(&raw) {
                        set.execute(params![id, file_kind(&file)])?;
                    }
                }
            }
            tx.commit()?;
        }
        // Bases creadas antes de los ajustes de servidor.
        for (table, column, decl) in [
            ("logs", "description", "TEXT NOT NULL DEFAULT ''"),
            ("logs", "gone", "INTEGER NOT NULL DEFAULT 0"),
            ("channels", "pos", "INTEGER"),
            ("channels", "deleted", "INTEGER NOT NULL DEFAULT 0"),
            ("member_times", "kick", "BLOB"),
            ("logs", "invites_closed", "INTEGER NOT NULL DEFAULT 0"),
            ("logs", "invites_ts", "INTEGER NOT NULL DEFAULT 0"),
            // El dueño eliminó el servidor.
            ("logs", "deleted", "INTEGER NOT NULL DEFAULT 0"),
            // Cuándo se vetó a alguien y cuándo se le levantó el veto.
            ("member_times", "ban", "INTEGER NOT NULL DEFAULT 0"),
            ("member_times", "unban", "INTEGER NOT NULL DEFAULT 0"),
            ("invites", "created", "INTEGER NOT NULL DEFAULT 0"),
            ("invites", "expires", "INTEGER"),
            ("invites", "max_uses", "INTEGER"),
            ("invites", "uses", "INTEGER NOT NULL DEFAULT 0"),
        ] {
            let has: bool = db.query_row(
                &format!("SELECT COUNT(*) FROM pragma_table_info('{table}') WHERE name = ?1"),
                [column],
                |r| Ok(r.get::<_, i64>(0)? > 0),
            )?;
            if !has {
                db.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {column} {decl};"))?;
            }
        }
        // Bases creadas antes de los stickers.
        let has_packs: bool = db.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('messages') WHERE name = 'pack_id'",
            [],
            |r| Ok(r.get::<_, i64>(0)? > 0),
        )?;
        if !has_packs {
            db.execute_batch(
                "ALTER TABLE messages ADD COLUMN pack BLOB;
                 ALTER TABLE messages ADD COLUMN pack_id BLOB;",
            )?;
        }
        // Bases creadas antes de la pestaña de GIFs: se marcan una vez los
        // que ya hay.
        let has_gifs: bool = db.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('messages') WHERE name = 'gif'",
            [],
            |r| Ok(r.get::<_, i64>(0)? > 0),
        )?;
        if !has_gifs {
            db.execute_batch("ALTER TABLE messages ADD COLUMN gif INTEGER;")?;
            let tx = db.unchecked_transaction()?;
            {
                let mut q = tx.prepare("SELECT id, file FROM messages WHERE file_kind = ?1")?;
                let mut set = tx.prepare("UPDATE messages SET gif = 1 WHERE id = ?1")?;
                let mut rows = q.query([FILE_IMAGE])?;
                while let Some(r) = rows.next()? {
                    let (id, raw): (Id32, Vec<u8>) = (r.get(0)?, r.get(1)?);
                    if postcard::from_bytes::<FileRef>(&raw).is_ok_and(|f| f.is_gif()) {
                        set.execute(params![id])?;
                    }
                }
            }
            tx.commit()?;
        }
        // Bases creadas antes de las encuestas.
        let has_polls: bool = db.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('messages') WHERE name = 'poll'",
            [],
            |r| Ok(r.get::<_, i64>(0)? > 0),
        )?;
        if !has_polls {
            db.execute_batch(
                "ALTER TABLE messages ADD COLUMN poll BLOB;
                 ALTER TABLE messages ADD COLUMN poll_closed INTEGER;",
            )?;
        }
        // Bases creadas antes de poder alojar un servidor en un equipo.
        let has_host: bool = db.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('logs') WHERE name = 'host'",
            [],
            |r| Ok(r.get::<_, i64>(0)? > 0),
        )?;
        if !has_host {
            db.execute_batch("ALTER TABLE logs ADD COLUMN host BLOB;")?;
        }
        // Invitaciones de otros miembros, que guarda el equipo que aloja.
        let has_by: bool = db.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('invites') WHERE name = 'by'",
            [],
            |r| Ok(r.get::<_, i64>(0)? > 0),
        )?;
        if !has_by {
            db.execute_batch("ALTER TABLE invites ADD COLUMN by BLOB;")?;
        }
        // Bases creadas antes de las conversaciones dentro de un mensaje.
        let has_threads: bool = db.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('messages') WHERE name = 'thread'",
            [],
            |r| Ok(r.get::<_, i64>(0)? > 0),
        )?;
        if !has_threads {
            db.execute_batch("ALTER TABLE messages ADD COLUMN thread BLOB;")?;
        }
        db.execute_batch(
            "CREATE INDEX IF NOT EXISTS messages_thread ON messages(thread, ts)
                 WHERE thread IS NOT NULL;",
        )?;
        // El segundo índice responde a la vista de multimedia sin tocar los
        // mensajes: contar por tipo y listar un tipo por fecha.
        db.execute_batch(
            "CREATE INDEX IF NOT EXISTS messages_file ON messages(file_id) WHERE file_id IS NOT NULL;
             CREATE INDEX IF NOT EXISTS messages_media ON messages(log, channel, file_kind, ts, id)
                 WHERE file_kind IS NOT NULL;
             CREATE INDEX IF NOT EXISTS messages_pack ON messages(pack_id) WHERE pack_id IS NOT NULL;
             CREATE INDEX IF NOT EXISTS messages_gif ON messages(ts) WHERE gif = 1;",
        )?;
        // Bases creadas antes de la pestaña de enlaces: los de los mensajes
        // ya guardados se recogen una vez.
        let store = Store { db, files: None };
        if !store.flag(LINKS_INDEXED)? {
            let tx = store.db.unchecked_transaction()?;
            {
                let mut q = tx.prepare(
                    "SELECT id, log, channel, ts, text FROM messages WHERE text LIKE '%.%'",
                )?;
                let mut rows = q.query([])?;
                while let Some(r) = rows.next()? {
                    let (id, log, channel): (Id32, Id32, ChannelId) =
                        (r.get(0)?, r.get(1)?, r.get(2)?);
                    let (ts, text): (i64, String) = (r.get(3)?, r.get(4)?);
                    set_links(&tx, &id, &log, &channel, ts, &text)?;
                }
            }
            tx.commit()?;
            store.set_flag(LINKS_INDEXED, true)?;
        }
        // Bases de antes de que se guardara lo leído: lo que ya había se da
        // por leído, en vez de avisar de todo el historial.
        if !store.flag(READS_STARTED)? {
            store.db.execute(
                "INSERT OR IGNORE INTO reads(log, channel, n)
                 SELECT DISTINCT log, channel, (SELECT COALESCE(MAX(n), 0) FROM events)
                 FROM messages",
                [],
            )?;
            store.set_flag(READS_STARTED, true)?;
        }
        Ok(store)
    }

    /// Dónde están los archivos adjuntos, para saber cuáles hay ya.
    pub fn set_files(&mut self, files: FileStore) {
        self.files = Some(files);
    }

    // ── Archivos adjuntos ───────────────────────────────────────────────

    /// El adjunto con esa huella. Con `peer`, solo si le corresponde: tiene
    /// que estar en un mensaje de un registro que compartimos.
    pub fn file_for(&self, id: &Id32, peer: Option<&Id32>) -> Result<Option<(Id32, FileRef)>> {
        let shared = peer.map(|p| self.shared_logs(p)).transpose()?;
        let mut q = self
            .db
            .prepare("SELECT log, file FROM messages WHERE file_id = ?1")?;
        let rows = q.query_map([id], |r| {
            Ok((r.get::<_, Id32>(0)?, r.get::<_, Vec<u8>>(1)?))
        })?;
        for row in rows {
            let (log, raw) = row?;
            if shared.as_ref().is_none_or(|logs| logs.contains(&log))
                && let Ok(file) = postcard::from_bytes::<FileRef>(&raw)
            {
                return Ok(Some((log, file)));
            }
        }
        // La lista de un pack del que hay algún sticker en un mensaje, o
        // uno de sus stickers si tengo el pack.
        let mut q = self.db.prepare(
            "SELECT log, pack, NULL FROM messages WHERE pack_id = ?1
             UNION ALL
             SELECT m.log, NULL, f.file FROM pack_files f
                 JOIN messages m ON m.pack_id = f.pack WHERE f.file_id = ?1",
        )?;
        let mut rows = q.query([id])?;
        while let Some(r) = rows.next()? {
            let log: Id32 = r.get(0)?;
            if !shared.as_ref().is_none_or(|logs| logs.contains(&log)) {
                continue;
            }
            let file = match (r.get::<_, Option<Vec<u8>>>(1)?, r.get::<_, Option<Vec<u8>>>(2)?) {
                (Some(pack), _) => postcard::from_bytes::<PackRef>(&pack).ok().map(|p| p.file()),
                (_, Some(file)) => postcard::from_bytes::<FileRef>(&file).ok(),
                _ => None,
            };
            if let Some(file) = file {
                return Ok(Some((log, file)));
            }
        }
        // Mis packs, aunque no haya enviado nada de ellos: solo para mí.
        if peer.is_none() {
            let pack: Option<Vec<u8>> = self
                .db
                .query_row("SELECT ref FROM packs WHERE id = ?1", [id], |r| r.get(0))
                .optional()?;
            if let Some(pack) = pack.and_then(|raw| postcard::from_bytes::<PackRef>(&raw).ok()) {
                return Ok(Some(([0; 32], pack.file())));
            }
            let file: Option<Vec<u8>> = self
                .db
                .query_row(
                    "SELECT file FROM pack_files WHERE file_id = ?1 LIMIT 1",
                    [id],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(file) = file.and_then(|raw| postcard::from_bytes::<FileRef>(&raw).ok()) {
                return Ok(Some(([0; 32], file)));
            }
            // Un GIF favorito cuyo mensaje ya no existe.
            let file: Option<Vec<u8>> = self
                .db
                .query_row("SELECT file FROM gif_favs WHERE file_id = ?1", [id], |r| {
                    r.get(0)
                })
                .optional()?;
            if let Some(file) = file.and_then(|raw| postcard::from_bytes::<FileRef>(&raw).ok()) {
                return Ok(Some(([0; 32], file)));
            }
        }
        Ok(None)
    }

    // ── GIFs ────────────────────────────────────────────────────────────

    /// Mis GIFs favoritos y, después, los últimos que han pasado por mis
    /// chats, cada uno una sola vez.
    pub fn gifs(&self, limit: u32) -> Result<Vec<GifView>> {
        let mut q = self.db.prepare(
            "SELECT file, 1, ts FROM gif_favs
             UNION ALL
             SELECT file, 0, MAX(ts) FROM messages
                 WHERE gif = 1 AND file_id NOT IN (SELECT file_id FROM gif_favs)
                 GROUP BY file_id
             ORDER BY 2 DESC, 3 DESC LIMIT ?1",
        )?;
        let rows = q.query_map([limit], |r| {
            Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, i64>(1)? != 0))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (raw, favorite) = row?;
            if let Ok(file) = postcard::from_bytes::<FileRef>(&raw) {
                out.push(GifView {
                    file: self.file_view(file, true),
                    favorite,
                });
            }
        }
        Ok(out)
    }

    pub fn set_gif_favorite(&self, file: &FileRef, on: bool, now: u64) -> Result<()> {
        if on {
            self.db.execute(
                "INSERT OR IGNORE INTO gif_favs(file_id, file, ts) VALUES(?1, ?2, ?3)",
                params![
                    file.id,
                    postcard::to_stdvec(file).expect("serializar adjunto"),
                    now as i64
                ],
            )?;
        } else {
            self.db
                .execute("DELETE FROM gif_favs WHERE file_id = ?1", [file.id])?;
        }
        Ok(())
    }

    /// `trusted`: si lo de quien lo envió se descarga y se enseña solo.
    fn file_view(&self, f: FileRef, trusted: bool) -> FileView {
        FileView {
            trusted,
            id: hex(&f.id),
            kind: f.kind(),
            thumb: thumb_mime(&f.thumb)
                .map(|mime| format!("data:{mime};base64,{}", BASE64.encode(&f.thumb))),
            ready: self.files.as_ref().is_some_and(|s| s.has(&f.id)),
            name: f.name,
            mime: f.mime,
            size: f.size,
            width: f.width,
            height: f.height,
        }
    }

    // ── Packs de stickers ───────────────────────────────────────────────

    /// Mis packs y los que he guardado, del más antiguo al más nuevo.
    pub fn packs(&self) -> Result<Vec<StickerPackView>> {
        let mut q = self
            .db
            .prepare("SELECT id, ref, mine, ready FROM packs ORDER BY ts, id")?;
        let rows = q.query_map([], |r| {
            Ok((
                r.get::<_, Id32>(0)?,
                r.get::<_, Vec<u8>>(1)?,
                r.get::<_, i64>(2)? != 0,
                r.get::<_, i64>(3)? != 0,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, raw, mine, ready) = row?;
            let Ok(pack) = postcard::from_bytes::<PackRef>(&raw) else {
                continue;
            };
            let stickers = self
                .pack_files(&id)?
                .into_iter()
                .map(|f| StickerView {
                    id: hex(&f.id),
                    ready: self.files.as_ref().is_some_and(|s| s.has(&f.id)),
                    name: f.name,
                    width: f.width,
                    height: f.height,
                })
                .collect();
            out.push(StickerPackView {
                id: hex(&id),
                name: pack.name,
                mine,
                ready,
                stickers,
            });
        }
        Ok(out)
    }

    /// Un pack que tengo: sus datos, si es mío y si ya llegó su lista.
    pub fn pack(&self, id: &Id32) -> Result<Option<(PackRef, bool, bool)>> {
        let row: Option<(Vec<u8>, i64, i64)> = self
            .db
            .query_row(
                "SELECT ref, mine, ready FROM packs WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        Ok(row.and_then(|(raw, mine, ready)| {
            let pack = postcard::from_bytes::<PackRef>(&raw).ok()?;
            Some((pack, mine != 0, ready != 0))
        }))
    }

    pub fn pack_files(&self, id: &Id32) -> Result<Vec<FileRef>> {
        let mut q = self
            .db
            .prepare("SELECT file FROM pack_files WHERE pack = ?1 ORDER BY n")?;
        let rows = q.query_map([id], |r| r.get::<_, Vec<u8>>(0))?;
        let mut out = Vec::new();
        for row in rows {
            if let Ok(file) = postcard::from_bytes::<FileRef>(&row?) {
                out.push(file);
            }
        }
        Ok(out)
    }

    /// Guarda un pack. Con `replaces`, ocupa el sitio de otro (el mismo
    /// pack antes de cambiarlo). `stickers` falta mientras no llega la lista.
    pub fn put_pack(
        &mut self,
        pack: &PackRef,
        stickers: Option<&[FileRef]>,
        mine: bool,
        replaces: Option<&Id32>,
        now: u64,
    ) -> Result<()> {
        let tx = self.db.transaction()?;
        let mut ts = now as i64;
        if let Some(old) = replaces {
            let at: Option<i64> = tx
                .query_row("SELECT ts FROM packs WHERE id = ?1", [old], |r| r.get(0))
                .optional()?;
            ts = at.unwrap_or(ts);
            tx.execute("DELETE FROM packs WHERE id = ?1", [old])?;
            tx.execute("DELETE FROM pack_files WHERE pack = ?1", [old])?;
        }
        tx.execute(
            "INSERT INTO packs(id, ref, mine, ready, ts) VALUES(?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(id) DO UPDATE SET ready = MAX(ready, excluded.ready)",
            params![
                pack.id,
                postcard::to_stdvec(pack).expect("serializar pack"),
                mine,
                stickers.is_some(),
                ts
            ],
        )?;
        if let Some(stickers) = stickers {
            tx.execute("DELETE FROM pack_files WHERE pack = ?1", [pack.id])?;
            for (n, file) in stickers.iter().enumerate() {
                tx.execute(
                    "INSERT INTO pack_files(pack, n, file_id, file) VALUES(?1, ?2, ?3, ?4)",
                    params![
                        pack.id,
                        n as i64,
                        file.id,
                        postcard::to_stdvec(file).expect("serializar sticker")
                    ],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn delete_pack(&mut self, id: &Id32) -> Result<()> {
        let tx = self.db.transaction()?;
        tx.execute("DELETE FROM packs WHERE id = ?1", [id])?;
        tx.execute("DELETE FROM pack_files WHERE pack = ?1", [id])?;
        tx.commit()?;
        Ok(())
    }

    /// El pack del sticker de un mensaje.
    pub fn message_pack(&self, log: &Id32, message: &Id32) -> Result<Option<PackRef>> {
        let raw: Option<Vec<u8>> = self
            .db
            .query_row(
                "SELECT pack FROM messages WHERE log = ?1 AND id = ?2",
                params![log, message],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        Ok(raw.and_then(|raw| postcard::from_bytes(&raw).ok()))
    }

    /// Huellas de todos los archivos en uso: los adjuntos de los mensajes y
    /// los packs de stickers.
    pub fn file_ids(&self) -> Result<HashSet<Id32>> {
        let mut q = self.db.prepare(
            "SELECT file_id FROM messages WHERE file_id IS NOT NULL
             UNION SELECT pack_id FROM messages WHERE pack_id IS NOT NULL
             UNION SELECT id FROM packs
             UNION SELECT file_id FROM gif_favs
             UNION SELECT file_id FROM pack_files",
        )?;
        let ids = q
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(ids)
    }

    /// Adjuntos recientes de un registro que deberían descargarse solos y
    /// aún no están.
    ///
    /// Con `all`, todos los que faltan, sean lo que sean: es lo que guarda
    /// el equipo que aloja el servidor.
    pub fn wanted_files(&self, log: &Id32, all: bool, me: &Id32, now: u64) -> Result<Vec<Id32>> {
        let Some(files) = &self.files else {
            return Ok(Vec::new());
        };
        let mut q = self.db.prepare(
            "SELECT file, author FROM messages WHERE log = ?1 AND file IS NOT NULL
             ORDER BY ts DESC LIMIT ?2",
        )?;
        let limit: i64 = if all { -1 } else { 200 };
        let rows = q.query_map(params![log, limit], |r| {
            Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Id32>(1)?))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (raw, author) = row?;
            if let Ok(file) = postcard::from_bytes::<FileRef>(&raw)
                && !files.has(&file.id)
                && (all || (file.auto_download() && self.trusts_images(log, &author, me, now)?))
            {
                out.push(file.id);
            }
        }
        // Lo que falta de los packs guardados a partir de este registro.
        let mut q = self.db.prepare(
            "SELECT DISTINCT p.id FROM packs p JOIN messages m ON m.pack_id = p.id
                 WHERE m.log = ?1 AND p.ready = 0
             UNION
             SELECT DISTINCT f.file_id FROM pack_files f JOIN messages m ON m.pack_id = f.pack
                 WHERE m.log = ?1",
        )?;
        let rows = q.query_map([log], |r| r.get::<_, Id32>(0))?;
        for row in rows {
            let id = row?;
            if !files.has(&id) && !out.contains(&id) {
                out.push(id);
            }
        }
        Ok(out)
    }

    pub fn flag(&self, key: &str) -> Result<bool> {
        let value: Option<Vec<u8>> = self
            .db
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
            .optional()?;
        Ok(value.is_some_and(|v| v == [1]))
    }

    pub fn set_flag(&self, key: &str, on: bool) -> Result<()> {
        self.db.execute(
            "INSERT INTO meta(key, value) VALUES(?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, vec![on as u8]],
        )?;
        Ok(())
    }

    /// Semilla de la clave de firma post-cuántica, creada en el primer
    /// arranque.
    pub fn pq_seed(&mut self) -> Result<[u8; 32]> {
        let existing: Option<[u8; 32]> = self
            .db
            .query_row("SELECT value FROM meta WHERE key = 'pq_seed'", [], |r| {
                r.get(0)
            })
            .optional()?;
        if let Some(seed) = existing {
            return Ok(seed);
        }
        let seed: [u8; 32] = crypto::random();
        self.db.execute(
            "INSERT INTO meta(key, value) VALUES('pq_seed', ?1)",
            params![seed],
        )?;
        Ok(seed)
    }

    /// Añade la firma post-cuántica a mis eventos anteriores a que
    /// existiera, para que los demás los sigan aceptando.
    pub fn resign_own(&mut self, me: &Id32, pq: &PqSigner) -> Result<()> {
        let tx = self.db.transaction()?;
        {
            let mut q =
                tx.prepare("SELECT n, body FROM events WHERE author = ?1 AND pq_sig IS NULL")?;
            let rows: Vec<(i64, Vec<u8>)> = q
                .query_map(params![me], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?;
            for (n, body) in rows {
                tx.execute(
                    "UPDATE events SET pq_sig = ?1 WHERE n = ?2",
                    params![pq_sign_event(pq, &body), n],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Clave post-cuántica con la que `id` firma, si ya conozco su perfil.
    pub fn pq_key(&self, id: &Id32) -> Result<Option<Vec<u8>>> {
        let key: Option<Option<Vec<u8>>> = self
            .db
            .query_row("SELECT pq_key FROM peers WHERE id = ?1", params![id], |r| {
                r.get(0)
            })
            .optional()?;
        Ok(key.flatten())
    }

    /// Fija la huella de la clave post-cuántica que debe tener `id`, tal
    /// como venía en su código. Devuelve falso si contradice lo que ya sé.
    pub fn set_pq_pin(&mut self, id: &Id32, pin: &Id32) -> Result<bool> {
        ensure_peer(&self.db, id)?;
        let (key, old): (Option<Vec<u8>>, Option<Id32>) = self.db.query_row(
            "SELECT pq_key, pq_pin FROM peers WHERE id = ?1",
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let known = key.map(|k| crate::event::pq_pin(&k)).or(old);
        if let Some(known) = known {
            return Ok(&known == pin);
        }
        self.db.execute(
            "UPDATE peers SET pq_pin = ?2 WHERE id = ?1",
            params![id, pin],
        )?;
        Ok(true)
    }

    /// Devuelve la clave secreta del perfil, creándola en el primer arranque.
    pub fn secret_key(&mut self) -> Result<SecretKey> {
        let existing: Option<[u8; 32]> = self
            .db
            .query_row("SELECT value FROM meta WHERE key = 'secret'", [], |r| {
                r.get(0)
            })
            .optional()?;
        if let Some(bytes) = existing {
            return Ok(SecretKey::from_bytes(&bytes));
        }
        let key = SecretKey::generate();
        self.db.execute(
            "INSERT INTO meta(key, value) VALUES('secret', ?1)",
            params![key.to_bytes()],
        )?;
        Ok(key)
    }

    // ── Usuarios ────────────────────────────────────────────────────────

    /// Guarda un perfil si es más reciente que el que teníamos y no cambia
    /// la clave post-cuántica de su dueño: la primera que se conoce (o la
    /// que venía en su código) queda fijada. Devuelve si se guardó y si con
    /// él se conoció esa clave por primera vez.
    pub fn upsert_profile(&mut self, p: &SignedProfile) -> Result<(bool, bool)> {
        let known: Option<(i64, Option<Vec<u8>>, Option<Id32>)> = self
            .db
            .query_row(
                "SELECT profile_ts, pq_key, pq_pin FROM peers WHERE id = ?1",
                params![p.id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let mut new_key = !p.pq_key.is_empty();
        if let Some((ts, key, pin)) = known {
            if p.ts as i64 <= ts {
                return Ok((false, false));
            }
            match (key, pin) {
                (Some(key), _) => {
                    if key != p.pq_key {
                        return Ok((false, false));
                    }
                    new_key = false;
                }
                (None, Some(pin)) => {
                    if p.pq_pin() != Some(pin) {
                        return Ok((false, false));
                    }
                }
                (None, None) => {}
            }
        }
        let pq_key = (!p.pq_key.is_empty()).then_some(&p.pq_key);
        self.db.execute(
            "INSERT INTO peers(id, name, profile_ts, profile_sig, avatar, status, status_text,
                               pq_key, profile_pq_sig)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                profile_ts = excluded.profile_ts,
                profile_sig = excluded.profile_sig,
                avatar = excluded.avatar,
                status = excluded.status,
                status_text = excluded.status_text,
                pq_key = excluded.pq_key,
                profile_pq_sig = excluded.profile_pq_sig",
            params![
                p.id,
                p.name,
                p.ts as i64,
                p.sig,
                p.avatar,
                p.status,
                p.status_text,
                pq_key,
                p.pq_sig
            ],
        )?;
        Ok((true, new_key))
    }

    /// Mi perfil tal cual está guardado; el nombre está vacío si aún no se
    /// eligió.
    pub fn own_profile(&self, me: &Id32) -> Result<OwnProfile> {
        let row = self
            .db
            .query_row(
                "SELECT name, avatar, status, status_text FROM peers WHERE id = ?1",
                params![me],
                |r| {
                    Ok(OwnProfile {
                        name: r.get::<_, Option<String>>(0)?.unwrap_or_default(),
                        avatar: r.get(1)?,
                        status: r.get(2)?,
                        status_text: r.get(3)?,
                    })
                },
            )
            .optional()?;
        Ok(row.unwrap_or_default())
    }

    // ── Imágenes ────────────────────────────────────────────────────────

    pub fn put_blob(&mut self, hash: &Id32, data: &[u8]) -> Result<()> {
        self.db.execute(
            "INSERT OR IGNORE INTO blobs(hash, data) VALUES(?1, ?2)",
            params![hash, data],
        )?;
        Ok(())
    }

    pub fn blob(&self, hash: &Id32) -> Result<Option<Vec<u8>>> {
        Ok(self
            .db
            .query_row(
                "SELECT data FROM blobs WHERE hash = ?1",
                params![hash],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Imágenes que algún perfil o servidor usa y que aún no tengo.
    pub fn missing_blobs(&self) -> Result<Vec<Id32>> {
        let mut q = self.db.prepare(&format!(
            "SELECT hash FROM ({REFERENCED_BLOBS}) WHERE hash NOT IN (SELECT hash FROM blobs)"
        ))?;
        let rows = q.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Borra las imágenes que ya nadie usa, por ejemplo la foto anterior de
    /// alguien que la cambió o la quitó. Devuelve cuántas borró.
    pub fn gc_blobs(&mut self) -> Result<usize> {
        Ok(self.db.execute(
            &format!("DELETE FROM blobs WHERE hash NOT IN ({REFERENCED_BLOBS})"),
            [],
        )?)
    }

    pub fn set_addr(&mut self, id: &Id32, addr: &[u8], overwrite: bool) -> Result<()> {
        ensure_peer(&self.db, id)?;
        let sql = if overwrite {
            "UPDATE peers SET addr = ?2 WHERE id = ?1"
        } else {
            "UPDATE peers SET addr = ?2 WHERE id = ?1 AND addr IS NULL"
        };
        self.db.execute(sql, params![id, addr])?;
        Ok(())
    }

    pub fn addr(&self, id: &Id32) -> Result<Option<Vec<u8>>> {
        let addr: Option<Option<Vec<u8>>> = self
            .db
            .query_row("SELECT addr FROM peers WHERE id = ?1", params![id], |r| {
                r.get(0)
            })
            .optional()?;
        Ok(addr.flatten())
    }

    /// Perfiles que tiene sentido enviar a `peer`: el mío y los de quienes
    /// comparten servidor con él.
    pub fn profiles_for(&self, peer: &Id32, me: &Id32) -> Result<Vec<SignedProfile>> {
        let mut q = self.db.prepare(
            "SELECT id, name, profile_ts, profile_sig, avatar, status, status_text,
                    pq_key, profile_pq_sig
             FROM peers
             WHERE profile_sig IS NOT NULL AND (id = ?2 OR id IN (
                SELECT member FROM members WHERE log IN (
                    SELECT log FROM members WHERE member = ?1)))",
        )?;
        let rows = q.query_map(params![peer, me], |r| {
            Ok(SignedProfile {
                id: r.get(0)?,
                name: r.get(1)?,
                ts: r.get::<_, i64>(2)? as u64,
                sig: r.get(3)?,
                avatar: r.get(4)?,
                status: r.get(5)?,
                status_text: r.get(6)?,
                pq_key: r.get::<_, Option<Vec<u8>>>(7)?.unwrap_or_default(),
                pq_sig: r.get::<_, Option<Vec<u8>>>(8)?.unwrap_or_default(),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Direcciones conocidas de quienes comparten servidor con `peer`.
    pub fn addrs_for(&self, peer: &Id32, me: &Id32) -> Result<Vec<Vec<u8>>> {
        let mut q = self.db.prepare(
            "SELECT addr FROM peers
             WHERE addr IS NOT NULL AND id != ?1 AND id != ?2 AND id IN (
                SELECT member FROM members WHERE log IN (
                    SELECT log FROM members WHERE member = ?1))",
        )?;
        let rows = q.query_map(params![peer, me], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Todos los usuarios con los que conviene mantener conexión.
    pub fn known_peers(&self, me: &Id32) -> Result<Vec<Id32>> {
        let mut q = self.db.prepare(
            "SELECT peer FROM logs WHERE kind = 0
             UNION SELECT member FROM members
             UNION SELECT inviter FROM pending_joins",
        )?;
        let rows = q.query_map([], |r| r.get::<_, Id32>(0))?;
        let mut out = Vec::new();
        for id in rows {
            let id = id?;
            if &id != me {
                out.push(id);
            }
        }
        Ok(out)
    }

    // ── Registros ───────────────────────────────────────────────────────

    pub fn log_info(&self, log: &Id32) -> Result<Option<LogInfo>> {
        log_info(&self.db, log)
    }

    /// Crea (si hace falta) la conversación directa con `peer`.
    pub fn ensure_dm(&mut self, me: &Id32, peer: &Id32, now: u64) -> Result<Id32> {
        let log = dm_log_id(me, peer);
        create_dm(&self.db, &log, peer, now)?;
        Ok(log)
    }

    pub fn is_member(&self, log: &Id32, id: &Id32) -> Result<bool> {
        is_member(&self.db, log, id)
    }

    /// Registros que `peer` tiene derecho a recibir de mí.
    pub fn shared_logs(&self, peer: &Id32) -> Result<Vec<Id32>> {
        let mut q = self.db.prepare(
            "SELECT id FROM logs WHERE kind = 0 AND peer = ?1
             UNION SELECT log FROM members WHERE member = ?1",
        )?;
        let rows = q.query_map(params![peer], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// A quién hay que difundir los eventos de un registro.
    pub fn recipients(&self, log: &Id32, me: &Id32) -> Result<Vec<Id32>> {
        let Some(info) = self.log_info(log)? else {
            return Ok(Vec::new());
        };
        if !info.is_server {
            return Ok(info.peer.into_iter().collect());
        }
        let mut q = self
            .db
            .prepare("SELECT member FROM members WHERE log = ?1 AND member != ?2")?;
        let rows = q.query_map(params![log, me], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn clock(&self, log: &Id32) -> Result<LogClock> {
        let mut q = self
            .db
            .prepare("SELECT author, MAX(seq) FROM events WHERE log = ?1 GROUP BY author")?;
        let rows = q.query_map(params![log], |r| {
            Ok((r.get::<_, Id32>(0)?, r.get::<_, i64>(1)? as u64))
        })?;
        Ok(LogClock {
            log: *log,
            clock: rows.collect::<rusqlite::Result<_>>()?,
        })
    }

    /// Eventos del registro que le faltan a quien tiene el reloj `theirs`,
    /// en el orden en que los guardé yo. Ese orden garantiza que cada evento
    /// llega después de aquello de lo que depende.
    pub fn events_after(&self, log: &Id32, theirs: &[(Id32, u64)]) -> Result<Vec<SignedEvent>> {
        let theirs: HashMap<&Id32, u64> = theirs.iter().map(|(a, s)| (a, *s)).collect();
        let mut q = self.db.prepare(
            // Sin firma post-cuántica solo quedan eventos antiguos de
            // otros; nadie los aceptaría, así que no se reenvían.
            "SELECT author, seq, body, sig, pq_sig FROM events
                 WHERE log = ?1 AND pq_sig IS NOT NULL ORDER BY n",
        )?;
        let mut rows = q.query(params![log])?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            let author: Id32 = r.get(0)?;
            let seq = r.get::<_, i64>(1)? as u64;
            if seq > theirs.get(&author).copied().unwrap_or(0) {
                out.push(SignedEvent {
                    body: r.get(2)?,
                    sig: r.get(3)?,
                    pq_sig: r.get(4)?,
                });
            }
        }
        Ok(out)
    }

    /// Indica si `theirs` contiene eventos que yo no tengo.
    pub fn is_behind(&self, log: &Id32, theirs: &[(Id32, u64)]) -> Result<bool> {
        let mine: HashMap<Id32, u64> = self.clock(log)?.clock.into_iter().collect();
        Ok(theirs
            .iter()
            .any(|(a, s)| *s > mine.get(a).copied().unwrap_or(0)))
    }

    // ── Borradores ──────────────────────────────────────────────────────

    /// Todo lo que tengo a medio escribir.
    pub fn drafts(&self) -> Result<Vec<DraftView>> {
        let some_hex = |raw: Vec<u8>| (!raw.is_empty()).then(|| hex(&raw));
        let mut q = self.db.prepare(
            "SELECT log, channel, thread, kind, text, caret, reply_to FROM drafts ORDER BY rowid",
        )?;
        let rows = q.query_map([], |r| {
            let kind: String = r.get(3)?;
            Ok(DraftView {
                chat: some_hex(r.get(0)?),
                channel: some_hex(r.get(1)?),
                thread: some_hex(r.get(2)?),
                kind: (!kind.is_empty()).then_some(kind),
                text: r.get(4)?,
                caret: r.get(5)?,
                reply_to: r.get::<_, Option<Id32>>(6)?.map(|id| hex(&id)),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Guarda lo que hay escrito en un sitio en lugar de lo anterior; sin
    /// texto, lo borra. Si el sitio ya se eliminó no se guarda nada: lo
    /// último que se tecleó puede llegar justo después, y nadie lo quitaría.
    pub fn set_draft(
        &mut self,
        place: &DraftPlace,
        text: &str,
        caret: u32,
        reply_to: Option<&Id32>,
    ) -> Result<()> {
        let log = place.log.as_ref().map_or(&[][..], |id| id);
        let channel = place.channel.as_ref().map_or(&[][..], |id| id);
        let thread = place.thread.as_ref().map_or(&[][..], |id| id);
        let kind = place.kind.unwrap_or_default();
        let tx = self.db.transaction()?;
        if text.is_empty() || draft_place_gone(&tx, place)? {
            tx.execute(
                "DELETE FROM drafts WHERE log = ?1 AND channel = ?2 AND thread = ?3 AND kind = ?4",
                params![log, channel, thread, kind],
            )?;
        } else {
            tx.execute(
                "INSERT INTO drafts(log, channel, thread, kind, text, caret, reply_to)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(log, channel, thread, kind) DO UPDATE
                 SET text = excluded.text, caret = excluded.caret, reply_to = excluded.reply_to",
                params![log, channel, thread, kind, text, caret, reply_to],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    // ── Eventos ─────────────────────────────────────────────────────────

    /// Crea, firma y guarda un evento propio al final de mi secuencia. El
    /// contenido de mensajería se cifra con la clave de mi época actual.
    pub fn append(
        &mut self,
        sk: &SecretKey,
        pq: &PqSigner,
        log: Id32,
        payload: Payload,
        now: u64,
    ) -> Result<(Event, Applied)> {
        let me = *sk.public().as_bytes();
        let seq = max_seq(&self.db, &log, &me)? + 1;
        let mut new_epoch = None;
        let payload = if payload.is_content() {
            let (key, new) = self.current_epoch(&log, now)?;
            new_epoch = new.then_some(key);
            seal_payload(&key, &log, &me, seq, &payload)
        } else {
            payload
        };
        let event = Event::create(
            sk,
            pq,
            EventBody {
                log,
                author: me,
                seq,
                ts: now,
                payload,
            },
        );
        match self.ingest(&event, &me, now)? {
            Ingest::Applied(mut a) => {
                a.new_epoch = new_epoch;
                Ok((event, a))
            }
            _ => Err(Error::Forbidden),
        }
    }

    // ── Épocas de cifrado ───────────────────────────────────────────────

    /// Clave con la que cifro ahora en `log`, y si la acabo de crear. Se
    /// renueva cada cierto tiempo o número de usos.
    fn current_epoch(&mut self, log: &Id32, now: u64) -> Result<(Key, bool)> {
        let current: Option<(EpochId, Key, i64, i64)> = self
            .db
            .query_row(
                "SELECT id, key, created, uses FROM epochs
                 WHERE log = ?1 AND mine = 1 ORDER BY created DESC LIMIT 1",
                params![log],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        if let Some((id, key, created, uses)) = current
            && now.saturating_sub(created as u64) < EPOCH_MAX_AGE_MS
            && uses < EPOCH_MAX_USES
        {
            self.db.execute(
                "UPDATE epochs SET uses = uses + 1 WHERE log = ?1 AND id = ?2",
                params![log, id],
            )?;
            return Ok((key, false));
        }
        let key: Key = crypto::random();
        self.db.execute(
            "INSERT INTO epochs(log, id, key, created, mine, uses) VALUES(?1, ?2, ?3, ?4, 1, 1)",
            params![log, epoch_id(&key), key, now as i64],
        )?;
        Ok((key, true))
    }

    /// Guarda una clave recibida de otro miembro. Devuelve si era nueva.
    pub fn add_epoch(&mut self, log: &Id32, key: &Key, now: u64) -> Result<bool> {
        Ok(self.db.execute(
            "INSERT OR IGNORE INTO epochs(log, id, key, created) VALUES(?1, ?2, ?3, ?4)",
            params![log, epoch_id(key), key, now as i64],
        )? > 0)
    }

    /// De las épocas pedidas, las claves que tengo.
    pub fn epoch_keys(&self, log: &Id32, epochs: &[EpochId]) -> Result<Vec<Key>> {
        let mut out = Vec::new();
        for epoch in epochs {
            if let Some(key) = epoch_key(&self.db, log, epoch)? {
                out.push(key);
            }
        }
        Ok(out)
    }

    /// Épocas de `log` cuya clave me falta para leer eventos ya guardados.
    pub fn pending_epochs(&self, log: &Id32) -> Result<Vec<EpochId>> {
        let mut q = self.db.prepare(
            "SELECT DISTINCT epoch FROM pending WHERE log = ?1 AND epoch IS NOT NULL
             AND epoch NOT IN (SELECT id FROM epochs WHERE log = ?1)",
        )?;
        let rows = q.query_map(params![log], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Reintenta los eventos pendientes de `log`, por orden. Devuelve los
    /// que tuvieron efecto, ya con su contenido descifrado.
    pub fn apply_pending(&mut self, log: &Id32, now: u64) -> Result<Vec<(Id32, EventBody)>> {
        let tx = self.db.transaction()?;
        let Some(info) = log_info(&tx, log)? else {
            return Ok(Vec::new());
        };
        let rows: Vec<(i64, Id32, Vec<u8>)> = {
            let mut q = tx.prepare(
                "SELECT p.n, e.id, e.body FROM pending p JOIN events e ON e.n = p.n
                 WHERE p.log = ?1 ORDER BY p.n",
            )?;
            q.query_map(params![log], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<rusqlite::Result<_>>()?
        };
        let mut out = Vec::new();
        // Mientras quede alguno anterior sin clave o sin poder leerse, los
        // que dependan de un mensaje que no está siguen esperando.
        let mut blocked = has_unknown(&tx, log)?;
        for (n, id, body) in rows {
            let mut done = true;
            if let Some(mut b) = decode_body(&body) {
                let content = match &b.payload {
                    Payload::Sealed { epoch, data } => match epoch_key(&tx, log, epoch)? {
                        Some(key) => open_payload(&key, &b.log, &b.author, b.seq, data),
                        None => {
                            blocked = true;
                            continue;
                        }
                    },
                    p if p.is_content() => Some(p.clone()),
                    _ => None,
                };
                if content == Some(Payload::Unknown) {
                    tx.execute(
                        "INSERT OR IGNORE INTO unknown(n, log) VALUES(?1, ?2)",
                        params![n, log],
                    )?;
                    blocked = true;
                } else if let Some(content) = content {
                    let ts = b.ts.min(now);
                    if info.is_server
                        && !matches!(content, Payload::Delete { .. })
                        && silenced_until(&tx, &b.log, &b.author, ts)?.is_some()
                    {
                        tx.execute("DELETE FROM pending WHERE n = ?1", params![n])?;
                        continue;
                    }
                    match apply_content(&tx, &b.log, &b.author, &id, &content, info.is_server, ts)?
                    {
                        Outcome::Applied => {
                            b.payload = content;
                            out.push((id, b));
                        }
                        Outcome::NoTarget if blocked => done = false,
                        Outcome::TooBig => done = false,
                        _ => {}
                    }
                }
            }
            if done {
                tx.execute("DELETE FROM pending WHERE n = ?1", params![n])?;
            }
        }
        tx.commit()?;
        Ok(out)
    }

    /// Hay eventos guardados que esta versión no sabe leer.
    pub fn has_unknown(&self) -> Result<bool> {
        Ok(self
            .db
            .query_row("SELECT 1 FROM unknown LIMIT 1", [], |_| Ok(()))
            .optional()?
            .is_some())
    }

    /// Vuelve a intentar los eventos que una versión anterior guardó sin
    /// entender. Se llama al arrancar: tras actualizar, lo que ahora sí se
    /// sabe leer se aplica, por orden de llegada.
    pub fn retry_unknown(&mut self, me: &Id32, now: u64) -> Result<()> {
        let tx = self.db.transaction()?;
        let rows: Vec<(i64, Id32, Vec<u8>, Vec<u8>, Option<Vec<u8>>)> = {
            let mut q = tx.prepare(
                "SELECT u.n, e.id, e.body, e.sig, e.pq_sig FROM unknown u
                 JOIN events e ON e.n = u.n ORDER BY u.n",
            )?;
            q.query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })?
            .collect::<rusqlite::Result<_>>()?
        };
        let mut logs = Vec::new();
        for (n, id, body, sig, pq_sig) in rows {
            let Some(decoded) = decode_body(&body) else {
                continue;
            };
            if decoded.payload == Payload::Unknown {
                continue;
            }
            let ev = Event {
                id,
                body: decoded,
                raw: SignedEvent {
                    body,
                    sig,
                    pq_sig: pq_sig.unwrap_or_default(),
                },
            };
            let b = &ev.body;
            let step = match log_info(&tx, &b.log)? {
                Some(info) => match apply_event(&tx, &ev, &info, false, me, b.ts.min(now))? {
                    Effect::Go { step, .. } => step,
                    Effect::Stop(_) => None,
                },
                None => None,
            };
            match step {
                Some(Step::Unknown) => continue,
                Some(Step::Pending(epoch)) => {
                    tx.execute(
                        "INSERT OR IGNORE INTO pending(n, log, epoch) VALUES(?1, ?2, ?3)",
                        params![n, b.log, epoch],
                    )?;
                }
                _ => {}
            }
            tx.execute("DELETE FROM unknown WHERE n = ?1", params![n])?;
            if !logs.contains(&b.log) {
                logs.push(b.log);
            }
        }
        tx.commit()?;
        // Lo que esperaba a alguno de esos eventos ya puede aplicarse.
        for log in logs {
            self.apply_pending(&log, now)?;
        }
        Ok(())
    }

    /// Valida un evento con la firma ya comprobada y lo incorpora.
    pub fn ingest(&mut self, ev: &Event, me: &Id32, now: u64) -> Result<Ingest> {
        let tx = self.db.transaction()?;
        let out = ingest_tx(&tx, ev, me, now)?;
        if matches!(out, Ingest::Applied(_)) {
            tx.commit()?;
        }
        Ok(out)
    }

    // ── Invitaciones ────────────────────────────────────────────────────

    pub fn create_invite(
        &mut self,
        log: &Id32,
        token: &[u8; 16],
        now: u64,
        expires: Option<u64>,
        max_uses: Option<u32>,
    ) -> Result<()> {
        self.db.execute(
            "INSERT INTO invites(token, log, created, expires, max_uses)
             VALUES(?1, ?2, ?3, ?4, ?5)",
            params![token, log, now as i64, expires.map(|e| e as i64), max_uses],
        )?;
        Ok(())
    }

    /// Si esa invitación mía sigue valiendo: existe, no ha caducado y le
    /// quedan usos.
    /// Quién de los miembros hizo esa invitación, si no es mía y la guardo
    /// porque alojo el servidor.
    pub fn invite_by(&self, token: &[u8; 16]) -> Result<Option<Id32>> {
        Ok(self
            .db
            .query_row("SELECT by FROM invites WHERE token = ?1", params![token], |r| {
                r.get(0)
            })
            .optional()?
            .flatten())
    }

    /// Mis invitaciones a un servidor que siguen valiendo, para dárselas al
    /// equipo que lo aloja: contraseña, cuándo caduca y cuántas veces sirve.
    pub fn invites_to_share(
        &self,
        log: &Id32,
        now: u64,
    ) -> Result<Vec<([u8; 16], Option<u64>, Option<u32>)>> {
        let mut q = self.db.prepare(
            "SELECT token, expires, max_uses FROM invites
             WHERE log = ?1 AND by IS NULL
             AND (expires IS NULL OR expires > ?2)
             AND (max_uses IS NULL OR uses < max_uses)
             ORDER BY created DESC LIMIT 100",
        )?;
        let rows = q.query_map(params![log, now as i64], |r| {
            Ok((
                r.get(0)?,
                r.get::<_, Option<i64>>(1)?.map(|e| e as u64),
                r.get(2)?,
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Alojo el servidor: estas son las invitaciones de `by` que valen. Las
    /// suyas que ya no estén dejan de servir; de las que siguen se conserva
    /// cuántas veces se usaron.
    pub fn set_member_invites(
        &mut self,
        log: &Id32,
        by: &Id32,
        invites: &[([u8; 16], Option<u64>, Option<u32>)],
        now: u64,
    ) -> Result<()> {
        let tx = self.db.transaction()?;
        let old: Vec<[u8; 16]> = {
            let mut q = tx.prepare("SELECT token FROM invites WHERE log = ?1 AND by = ?2")?;
            q.query_map(params![log, by], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?
        };
        for token in old {
            if !invites.iter().any(|(t, ..)| *t == token) {
                tx.execute("DELETE FROM invites WHERE token = ?1", params![token])?;
            }
        }
        for (token, expires, max_uses) in invites {
            tx.execute(
                "INSERT OR IGNORE INTO invites(token, log, created, expires, max_uses, by)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
                params![token, log, now as i64, expires.map(|e| e as i64), max_uses, by],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Dejo de alojar el servidor: las invitaciones de los demás ya no
    /// pasan por aquí.
    pub fn drop_member_invites(&self, log: &Id32) -> Result<()> {
        self.db.execute(
            "DELETE FROM invites WHERE log = ?1 AND by IS NOT NULL",
            params![log],
        )?;
        Ok(())
    }

    /// Lo más que puede ocupar un archivo que se envíe ahora a `log`.
    pub fn file_limit(&self, log: &Id32, now: u64) -> Result<u64> {
        let is_server = self.log_info(log)?.is_some_and(|i| i.is_server);
        file_limit_at(&self.db, log, is_server, now)
    }

    /// Lo que ocupan en este equipo los archivos de un servidor.
    pub fn server_files_bytes(&self, log: &Id32) -> Result<u64> {
        let Some(files) = &self.files else {
            return Ok(0);
        };
        let mut q = self.db.prepare(
            "SELECT DISTINCT file_id FROM messages WHERE log = ?1 AND file_id IS NOT NULL",
        )?;
        let rows = q.query_map(params![log], |r| r.get::<_, Id32>(0))?;
        let mut total = 0;
        for row in rows {
            total += files.stored_bytes(&row?);
        }
        Ok(total)
    }

    /// Quién aloja un servidor en su equipo, si alguien.
    pub fn host_of(&self, log: &Id32) -> Result<Option<Id32>> {
        Ok(self
            .db
            .query_row(
                "SELECT host FROM logs WHERE id = ?1 AND kind = 1",
                params![log],
                |r| r.get(0),
            )
            .optional()?
            .flatten())
    }

    pub fn invite_ok(&self, log: &Id32, token: &[u8; 16], now: u64) -> Result<bool> {
        Ok(self
            .db
            .query_row(
                "SELECT 1 FROM invites WHERE token = ?1 AND log = ?2
                 AND (expires IS NULL OR expires > ?3)
                 AND (max_uses IS NULL OR uses < max_uses)",
                params![token, log, now as i64],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    /// Apunta que alguien entró con esa invitación.
    pub fn invite_used(&mut self, token: &[u8; 16]) -> Result<()> {
        self.db.execute(
            "UPDATE invites SET uses = uses + 1 WHERE token = ?1",
            params![token],
        )?;
        Ok(())
    }

    /// Mis invitaciones a un servidor que siguen valiendo, de la más
    /// reciente a la más antigua. Las caducadas o agotadas se borran.
    pub fn invites(&mut self, log: &Id32, now: u64) -> Result<Vec<InviteRow>> {
        self.db.execute(
            "DELETE FROM invites WHERE log = ?1 AND by IS NULL
             AND ((expires IS NOT NULL AND expires <= ?2)
                  OR (max_uses IS NOT NULL AND uses >= max_uses))",
            params![log, now as i64],
        )?;
        let mut q = self.db.prepare(
            "SELECT token, created, expires, max_uses, uses FROM invites
             WHERE log = ?1 AND by IS NULL ORDER BY created DESC, rowid DESC",
        )?;
        let rows = q.query_map(params![log], |r| {
            Ok(InviteRow {
                token: r.get(0)?,
                created: r.get::<_, i64>(1)? as u64,
                expires: r.get::<_, Option<i64>>(2)?.map(|e| e as u64),
                max_uses: r.get(3)?,
                uses: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Anula una invitación mía. Devuelve si existía.
    pub fn delete_invite(&mut self, log: &Id32, token: &[u8; 16]) -> Result<bool> {
        Ok(self.db.execute(
            "DELETE FROM invites WHERE log = ?1 AND token = ?2 AND by IS NULL",
            params![log, token],
        )? > 0)
    }

    /// Si cualquier miembro puede enviar ahora archivos a ese servidor.
    pub fn files_open(&self, log: &Id32, now: u64) -> Result<bool> {
        files_open_at(&self.db, log, now)
    }

    /// Si `id` puede enviar ahora un archivo a ese chat.
    pub fn can_send_files(&self, log: &Id32, id: &Id32, now: u64) -> Result<bool> {
        let is_server = self.log_info(log)?.is_some_and(|i| i.is_server);
        Ok(!is_server || may_send_files(&self.db, log, id, now)?)
    }

    /// De quién se descargan solas las imágenes: `all`, `contacts` o `none`.
    pub fn auto_images(&self) -> Result<&'static str> {
        let saved = self.setting(AUTO_IMAGES)?;
        Ok(AUTO_IMAGES_MODES
            .into_iter()
            .find(|mode| Some(*mode) == saved.as_deref())
            .unwrap_or("all"))
    }

    /// Si las imágenes que `author` envía a `log` se descargan y se enseñan
    /// solas. Con el ajuste en `all` se exceptúa a quien acaba de entrar a
    /// un servidor y no es contacto mío ni lo gestiona: es desde donde un
    /// desconocido puede hacer llegar una imagen a mucha gente a la vez.
    pub fn trusts_images(&self, log: &Id32, author: &Id32, me: &Id32, now: u64) -> Result<bool> {
        if author == me {
            return Ok(true);
        }
        let mode = self.auto_images()?;
        if mode == "none" {
            return Ok(false);
        }
        let contact: bool = self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM logs WHERE kind = 0 AND peer = ?1)",
            params![author],
            |r| r.get(0),
        )?;
        if contact || mode == "contacts" {
            return Ok(contact);
        }
        let Some(info) = self.log_info(log)?.filter(|i| i.is_server) else {
            return Ok(true);
        };
        if info.owner.as_ref() == Some(author) || is_admin(&self.db, log, author)? {
            return Ok(true);
        }
        let added: Option<i64> = self
            .db
            .query_row(
                "SELECT added FROM member_times WHERE log = ?1 AND member = ?2",
                params![log, author],
                |r| r.get(0),
            )
            .optional()?;
        Ok(added.is_none_or(|added| (added as u64).saturating_add(NEWCOMER_MS) <= now))
    }

    /// Mis registros que siguen en uso.
    pub fn live_logs(&self) -> Result<Vec<Id32>> {
        let mut q = self.db.prepare("SELECT id FROM logs WHERE gone = 0")?;
        let rows = q.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Si en ese servidor solo invitan el dueño y los administradores.
    pub fn invites_closed(&self, log: &Id32) -> Result<bool> {
        Ok(self
            .db
            .query_row(
                "SELECT invites_closed FROM logs WHERE id = ?1",
                params![log],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
            .is_some_and(|c| c != 0))
    }

    // ── Permisos ────────────────────────────────────────────────────────

    /// Si `id` es ahora administrador de ese servidor.
    pub fn is_admin(&self, log: &Id32, id: &Id32) -> Result<bool> {
        is_admin(&self.db, log, id)
    }

    /// Si `id` puede gestionar canales e invitaciones: el dueño y los
    /// administradores.
    pub fn can_manage(&self, log: &Id32, id: &Id32) -> Result<bool> {
        let Some(info) = self.log_info(log)?.filter(|i| i.is_server) else {
            return Ok(false);
        };
        Ok(info.owner.as_ref() == Some(id)
            || (self.is_member(log, id)? && self.is_admin(log, id)?))
    }

    /// Número del último evento de `author` que tengo en ese registro.
    pub fn author_seq(&self, log: &Id32, author: &Id32) -> Result<u64> {
        max_seq(&self.db, log, author)
    }

    /// Lo que le falta a alguien a quien expulsaron para enterarse: los
    /// eventos del dueño hasta su expulsión. Vacío si `peer` no salió así.
    pub fn kick_events(
        &self,
        log: &Id32,
        peer: &Id32,
        theirs: &[(Id32, u64)],
    ) -> Result<Vec<SignedEvent>> {
        let kick: Option<(Id32, i64)> = self
            .db
            .query_row(
                "SELECT e.author, e.seq FROM member_times t JOIN events e ON e.id = t.kick
                 WHERE t.log = ?1 AND t.member = ?2 AND t.gone > t.added
                 AND NOT EXISTS(SELECT 1 FROM members m
                                WHERE m.log = t.log AND m.member = t.member)",
                params![log, peer],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((author, seq)) = kick else {
            return Ok(Vec::new());
        };
        let have = theirs
            .iter()
            .find(|(a, _)| *a == author)
            .map_or(0, |(_, s)| *s);
        let mut q = self.db.prepare(
            "SELECT body, sig, pq_sig FROM events
             WHERE log = ?1 AND author = ?2 AND seq > ?3 AND seq <= ?4
             AND pq_sig IS NOT NULL ORDER BY seq",
        )?;
        let rows = q.query_map(params![log, author, have as i64, seq], |r| {
            Ok(SignedEvent {
                body: r.get(0)?,
                sig: r.get(1)?,
                pq_sig: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Vuelve a esconder un servidor al que intenté volver sin conseguirlo.
    pub fn hide_if_outside(&mut self, log: &Id32, me: &Id32) -> Result<()> {
        let tx = self.db.transaction()?;
        let outside = tx.execute(
            "UPDATE logs SET gone = 1 WHERE id = ?1 AND kind = 1
             AND NOT EXISTS(SELECT 1 FROM members WHERE log = ?1 AND member = ?2)",
            params![log, me],
        )?;
        if outside > 0 {
            drop_drafts(&tx, log)?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn add_pending_join(&mut self, log: &Id32, token: &[u8; 16], inviter: &Id32) -> Result<()> {
        ensure_peer(&self.db, inviter)?;
        // Si había salido de ese servidor, vuelvo a querer lo suyo.
        self.db
            .execute("UPDATE logs SET gone = 0 WHERE id = ?1", params![log])?;
        self.db.execute(
            "INSERT OR REPLACE INTO pending_joins(log, token, inviter) VALUES(?1, ?2, ?3)",
            params![log, token, inviter],
        )?;
        Ok(())
    }

    pub fn remove_pending_join(&mut self, log: &Id32) -> Result<()> {
        self.db
            .execute("DELETE FROM pending_joins WHERE log = ?1", params![log])?;
        Ok(())
    }

    /// Solicitudes de ingreso que aún esperan a que `inviter` responda.
    pub fn pending_joins_for(&self, inviter: &Id32) -> Result<Vec<(Id32, [u8; 16])>> {
        let mut q = self
            .db
            .prepare("SELECT log, token FROM pending_joins WHERE inviter = ?1")?;
        let rows = q.query_map(params![inviter], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    // ── Consultas para la interfaz ──────────────────────────────────────

    /// Conversaciones directas con otras personas; la de notas privadas, que
    /// es conmigo mismo, no cuenta como contacto.
    pub fn contacts(&self, me: &Id32, online: impl Fn(&Id32) -> bool) -> Result<Vec<ContactView>> {
        let mut q = self.db.prepare(&format!(
            "SELECT l.peer, l.id, p.name,
                    COALESCE((SELECT MAX(ts) FROM messages m WHERE m.log = l.id), l.created),
                    {avatar}, COALESCE(p.status, 0), COALESCE(p.status_text, ''),
                    EXISTS(SELECT 1 FROM meta WHERE key = 'new:' || hex(l.id))
             FROM logs l LEFT JOIN peers p ON p.id = l.peer
             WHERE l.kind = 0 AND l.peer != ?1
             ORDER BY 4 DESC",
            avatar = if_present("p.avatar")
        ))?;
        let rows = q.query_map(params![me], |r| {
            let peer: Id32 = r.get(0)?;
            let chat: Id32 = r.get(1)?;
            let name: Option<String> = r.get(2)?;
            let avatar: Option<Id32> = r.get(4)?;
            let (online, status, status_text) = presence(online(&peer), r.get(5)?, r.get(6)?);
            Ok(ContactView {
                id: hex(&peer),
                chat: hex(&chat),
                name: name.unwrap_or_else(|| fallback_name(&peer)),
                online,
                status,
                status_text,
                last_ts: r.get::<_, i64>(3)? as u64,
                avatar: avatar.as_ref().map(|h| hex(h)),
                is_new: r.get(7)?,
                handle: String::new(),
                activity: None,
                raw: peer,
            })
        })?;
        let mut out: Vec<ContactView> = rows.collect::<rusqlite::Result<_>>()?;
        for contact in &mut out {
            contact.handle = self.peer_handle(&contact.raw)?;
        }
        // Si dos contactos coinciden, se distinguen por su clave.
        let mut seen: HashMap<String, u32> = HashMap::new();
        for contact in &out {
            *seen.entry(contact.handle.clone()).or_default() += 1;
        }
        for contact in &mut out {
            if seen[&contact.handle] > 1 {
                contact.handle = format!("{}#{}", contact.handle, handle_suffix(&contact.raw));
            }
        }
        Ok(out)
    }

    // ── Los @ ───────────────────────────────────────────────────────────

    /// El @ que eligió alguien (lo último que dijo en cualquier registro)
    /// o, si no ha elegido, el que sale de su nombre.
    pub fn peer_handle(&self, id: &Id32) -> Result<String> {
        let claimed: Option<String> = self
            .db
            .query_row(
                "SELECT handle FROM handles WHERE member = ?1 ORDER BY ts DESC LIMIT 1",
                params![id],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(handle) = claimed.filter(|h| valid_handle(h)) {
            return Ok(handle);
        }
        let name: Option<String> = self
            .db
            .query_row("SELECT name FROM peers WHERE id = ?1", params![id], |r| r.get(0))
            .optional()?
            .flatten();
        Ok(handle_from_name(&name.unwrap_or_default(), id))
    }

    /// Mi @: el que elegí o el que sale de mi nombre, y si lo elegí.
    pub fn own_handle(&self, me: &Id32) -> Result<(String, bool)> {
        match self.setting(OWN_HANDLE)?.filter(|h| valid_handle(h)) {
            Some(handle) => Ok((handle, !self.flag(HANDLE_AUTO)?)),
            None => Ok((handle_from_name(&self.own_profile(me)?.name, me), false)),
        }
    }

    /// Guarda mi @; `auto` si no lo elegí yo sino que salió de mi nombre.
    pub fn set_own_handle(&self, handle: &str, auto: bool) -> Result<()> {
        self.set_setting(OWN_HANDLE, Some(handle))?;
        self.set_flag(HANDLE_AUTO, auto)
    }

    /// El @ que me corresponde por mi nombre, si aún no tengo ninguno y ya
    /// tengo nombre: se toma como mío para que conste desde cuándo lo uso.
    pub fn claim_handle(&self, me: &Id32) -> Result<bool> {
        let name = self.own_profile(me)?.name;
        if self.setting(OWN_HANDLE)?.is_some() || !valid_name(&name) {
            return Ok(false);
        }
        self.set_own_handle(&handle_from_name(&name, me), true)?;
        Ok(true)
    }

    /// Mi @, si lo elegí y en `log` aún no consta: hay que decirlo allí.
    /// En una conversación directa solo cuando ya hay algo escrito o voy a
    /// escribir (`sending`): no se abre un chat solo para decir el @.
    pub fn stale_handle(&self, log: &Id32, me: &Id32, sending: bool) -> Result<Option<String>> {
        let Some(own) = self.setting(OWN_HANDLE)?.filter(|h| valid_handle(h)) else {
            return Ok(None);
        };
        let Some(info) = self.log_info(log)? else {
            return Ok(None);
        };
        let open = if info.is_server {
            !log_gone(&self.db, log)? && is_member(&self.db, log, me)?
        } else {
            info.peer.is_some_and(|p| &p != me)
                && (sending
                    || self.db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM events WHERE log = ?1)",
                    params![log],
                    |r| r.get(0),
                )?)
        };
        if !open {
            return Ok(None);
        }
        let said: Option<String> = self
            .db
            .query_row(
                "SELECT handle FROM handles WHERE log = ?1 AND member = ?2",
                params![log, me],
                |r| r.get(0),
            )
            .optional()?;
        Ok((said.as_ref() != Some(&own)).then_some(own))
    }

    /// Todos los registros en los que estoy.
    pub fn open_logs(&self) -> Result<Vec<Id32>> {
        let mut q = self.db.prepare("SELECT id FROM logs WHERE gone = 0")?;
        let rows = q.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Con qué @ se ve a cada miembro de un servidor. Si dos coinciden, lo
    /// conserva quien lo tenía antes y el otro queda marcado.
    pub fn server_handles(&self, log: &Id32) -> Result<HashMap<Id32, HandleInfo>> {
        struct Row {
            id: Id32,
            base: String,
            handle: String,
            since: i64,
            fixed: bool,
        }
        let mut q = self.db.prepare(
            "SELECT m.member, p.name, h.handle, COALESCE(h.ts, 0), f.handle, COALESCE(f.ts, 0),
                    COALESCE(t.added, 0)
             FROM members m
             LEFT JOIN peers p ON p.id = m.member
             LEFT JOIN handles h ON h.log = m.log AND h.member = m.member
             LEFT JOIN handle_fixes f ON f.log = m.log AND f.member = m.member
             LEFT JOIN member_times t ON t.log = m.log AND t.member = m.member
             WHERE m.log = ?1",
        )?;
        let rows = q.query_map(params![log], |r| {
            let id: Id32 = r.get(0)?;
            let name: Option<String> = r.get(1)?;
            let own: Option<String> = r.get(2)?;
            let own_ts: i64 = r.get(3)?;
            let fix: Option<String> = r.get(4)?;
            let fix_ts: i64 = r.get(5)?;
            let added: i64 = r.get(6)?;
            let base = own
                .filter(|h| valid_handle(h))
                .unwrap_or_else(|| handle_from_name(&name.unwrap_or_default(), &id));
            Ok(match fix.filter(|f| fix_ts > own_ts && valid_handle(f)) {
                Some(handle) => Row { id, base, handle, since: fix_ts, fixed: true },
                // Quien lo eligió va por delante de quien solo lo tiene
                // porque sale de su nombre.
                None if own_ts > 0 => Row { id, handle: base.clone(), base, since: own_ts.max(added), fixed: false },
                None => Row { id, handle: base.clone(), base, since: DERIVED_SINCE.saturating_add(added), fixed: false },
            })
        })?;
        let mut rows: Vec<Row> = rows.collect::<rusqlite::Result<_>>()?;
        rows.sort_by(|a, b| (&a.handle, a.since, &a.id).cmp(&(&b.handle, b.since, &b.id)));
        let mut out = HashMap::with_capacity(rows.len());
        let mut last: Option<String> = None;
        for row in rows {
            let clash = last.as_ref() == Some(&row.handle);
            last = Some(row.handle.clone());
            out.insert(
                row.id,
                HandleInfo {
                    base: row.base,
                    handle: row.handle,
                    clash,
                    fixed: row.fixed,
                },
            );
        }
        Ok(out)
    }

    /// Gente de mis servidores cuyo @ empieza por `name`; con `suffix`,
    /// solo aquellos cuya clave empieza así.
    pub fn find_people(&self, me: &Id32, name: &str, suffix: Option<&str>) -> Result<Vec<PersonView>> {
        let servers: Vec<(Id32, String)> = {
            let mut q = self
                .db
                .prepare("SELECT id, name FROM logs WHERE kind = 1 AND gone = 0 ORDER BY created")?;
            q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?
        };
        let mut found: Vec<(Id32, PersonView)> = Vec::new();
        for (log, server) in servers {
            for (id, info) in self.server_handles(&log)? {
                let hit = info.handle.starts_with(name) || info.base.starts_with(name);
                if &id == me || !hit || suffix.is_some_and(|s| !hex(&id).starts_with(s)) {
                    continue;
                }
                if let Some((_, person)) = found.iter_mut().find(|(i, _)| *i == id) {
                    person.servers.push(server.clone());
                    continue;
                }
                let (peer_name, avatar): (Option<String>, Option<Id32>) = self.db.query_row(
                    &format!(
                        "SELECT p.name, {avatar} FROM peers p WHERE p.id = ?1",
                        avatar = if_present("p.avatar")
                    ),
                    params![id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?;
                let is_contact: bool = self.db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM logs WHERE kind = 0 AND peer = ?1)",
                    params![id],
                    |r| r.get(0),
                )?;
                found.push((
                    id,
                    PersonView {
                        id: hex(&id),
                        name: peer_name.unwrap_or_else(|| fallback_name(&id)),
                        avatar: avatar.as_ref().map(|h| hex(h)),
                        exact: info.handle == name || info.base == name,
                        handle: info.shown(&id),
                        servers: vec![server.clone()],
                        is_contact,
                    },
                ));
            }
        }
        let mut out: Vec<PersonView> = found.into_iter().map(|(_, p)| p).collect();
        out.sort_by(|a, b| (!a.exact, a.name.to_lowercase(), &a.id).cmp(&(!b.exact, b.name.to_lowercase(), &b.id)));
        out.truncate(20);
        Ok(out)
    }

    /// Si comparto algún servidor con `peer`.
    /// Lo que sé de alguien para enseñarlo fuera de un chat: nombre, foto,
    /// mi conversación directa con él y los servidores que compartimos.
    #[allow(clippy::type_complexity)]
    pub fn person(&self, peer: &Id32) -> Result<(String, Option<Id32>, Option<Id32>, Vec<String>)> {
        let found: Option<(Option<String>, Option<Id32>)> = self
            .db
            .query_row(
                &format!(
                    "SELECT p.name, {avatar} FROM peers p WHERE p.id = ?1",
                    avatar = if_present("p.avatar")
                ),
                params![peer],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let (name, avatar) = found.unwrap_or((None, None));
        let chat: Option<Id32> = self
            .db
            .query_row(
                "SELECT id FROM logs WHERE kind = 0 AND peer = ?1",
                params![peer],
                |r| r.get(0),
            )
            .optional()?;
        let mut q = self.db.prepare(
            "SELECT l.name FROM members m JOIN logs l ON l.id = m.log
             WHERE m.member = ?1 AND l.kind = 1 AND l.gone = 0 ORDER BY l.created",
        )?;
        let servers = q
            .query_map(params![peer], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok((name.unwrap_or_else(|| fallback_name(peer)), avatar, chat, servers))
    }

    pub fn shares_server(&self, peer: &Id32) -> Result<bool> {
        Ok(self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM members m JOIN logs l ON l.id = m.log
                           WHERE m.member = ?1 AND l.kind = 1 AND l.gone = 0)",
            params![peer],
            |r| r.get(0),
        )?)
    }

    /// Canal de un mensaje.
    pub fn message_channel(&self, log: &Id32, id: &Id32) -> Result<Option<ChannelId>> {
        Ok(self
            .db
            .query_row(
                "SELECT channel FROM messages WHERE log = ?1 AND id = ?2",
                params![log, id],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Da por leído todo lo que ha llegado hasta ahora a un chat o canal.
    pub fn mark_read(&self, log: &Id32, channel: &ChannelId) -> Result<()> {
        self.db.execute(
            "INSERT INTO reads(log, channel, n)
             VALUES(?1, ?2, (SELECT COALESCE(MAX(n), 0) FROM events))
             ON CONFLICT(log, channel) DO UPDATE SET n = excluded.n",
            params![log, channel],
        )?;
        // Quien me escribió por primera vez deja de ser una novedad.
        self.db.execute(
            "DELETE FROM meta WHERE key = 'new:' || hex(?1)",
            params![log],
        )?;
        Ok(())
    }

    /// Lo último de cada conversación directa y de cada canal con mensajes
    /// por leer, con cuántos son.
    pub fn inbox(&self, me: &Id32) -> Result<Vec<InboxView>> {
        let mut out: Vec<(Id32, ChannelId, bool, u32, u32)> = Vec::new();
        {
            // Lo de un servidor anterior a mi entrada no cuenta: es historial.
            let mut q = self.db.prepare(
                "SELECT m.log, m.channel, l.kind, COUNT(*),
                        COALESCE(SUM(EXISTS(SELECT 1 FROM mentions x WHERE x.message = m.id
                                            AND (x.who = ?1 OR x.who = X''))), 0)
                 FROM messages m
                 JOIN events e ON e.id = m.id
                 JOIN logs l ON l.id = m.log
                 LEFT JOIN reads r ON r.log = m.log AND r.channel = m.channel
                 WHERE m.author != ?1 AND e.n > COALESCE(r.n, 0) AND l.gone = 0
                   AND NOT EXISTS(SELECT 1 FROM meta WHERE key = 'hidden:' || hex(l.id))
                   AND (m.thread IS NULL
                        OR EXISTS(SELECT 1 FROM messages t WHERE t.author = ?1
                                  AND (t.id = m.thread OR t.thread = m.thread))
                        OR EXISTS(SELECT 1 FROM tasks k WHERE k.id = m.thread
                                  AND (k.author = ?1 OR k.assignee = ?1))
                        OR EXISTS(SELECT 1 FROM wiki w WHERE w.id = m.thread AND w.author = ?1)
                        OR EXISTS(SELECT 1 FROM mentions x WHERE x.message = m.id
                                  AND (x.who = ?1 OR x.who = X'')))
                   AND (l.kind = ?2 OR (m.ts > l.created AND EXISTS(
                        SELECT 1 FROM channels c
                        WHERE c.log = m.log AND c.id = m.channel AND c.deleted = 0)))
                 GROUP BY m.log, m.channel",
            )?;
            let mut rows = q.query(params![me, KIND_DM])?;
            while let Some(r) = rows.next()? {
                let dm = r.get::<_, i64>(2)? == KIND_DM;
                out.push((r.get(0)?, r.get(1)?, dm, r.get(3)?, r.get(4)?));
            }
        }
        {
            // Las conversaciones directas van todas, tengan o no algo nuevo.
            let mut q = self.db.prepare("SELECT id FROM logs WHERE kind = ?1")?;
            let mut rows = q.query(params![KIND_DM])?;
            while let Some(r) = rows.next()? {
                let log: Id32 = r.get(0)?;
                if !out.iter().any(|(l, _, dm, _, _)| *dm && *l == log) {
                    out.push((log, DM_CHANNEL, true, 0, 0));
                }
            }
        }
        let mut last = self.db.prepare(
            "SELECT m.author, p.name, m.ts, m.text, m.file_kind, m.gif, m.poll IS NOT NULL
             FROM messages m LEFT JOIN peers p ON p.id = m.author
             WHERE m.log = ?1 AND m.channel = ?2 AND m.thread IS NULL
             ORDER BY m.ts DESC, m.id DESC LIMIT 1",
        )?;
        let mut name = self
            .db
            .prepare("SELECT name FROM channels WHERE log = ?1 AND id = ?2")?;
        let mut views = Vec::with_capacity(out.len());
        for (log, channel, dm, unread, mentions) in out {
            let channel_name: Option<String> = if dm {
                None
            } else {
                name.query_row(params![log, channel], |r| r.get(0)).optional()?
            };
            let preview = last
                .query_row(params![log, channel], |r| {
                    let author: Id32 = r.get(0)?;
                    let name: Option<String> = r.get(1)?;
                    let gif = r.get::<_, Option<i64>>(5)? == Some(1);
                    let attachment = match r.get::<_, Option<i64>>(4)? {
                        Some(FILE_STICKER) => Some("sticker"),
                        Some(FILE_IMAGE) if gif => Some("gif"),
                        Some(FILE_IMAGE) => Some("image"),
                        Some(FILE_VIDEO) => Some("video"),
                        Some(_) => Some("file"),
                        None if r.get(6)? => Some("poll"),
                        None => None,
                    };
                    Ok(PreviewView {
                        mine: &author == me,
                        author_name: name.unwrap_or_else(|| fallback_name(&author)),
                        ts: r.get::<_, i64>(2)? as u64,
                        text: r.get(3)?,
                        attachment,
                    })
                })
                .optional()?;
            views.push(InboxView {
                chat: hex(&log),
                channel: (!dm).then(|| hex(&channel)),
                channel_name,
                unread,
                mentions,
                last: preview,
            });
        }
        Ok(views)
    }

    /// Si alguien está silenciado ahora en un servidor y, si tiene fin,
    /// hasta cuándo.
    pub fn silence(&self, log: &Id32, member: &Id32, now: u64) -> Result<(bool, Option<u64>)> {
        let until = silenced_until(&self.db, log, member, now)?;
        Ok((until.is_some(), until.filter(|u| *u < i64::MAX as u64)))
    }

    /// Si a alguien se le ha vetado en un servidor.
    pub fn is_banned(&self, log: &Id32, member: &Id32) -> Result<bool> {
        Ok(self
            .db
            .query_row(
                "SELECT ban > 0 AND ban >= unban FROM member_times WHERE log = ?1 AND member = ?2",
                params![log, member],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(false))
    }

    /// Los vetados de un servidor, por nombre.
    pub fn bans(&self, log: &Id32) -> Result<Vec<BanView>> {
        let mut q = self.db.prepare(&format!(
            "SELECT t.member, p.name, {avatar} FROM member_times t
             LEFT JOIN peers p ON p.id = t.member
             WHERE t.log = ?1 AND t.ban > 0 AND t.ban >= t.unban",
            avatar = if_present("p.avatar")
        ))?;
        let rows = q.query_map(params![log], |r| {
            let id: Id32 = r.get(0)?;
            let name: Option<String> = r.get(1)?;
            let avatar: Option<Id32> = r.get(2)?;
            Ok(BanView {
                name: name.unwrap_or_else(|| fallback_name(&id)),
                avatar: avatar.as_ref().map(|h| hex(h)),
                id: hex(&id),
            })
        })?;
        let mut out: Vec<BanView> = rows.collect::<rusqlite::Result<_>>()?;
        out.sort_by_key(|b| b.name.to_lowercase());
        Ok(out)
    }

    /// Si el dueño eliminó ese servidor.
    pub fn server_deleted(&self, log: &Id32) -> Result<bool> {
        Ok(self
            .db
            .query_row("SELECT deleted FROM logs WHERE id = ?1", params![log], |r| {
                r.get::<_, i64>(0)
            })
            .optional()?
            .is_some_and(|d| d != 0))
    }

    pub fn servers(&self, me: &Id32, now: u64) -> Result<Vec<ServerView>> {
        let mut q = self.db.prepare(&format!(
            "SELECT id, name, owner, {icon}, description,
                    EXISTS(SELECT 1 FROM meta WHERE key = 'muted:' || hex(logs.id)),
                    invites_closed,
                    EXISTS(SELECT 1 FROM meta WHERE key = 'notify_all:' || hex(logs.id)),
                    host, (SELECT name FROM peers WHERE id = logs.host)
             FROM logs WHERE kind = 1 AND gone = 0
                 AND NOT EXISTS(SELECT 1 FROM meta WHERE key = 'hidden:' || hex(logs.id))
             ORDER BY created",
            icon = if_present("logs.icon")
        ))?;
        let rows = q.query_map([], |r| {
            let id: Id32 = r.get(0)?;
            let owner: Id32 = r.get(2)?;
            let icon: Option<Id32> = r.get(3)?;
            let is_owner = &owner == me;
            let is_admin = !is_owner && is_admin(&self.db, &id, me).unwrap_or(false);
            let invites_open = r.get::<_, i64>(6)? == 0;
            let host: Option<Id32> = r.get(8)?;
            let host_name: Option<String> = r.get(9)?;
            Ok(ServerView {
                id: hex(&id),
                name: r.get(1)?,
                is_owner,
                is_admin,
                owner: hex(&owner),
                icon: icon.as_ref().map(|h| hex(h)),
                description: r.get(4)?,
                muted: r.get(5)?,
                notify_all: r.get(7)?,
                invites_open,
                can_invite: invites_open || is_owner || is_admin,
                silenced: false,
                silenced_until: None,
                handle: String::new(),
                handle_clash: false,
                file_limit: DEFAULT_FILE_LIMIT,
                files_open: true,
                can_send_files: true,
                host: host.map(|host| HostView {
                    id: hex(&host),
                    name: host_name.unwrap_or_default(),
                    mine: &host == me,
                    online: false,
                    raw: host,
                }),
                raw: id,
            })
        })?;
        let mut out: Vec<ServerView> = rows.collect::<rusqlite::Result<_>>()?;
        for server in &mut out {
            (server.silenced, server.silenced_until) = self.silence(&server.raw, me, now)?;
            server.file_limit = file_limit_at(&self.db, &server.raw, true, now)?;
            server.files_open = files_open_at(&self.db, &server.raw, now)?;
            server.can_send_files = server.files_open || server.is_owner || server.is_admin;
            if let Some(info) = self.server_handles(&server.raw)?.get(me) {
                server.handle = info.shown(me);
                server.handle_clash = info.clash;
            }
        }
        Ok(out)
    }

    /// No avisar de lo nuevo de un servidor: un ajuste solo mío.
    pub fn set_server_muted(&self, log: &Id32, on: bool) -> Result<()> {
        let key = format!("muted:{}", hex(log).to_uppercase());
        self.set_setting(&key, on.then_some("1"))
    }

    /// Quitar un servidor de mi lista, o devolverlo: un ajuste solo mío. Al
    /// quitarlo se va también lo que tuviera a medio escribir en él.
    pub fn set_server_hidden(&self, log: &Id32, on: bool) -> Result<()> {
        let key = format!("hidden:{}", hex(log).to_uppercase());
        let tx = self.db.unchecked_transaction()?;
        self.set_setting(&key, on.then_some("1"))?;
        if on {
            drop_drafts(&tx, log)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Servidores que he quitado de mi lista y en los que sigo.
    pub fn hidden_servers(&self, me: &Id32) -> Result<Vec<crate::views::HiddenServerView>> {
        let mut q = self.db.prepare(&format!(
            "SELECT id, name, owner, {icon}, host FROM logs
             WHERE kind = 1 AND gone = 0
                 AND EXISTS(SELECT 1 FROM meta WHERE key = 'hidden:' || hex(logs.id))
             ORDER BY created",
            icon = if_present("logs.icon")
        ))?;
        let rows = q.query_map([], |r| {
            Ok(crate::views::HiddenServerView {
                id: hex(&r.get::<_, Id32>(0)?),
                name: r.get(1)?,
                is_owner: &r.get::<_, Id32>(2)? == me,
                icon: r.get::<_, Option<Id32>>(3)?.map(|h| hex(&h)),
                hosted_here: r.get::<_, Option<Id32>>(4)?.as_ref() == Some(me),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Todos los marcados, también aquellos de los que ya salí.
    pub fn hidden_marks(&self) -> Result<HashSet<String>> {
        let mut q = self
            .db
            .prepare("SELECT lower(substr(key, 8)) FROM meta WHERE key LIKE 'hidden:%'")?;
        let rows = q.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Avisar de cada mensaje de un servidor, no solo de las menciones.
    pub fn set_server_notify_all(&self, log: &Id32, on: bool) -> Result<()> {
        let key = format!("notify_all:{}", hex(log).to_uppercase());
        self.set_setting(&key, on.then_some("1"))
    }

    /// Nombre de un servidor, también si ya no se enseña.
    pub fn server_name(&self, log: &Id32) -> Result<Option<String>> {
        Ok(self
            .db
            .query_row(
                "SELECT name FROM logs WHERE id = ?1 AND kind = 1",
                params![log],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Si salí de ese servidor (y sigue guardado).
    pub fn left_server(&self, log: &Id32) -> Result<bool> {
        let gone: Option<i64> = self
            .db
            .query_row("SELECT gone FROM logs WHERE id = ?1", params![log], |r| {
                r.get(0)
            })
            .optional()?;
        Ok(gone.is_some_and(|g| g != 0))
    }

    /// Cuántos canales de texto tiene un servidor.
    pub fn text_channels(&self, log: &Id32) -> Result<usize> {
        Ok(self.db.query_row(
            "SELECT COUNT(*) FROM channels WHERE log = ?1 AND kind = ?2 AND deleted = 0",
            params![log, CHANNEL_TEXT],
            |r| r.get::<_, i64>(0),
        )? as usize)
    }

    pub fn channel_deleted(&self, log: &Id32, channel: &ChannelId) -> Result<bool> {
        Ok(self
            .db
            .query_row(
                "SELECT 1 FROM channels WHERE log = ?1 AND id = ?2 AND deleted = 1",
                params![log, channel],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    pub fn has_channel(&self, log: &Id32, channel: &ChannelId) -> Result<bool> {
        Ok(self
            .db
            .query_row(
                "SELECT 1 FROM channels WHERE log = ?1 AND id = ?2 AND deleted = 0",
                params![log, channel],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    /// Huella de mi foto, si la tengo guardada.
    pub fn own_avatar_view(&self, me: &Id32) -> Result<Option<String>> {
        let avatar: Option<Option<Id32>> = self
            .db
            .query_row(
                &format!(
                    "SELECT {} FROM peers WHERE id = ?1",
                    if_present("peers.avatar")
                ),
                params![me],
                |r| r.get(0),
            )
            .optional()?;
        Ok(avatar.flatten().as_ref().map(|h| hex(h)))
    }

    pub fn channels(&self, log: &Id32) -> Result<Vec<ChannelView>> {
        let mut q = self
            .db
            .prepare(
                "SELECT id, name, kind, video FROM channels WHERE log = ?1 AND deleted = 0
                 ORDER BY pos IS NULL, pos, created, id",
            )?;
        let rows = q.query_map(params![log], |r| {
            let id: ChannelId = r.get(0)?;
            Ok(ChannelView {
                id: hex(&id),
                name: r.get(1)?,
                kind: match (r.get::<_, i64>(2)?, r.get::<_, bool>(3)?) {
                    (CHANNEL_VOICE, true) => "video",
                    (CHANNEL_VOICE, false) => "voice",
                    _ => "text",
                },
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Si es un canal de llamada: de voz o de vídeo.
    pub fn is_voice_channel(&self, log: &Id32, channel: &ChannelId) -> Result<bool> {
        Ok(self
            .db
            .query_row(
                "SELECT 1 FROM channels WHERE log = ?1 AND id = ?2 AND kind = ?3 AND deleted = 0",
                params![log, channel, CHANNEL_VOICE],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    /// Un ajuste de texto guardado, como el micrófono elegido.
    pub fn setting(&self, key: &str) -> Result<Option<String>> {
        let value: Option<Vec<u8>> = self
            .db
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
            .optional()?;
        Ok(value.and_then(|v| String::from_utf8(v).ok()))
    }

    pub fn set_setting(&self, key: &str, value: Option<&str>) -> Result<()> {
        match value {
            Some(value) => self.db.execute(
                "INSERT INTO meta(key, value) VALUES(?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![key, value.as_bytes()],
            )?,
            None => self.db.execute("DELETE FROM meta WHERE key = ?1", [key])?,
        };
        Ok(())
    }

    pub fn members(
        &self,
        log: &Id32,
        me: &Id32,
        now: u64,
        online: impl Fn(&Id32) -> bool,
    ) -> Result<Vec<MemberView>> {
        let owner = self.log_info(log)?.and_then(|i| i.owner);
        let mut q = self.db.prepare(&format!(
            "SELECT m.member, p.name, {avatar},
                        COALESCE(p.status, 0), COALESCE(p.status_text, '')
                 FROM members m LEFT JOIN peers p ON p.id = m.member
                 WHERE m.log = ?1",
            avatar = if_present("p.avatar")
        ))?;
        let rows = q.query_map(params![log], |r| {
            let id: Id32 = r.get(0)?;
            let name: Option<String> = r.get(1)?;
            let avatar: Option<Id32> = r.get(2)?;
            let (status, text): (u8, String) = (r.get(3)?, r.get(4)?);
            // Mi propio estado lo veo tal cual, también si soy invisible.
            let (online, status, status_text) = if &id == me {
                (true, status_name(status), text)
            } else {
                presence(online(&id), status, text)
            };
            Ok(MemberView {
                avatar: avatar.as_ref().map(|h| hex(h)),
                name: name.unwrap_or_else(|| fallback_name(&id)),
                online,
                status,
                status_text,
                is_owner: owner.as_ref() == Some(&id),
                is_admin: owner.as_ref() != Some(&id)
                    && is_admin(&self.db, log, &id).unwrap_or(false),
                is_me: &id == me,
                silenced: false,
                silenced_until: None,
                handle: String::new(),
                handle_clash: false,
                handle_fixed: false,
                activity: None,
                id: hex(&id),
                raw: id,
            })
        })?;
        let mut out: Vec<MemberView> = rows.collect::<rusqlite::Result<_>>()?;
        let handles = self.server_handles(log)?;
        for member in &mut out {
            (member.silenced, member.silenced_until) = self.silence(log, &member.raw, now)?;
            if let Some(info) = handles.get(&member.raw) {
                member.handle = info.shown(&member.raw);
                member.handle_clash = info.clash;
                member.handle_fixed = info.fixed;
            }
        }
        out.sort_by(|a, b| {
            (b.online, a.name.to_lowercase(), &a.id).cmp(&(a.online, b.name.to_lowercase(), &b.id))
        });
        Ok(out)
    }

    /// Los `limit` mensajes más recientes anteriores a `before`, del más
    /// antiguo al más nuevo.
    /// Enlaces enviados en un chat, del más reciente al más antiguo. Con
    /// `query`, solo los que tienen todas sus palabras en la dirección, el
    /// título, la descripción, el mensaje o el nombre de quien lo envió.
    pub fn links(
        &self,
        log: &Id32,
        channel: &ChannelId,
        me: &Id32,
        query: &str,
        before: Option<u64>,
        limit: u32,
    ) -> Result<Vec<LinkItem>> {
        let query = fold(query);
        let words: Vec<&str> = query.split_whitespace().collect();
        let mut out: Vec<LinkItem> = Vec::new();
        if limit == 0 {
            return Ok(out);
        }
        let mut q = self.db.prepare(
            "SELECT l.message, l.ts, l.url, l.title, l.description, l.site, l.image,
                    m.author, p.name, m.text
             FROM links l JOIN messages m ON m.id = l.message
             LEFT JOIN peers p ON p.id = m.author
             WHERE l.log = ?1 AND l.channel = ?2 AND l.ts < ?3
             ORDER BY l.ts DESC, l.message DESC, l.n",
        )?;
        let before = before.map(|b| b as i64).unwrap_or(i64::MAX);
        let mut rows = q.query(params![log, channel, before])?;
        while let Some(r) = rows.next()? {
            let ts = r.get::<_, i64>(1)? as u64;
            // La página no parte un instante: la siguiente pide «antes de».
            if out.len() >= limit as usize && out.last().is_some_and(|last| last.ts != ts) {
                break;
            }
            let (message, author): (Id32, Id32) = (r.get(0)?, r.get(7)?);
            let author_name = r
                .get::<_, Option<String>>(8)?
                .unwrap_or_else(|| fallback_name(&author));
            let text: String = r.get(9)?;
            let link = link_view(r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?);
            if !words.is_empty() {
                let all = fold(&format!(
                    "{}\n{}\n{}\n{}\n{text}\n{author_name}",
                    link.url, link.title, link.description, link.site
                ));
                if !words.iter().all(|w| all.contains(w)) {
                    continue;
                }
            }
            out.push(LinkItem {
                message: hex(&message),
                mine: &author == me,
                author: hex(&author),
                author_name,
                ts,
                text,
                link,
            });
        }
        Ok(out)
    }

    /// Las vistas previas que acompañan a un mensaje.
    fn previews(&self, message: &Id32) -> Result<Vec<LinkView>> {
        let mut q = self.db.prepare_cached(
            "SELECT url, title, description, site, image FROM links
             WHERE message = ?1 AND (title != '' OR image IS NOT NULL) ORDER BY n",
        )?;
        let rows = q.query_map(params![message], |r| {
            Ok(link_view(
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
            ))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn messages(
        &self,
        log: &Id32,
        channel: &ChannelId,
        me: &Id32,
        before: Option<u64>,
        limit: u32,
    ) -> Result<Vec<MessageView>> {
        let mut q = self.db.prepare(&format!(
            "{MESSAGE_SELECT} WHERE m.log = ?1 AND m.channel = ?2 AND m.ts < ?3
             AND m.thread IS NULL ORDER BY m.ts DESC, m.id DESC LIMIT ?4"
        ))?;
        let before = before.map(|b| b as i64).unwrap_or(i64::MAX);
        let rows = q.query_map(params![log, channel, before, limit], message_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(self.finish_view(row?, me)?);
        }
        out.reverse();
        Ok(out)
    }

    /// Mensajes del chat que contienen todas las palabras de `query`, en el
    /// texto o en el nombre del archivo adjunto, del más reciente al más
    /// antiguo. No distingue mayúsculas ni acentos.
    pub fn search(
        &self,
        log: &Id32,
        channel: &ChannelId,
        me: &Id32,
        query: &str,
        before: Option<u64>,
        limit: u32,
    ) -> Result<Vec<MessageView>> {
        let query = fold(query);
        let words: Vec<&str> = query.split_whitespace().collect();
        let mut out = Vec::new();
        if words.is_empty() || limit == 0 {
            return Ok(out);
        }
        let mut q = self.db.prepare(&format!(
            "{MESSAGE_SELECT} WHERE m.log = ?1 AND m.channel = ?2 AND m.ts < ?3
             ORDER BY m.ts DESC, m.id DESC"
        ))?;
        let before = before.map(|b| b as i64).unwrap_or(i64::MAX);
        let mut rows = q.query(params![log, channel, before])?;
        while let Some(r) = rows.next()? {
            let row = message_row(r)?;
            let mut text = fold(&row.text);
            if let Some(file) = row
                .file
                .as_deref()
                .and_then(|raw| postcard::from_bytes::<FileRef>(raw).ok())
            {
                text.push('\n');
                text.push_str(&fold(&file.name));
            }
            if words.iter().all(|w| text.contains(w)) {
                out.push(self.finish_view(row, me)?);
                if out.len() >= limit as usize {
                    break;
                }
            }
        }
        Ok(out)
    }

    /// Mensajes del chat con un adjunto de tipo `kind` (`image`, `video` o
    /// `file`), del más reciente al más antiguo. Con `query`, solo los que
    /// tienen todas sus palabras en el nombre del archivo, el texto que lo
    /// acompaña o el nombre de quien lo envió.
    pub fn media(
        &self,
        log: &Id32,
        channel: &ChannelId,
        me: &Id32,
        kind: &str,
        query: &str,
        before: Option<u64>,
        limit: u32,
    ) -> Result<Vec<MessageView>> {
        let query = fold(query);
        let words: Vec<&str> = query.split_whitespace().collect();
        let mut out = Vec::new();
        if limit == 0 {
            return Ok(out);
        }
        let code = match kind {
            "image" => FILE_IMAGE,
            "video" => FILE_VIDEO,
            _ => FILE_OTHER,
        };
        let mut q = self.db.prepare(&format!(
            "{MESSAGE_SELECT} WHERE m.log = ?1 AND m.channel = ?2 AND m.file_kind = ?4
             AND m.ts < ?3 ORDER BY m.ts DESC, m.id DESC"
        ))?;
        let before = before.map(|b| b as i64).unwrap_or(i64::MAX);
        let mut rows = q.query(params![log, channel, before, code])?;
        while let Some(r) = rows.next()? {
            let row = message_row(r)?;
            let Some(file) = row
                .file
                .as_deref()
                .and_then(|raw| postcard::from_bytes::<FileRef>(raw).ok())
            else {
                continue;
            };
            if !words.is_empty() {
                let author = row
                    .name
                    .clone()
                    .unwrap_or_else(|| fallback_name(&row.author));
                let text = fold(&format!("{}\n{}\n{author}", file.name, row.text));
                if !words.iter().all(|w| text.contains(w)) {
                    continue;
                }
            }
            out.push(self.finish_view(row, me)?);
            if out.len() >= limit as usize {
                break;
            }
        }
        Ok(out)
    }

    /// Cuántos adjuntos de cada tipo hay en un chat.
    pub fn media_counts(&self, log: &Id32, channel: &ChannelId) -> Result<MediaCounts> {
        let mut q = self.db.prepare(
            "SELECT file_kind, COUNT(*) FROM messages
             WHERE log = ?1 AND channel = ?2 AND file_kind IS NOT NULL GROUP BY file_kind",
        )?;
        let mut rows = q.query(params![log, channel])?;
        let mut counts = MediaCounts::default();
        while let Some(r) = rows.next()? {
            let n = r.get::<_, i64>(1)? as u32;
            match r.get::<_, i64>(0)? {
                FILE_IMAGE => counts.images = n,
                FILE_VIDEO => counts.videos = n,
                FILE_STICKER => {}
                _ => counts.files += n,
            }
        }
        counts.links = self.db.query_row(
            "SELECT COUNT(*) FROM links WHERE log = ?1 AND channel = ?2",
            params![log, channel],
            |r| r.get::<_, i64>(0),
        )? as u32;
        Ok(counts)
    }

    /// El mensaje `id`, los `context` anteriores y todos los posteriores, del
    /// más antiguo al más nuevo: lo que hace falta para saltar a él.
    pub fn messages_from(
        &self,
        log: &Id32,
        channel: &ChannelId,
        me: &Id32,
        id: &Id32,
        context: u32,
    ) -> Result<Vec<MessageView>> {
        // De un mensaje de dentro de una conversación se va al que la abre.
        let ts: i64 = self
            .db
            .query_row(
                "SELECT ts FROM messages WHERE log = ?1 AND channel = ?2
                 AND id = COALESCE((SELECT thread FROM messages WHERE id = ?3), ?3)",
                params![log, channel, id],
                |r| r.get(0),
            )
            .optional()?
            .ok_or(Error::NotFound)?;
        let mut out = self.messages(log, channel, me, Some(ts as u64), context)?;
        let mut q = self.db.prepare(&format!(
            "{MESSAGE_SELECT} WHERE m.log = ?1 AND m.channel = ?2 AND m.ts >= ?3
             AND m.thread IS NULL ORDER BY m.ts, m.id"
        ))?;
        let rows = q.query_map(params![log, channel, ts], message_row)?;
        for row in rows {
            out.push(self.finish_view(row?, me)?);
        }
        Ok(out)
    }

    /// Artefactos activados en un canal.
    pub fn artifacts(&self, log: &Id32, channel: &ChannelId) -> Result<Vec<String>> {
        let mut q = self
            .db
            .prepare("SELECT kind FROM artifacts WHERE log = ?1 AND channel = ?2 ORDER BY kind")?;
        let rows = q.query_map(params![log, channel], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    // ── Contenidos reservados ───────────────────────────────────────────

    /// Crea la clave de un contenido para `members` y la guarda.
    pub fn new_secret(&mut self, log: &Id32, members: &[Id32]) -> Result<Key> {
        let key: Key = crypto::random();
        let id = epoch_id(&key);
        let tx = self.db.transaction()?;
        tx.execute(
            "INSERT INTO secrets(log, id, key) VALUES(?1, ?2, ?3)",
            params![log, id, key],
        )?;
        for member in members {
            tx.execute(
                "INSERT OR IGNORE INTO secret_members(log, secret, member) VALUES(?1, ?2, ?3)",
                params![log, id, member],
            )?;
        }
        tx.commit()?;
        Ok(key)
    }

    pub fn private_key(&self, log: &Id32, id: &EpochId) -> Result<Option<Key>> {
        Ok(self
            .db
            .query_row(
                "SELECT key FROM secrets WHERE log = ?1 AND id = ?2",
                params![log, id],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// De las claves pedidas, las que tengo y son para `peer`.
    pub fn secrets_for(&self, log: &Id32, ids: &[EpochId], peer: &Id32) -> Result<Vec<Key>> {
        let mut out = Vec::new();
        for id in ids {
            let key: Option<Key> = self
                .db
                .query_row(
                    "SELECT s.key FROM secrets s JOIN secret_members m
                         ON m.log = s.log AND m.secret = s.id
                     WHERE s.log = ?1 AND s.id = ?2 AND m.member = ?3",
                    params![log, id, peer],
                    |r| r.get(0),
                )
                .optional()?;
            out.extend(key);
        }
        Ok(out)
    }

    /// Claves de contenidos reservados de `log` que tengo guardados sin
    /// poder leer.
    pub fn wanted_secrets(&self, log: &Id32) -> Result<Vec<EpochId>> {
        let mut q = self
            .db
            .prepare("SELECT DISTINCT secret FROM private_waiting WHERE log = ?1 LIMIT 256")?;
        let rows = q.query_map(params![log], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Guarda la clave de un contenido reservado y aplica lo que la estaba
    /// esperando. Devuelve los eventos que tuvieron efecto.
    pub fn add_secret(&mut self, log: &Id32, key: &Key, now: u64) -> Result<Vec<Id32>> {
        let secret = epoch_id(key);
        let tx = self.db.transaction()?;
        let Some(info) = log_info(&tx, log)? else {
            return Ok(Vec::new());
        };
        tx.execute(
            "INSERT OR IGNORE INTO secrets(log, id, key) VALUES(?1, ?2, ?3)",
            params![log, secret, key],
        )?;
        let waiting: Vec<Id32> = {
            let mut q =
                tx.prepare("SELECT event FROM private_waiting WHERE log = ?1 AND secret = ?2")?;
            q.query_map(params![log, secret], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?
        };
        let mut out = Vec::new();
        for event in waiting {
            let body: Option<Vec<u8>> = tx
                .query_row("SELECT body FROM events WHERE id = ?1", params![event], |r| {
                    r.get(0)
                })
                .optional()?;
            let mut keep = false;
            if let Some(b) = body.as_deref().and_then(decode_body) {
                let content = match &b.payload {
                    Payload::Sealed { epoch, data } => match epoch_key(&tx, log, epoch)? {
                        Some(k) => open_payload(&k, &b.log, &b.author, b.seq, data),
                        None => None,
                    },
                    other => Some(other.clone()),
                };
                if let Some(Payload::Private { secret: s, data }) = &content
                    && *s == secret
                {
                    let ts = b.ts.min(now);
                    match apply_private(&tx, log, &b.author, &event, s, data, info.is_server, ts)? {
                        Outcome::Applied => out.push(event),
                        // Falta el canal: sigue esperando.
                        Outcome::NotReady => keep = true,
                        _ => {}
                    }
                }
            }
            if !keep {
                tx.execute(
                    "DELETE FROM private_waiting WHERE log = ?1 AND event = ?2",
                    params![log, event],
                )?;
            }
        }
        tx.commit()?;
        Ok(out)
    }

    // ── Calendario ──────────────────────────────────────────────────────

    /// Los eventos del calendario de un canal que puedo ver, por fecha.
    pub fn calendar(&self, log: &Id32, channel: &ChannelId) -> Result<Vec<CalendarEventView>> {
        let ids: Vec<Id32> = {
            let mut q = self.db.prepare(
                "SELECT id FROM calendar WHERE log = ?1 AND channel = ?2 ORDER BY starts, id",
            )?;
            q.query_map(params![log, channel], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?
        };
        let mut out = Vec::new();
        for id in ids {
            let Some(info) = self.calendar_event(log, &id)? else {
                continue;
            };
            let mut audience = Vec::new();
            for member in info.audience.iter().filter(|m| **m != info.author) {
                audience.push(CalendarPersonView {
                    id: hex(member),
                    name: self.peer_name(member)?,
                });
            }
            out.push(CalendarEventView {
                id: hex(&info.id),
                title: info.title,
                note: info.note,
                start: info.start,
                end: info.end,
                all_day: info.all_day,
                color: info.color,
                private: info.secret.is_some(),
                audience,
            });
        }
        Ok(out)
    }

    /// Un evento del calendario, por su identificador.
    pub fn calendar_event(&self, log: &Id32, id: &Id32) -> Result<Option<CalendarInfo>> {
        self.calendar_where("id", log, id)
    }

    /// El evento del calendario que creó el evento `event` del registro.
    pub fn calendar_created_by(&self, log: &Id32, event: &Id32) -> Result<Option<CalendarInfo>> {
        self.calendar_where("first", log, event)
    }

    fn calendar_where(&self, column: &str, log: &Id32, value: &Id32) -> Result<Option<CalendarInfo>> {
        let info = self
            .db
            .query_row(
                &format!(
                    "SELECT id, channel, author, title, note, starts, ends, all_day, color, secret
                     FROM calendar WHERE log = ?1 AND {column} = ?2"
                ),
                params![log, value],
                |r| {
                    Ok(CalendarInfo {
                        id: r.get(0)?,
                        channel: r.get(1)?,
                        author: r.get(2)?,
                        title: r.get(3)?,
                        note: r.get(4)?,
                        start: r.get::<_, i64>(5)? as u64,
                        end: r.get::<_, i64>(6)? as u64,
                        all_day: r.get(7)?,
                        color: r.get(8)?,
                        secret: r.get(9)?,
                        audience: Vec::new(),
                    })
                },
            )
            .optional()?;
        let Some(mut info) = info else {
            return Ok(None);
        };
        if let Some(secret) = &info.secret {
            let mut q = self.db.prepare(
                "SELECT member FROM secret_members WHERE log = ?1 AND secret = ?2 ORDER BY member",
            )?;
            info.audience = q
                .query_map(params![log, secret], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
        }
        Ok(Some(info))
    }

    /// Los artículos de la wiki de un canal, por título. Con `query`, solo
    /// los que contienen todas sus palabras, primero los que las llevan en
    /// el título. Sin el texto entero: cada uno trae un extracto.
    pub fn wiki(
        &self,
        log: &Id32,
        channel: &ChannelId,
        me: &Id32,
        query: &str,
    ) -> Result<Vec<WikiArticleView>> {
        let ids: Vec<Id32> = {
            let mut q = self
                .db
                .prepare("SELECT id FROM wiki WHERE log = ?1 AND channel = ?2")?;
            q.query_map(params![log, channel], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?
        };
        let terms: Vec<String> = fold(query).split_whitespace().map(String::from).collect();
        let mut found: Vec<(bool, String, WikiArticleView)> = Vec::new();
        for id in ids {
            let Some(mut view) = self.wiki_article(log, &id, me)? else {
                continue;
            };
            let (title, body) = (fold(&view.title), fold(&view.body));
            if !terms.iter().all(|t| title.contains(t) || body.contains(t)) {
                continue;
            }
            let in_title = !terms.is_empty() && terms.iter().all(|t| title.contains(t));
            view.excerpt = wiki_excerpt(&view.body, terms.first().map(String::as_str));
            view.body = String::new();
            found.push((!in_title, title, view));
        }
        found.sort_by(|a, b| (a.0, &a.1, &a.2.id).cmp(&(b.0, &b.1, &b.2.id)));
        Ok(found.into_iter().map(|(_, _, view)| view).collect())
    }

    /// Un artículo de la wiki con su texto entero y cómo va su validación.
    pub fn wiki_article(&self, log: &Id32, id: &Id32, me: &Id32) -> Result<Option<WikiArticleView>> {
        let Some(info) = self.wiki_info(log, id)? else {
            return Ok(None);
        };
        let created: i64 =
            self.db
                .query_row("SELECT ts FROM wiki WHERE id = ?1", params![id], |r| r.get(0))?;
        // Cuentan los votos de quienes siguen en el servidor, dados a esta
        // redacción; el de quien lo escribió, no.
        let (up, down, my_vote): (u32, u32, i8) = self.db.query_row(
            "SELECT COALESCE(SUM(v.vote = 1), 0), COALESCE(SUM(v.vote = -1), 0),
                    COALESCE(SUM(CASE WHEN v.author = ?5 THEN v.vote ELSE 0 END), 0)
             FROM wiki_votes v
             WHERE v.article = ?1 AND v.log = ?2 AND v.rev = ?3 AND v.author != ?4
               AND EXISTS(SELECT 1 FROM members m WHERE m.log = v.log AND m.member = v.author)",
            params![id, log, info.edited as i64, info.author, me],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let members: u32 = self.db.query_row(
            "SELECT COUNT(*) FROM members WHERE log = ?1",
            params![log],
            |r| r.get(0),
        )?;
        let need = wiki_votes_needed(members);
        let status = if up >= down + need {
            "validated"
        } else if down >= up + need {
            "false"
        } else {
            "unverified"
        };
        let owner = self.log_info(log)?.and_then(|i| i.owner);
        Ok(Some(WikiArticleView {
            thread: self.thread_view(log, &info.channel, id, me)?,
            id: hex(id),
            kind: if info.skill { "skill" } else { "article" },
            excerpt: String::new(),
            author_name: self.peer_name(&info.author)?,
            mine: &info.author == me,
            can_delete: &info.author == me || owner.as_ref() == Some(me) || self.is_admin(log, me)?,
            author: hex(&info.author),
            title: info.title,
            body: info.body,
            created: created as u64,
            edited: info.edited,
            status: status.to_string(),
            up,
            down,
            need,
            my_vote,
        }))
    }

    /// Lo que hace falta saber de un artículo para actuar sobre él.
    pub fn wiki_info(&self, log: &Id32, id: &Id32) -> Result<Option<WikiInfo>> {
        Ok(self
            .db
            .query_row(
                "SELECT channel, author, title, lead || body || trail, edited, skill
                 FROM wiki WHERE log = ?1 AND id = ?2",
                params![log, id],
                |r| {
                    Ok(WikiInfo {
                        channel: r.get(0)?,
                        author: r.get(1)?,
                        title: r.get(2)?,
                        body: r.get(3)?,
                        edited: r.get::<_, i64>(4)? as u64,
                        skill: r.get(5)?,
                    })
                },
            )
            .optional()?)
    }

    /// Las tareas de la lista de un canal, por orden de creación.
    pub fn tasks(&self, log: &Id32, channel: &ChannelId, me: &Id32) -> Result<Vec<TaskView>> {
        let rows: Vec<(Id32, String, String, Id32, Id32, Option<String>, i64)> = {
            let mut q = self.db.prepare(
                "SELECT k.id, k.title, k.note, k.author, k.assignee,
                        (SELECT name FROM peers WHERE id = k.assignee), k.ts
                 FROM tasks k WHERE k.log = ?1 AND k.channel = ?2 ORDER BY k.ts, k.id",
            )?;
            q.query_map(params![log, channel], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                ))
            })?
            .collect::<rusqlite::Result<_>>()?
        };
        let mut out = Vec::new();
        for (id, title, note, author, assignee, name, ts) in rows {
            let mark = self.task_mark(&id, &author, &assignee)?;
            out.push(TaskView {
                thread: self.thread_view(log, channel, &id, me)?,
                id: hex(&id),
                title,
                note,
                assignee_name: name.unwrap_or_else(|| fallback_name(&assignee)),
                mine: &assignee == me,
                assignee: hex(&assignee),
                done: mark.is_some_and(|(_, done, _)| done),
                done_at: mark.filter(|(_, done, _)| *done).map(|(_, _, at)| at),
                created: ts as u64,
            });
        }
        Ok(out)
    }

    /// Lo último que se dijo de si una tarea está hecha, entre quien la
    /// creó y quien la tiene asignada: quién, qué y cuándo.
    fn task_mark(
        &self,
        task: &Id32,
        author: &Id32,
        assignee: &Id32,
    ) -> Result<Option<(Id32, bool, u64)>> {
        Ok(self
            .db
            .query_row(
                "SELECT author, done, ts FROM task_marks
                 WHERE task = ?1 AND author IN (?2, ?3) ORDER BY ts DESC, author DESC LIMIT 1",
                params![task, author, assignee],
                |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? as u64)),
            )
            .optional()?)
    }

    /// Lo que hace falta saber de una tarea para actuar sobre ella.
    pub fn task_info(&self, log: &Id32, id: &Id32) -> Result<Option<TaskInfo>> {
        let found = self
            .db
            .query_row(
                "SELECT channel, author, assignee, title, note FROM tasks
                 WHERE log = ?1 AND id = ?2",
                params![log, id],
                |r| {
                    Ok((
                        r.get::<_, ChannelId>(0)?,
                        r.get::<_, Id32>(1)?,
                        r.get::<_, Id32>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                    ))
                },
            )
            .optional()?;
        let Some((channel, author, assignee, title, note)) = found else {
            return Ok(None);
        };
        let mark = self.task_mark(id, &author, &assignee)?;
        Ok(Some(TaskInfo {
            channel,
            author,
            assignee,
            title,
            note,
            done: mark.is_some_and(|(_, done, _)| done),
            marked_by: mark.map(|(who, _, _)| who),
        }))
    }

    /// Cómo se llama alguien aquí.
    pub fn peer_name(&self, id: &Id32) -> Result<String> {
        let name: Option<String> = self
            .db
            .query_row("SELECT name FROM peers WHERE id = ?1", params![id], |r| {
                r.get(0)
            })
            .optional()?
            .flatten();
        Ok(name.unwrap_or_else(|| fallback_name(id)))
    }

    /// Elementos del tablero de un canal. Con `only`, esos en concreto,
    /// incluidos los eliminados; sin él, todos los que siguen puestos.
    pub fn board(
        &self,
        log: &Id32,
        channel: &ChannelId,
        only: Option<&[BoardItemId]>,
    ) -> Result<Vec<BoardItemView>> {
        let view = |r: &rusqlite::Row| {
            Ok(BoardItemView {
                id: hex(&r.get::<_, BoardItemId>(0)?),
                data: r.get(1)?,
                deleted: r.get::<_, i64>(2)? != 0,
            })
        };
        let mut out = Vec::new();
        match only {
            None => {
                let mut q = self.db.prepare(
                    "SELECT id, data, deleted FROM board
                     WHERE log = ?1 AND channel = ?2 AND deleted = 0 ORDER BY ts, id",
                )?;
                for row in q.query_map(params![log, channel], view)? {
                    out.push(row?);
                }
            }
            Some(ids) => {
                let mut q = self.db.prepare(
                    "SELECT id, data, deleted FROM board
                     WHERE log = ?1 AND channel = ?2 AND id = ?3",
                )?;
                for id in ids {
                    if let Some(item) = q.query_row(params![log, channel, id], view).optional()? {
                        out.push(item);
                    }
                }
            }
        }
        Ok(out)
    }

    /// Resumen de la conversación que cuelga de `root`, si tiene mensajes.
    fn thread_view(
        &self,
        log: &Id32,
        channel: &ChannelId,
        root: &Id32,
        me: &Id32,
    ) -> Result<Option<ThreadView>> {
        let mut q = self.db.prepare_cached(
            "SELECT COUNT(*), COALESCE(MAX(m.ts), 0),
                    COALESCE(SUM(m.author != ?4 AND e.n > COALESCE(
                        (SELECT n FROM thread_reads r WHERE r.log = ?1 AND r.root = ?3), 0)), 0),
                    COALESCE(SUM(m.author = ?4), 0)
                        + EXISTS(SELECT 1 FROM messages o WHERE o.id = ?3 AND o.author = ?4)
                        + EXISTS(SELECT 1 FROM tasks k WHERE k.id = ?3
                                 AND (k.author = ?4 OR k.assignee = ?4))
                        + EXISTS(SELECT 1 FROM wiki w WHERE w.id = ?3 AND w.author = ?4)
             FROM messages m JOIN events e ON e.id = m.id
             WHERE m.thread = ?3 AND m.log = ?1 AND m.channel = ?2",
        )?;
        let view = q.query_row(params![log, channel, root, me], |r| {
            Ok(ThreadView {
                count: r.get(0)?,
                last: r.get::<_, i64>(1)? as u64,
                unread: r.get(2)?,
                involved: r.get::<_, i64>(3)? > 0,
            })
        })?;
        Ok((view.count > 0).then_some(view))
    }

    /// Los mensajes de la conversación que cuelga de `root`, por orden.
    pub fn thread_messages(&self, log: &Id32, root: &Id32, me: &Id32) -> Result<Vec<MessageView>> {
        let mut q = self.db.prepare(&format!(
            "{MESSAGE_SELECT} WHERE m.log = ?1 AND m.thread = ?2
             AND m.channel = COALESCE(
                 (SELECT channel FROM messages WHERE id = ?2 AND thread IS NULL),
                 (SELECT channel FROM tasks WHERE id = ?2),
                 (SELECT channel FROM wiki WHERE id = ?2))
             ORDER BY m.ts, m.id"
        ))?;
        let rows = q.query_map(params![log, root], message_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(self.finish_view(row?, me)?);
        }
        Ok(out)
    }

    /// Da por leída la conversación de un mensaje hasta ahora.
    pub fn mark_thread_read(&self, log: &Id32, root: &Id32) -> Result<()> {
        self.db.execute(
            "INSERT INTO thread_reads(log, root, n)
             VALUES(?1, ?2, (SELECT COALESCE(MAX(n), 0) FROM events))
             ON CONFLICT(log, root) DO UPDATE SET n = excluded.n",
            params![log, root],
        )?;
        Ok(())
    }

    /// De qué mensaje cuelga otro, si va dentro de una conversación.
    pub fn thread_root(&self, log: &Id32, id: &Id32) -> Result<Option<Id32>> {
        Ok(self
            .db
            .query_row(
                "SELECT thread FROM messages WHERE log = ?1 AND id = ?2",
                params![log, id],
                |r| r.get(0),
            )
            .optional()?
            .flatten())
    }

    /// Un mensaje concreto de un registro, si existe.
    pub fn message_view(&self, log: &Id32, id: &Id32, me: &Id32) -> Result<Option<MessageView>> {
        let row = self
            .db
            .query_row(
                &format!("{MESSAGE_SELECT} WHERE m.log = ?1 AND m.id = ?2"),
                params![log, id],
                message_row,
            )
            .optional()?;
        row.map(|r| self.finish_view(r, me)).transpose()
    }

    pub fn message_author(&self, log: &Id32, id: &Id32) -> Result<Option<Id32>> {
        Ok(self
            .db
            .query_row(
                "SELECT author FROM messages WHERE log = ?1 AND id = ?2",
                params![log, id],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn has_reacted(&self, id: &Id32, author: &Id32, emoji: &str) -> Result<bool> {
        Ok(self
            .db
            .query_row(
                "SELECT 1 FROM reactions WHERE message = ?1 AND author = ?2 AND emoji = ?3",
                params![id, author, emoji],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    /// Completa un mensaje con la cita y las reacciones.
    /// Una encuesta con el recuento de sus votos. De cada persona vale su
    /// último voto; si la encuesta está cerrada, solo los anteriores al
    /// cierre, para que todos cuenten lo mismo llegue en el orden que llegue.
    fn poll_view(
        &self,
        log: &Id32,
        message: &Id32,
        def: PollDef,
        closed: Option<u64>,
        me: &Id32,
    ) -> Result<PollView> {
        let mut options: Vec<PollOptionView> = def
            .options
            .into_iter()
            .map(|text| PollOptionView {
                text,
                votes: 0,
                mine: false,
                voters: Vec::new(),
            })
            .collect();
        let mut q = self.db.prepare(
            "SELECT v.author, p.name, v.options FROM poll_votes v
             LEFT JOIN peers p ON p.id = v.author
             WHERE v.message = ?1 AND v.log = ?2 AND v.ts <= ?3
             ORDER BY v.ts, v.author",
        )?;
        let limit = closed.map(|t| t as i64).unwrap_or(i64::MAX);
        let mut rows = q.query(params![message, log, limit])?;
        let mut voters = 0;
        while let Some(r) = rows.next()? {
            let author: Id32 = r.get(0)?;
            let name: Option<String> = r.get(1)?;
            let chosen: Vec<u8> = r.get(2)?;
            let mut chosen: Vec<usize> = chosen
                .into_iter()
                .map(usize::from)
                .filter(|i| *i < options.len())
                .collect();
            chosen.dedup();
            if !def.multiple {
                chosen.truncate(1);
            }
            if chosen.is_empty() {
                continue;
            }
            voters += 1;
            let name = name.unwrap_or_else(|| fallback_name(&author));
            for i in chosen {
                options[i].votes += 1;
                options[i].mine |= &author == me;
                options[i].voters.push(name.clone());
            }
        }
        Ok(PollView {
            options,
            multiple: def.multiple,
            closed: closed.is_some(),
            voters,
        })
    }

    /// Si un mensaje es una encuesta: si admite varias opciones, cuántas
    /// tiene y si está cerrada.
    pub fn poll_info(&self, log: &Id32, id: &Id32) -> Result<Option<(bool, usize, bool)>> {
        let row: Option<(Option<Vec<u8>>, Option<i64>)> = self
            .db
            .query_row(
                "SELECT poll, poll_closed FROM messages WHERE id = ?1 AND log = ?2",
                params![id, log],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        Ok(row.and_then(|(raw, closed)| {
            let def = postcard::from_bytes::<PollDef>(&raw?).ok()?;
            Some((def.multiple, def.options.len(), closed.is_some()))
        }))
    }

    fn finish_view(&self, row: MessageRow, me: &Id32) -> Result<MessageView> {
        let reply_to = match &row.reply_to {
            None => None,
            Some(target) => {
                let quoted: Option<(Id32, Option<String>, String)> = self
                    .db
                    .query_row(
                        "SELECT m.author, p.name, m.text, m.file, m.file_kind
                         FROM messages m LEFT JOIN peers p ON p.id = m.author
                         WHERE m.log = ?1 AND m.id = ?2",
                        params![row.log, target],
                        |r| {
                            let text: String = r.get(2)?;
                            let file: Option<Vec<u8>> = r.get(3)?;
                            // De un adjunto sin texto se cita su nombre.
                            let text = match file {
                                Some(_) if r.get::<_, Option<i64>>(4)? == Some(FILE_STICKER) => {
                                    "Sticker".to_string()
                                }
                                Some(raw) if text.is_empty() => {
                                    postcard::from_bytes::<FileRef>(&raw)
                                        .map(|f| f.name)
                                        .unwrap_or_default()
                                }
                                _ => text,
                            };
                            Ok((r.get(0)?, r.get(1)?, text))
                        },
                    )
                    .optional()?;
                Some(match quoted {
                    Some((author, name, text)) => ReplyView {
                        id: hex(target),
                        author_name: name.unwrap_or_else(|| fallback_name(&author)),
                        text: text.chars().take(QUOTE_CHARS).collect(),
                        missing: false,
                    },
                    None => ReplyView {
                        id: hex(target),
                        author_name: String::new(),
                        text: String::new(),
                        missing: true,
                    },
                })
            }
        };
        let mut q = self.db.prepare(
            "SELECT emoji, COUNT(*), SUM(author = ?2) FROM reactions
             WHERE message = ?1 AND log = ?3 GROUP BY emoji ORDER BY MIN(n)",
        )?;
        let reactions = q
            .query_map(params![row.id, me, row.log], |r| {
                Ok(ReactionView {
                    emoji: r.get(0)?,
                    count: r.get::<_, i64>(1)? as u32,
                    mine: r.get::<_, i64>(2)? > 0,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        let poll = match row
            .poll
            .as_deref()
            .and_then(|raw| postcard::from_bytes::<PollDef>(raw).ok())
        {
            Some(def) => Some(self.poll_view(&row.log, &row.id, def, row.poll_closed, me)?),
            None => None,
        };
        let units = row.text.encode_utf16().count() as u32;
        let mentions: Vec<MentionView> = {
            let mut q = self.db.prepare_cached(
                "SELECT start, len, who FROM mentions WHERE message = ?1 ORDER BY start",
            )?;
            q.query_map(params![row.id], |r| {
                let who: Vec<u8> = r.get(2)?;
                Ok((r.get::<_, u32>(0)?, r.get::<_, u32>(1)?, who))
            })?
            .filter_map(|m| match m {
                // Un tramo que no cabe en el texto no se enseña.
                Ok((start, len, _)) if start + len > units => None,
                Ok((start, len, who)) => Some(Ok(MentionView {
                    start,
                    len,
                    me: who.is_empty() || who == me,
                    id: (!who.is_empty()).then(|| hex(&who)),
                })),
                Err(e) => Some(Err(e)),
            })
            .collect::<rusqlite::Result<_>>()?
        };
        let thread = self.thread_view(
            &row.log,
            &row.channel,
            row.thread.as_ref().unwrap_or(&row.id),
            me,
        )?;
        Ok(MessageView {
            thread,
            thread_root: row.thread.as_ref().map(|id| hex(id)),
            poll,
            mentions_me: &row.author != me && mentions.iter().any(|m| m.me),
            mentions,
            links: self.previews(&row.id)?,
            sticker: row
                .pack
                .and_then(|raw| postcard::from_bytes::<PackRef>(&raw).ok())
                .map(|p| StickerRefView {
                    pack: hex(&p.id),
                    pack_name: p.name,
                }),
            id: hex(&row.id),
            author_name: row.name.unwrap_or_else(|| fallback_name(&row.author)),
            mine: &row.author == me,
            author: hex(&row.author),
            ts: row.ts,
            text: row.text,
            edited: row.edited,
            reply_to,
            reactions,
            file: match row
                .file
                .and_then(|raw| postcard::from_bytes::<FileRef>(&raw).ok())
            {
                Some(f) => {
                    let trusted = self.trusts_images(&row.log, &row.author, me, now_ms())?;
                    Some(self.file_view(f, trusted))
                }
                None => None,
            },
        })
    }
}

/// Longitud máxima del texto citado que se muestra en una respuesta.
const QUOTE_CHARS: usize = 140;

const MESSAGE_SELECT: &str =
    "SELECT m.id, m.log, m.author, p.name, m.ts, m.text, m.edited, m.reply_to, m.file,
            m.pack, m.poll, m.poll_closed, m.thread, m.channel
     FROM messages m LEFT JOIN peers p ON p.id = m.author";

/// Lo que se guarda de una encuesta junto a su mensaje; la pregunta es el
/// texto del mensaje.
#[derive(serde::Serialize, serde::Deserialize)]
struct PollDef {
    options: Vec<String>,
    multiple: bool,
}

/// Marca de que los enlaces de los mensajes ya guardados están recogidos.
const LINKS_INDEXED: &str = "links_indexed_2";
/// Marca de que lo que había antes de guardar lo leído ya se dio por leído.
const READS_STARTED: &str = "reads_started";

fn link_view(
    url: String,
    title: String,
    description: String,
    site: String,
    image: Option<Vec<u8>>,
) -> LinkView {
    LinkView {
        host: links::host(&url),
        url,
        title,
        description,
        site,
        image: image.and_then(|raw| {
            thumb_mime(&raw).map(|mime| format!("data:{mime};base64,{}", BASE64.encode(&raw)))
        }),
    }
}

/// Apunta los enlaces que hay en el texto de un mensaje. Si el mensaje ya
/// tenía (se editó), los que siguen conservan su vista previa.
fn set_links(
    db: &Connection,
    message: &Id32,
    log: &Id32,
    channel: &ChannelId,
    ts: i64,
    text: &str,
) -> Result<()> {
    type Kept = (String, String, String, String, Option<Vec<u8>>);
    let kept: Vec<Kept> = {
        let mut q = db.prepare_cached(
            "SELECT url, title, description, site, image FROM links WHERE message = ?1",
        )?;
        let rows = q.query_map(params![message], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    if !kept.is_empty() {
        db.execute("DELETE FROM links WHERE message = ?1", params![message])?;
    }
    if !text.contains('.') {
        return Ok(());
    }
    let mut put = db.prepare_cached(
        "INSERT INTO links(message, n, log, channel, ts, url, title, description, site, image)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
    )?;
    for (n, url) in links::extract(text).into_iter().enumerate() {
        let old = kept.iter().find(|k| k.0 == url);
        put.execute(params![
            message,
            n as i64,
            log,
            channel,
            ts,
            url,
            old.map_or("", |k| k.1.as_str()),
            old.map_or("", |k| k.2.as_str()),
            old.map_or("", |k| k.3.as_str()),
            old.and_then(|k| k.4.as_deref()),
        ])?;
    }
    Ok(())
}

/// Tipo de adjunto de un mensaje, como se guarda en `file_kind`.
const FILE_IMAGE: i64 = 0;
const FILE_VIDEO: i64 = 1;
const FILE_OTHER: i64 = 2;
/// Un sticker: no cuenta como multimedia del chat.
const FILE_STICKER: i64 = 3;

fn file_kind(file: &FileRef) -> i64 {
    match file.kind() {
        "image" => FILE_IMAGE,
        "video" => FILE_VIDEO,
        _ => FILE_OTHER,
    }
}

const CHANNEL_TEXT: i64 = 0;
const CHANNEL_VOICE: i64 = 1;

struct MessageRow {
    id: Id32,
    log: Id32,
    author: Id32,
    name: Option<String>,
    ts: u64,
    text: String,
    edited: bool,
    reply_to: Option<Id32>,
    file: Option<Vec<u8>>,
    pack: Option<Vec<u8>>,
    poll: Option<Vec<u8>>,
    poll_closed: Option<u64>,
    thread: Option<Id32>,
    channel: ChannelId,
}

fn message_row(r: &rusqlite::Row) -> rusqlite::Result<MessageRow> {
    Ok(MessageRow {
        id: r.get(0)?,
        log: r.get(1)?,
        author: r.get(2)?,
        name: r.get(3)?,
        ts: r.get::<_, i64>(4)? as u64,
        text: r.get(5)?,
        edited: r.get::<_, i64>(6)? != 0,
        reply_to: r.get(7)?,
        file: r.get(8)?,
        pack: r.get(9)?,
        poll: r.get(10)?,
        poll_closed: r.get::<_, Option<i64>>(11)?.map(|t| t as u64),
        thread: r.get(12)?,
        channel: r.get(13)?,
    })
}

/// Un trozo corto de un artículo para las listas: donde aparece `term` (ya
/// en minúsculas y sin acentos) o, si no, el comienzo. Sin marcas de formato.
fn wiki_excerpt(body: &str, term: Option<&str>) -> String {
    const LEN: usize = 180;
    // Cada línea sin lo que la hace título, cita o elemento de una lista.
    let plain: Vec<char> = body
        .lines()
        // La raya que separa la cabecera de una tabla no dice nada.
        .filter(|line| !line.contains("---") || line.contains(char::is_alphanumeric))
        .map(|line| {
            let line = line.trim().trim_start_matches(['#', '>', '-', '*', '•']);
            let numbered = line.trim_start_matches(|c: char| c.is_ascii_digit());
            let line = match numbered.strip_prefix(['.', ')']) {
                Some(rest) if numbered.len() < line.len() => rest,
                _ => line,
            };
            // La casilla de una lista de tareas.
            let line = line.trim_start();
            let line = ["[ ]", "[x]", "[X]"]
                .iter()
                .find_map(|mark| line.strip_prefix(mark))
                .unwrap_or(line);
            // Las marcas de color, tamaño o alineación, como `{c=#f07178}`.
            let mut text = String::with_capacity(line.len());
            let mut rest = line;
            while let Some(open) = rest.find('{') {
                let close = rest[open..].find('}').filter(|len| *len <= 40);
                match close {
                    Some(len) if !rest[..open].ends_with('\\') => {
                        text.push_str(&rest[..open]);
                        rest = &rest[open + len + 1..];
                    }
                    _ => {
                        text.push_str(&rest[..=open]);
                        rest = &rest[open + 1..];
                    }
                }
            }
            text.push_str(rest);
            // Una nota al pie queda como un inciso.
            text.replace("^[", " ")
                .replace(['*', '`', '[', ']', '\\', '{', '}'], "")
                .replace('|', " ")
                .replace("~~", "")
                .replace("==", "")
                .replace("__", "")
        })
        .flat_map(|line| line.split_whitespace().map(String::from).collect::<Vec<_>>())
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .collect();
    // Dónde empieza cada letra original en el texto ya plegado.
    let mut folded = String::new();
    let mut starts = Vec::with_capacity(plain.len());
    for c in &plain {
        starts.push(folded.len());
        folded.push_str(&fold(&c.to_string()));
    }
    let hit = term
        .filter(|t| !t.is_empty())
        .and_then(|t| folded.find(t))
        .map(|at| starts.partition_point(|s| *s <= at).saturating_sub(1))
        .unwrap_or(0);
    let from = hit.saturating_sub(LEN / 3);
    // Mejor empezar en una palabra entera.
    let from = if from == 0 {
        0
    } else {
        plain[from..hit]
            .iter()
            .position(|c| *c == ' ')
            .map_or(from, |i| from + i + 1)
    };
    let to = (from + LEN).min(plain.len());
    let mut out: String = plain[from..to].iter().collect();
    if from > 0 {
        out.insert(0, '…');
    }
    if to < plain.len() {
        out.push('…');
    }
    out.trim().to_string()
}

/// Texto en minúsculas y sin acentos, para comparar al buscar.
fn fold(text: &str) -> String {
    use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};
    text.nfd()
        .filter(|c| !is_combining_mark(*c))
        .flat_map(char::to_lowercase)
        .collect()
}

pub fn fallback_name(id: &Id32) -> String {
    format!("usuario-{}", &hex(id)[..6])
}

fn ensure_peer(db: &Connection, id: &Id32) -> Result<()> {
    db.execute("INSERT OR IGNORE INTO peers(id) VALUES(?1)", params![id])?;
    Ok(())
}

fn create_dm(db: &Connection, log: &Id32, peer: &Id32, now: u64) -> Result<()> {
    ensure_peer(db, peer)?;
    db.execute(
        "INSERT OR IGNORE INTO logs(id, kind, peer, created) VALUES(?1, ?2, ?3, ?4)",
        params![log, KIND_DM, peer, now as i64],
    )?;
    Ok(())
}

fn log_info(db: &Connection, log: &Id32) -> Result<Option<LogInfo>> {
    Ok(db
        .query_row(
            "SELECT kind, owner, peer FROM logs WHERE id = ?1",
            params![log],
            |r| {
                Ok(LogInfo {
                    is_server: r.get::<_, i64>(0)? == KIND_SERVER,
                    owner: r.get(1)?,
                    peer: r.get(2)?,
                })
            },
        )
        .optional()?)
}

fn is_member(db: &Connection, log: &Id32, id: &Id32) -> Result<bool> {
    Ok(db
        .query_row(
            "SELECT 1 FROM members WHERE log = ?1 AND member = ?2",
            params![log, id],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

fn max_seq(db: &Connection, log: &Id32, author: &Id32) -> Result<u64> {
    let n: Option<i64> = db.query_row(
        "SELECT MAX(seq) FROM events WHERE log = ?1 AND author = ?2",
        params![log, author],
        |r| r.get(0),
    )?;
    Ok(n.unwrap_or(0) as u64)
}

fn ingest_tx(tx: &Transaction, ev: &Event, me: &Id32, now: u64) -> Result<Ingest> {
    let b = &ev.body;
    let mut new_log = false;

    let info = match log_info(tx, &b.log)? {
        Some(info) => info,
        None => match &b.payload {
            // Un servidor nuevo: lo creo yo, o me han invitado a él.
            Payload::ServerCreate { name, nonce }
                if b.seq == 1
                    && valid_name(name)
                    && server_log_id(&b.author, nonce) == b.log
                    && (&b.author == me || has_pending_join(tx, &b.log)?) =>
            {
                ensure_peer(tx, &b.author)?;
                tx.execute(
                    "INSERT INTO logs(id, kind, name, owner, created) VALUES(?1, ?2, ?3, ?4, ?5)",
                    params![b.log, KIND_SERVER, name, b.author, now as i64],
                )?;
                tx.execute(
                    "INSERT INTO members(log, member) VALUES(?1, ?2)",
                    params![b.log, b.author],
                )?;
                tx.execute("DELETE FROM pending_joins WHERE log = ?1", params![b.log])?;
                new_log = true;
                LogInfo {
                    is_server: true,
                    owner: Some(b.author),
                    peer: None,
                }
            }
            // Alguien me escribe por primera vez.
            Payload::Message { .. } | Payload::Sealed { .. } | Payload::Unknown
                if &b.author != me && dm_log_id(me, &b.author) == b.log =>
            {
                create_dm(tx, &b.log, &b.author, now)?;
                // Hasta que abra su chat, es alguien nuevo que me ha escrito.
                tx.execute(
                    "INSERT OR REPLACE INTO meta(key, value) VALUES('new:' || hex(?1), X'31')",
                    params![b.log],
                )?;
                new_log = true;
                LogInfo {
                    is_server: false,
                    owner: None,
                    peer: Some(b.author),
                }
            }
            _ => return Ok(Ingest::Rejected),
        },
    };

    // De un servidor del que salí no quiero nada más.
    if &b.author != me && info.is_server && log_gone(tx, &b.log)? {
        return Ok(Ingest::Rejected);
    }

    let have = max_seq(tx, &b.log, &b.author)?;
    if b.seq <= have {
        return Ok(Ingest::Duplicate);
    }
    if b.seq > have + 1 {
        return Ok(Ingest::NotReady);
    }

    // A partir de aquí el evento se guarda (para que la secuencia del autor
    // avance) aunque su contenido resulte no ser válido; en ese caso
    // simplemente no tiene efecto.
    let ts = b.ts.min(now);
    let (mut effective, step) = match apply_event(tx, ev, &info, new_log, me, ts)? {
        Effect::Go { effective, step } => (effective, step),
        Effect::Stop(out) => return Ok(out),
    };

    let mut content = None;
    let mut pending = None;
    let mut unknown = false;
    match step {
        Some(Step::Done {
            effective: e,
            content: c,
        }) => {
            effective = e;
            content = c;
        }
        Some(Step::Pending(epoch)) => pending = Some(epoch),
        Some(Step::Unknown) => unknown = true,
        // En una conversación directa no hay nada anterior que esperar.
        Some(Step::NotReady) if info.is_server => return Ok(Ingest::NotReady),
        Some(Step::NotReady) | None => {}
    }

    tx.execute(
        "INSERT INTO events(id, log, author, seq, body, sig, pq_sig)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            ev.id,
            b.log,
            b.author,
            b.seq as i64,
            ev.raw.body,
            ev.raw.sig,
            ev.raw.pq_sig
        ],
    )?;
    if let Some(epoch) = pending {
        tx.execute(
            "INSERT INTO pending(n, log, epoch) VALUES(?1, ?2, ?3)",
            params![tx.last_insert_rowid(), b.log, epoch],
        )?;
    }
    if unknown {
        tx.execute(
            "INSERT INTO unknown(n, log) VALUES(?1, ?2)",
            params![tx.last_insert_rowid(), b.log],
        )?;
    }

    Ok(Ingest::Applied(Applied {
        new_log,
        effective,
        content,
        pending_epoch: pending.flatten(),
        unknown,
        new_epoch: None,
    }))
}

/// Resultado de aplicar la parte estructural de un evento.
enum Effect {
    /// El evento no se guarda.
    Stop(Ingest),
    Go {
        effective: bool,
        step: Option<Step>,
    },
}

/// Aplica un evento a su registro, sin guardarlo todavía.
fn apply_event(
    tx: &Transaction,
    ev: &Event,
    info: &LogInfo,
    new_log: bool,
    me: &Id32,
    ts: u64,
) -> Result<Effect> {
    let b = &ev.body;
    let mut effective = false;
    let mut step = None;
    if info.is_server {
        if !is_member(tx, &b.log, &b.author)? {
            return Ok(Effect::Stop(Ingest::NotReady));
        }
        let owner = info.owner == Some(b.author);
        // Canales e invitaciones los gestionan el dueño y los
        // administradores.
        let manages = matches!(
            b.payload,
            Payload::ChannelCreate { .. }
                | Payload::VoiceChannelCreate { .. }
                | Payload::ChannelVideo { .. }
                | Payload::ChannelRename { .. }
                | Payload::ChannelOrder { .. }
                | Payload::ChannelDelete { .. }
                | Payload::InvitePolicy { .. }
                | Payload::MessageRemove { .. }
                | Payload::MemberMute { .. }
        );
        let manager = match manages.then(|| may_manage(tx, info, b)).transpose()? {
            // Aún no me consta su nombramiento: espero a que llegue.
            Some(None) => return Ok(Effect::Stop(Ingest::NotReady)),
            Some(Some(allowed)) => allowed,
            None => false,
        };
        match &b.payload {
            Payload::ServerCreate { .. } => effective = new_log,
            Payload::ChannelCreate { channel, name }
            | Payload::VoiceChannelCreate { channel, name } => {
                let kind = match b.payload {
                    Payload::VoiceChannelCreate { .. } => CHANNEL_VOICE,
                    _ => CHANNEL_TEXT,
                };
                if manager && valid_name(name) {
                    effective = tx.execute(
                        "INSERT OR IGNORE INTO channels(log, id, name, created, kind)
                         VALUES(?1, ?2, ?3, ?4, ?5)",
                        params![b.log, channel, name, ts as i64, kind],
                    )? > 0;
                }
            }
            Payload::ServerRename { name } => {
                if info.owner == Some(b.author) && valid_name(name) {
                    tx.execute(
                        "UPDATE logs SET name = ?1 WHERE id = ?2",
                        params![name, b.log],
                    )?;
                    effective = true;
                }
            }
            Payload::ServerIcon { icon } => {
                if info.owner == Some(b.author) {
                    tx.execute(
                        "UPDATE logs SET icon = ?1 WHERE id = ?2",
                        params![icon, b.log],
                    )?;
                    effective = true;
                }
            }
            Payload::MemberAdd { member } => {
                ensure_peer(tx, member)?;
                effective = member_change(tx, &b.log, member, true, ts)?;
            }
            Payload::MemberLeave => {
                if info.owner != Some(b.author) {
                    effective = member_change(tx, &b.log, &b.author, false, ts)?;
                    if effective && &b.author == me {
                        leave_log(tx, &b.log)?;
                    }
                }
            }
            Payload::ServerDescribe { text } => {
                if info.owner == Some(b.author) && valid_description(text) {
                    tx.execute(
                        "UPDATE logs SET description = ?1 WHERE id = ?2",
                        params![text, b.log],
                    )?;
                    effective = true;
                }
            }
            Payload::ChannelRename { channel, name } => {
                if manager && valid_name(name) {
                    effective = tx.execute(
                        "UPDATE channels SET name = ?1 WHERE log = ?2 AND id = ?3 AND deleted = 0",
                        params![name, b.log, channel],
                    )? > 0;
                }
            }
            Payload::ChannelVideo { channel } => {
                if manager {
                    effective = tx.execute(
                        "UPDATE channels SET video = 1
                         WHERE log = ?1 AND id = ?2 AND kind = ?3 AND video = 0 AND deleted = 0",
                        params![b.log, channel, CHANNEL_VOICE],
                    )? > 0;
                }
            }
            Payload::ChannelOrder { channels } => {
                if manager && channels.len() <= MAX_CHANNELS {
                    tx.execute("UPDATE channels SET pos = NULL WHERE log = ?1", params![b.log])?;
                    for (pos, channel) in channels.iter().enumerate() {
                        tx.execute(
                            "UPDATE channels SET pos = ?1 WHERE log = ?2 AND id = ?3",
                            params![pos as i64, b.log, channel],
                        )?;
                    }
                    effective = true;
                }
            }
            Payload::ChannelDelete { channel } => {
                if manager {
                    effective = delete_channel(tx, &b.log, channel)?;
                }
            }
            Payload::MemberRemove { member } => {
                if owner && info.owner != Some(*member) {
                    effective = member_change(tx, &b.log, member, false, ts)?;
                    // Para poder contárselo si vuelve a conectarse.
                    tx.execute(
                        "UPDATE member_times SET kick = ?1
                         WHERE log = ?2 AND member = ?3 AND gone = ?4",
                        params![ev.id, b.log, member, (ts as i64).max(1)],
                    )?;
                    if effective && member == me {
                        leave_log(tx, &b.log)?;
                    }
                }
            }
            Payload::MemberRole { member, admin, seq } => {
                if owner && info.owner != Some(*member) {
                    effective = tx.execute(
                        "INSERT OR IGNORE INTO roles(log, member, at, seq, admin)
                         VALUES(?1, ?2, ?3, ?4, ?5)",
                        params![b.log, member, b.seq as i64, (*seq).min(i64::MAX as u64) as i64, admin],
                    )? > 0;
                }
            }
            Payload::InvitePolicy { open } => {
                if manager {
                    // Si dos lo cambian a la vez, queda lo más reciente.
                    effective = tx.execute(
                        "UPDATE logs SET invites_closed = ?1, invites_ts = ?2
                         WHERE id = ?3 AND invites_ts <= ?2",
                        params![!open, ts as i64, b.log],
                    )? > 0;
                }
            }
            Payload::ServerFileLimit { bytes } => {
                if owner && FILE_LIMITS.contains(bytes) {
                    tx.execute(
                        "INSERT OR REPLACE INTO file_limits(log, at, bytes) VALUES(?1, ?2, ?3)",
                        params![b.log, ts as i64, *bytes as i64],
                    )?;
                    effective = true;
                }
            }
            Payload::ServerFilePolicy { open } => {
                if owner {
                    tx.execute(
                        "INSERT OR REPLACE INTO file_policies(log, at, open) VALUES(?1, ?2, ?3)",
                        params![b.log, ts as i64, open],
                    )?;
                    effective = true;
                }
            }
            Payload::ServerHost { host } => {
                // Solo el dueño, y solo en su propio equipo.
                if owner && host.is_none_or(|host| host == b.author) {
                    tx.execute(
                        "UPDATE logs SET host = ?1 WHERE id = ?2",
                        params![host, b.log],
                    )?;
                    effective = true;
                }
            }
            Payload::MessageRemove { target } => {
                if manager {
                    // Si ya lo quitó el dueño, eso es lo que queda apuntado.
                    tx.execute(
                        "INSERT INTO removed(log, message, by_owner) VALUES(?1, ?2, ?3)
                         ON CONFLICT(log, message) DO UPDATE
                         SET by_owner = MAX(by_owner, excluded.by_owner)",
                        params![b.log, target, owner],
                    )?;
                    let author: Option<Id32> = tx
                        .query_row(
                            "SELECT author FROM messages WHERE id = ?1 AND log = ?2",
                            params![target, b.log],
                            |r| r.get(0),
                        )
                        .optional()?;
                    // Lo del dueño solo lo quita él.
                    if let Some(author) = author
                        && (owner || info.owner != Some(author))
                    {
                        drop_message(tx, target)?;
                        effective = true;
                    }
                }
            }
            Payload::MemberBan { member, on } => {
                if owner && info.owner != Some(*member) {
                    ensure_peer(tx, member)?;
                    let column = if *on { "ban" } else { "unban" };
                    tx.execute(
                        &format!(
                            "INSERT INTO member_times(log, member, {column}) VALUES(?1, ?2, ?3)
                             ON CONFLICT(log, member) DO UPDATE
                             SET {column} = MAX({column}, excluded.{column})"
                        ),
                        params![b.log, member, (ts as i64).max(1)],
                    )?;
                    if *on {
                        // Vetar es también echar, y se le cuenta igual.
                        let left = member_change(tx, &b.log, member, false, ts)?;
                        tx.execute(
                            "UPDATE member_times SET kick = ?1
                             WHERE log = ?2 AND member = ?3 AND gone = ?4",
                            params![ev.id, b.log, member, (ts as i64).max(1)],
                        )?;
                        if left && member == me {
                            leave_log(tx, &b.log)?;
                        }
                    } else {
                        refresh_member(tx, &b.log, member)?;
                    }
                    effective = true;
                }
            }
            Payload::MemberMute { member, until } => {
                if manager && info.owner != Some(*member) {
                    effective = tx.execute(
                        "INSERT OR IGNORE INTO mutes(log, member, at, until)
                         VALUES(?1, ?2, ?3, ?4)",
                        params![b.log, member, ts as i64, (*until).min(i64::MAX as u64) as i64],
                    )? > 0;
                    if effective {
                        // Lo que hubiera llegado ya de dentro del silencio
                        // se quita: así todos acaban viendo lo mismo.
                        let ids: Vec<Id32> = {
                            let mut q = tx.prepare(
                                "SELECT id FROM messages m
                                 WHERE m.log = ?1 AND m.author = ?2 AND m.ts >= ?3
                                 AND (SELECT until FROM mutes u
                                      WHERE u.log = m.log AND u.member = m.author AND u.at <= m.ts
                                      ORDER BY u.at DESC LIMIT 1) > m.ts",
                            )?;
                            q.query_map(params![b.log, member, ts as i64], |r| r.get(0))?
                                .collect::<rusqlite::Result<_>>()?
                        };
                        for id in ids {
                            drop_message(tx, &id)?;
                        }
                    }
                }
            }
            Payload::ServerDelete => {
                if owner {
                    delete_server(tx, &b.log)?;
                    effective = true;
                }
            }
            Payload::MemberHandle { member, handle } => {
                if owner && valid_handle(handle) {
                    effective = tx.execute(
                        "INSERT INTO handle_fixes(log, member, handle, ts) VALUES(?1, ?2, ?3, ?4)
                         ON CONFLICT(log, member) DO UPDATE
                         SET handle = excluded.handle, ts = excluded.ts
                         WHERE excluded.ts >= ts",
                        params![b.log, member, handle, ts as i64],
                    )? > 0;
                }
            }
            _ => {
                let silenced = silenced_until(tx, &b.log, &b.author, ts)?.is_some();
                step = Some(content_step(tx, ev, true, silenced, ts)?);
            }
        }
    } else {
        if &b.author != me && info.peer != Some(b.author) {
            return Ok(Effect::Stop(Ingest::Rejected));
        }
        step = Some(content_step(tx, ev, false, false, ts)?);
    }

    Ok(Effect::Go { effective, step })
}

/// Esconde un servidor del que ya no soy miembro.
fn leave_log(tx: &Transaction, log: &Id32) -> Result<()> {
    tx.execute("UPDATE logs SET gone = 1 WHERE id = ?1", params![log])?;
    drop_drafts(tx, log)
}

/// Quita lo que tenía a medio escribir en una conversación o servidor.
fn drop_drafts(tx: &Transaction, log: &Id32) -> Result<()> {
    tx.execute("DELETE FROM drafts WHERE log = ?1", params![log])?;
    Ok(())
}

/// Si consta que el sitio de un borrador ya no está: salí del servidor o lo
/// quité de mi lista, se eliminó el canal, o no existe aquello de lo que
/// cuelga. De una conversación que aún no ha empezado no consta nada.
fn draft_place_gone(db: &Connection, place: &DraftPlace) -> Result<bool> {
    let Some(log) = &place.log else {
        return Ok(false);
    };
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM logs WHERE id = ?1 AND gone != 0)
             OR EXISTS(SELECT 1 FROM meta WHERE key = 'hidden:' || hex(?1))
             OR EXISTS(SELECT 1 FROM channels WHERE log = ?1 AND id = ?2 AND deleted != 0)
             OR (?3 IS NOT NULL
                 AND NOT EXISTS(SELECT 1 FROM messages WHERE id = ?3 AND log = ?1)
                 AND NOT EXISTS(SELECT 1 FROM tasks WHERE id = ?3 AND log = ?1)
                 AND NOT EXISTS(SELECT 1 FROM wiki WHERE id = ?3 AND log = ?1))",
        params![log, place.channel, place.thread],
        |r| r.get(0),
    )?)
}

/// Elimina un canal con sus mensajes. No toca el último canal de texto.
fn delete_channel(tx: &Transaction, log: &Id32, channel: &ChannelId) -> Result<bool> {
    let kind: Option<i64> = tx
        .query_row(
            "SELECT kind FROM channels WHERE log = ?1 AND id = ?2 AND deleted = 0",
            params![log, channel],
            |r| r.get(0),
        )
        .optional()?;
    let Some(kind) = kind else {
        return Ok(false);
    };
    if kind == CHANNEL_TEXT {
        let texts: i64 = tx.query_row(
            "SELECT COUNT(*) FROM channels WHERE log = ?1 AND kind = ?2 AND deleted = 0",
            params![log, CHANNEL_TEXT],
            |r| r.get(0),
        )?;
        if texts <= 1 {
            return Ok(false);
        }
    }
    tx.execute(
        "UPDATE channels SET deleted = 1 WHERE log = ?1 AND id = ?2",
        params![log, channel],
    )?;
    tx.execute(
        "DELETE FROM reactions WHERE message IN
             (SELECT id FROM messages WHERE log = ?1 AND channel = ?2)",
        params![log, channel],
    )?;
    tx.execute(
        "DELETE FROM mentions WHERE message IN
             (SELECT id FROM messages WHERE log = ?1 AND channel = ?2)",
        params![log, channel],
    )?;
    tx.execute(
        "DELETE FROM poll_votes WHERE message IN
             (SELECT id FROM messages WHERE log = ?1 AND channel = ?2)",
        params![log, channel],
    )?;
    tx.execute(
        "DELETE FROM wiki_votes WHERE article IN
             (SELECT id FROM wiki WHERE log = ?1 AND channel = ?2)",
        params![log, channel],
    )?;
    // Los borradores llevan su canal, pero el de una conversación podría
    // haberse guardado solo con el mensaje del que cuelga.
    tx.execute(
        "DELETE FROM drafts WHERE log = ?1 AND thread IN
             (SELECT id FROM messages WHERE log = ?1 AND channel = ?2
              UNION ALL SELECT id FROM tasks WHERE log = ?1 AND channel = ?2
              UNION ALL SELECT id FROM wiki WHERE log = ?1 AND channel = ?2)",
        params![log, channel],
    )?;
    for table in ["messages", "links", "artifacts", "board", "calendar", "wiki", "drafts"] {
        tx.execute(
            &format!("DELETE FROM {table} WHERE log = ?1 AND channel = ?2"),
            params![log, channel],
        )?;
    }
    Ok(true)
}

/// Si el autor de un evento podía gestionar el servidor al firmarlo: el
/// dueño siempre, y un administrador mientras lo sea. `None` si de ese
/// autor no me consta todavía ningún nombramiento.
fn may_manage(tx: &Transaction, info: &LogInfo, b: &EventBody) -> Result<Option<bool>> {
    if info.owner == Some(b.author) {
        return Ok(Some(true));
    }
    // Vale el último nombramiento o cese que el dueño firmó conociendo
    // menos eventos del autor que este.
    let role: Option<bool> = tx
        .query_row(
            "SELECT admin FROM roles WHERE log = ?1 AND member = ?2 AND seq < ?3
             ORDER BY at DESC LIMIT 1",
            params![b.log, b.author, b.seq as i64],
            |r| r.get(0),
        )
        .optional()?;
    if role.is_some() {
        return Ok(role);
    }
    let known: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM roles WHERE log = ?1 AND member = ?2)",
        params![b.log, b.author],
        |r| r.get(0),
    )?;
    Ok(known.then_some(false))
}

fn is_admin(db: &Connection, log: &Id32, id: &Id32) -> Result<bool> {
    Ok(db
        .query_row(
            "SELECT admin FROM roles WHERE log = ?1 AND member = ?2 ORDER BY at DESC LIMIT 1",
            params![log, id],
            |r| r.get::<_, bool>(0),
        )
        .optional()?
        .unwrap_or(false))
}

fn log_gone(db: &Connection, log: &Id32) -> Result<bool> {
    Ok(db.query_row(
        "SELECT gone FROM logs WHERE id = ?1",
        params![log],
        |r| r.get::<_, i64>(0),
    )? != 0)
}

/// Apunta un alta (`added`) o una salida de un miembro y deja la lista de
/// miembros como corresponde a lo más reciente. Devuelve si cambió.
fn member_change(tx: &Transaction, log: &Id32, member: &Id32, added: bool, ts: u64) -> Result<bool> {
    let column = if added { "added" } else { "gone" };
    tx.execute(
        &format!(
            "INSERT INTO member_times(log, member, {column}) VALUES(?1, ?2, ?3)
             ON CONFLICT(log, member) DO UPDATE SET {column} = MAX({column}, excluded.{column})"
        ),
        // Un alta en el mismo instante que una salida gana: cuenta desde 1.
        params![log, member, (ts as i64).max(1)],
    )?;
    refresh_member(tx, log, member)
}

/// Deja la lista de miembros como dicen las altas, salidas y vetos de
/// alguien. Está dentro si su última alta no es anterior a su última
/// salida y, de haber estado vetado, es posterior a que se le levantara.
fn refresh_member(tx: &Transaction, log: &Id32, member: &Id32) -> Result<bool> {
    let inside: bool = tx.query_row(
        "SELECT added >= gone AND added > 0 AND (ban = 0 OR (unban > ban AND added > unban))
         FROM member_times WHERE log = ?1 AND member = ?2",
        params![log, member],
        |r| r.get(0),
    )?;
    let n = if inside {
        tx.execute(
            "INSERT OR IGNORE INTO members(log, member) VALUES(?1, ?2)",
            params![log, member],
        )?
    } else {
        let n = tx.execute(
            "DELETE FROM members WHERE log = ?1 AND member = ?2",
            params![log, member],
        )?;
        if n > 0 {
            // Quien se va conocía mi clave: lo siguiente que escriba irá
            // con una nueva, que ya no recibe.
            tx.execute(
                "UPDATE epochs SET uses = ?1 WHERE log = ?2 AND mine = 1",
                params![EPOCH_MAX_USES, log],
            )?;
        }
        n
    };
    Ok(n > 0)
}

/// Quita un mensaje y lo que cuelga de él.
fn drop_message(tx: &Transaction, id: &Id32) -> Result<()> {
    // Con el mensaje se va la conversación que colgaba de él.
    let inside: Vec<Id32> = {
        let mut q = tx.prepare_cached("SELECT id FROM messages WHERE thread = ?1")?;
        q.query_map(params![id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?
    };
    for message in &inside {
        drop_message(tx, message)?;
    }
    tx.execute("DELETE FROM thread_reads WHERE root = ?1", params![id])?;
    for (table, column) in [
        ("messages", "id"),
        ("reactions", "message"),
        ("links", "message"),
        ("poll_votes", "message"),
        ("mentions", "message"),
        ("drafts", "thread"),
    ] {
        tx.execute(
            &format!("DELETE FROM {table} WHERE {column} = ?1"),
            params![id],
        )?;
    }
    Ok(())
}

/// Lo más que podía ocupar un archivo enviado a `log` en el instante `ts`.
fn file_limit_at(db: &Connection, log: &Id32, is_server: bool, ts: u64) -> Result<u64> {
    if !is_server {
        return Ok(DEFAULT_FILE_LIMIT);
    }
    let bytes: Option<i64> = db
        .query_row(
            "SELECT bytes FROM file_limits WHERE log = ?1 AND at <= ?2
             ORDER BY at DESC LIMIT 1",
            params![log, ts as i64],
            |r| r.get(0),
        )
        .optional()?;
    Ok(bytes.map_or(DEFAULT_FILE_LIMIT, |b| b as u64))
}

/// Si cualquier miembro podía enviar archivos a `log` en el instante `ts`.
fn files_open_at(db: &Connection, log: &Id32, ts: u64) -> Result<bool> {
    let open: Option<bool> = db
        .query_row(
            "SELECT open FROM file_policies WHERE log = ?1 AND at <= ?2
             ORDER BY at DESC LIMIT 1",
            params![log, ts as i64],
            |r| r.get(0),
        )
        .optional()?;
    Ok(open.unwrap_or(true))
}

/// Si `author` podía enviar un archivo a ese servidor en el instante `ts`:
/// cualquiera mientras esté abierto; si no, el dueño y los administradores.
fn may_send_files(db: &Connection, log: &Id32, author: &Id32, ts: u64) -> Result<bool> {
    if files_open_at(db, log, ts)? {
        return Ok(true);
    }
    let owner = log_info(db, log)?.and_then(|i| i.owner);
    Ok(owner.as_ref() == Some(author) || is_admin(db, log, author)?)
}

/// Si `member` está silenciado en el instante `ts`, hasta cuándo.
fn silenced_until(db: &Connection, log: &Id32, member: &Id32, ts: u64) -> Result<Option<u64>> {
    let until: Option<i64> = db
        .query_row(
            "SELECT until FROM mutes WHERE log = ?1 AND member = ?2 AND at <= ?3
             ORDER BY at DESC LIMIT 1",
            params![log, member, ts as i64],
            |r| r.get(0),
        )
        .optional()?;
    Ok(until.filter(|u| *u > ts as i64).map(|u| u as u64))
}

/// Elimina un servidor de este equipo: lo esconde y borra su contenido y
/// las claves con que se leía. Los eventos firmados se conservan, ya
/// ilegibles, para poder contárselo a los miembros que aún no lo saben.
fn delete_server(tx: &Transaction, log: &Id32) -> Result<()> {
    tx.execute(
        "UPDATE logs SET gone = 1, deleted = 1 WHERE id = ?1 AND kind = ?2",
        params![log, KIND_SERVER],
    )?;
    for table in [
        "reactions",
        "poll_votes",
        "links",
        "messages",
        "artifacts",
        "board",
        "epochs",
        "invites",
        "reads",
        "thread_reads",
        "pending",
        "pending_joins",
        "removed",
        "mentions",
        "handles",
        "handle_fixes",
        "file_limits",
        "file_policies",
        "calendar",
        "secrets",
        "secret_members",
        "private_waiting",
        "tasks",
        "task_marks",
        "wiki",
        "wiki_votes",
        "drafts",
    ] {
        tx.execute(&format!("DELETE FROM {table} WHERE log = ?1"), params![log])?;
    }
    Ok(())
}

fn has_pending_join(db: &Connection, log: &Id32) -> Result<bool> {
    Ok(db
        .query_row(
            "SELECT 1 FROM pending_joins WHERE log = ?1",
            params![log],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

fn epoch_key(db: &Connection, log: &Id32, epoch: &EpochId) -> Result<Option<Key>> {
    Ok(db
        .query_row(
            "SELECT key FROM epochs WHERE log = ?1 AND id = ?2",
            params![log, epoch],
            |r| r.get(0),
        )
        .optional()?)
}

fn has_unknown(db: &Connection, log: &Id32) -> Result<bool> {
    Ok(db
        .query_row(
            "SELECT 1 FROM unknown WHERE log = ?1 LIMIT 1",
            params![log],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

fn has_pending(db: &Connection, log: &Id32) -> Result<bool> {
    Ok(db
        .query_row(
            "SELECT 1 FROM pending WHERE log = ?1 LIMIT 1",
            params![log],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// Descifra (si hace falta) y aplica el contenido de un evento.
fn content_step(
    tx: &Transaction,
    ev: &Event,
    is_server: bool,
    silenced: bool,
    ts: u64,
) -> Result<Step> {
    let b = &ev.body;
    let ignored = Step::Done {
        effective: false,
        content: None,
    };
    let (payload, sealed) = match &b.payload {
        Payload::Sealed { epoch, data } => match epoch_key(tx, &b.log, epoch)? {
            None => return Ok(Step::Pending(Some(*epoch))),
            Some(key) => match open_payload(&key, &b.log, &b.author, b.seq, data) {
                Some(Payload::Unknown) => return Ok(Step::Unknown),
                Some(payload) => (payload, true),
                None => return Ok(ignored),
            },
        },
        Payload::Unknown => return Ok(Step::Unknown),
        p if p.is_content() => (p.clone(), false),
        _ => return Ok(ignored),
    };
    // A quien está silenciado solo se le deja borrar lo suyo y decir su @.
    if silenced && !matches!(payload, Payload::Delete { .. } | Payload::Handle { .. }) {
        return Ok(ignored);
    }
    Ok(
        match apply_content(tx, &b.log, &b.author, &ev.id, &payload, is_server, ts)? {
            Outcome::Applied => Step::Done {
                effective: true,
                content: sealed.then_some(payload),
            },
            Outcome::Ignored => ignored,
            Outcome::NotReady => Step::NotReady,
            Outcome::TooBig => Step::Pending(None),
            // Puede referirse a un mensaje que aún no se pudo descifrar.
            Outcome::NoTarget if has_pending(tx, &b.log)? || has_unknown(tx, &b.log)? => {
                Step::Pending(None)
            }
            Outcome::NoTarget => ignored,
        },
    )
}

/// Si un canal no admite artefactos, qué hacer con el evento: esperar a que
/// llegue el canal o ignorarlo. Solo los canales de texto y las
/// conversaciones directas los admiten.
fn board_channel(
    tx: &Transaction,
    log: &Id32,
    channel: &ChannelId,
    is_server: bool,
) -> Result<Option<Outcome>> {
    if !is_server {
        return Ok((*channel != DM_CHANNEL).then_some(Outcome::Ignored));
    }
    let kind = tx
        .query_row(
            "SELECT CASE WHEN deleted THEN -1 ELSE kind END FROM channels
             WHERE log = ?1 AND id = ?2",
            params![log, channel],
            |r| r.get::<_, i64>(0),
        )
        .optional()?;
    Ok(match kind {
        None => Some(Outcome::NotReady),
        Some(kind) if kind != CHANNEL_TEXT => Some(Outcome::Ignored),
        Some(_) => None,
    })
}

/// Pone (`data`) o quita un elemento del tablero, salvo que ya tenga un
/// cambio más reciente. A igual hora decide el autor, para que todos
/// lleguen a lo mismo sea cual sea el orden en que reciban los eventos.
fn board_set(
    tx: &Transaction,
    log: &Id32,
    channel: &ChannelId,
    id: &BoardItemId,
    data: Option<&String>,
    ts: u64,
    author: &Id32,
) -> Result<usize> {
    Ok(tx.execute(
        "INSERT INTO board(log, channel, id, data, ts, author, deleted)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(log, channel, id) DO UPDATE SET
             data = excluded.data, ts = excluded.ts,
             author = excluded.author, deleted = excluded.deleted
         WHERE excluded.ts > board.ts
            OR (excluded.ts = board.ts AND excluded.author >= board.author)",
        params![
            log,
            channel,
            id,
            data.map(String::as_str).unwrap_or(""),
            ts as i64,
            author,
            data.is_none()
        ],
    )?)
}

/// Aplica un contenido reservado a unas personas. Sin su clave se apunta
/// para cuando llegue, si es que es para mí.
#[allow(clippy::too_many_arguments)]
fn apply_private(
    tx: &Transaction,
    log: &Id32,
    author: &Id32,
    event: &Id32,
    secret: &EpochId,
    data: &[u8],
    is_server: bool,
    ts: u64,
) -> Result<Outcome> {
    let key: Option<Key> = tx
        .query_row(
            "SELECT key FROM secrets WHERE log = ?1 AND id = ?2",
            params![log, secret],
            |r| r.get(0),
        )
        .optional()?;
    let Some(key) = key else {
        tx.execute(
            "INSERT OR IGNORE INTO private_waiting(log, event, secret) VALUES(?1, ?2, ?3)",
            params![log, event, secret],
        )?;
        return Ok(Outcome::Ignored);
    };
    match open_private(&key, log, author, data) {
        // Lo reservado lleva siempre a quién va.
        Some(put @ Payload::CalendarPut { .. }) => {
            let Payload::CalendarPut { audience, .. } = &put else {
                unreachable!()
            };
            if audience.is_empty() {
                return Ok(Outcome::Ignored);
            }
            calendar_put(tx, log, author, event, &put, Some(secret), is_server, ts)
        }
        _ => Ok(Outcome::Ignored),
    }
}

/// Pone o cambia un evento del calendario, salvo que ya tenga un cambio más
/// reciente. Solo el dueño del servidor. Con `secret`, es la clave con la
/// que llegó y se apunta a quién va dirigido.
#[allow(clippy::too_many_arguments)]
fn calendar_put(
    tx: &Transaction,
    log: &Id32,
    author: &Id32,
    event: &Id32,
    put: &Payload,
    secret: Option<&EpochId>,
    is_server: bool,
    ts: u64,
) -> Result<Outcome> {
    let Payload::CalendarPut {
        channel,
        id,
        title,
        note,
        start,
        end,
        all_day,
        color,
        audience,
    } = put
    else {
        return Ok(Outcome::Ignored);
    };
    if !is_server || !valid_calendar(title, note, *start, *end, *color, audience) {
        return Ok(Outcome::Ignored);
    }
    if let Some(early) = board_channel(tx, log, channel, is_server)? {
        return Ok(early);
    }
    let owner = log_info(tx, log)?.and_then(|i| i.owner);
    if owner.as_ref() != Some(author) {
        return Ok(Outcome::Ignored);
    }
    let n = tx.execute(
        "INSERT INTO calendar(id, log, channel, author, title, note, starts, ends, all_day, color, ts, secret, first)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
         ON CONFLICT(id) DO UPDATE SET
             title = excluded.title, note = excluded.note, starts = excluded.starts,
             ends = excluded.ends, all_day = excluded.all_day, color = excluded.color,
             ts = excluded.ts, secret = excluded.secret
         WHERE calendar.log = excluded.log AND calendar.author = excluded.author
           AND excluded.ts >= calendar.ts",
        params![
            id,
            log,
            channel,
            author,
            title,
            note,
            *start as i64,
            *end as i64,
            all_day,
            color,
            ts as i64,
            secret,
            event
        ],
    )?;
    if n == 0 {
        return Ok(Outcome::Ignored);
    }
    if let Some(secret) = secret {
        for member in audience.iter().chain([author]) {
            tx.execute(
                "INSERT OR IGNORE INTO secret_members(log, secret, member) VALUES(?1, ?2, ?3)",
                params![log, secret, member],
            )?;
        }
    }
    Ok(Outcome::Applied)
}

/// Aplica un evento de mensajería (mensaje, respuesta, edición, borrado o
/// reacción) ya en claro.
fn apply_content(
    tx: &Transaction,
    log: &Id32,
    author: &Id32,
    id: &Id32,
    payload: &Payload,
    is_server: bool,
    ts: u64,
) -> Result<Outcome> {
    let done = |n: usize| {
        if n > 0 {
            Outcome::Applied
        } else {
            Outcome::Ignored
        }
    };
    if let Payload::Private { secret, data } = payload {
        return apply_private(tx, log, author, id, secret, data, is_server, ts);
    }
    static NO_TEXT: String = String::new();
    let mut sticker = None;
    let mut poll = None;
    // Dentro de una conversación solo van mensajes, y ninguno abre otra.
    let (payload, thread) = match payload {
        Payload::Thread { root, inner } => {
            let plain = matches!(
                **inner,
                Payload::Message { .. }
                    | Payload::Reply { .. }
                    | Payload::File { .. }
                    | Payload::Sticker { .. }
            );
            let nested: Option<bool> = tx
                .query_row(
                    "SELECT thread IS NOT NULL FROM messages WHERE id = ?1 AND log = ?2",
                    params![root, log],
                    |r| r.get(0),
                )
                .optional()?;
            if !plain || root == id || nested == Some(true) {
                return Ok(Outcome::Ignored);
            }
            (&**inner, Some(root))
        }
        other => (other, None),
    };
    let (channel, text, reply_to, file) = match payload {
        Payload::Message { channel, text } => (channel, text, None, None),
        Payload::Poll {
            channel,
            question,
            options,
            multiple,
        } => {
            if !valid_poll(question, options) {
                return Ok(Outcome::Ignored);
            }
            let def = PollDef {
                options: options.clone(),
                multiple: *multiple,
            };
            poll = Some(postcard::to_stdvec(&def).expect("serializar encuesta"));
            (channel, question, None, None)
        }
        Payload::PollVote { target, options } => {
            if !valid_poll_vote(options) {
                return Ok(Outcome::Ignored);
            }
            // Como las reacciones: se guarda aunque la encuesta aún no esté.
            tx.execute(
                "INSERT INTO poll_votes(log, message, author, options, ts)
                 VALUES(?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(message, author) DO UPDATE
                 SET options = excluded.options, ts = excluded.ts",
                params![log, target, author, options, ts as i64],
            )?;
            return Ok(Outcome::Applied);
        }
        Payload::PollClose { target } => {
            let n = tx.execute(
                "UPDATE messages SET poll_closed = ?1
                 WHERE id = ?2 AND log = ?3 AND author = ?4
                   AND poll IS NOT NULL AND poll_closed IS NULL",
                params![ts as i64, target, log, author],
            )?;
            return Ok(if n > 0 {
                Outcome::Applied
            } else {
                Outcome::NoTarget
            });
        }
        Payload::Sticker {
            channel,
            reply_to,
            file,
            pack,
        } => {
            if !valid_sticker(file) || !pack.is_valid() {
                return Ok(Outcome::Ignored);
            }
            sticker = Some(pack);
            (channel, &NO_TEXT, reply_to.as_ref(), Some(file))
        }
        Payload::Reply {
            channel,
            text,
            reply_to,
        } => (channel, text, Some(reply_to), None),
        Payload::File {
            channel,
            text,
            reply_to,
            file,
        } => (channel, text, reply_to.as_ref(), Some(file)),
        Payload::Edit { target, text } => {
            if !valid_text(text) {
                return Ok(Outcome::Ignored);
            }
            let n = tx.execute(
                "UPDATE messages SET text = ?1, edited = 1
                 WHERE id = ?2 AND log = ?3 AND author = ?4 AND poll IS NULL",
                params![text, target, log, author],
            )?;
            if n > 0 {
                // Las menciones eran del texto anterior; las del nuevo
                // llegan después, si las tiene.
                tx.execute("DELETE FROM mentions WHERE message = ?1", params![target])?;
                let (channel, at): (ChannelId, i64) = tx.query_row(
                    "SELECT channel, ts FROM messages WHERE id = ?1",
                    params![target],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?;
                set_links(tx, target, log, &channel, at, text)?;
            }
            return Ok(if n > 0 {
                Outcome::Applied
            } else {
                Outcome::NoTarget
            });
        }
        Payload::Delete { target } => {
            let n = tx.execute(
                "DELETE FROM messages WHERE id = ?1 AND log = ?2 AND author = ?3",
                params![target, log, author],
            )?;
            if n > 0 {
                drop_message(tx, target)?;
            }
            return Ok(if n > 0 {
                Outcome::Applied
            } else {
                Outcome::NoTarget
            });
        }
        // Las reacciones se guardan aunque el mensaje aún no haya llegado;
        // solo se muestran si el mensaje existe en el mismo registro.
        Payload::React { target, emoji, on } => {
            if !valid_emoji(emoji) {
                return Ok(Outcome::Ignored);
            }
            let n = if *on {
                tx.execute(
                    "INSERT OR IGNORE INTO reactions(log, message, author, emoji)
                     VALUES(?1, ?2, ?3, ?4)",
                    params![log, target, author, emoji],
                )?
            } else {
                tx.execute(
                    "DELETE FROM reactions
                     WHERE log = ?1 AND message = ?2 AND author = ?3 AND emoji = ?4",
                    params![log, target, author, emoji],
                )?
            };
            return Ok(done(n));
        }
        Payload::ArtifactAdd { channel, kind } => {
            if !valid_artifact(kind) {
                return Ok(Outcome::Ignored);
            }
            if let Some(early) = board_channel(tx, log, channel, is_server)? {
                return Ok(early);
            }
            // En un servidor decide su dueño qué hay en cada canal.
            if is_server {
                let owner: Option<Id32> = tx
                    .query_row("SELECT owner FROM logs WHERE id = ?1", params![log], |r| {
                        r.get(0)
                    })
                    .optional()?
                    .flatten();
                if owner.as_ref() != Some(author) {
                    return Ok(Outcome::Ignored);
                }
            }
            let n = tx.execute(
                "INSERT OR IGNORE INTO artifacts(log, channel, kind) VALUES(?1, ?2, ?3)",
                params![log, channel, kind],
            )?;
            return Ok(done(n));
        }
        Payload::BoardPut { channel, items } => {
            if !valid_board_put(items) {
                return Ok(Outcome::Ignored);
            }
            if let Some(early) = board_channel(tx, log, channel, is_server)? {
                return Ok(early);
            }
            let mut n = 0;
            for (id, data) in items {
                n += board_set(tx, log, channel, id, Some(data), ts, author)?;
            }
            return Ok(done(n));
        }
        Payload::BoardDel { channel, ids } => {
            if ids.is_empty() || ids.len() > MAX_BOARD_ITEMS {
                return Ok(Outcome::Ignored);
            }
            if let Some(early) = board_channel(tx, log, channel, is_server)? {
                return Ok(early);
            }
            let mut n = 0;
            for id in ids {
                n += board_set(tx, log, channel, id, None, ts, author)?;
            }
            return Ok(done(n));
        }
        put @ Payload::CalendarPut { audience, .. } => {
            // Con público elegido solo vale dentro de un `Private`.
            if !audience.is_empty() {
                return Ok(Outcome::Ignored);
            }
            return calendar_put(tx, log, author, id, put, None, is_server, ts);
        }
        Payload::CalendarDelete { id: target } => {
            let n = tx.execute(
                "DELETE FROM calendar WHERE id = ?1 AND log = ?2 AND author = ?3",
                params![target, log, author],
            )?;
            return Ok(done(n));
        }
        Payload::WikiAdd {
            channel,
            title,
            body,
        } => {
            // Las wikis son de los servidores; escribe cualquier miembro.
            if !is_server || !valid_wiki(title, body) {
                return Ok(Outcome::Ignored);
            }
            if let Some(early) = board_channel(tx, log, channel, is_server)? {
                return Ok(early);
            }
            let n = tx.execute(
                "INSERT OR IGNORE INTO wiki(id, log, channel, author, title, body, ts, edited)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
                params![id, log, channel, author, title, body, ts as i64],
            )?;
            return Ok(done(n));
        }
        Payload::WikiEdit {
            target,
            title,
            body,
        } => {
            if !valid_wiki(title, body) {
                return Ok(Outcome::Ignored);
            }
            let n = tx.execute(
                "UPDATE wiki SET title = ?1, body = ?2, edited = ?3
                 WHERE id = ?4 AND log = ?5 AND author = ?6 AND edited < ?3",
                params![title, body, ts as i64, target, log, author],
            )?;
            return Ok(done(n));
        }
        Payload::WikiVote { target, rev, vote } => {
            if !is_server || !(-1..=1).contains(vote) {
                return Ok(Outcome::Ignored);
            }
            let n = tx.execute(
                "INSERT INTO wiki_votes(log, article, author, rev, vote, ts)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(article, author) DO UPDATE
                 SET rev = excluded.rev, vote = excluded.vote, ts = excluded.ts
                 WHERE excluded.ts >= wiki_votes.ts AND wiki_votes.log = excluded.log",
                params![log, target, author, *rev as i64, vote, ts as i64],
            )?;
            return Ok(done(n));
        }
        Payload::WikiSkill {
            target,
            lead,
            trail,
        } => {
            if !valid_skill_edges(lead, trail) {
                return Ok(Outcome::Ignored);
            }
            let writer: Option<Id32> = tx
                .query_row(
                    "SELECT author FROM wiki WHERE id = ?1 AND log = ?2",
                    params![target, log],
                    |r| r.get(0),
                )
                .optional()?;
            return match writer {
                None => Ok(Outcome::NoTarget),
                Some(writer) if &writer != author => Ok(Outcome::Ignored),
                Some(_) => Ok(done(tx.execute(
                    "UPDATE wiki SET skill = 1, lead = ?1, trail = ?2 WHERE id = ?3",
                    params![lead, trail, target],
                )?)),
            };
        }
        Payload::WikiDelete { target } => {
            let writer: Option<Id32> = tx
                .query_row(
                    "SELECT author FROM wiki WHERE id = ?1 AND log = ?2",
                    params![target, log],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(writer) = writer else {
                return Ok(Outcome::NoTarget);
            };
            let owner: Option<Id32> = tx
                .query_row("SELECT owner FROM logs WHERE id = ?1", params![log], |r| {
                    r.get(0)
                })
                .optional()?
                .flatten();
            if &writer != author && owner.as_ref() != Some(author) && !is_admin(tx, log, author)? {
                return Ok(Outcome::Ignored);
            }
            tx.execute("DELETE FROM wiki WHERE id = ?1", params![target])?;
            tx.execute("DELETE FROM wiki_votes WHERE article = ?1", params![target])?;
            // Con el artículo se va su conversación.
            drop_message(tx, target)?;
            return Ok(Outcome::Applied);
        }
        Payload::TaskAdd {
            channel,
            title,
            note,
            assignee,
        } => {
            // Las listas de tareas son de los servidores, y las lleva su dueño.
            if !is_server || !valid_task(title, note) {
                return Ok(Outcome::Ignored);
            }
            if let Some(early) = board_channel(tx, log, channel, is_server)? {
                return Ok(early);
            }
            let owner: Option<Id32> = tx
                .query_row("SELECT owner FROM logs WHERE id = ?1", params![log], |r| {
                    r.get(0)
                })
                .optional()?
                .flatten();
            if owner.as_ref() != Some(author) {
                return Ok(Outcome::Ignored);
            }
            let n = tx.execute(
                "INSERT OR IGNORE INTO tasks(id, log, channel, author, assignee, title, note, ts, edited, assigned)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8, ?8)",
                params![id, log, channel, author, assignee, title, note, ts as i64],
            )?;
            return Ok(done(n));
        }
        Payload::TaskEdit {
            target,
            title,
            note,
        } => {
            if !valid_task(title, note) {
                return Ok(Outcome::Ignored);
            }
            let n = tx.execute(
                "UPDATE tasks SET title = ?1, note = ?2, edited = ?3
                 WHERE id = ?4 AND log = ?5 AND author = ?6 AND edited <= ?3",
                params![title, note, ts as i64, target, log, author],
            )?;
            return Ok(done(n));
        }
        Payload::TaskAssign { target, assignee } => {
            let n = tx.execute(
                "UPDATE tasks SET assignee = ?1, assigned = ?2
                 WHERE id = ?3 AND log = ?4 AND author = ?5 AND assigned <= ?2",
                params![assignee, ts as i64, target, log, author],
            )?;
            return Ok(done(n));
        }
        Payload::TaskDone { target, done: on } => {
            if !is_server {
                return Ok(Outcome::Ignored);
            }
            let n = tx.execute(
                "INSERT INTO task_marks(log, task, author, done, ts) VALUES(?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(task, author) DO UPDATE SET done = excluded.done, ts = excluded.ts
                 WHERE excluded.ts >= task_marks.ts",
                params![log, target, author, on, ts as i64],
            )?;
            return Ok(done(n));
        }
        Payload::TaskDelete { target } => {
            let n = tx.execute(
                "DELETE FROM tasks WHERE id = ?1 AND log = ?2 AND author = ?3",
                params![target, log, author],
            )?;
            if n > 0 {
                // Con la tarea se va su conversación.
                drop_message(tx, target)?;
                tx.execute("DELETE FROM task_marks WHERE task = ?1", params![target])?;
            }
            return Ok(done(n));
        }
        Payload::Handle { handle } => {
            if !valid_handle(handle) {
                return Ok(Outcome::Ignored);
            }
            let n = tx.execute(
                "INSERT INTO handles(log, member, handle, ts) VALUES(?1, ?2, ?3, ?4)
                 ON CONFLICT(log, member) DO UPDATE
                 SET handle = excluded.handle, ts = excluded.ts
                 WHERE excluded.ts >= ts",
                params![log, author, handle, ts as i64],
            )?;
            return Ok(done(n));
        }
        Payload::Mentions { target, items } => {
            if !valid_mentions(items) {
                return Ok(Outcome::Ignored);
            }
            // Solo quien escribió el mensaje dice a quién menciona.
            let own = tx
                .query_row(
                    "SELECT 1 FROM messages WHERE id = ?1 AND log = ?2 AND author = ?3",
                    params![target, log, author],
                    |_| Ok(()),
                )
                .optional()?
                .is_some();
            if !own {
                return Ok(Outcome::NoTarget);
            }
            // Mencionar a todos es cosa del dueño y los administradores.
            let everyone = is_server && {
                let owner: Option<Id32> = tx
                    .query_row("SELECT owner FROM logs WHERE id = ?1", params![log], |r| {
                        r.get(0)
                    })
                    .optional()?
                    .flatten();
                owner.as_ref() == Some(author) || is_admin(tx, log, author)?
            };
            tx.execute("DELETE FROM mentions WHERE message = ?1", params![target])?;
            let mut n = 0;
            for m in items {
                let who: &[u8] = match &m.who {
                    Some(id) => id,
                    None if everyone => &[],
                    None => continue,
                };
                n += tx.execute(
                    "INSERT OR IGNORE INTO mentions(message, start, len, who, log)
                     VALUES(?1, ?2, ?3, ?4, ?5)",
                    params![target, m.start, m.len, who, log],
                )?;
            }
            return Ok(done(n));
        }
        Payload::Links { target, previews } => {
            if previews.is_empty()
                || previews.len() > links::MAX_PREVIEWS
                || !previews.iter().all(LinkPreview::is_valid)
            {
                return Ok(Outcome::Ignored);
            }
            // Solo quien escribió el mensaje dice cómo se ven sus enlaces.
            let own = tx
                .query_row(
                    "SELECT 1 FROM messages WHERE id = ?1 AND log = ?2 AND author = ?3",
                    params![target, log, author],
                    |_| Ok(()),
                )
                .optional()?
                .is_some();
            if !own {
                return Ok(Outcome::NoTarget);
            }
            let mut n = 0;
            for p in previews {
                n += tx.execute(
                    "UPDATE links SET title = ?3, description = ?4, site = ?5, image = ?6
                     WHERE message = ?1 AND url = ?2",
                    params![
                        target,
                        p.url,
                        p.title,
                        p.description,
                        p.site,
                        (!p.image.is_empty()).then_some(&p.image)
                    ],
                )?;
            }
            return Ok(done(n));
        }
        _ => return Ok(Outcome::Ignored),
    };

    if is_server {
        let known = tx
            .query_row(
                "SELECT CASE WHEN deleted THEN -1 ELSE kind END FROM channels
                 WHERE log = ?1 AND id = ?2",
                params![log, channel],
                |r| r.get::<_, i64>(0),
            )
            .optional()?;
        match known {
            None => return Ok(Outcome::NotReady),
            // En un canal de voz no se escribe.
            Some(kind) if kind != CHANNEL_TEXT => return Ok(Outcome::Ignored),
            Some(_) => {}
        }
    } else if *channel != DM_CHANNEL {
        return Ok(Outcome::Ignored);
    }
    // Un moderador ya lo había quitado antes de que llegara.
    if is_server {
        let removed: Option<bool> = tx
            .query_row(
                "SELECT by_owner OR NOT EXISTS(SELECT 1 FROM logs WHERE id = ?1 AND owner = ?3)
                 FROM removed WHERE log = ?1 AND message = ?2",
                params![log, id, author],
                |r| r.get(0),
            )
            .optional()?;
        if removed == Some(true) {
            return Ok(Outcome::Ignored);
        }
    }
    // Con un adjunto, el texto puede faltar.
    let text_ok = match file {
        Some(file) => file.is_valid() && (text.is_empty() || valid_text(text)),
        None => valid_text(text),
    };
    if !text_ok {
        return Ok(Outcome::Ignored);
    }
    // Un archivo que hoy no cabe o que su autor no podía enviar se queda
    // esperando: puede valer cuando llegue lo que el dueño decidió.
    if let Some(file) = file
        && sticker.is_none()
        && (file.size > file_limit_at(tx, log, is_server, ts)?
            || (is_server && !may_send_files(tx, log, author, ts)?))
    {
        return Ok(Outcome::TooBig);
    }
    let raw = file.map(|f| postcard::to_stdvec(f).expect("serializar adjunto"));
    tx.execute(
        "INSERT OR IGNORE INTO messages(id, log, channel, author, ts, text, reply_to, file, file_id, file_kind, pack, pack_id, gif, poll, thread)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
        params![
            id,
            log,
            channel,
            author,
            ts as i64,
            text,
            reply_to,
            raw,
            file.map(|f| f.id),
            file.map(|f| if sticker.is_some() {
                FILE_STICKER
            } else {
                file_kind(f)
            }),
            sticker.map(|p| postcard::to_stdvec(p).expect("serializar pack")),
            sticker.map(|p| p.id),
            file.and_then(|f| (sticker.is_none() && f.is_gif()).then_some(1)),
            poll,
            thread
        ],
    )?;
    if tx.changes() > 0 {
        set_links(tx, id, log, channel, ts as i64, text)?;
    }
    Ok(Outcome::Applied)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Peer {
        dir: tempfile::TempDir,
        store: Store,
        sk: SecretKey,
        pq: PqSigner,
        id: Id32,
    }

    #[test]
    fn la_base_se_cifra_y_migra() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("friendzz.db");
        let key = [9u8; 32];
        // Base antigua, sin cifrar.
        let seed = Store::open(&path, None).unwrap().pq_seed().unwrap();
        assert!(is_plain_db(&path).unwrap());
        // Al abrirla con clave se convierte y conserva los datos.
        let mut store = Store::open(&path, Some(&key)).unwrap();
        assert_eq!(store.pq_seed().unwrap(), seed);
        store.set_flag("x", true).unwrap();
        drop(store);
        assert!(!is_plain_db(&path).unwrap());
        assert!(has_encrypted_db(dir.path()).unwrap());
        let raw = std::fs::read(&path).unwrap();
        assert!(!raw.windows(7).any(|w| w == b"pq_seed"));
        // Sin la clave, o con otra, no se abre.
        assert!(Store::open(&path, None).is_err());
        assert!(Store::open(&path, Some(&[1u8; 32])).is_err());
        assert!(Store::open(&path, Some(&key)).unwrap().flag("x").unwrap());
    }

    fn peer() -> Peer {
        let dir = tempfile::TempDir::new().unwrap();
        let mut store = Store::open(&dir.path().join("t.db"), None).unwrap();
        let sk = store.secret_key().unwrap();
        let pq = PqSigner::from_seed(&store.pq_seed().unwrap());
        let id = *sk.public().as_bytes();
        Peer {
            dir,
            store,
            sk,
            pq,
            id,
        }
    }

    fn contains(haystack: &[u8], needle: &[u8]) -> bool {
        haystack.windows(needle.len()).any(|w| w == needle)
    }

    fn message(text: &str) -> Payload {
        Payload::Message {
            channel: DM_CHANNEL,
            text: text.into(),
        }
    }

    #[test]
    fn el_contenido_va_cifrado_y_espera_a_su_clave() {
        let (mut a, mut b) = (peer(), peer());
        let log = a.store.ensure_dm(&a.id, &b.id, 1).unwrap();
        b.store.ensure_dm(&b.id, &a.id, 1).unwrap();

        let (first, applied) = a
            .store
            .append(&a.sk, &a.pq, log, message("texto secreto"), 10)
            .unwrap();
        let key = applied.new_epoch.expect("la primera vez se crea una época");
        assert!(applied.effective);
        assert!(matches!(first.body.payload, Payload::Sealed { .. }));
        assert!(!contains(&first.raw.body, b"texto secreto"));

        // La edición usa la misma época, sin clave nueva.
        let edit = Payload::Edit {
            target: first.id,
            text: "texto corregido".into(),
        };
        let (second, applied) = a.store.append(&a.sk, &a.pq, log, edit, 11).unwrap();
        assert!(applied.new_epoch.is_none());

        // Beto recibe los dos eventos antes que la clave: se guardan, pero
        // no se ven.
        for ev in [&first, &second] {
            let event = Event::verify(ev.raw.clone()).unwrap();
            assert!(event.pq_ok(a.pq.public()));
            let Ingest::Applied(applied) = b.store.ingest(&event, &b.id, 20).unwrap() else {
                panic!("debía guardarse");
            };
            assert!(!applied.effective);
        }
        assert_eq!(b.store.pending_epochs(&log).unwrap(), [epoch_id(&key)]);
        assert!(
            b.store
                .messages(&log, &DM_CHANNEL, &b.id, None, 10)
                .unwrap()
                .is_empty()
        );

        // Una clave que no es no sirve de nada.
        let other: Key = crypto::random();
        assert!(b.store.add_epoch(&log, &other, 20).unwrap());
        assert!(b.store.apply_pending(&log, 20).unwrap().is_empty());

        // Con la buena se aplican los dos, en orden.
        assert!(b.store.add_epoch(&log, &key, 20).unwrap());
        assert!(!b.store.add_epoch(&log, &key, 20).unwrap());
        assert_eq!(b.store.apply_pending(&log, 20).unwrap().len(), 2);
        let seen = b
            .store
            .messages(&log, &DM_CHANNEL, &b.id, None, 10)
            .unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].text, "texto corregido");
        assert!(seen[0].edited);
        assert!(b.store.pending_epochs(&log).unwrap().is_empty());
        drop((a.dir, b.dir));
    }

    #[test]
    fn en_el_tablero_queda_el_cambio_mas_reciente() {
        let (mut a, mut b) = (peer(), peer());
        let log = a.store.ensure_dm(&a.id, &b.id, 1).unwrap();
        b.store.ensure_dm(&b.id, &a.id, 1).unwrap();
        let give = |to: &mut Peer, ev: &Event| {
            let event = Event::verify(ev.raw.clone()).expect("debe aceptarse");
            match to.store.ingest(&event, &to.id, 1000).unwrap() {
                Ingest::Applied(applied) => applied,
                _ => panic!("debía guardarse"),
            }
        };
        let put = |id: u8, data: &str| Payload::BoardPut {
            channel: DM_CHANNEL,
            items: vec![([id; 16], data.to_string())],
        };
        let board = |p: &Peer| -> Vec<(String, String)> {
            p.store
                .board(&log, &DM_CHANNEL, None)
                .unwrap()
                .into_iter()
                .map(|i| (i.id, i.data))
                .collect()
        };

        // Ana activa el tablero y pone dos elementos.
        let (on, applied) = a
            .store
            .append(
                &a.sk,
                &a.pq,
                log,
                Payload::ArtifactAdd {
                    channel: DM_CHANNEL,
                    kind: "board".into(),
                },
                10,
            )
            .unwrap();
        let key_a = applied.new_epoch.unwrap();
        b.store.add_epoch(&log, &key_a, 10).unwrap();
        assert!(give(&mut b, &on).effective);
        assert_eq!(b.store.artifacts(&log, &DM_CHANNEL).unwrap(), ["board"]);
        let (first, _) = a
            .store
            .append(&a.sk, &a.pq, log, put(1, "uno"), 20)
            .unwrap();
        let (second, _) = a
            .store
            .append(&a.sk, &a.pq, log, put(2, "dos"), 21)
            .unwrap();
        give(&mut b, &first);
        give(&mut b, &second);

        // Beto cambia el primero más tarde y quita el segundo.
        let (edit, applied) = b
            .store
            .append(&b.sk, &b.pq, log, put(1, "uno bis"), 30)
            .unwrap();
        a.store
            .add_epoch(&log, &applied.new_epoch.unwrap(), 30)
            .unwrap();
        let (gone, _) = b
            .store
            .append(
                &b.sk,
                &b.pq,
                log,
                Payload::BoardDel {
                    channel: DM_CHANNEL,
                    ids: vec![[2; 16]],
                },
                31,
            )
            .unwrap();
        // Y Ana, sin saberlo aún, había tocado el primero antes que Beto.
        let (stale, _) = a
            .store
            .append(&a.sk, &a.pq, log, put(1, "viejo"), 25)
            .unwrap();
        assert!(give(&mut a, &edit).effective);
        assert!(give(&mut a, &gone).effective);
        // A Beto ese cambio le llega después, pero es anterior al suyo.
        assert!(!give(&mut b, &stale).effective);

        let expected = vec![(hex(&[1u8; 16]), "uno bis".to_string())];
        assert_eq!(board(&a), expected);
        assert_eq!(board(&b), expected);
        // El eliminado sigue constando como tal, para no resucitarlo.
        let removed = b.store.board(&log, &DM_CHANNEL, Some(&[[2; 16]])).unwrap();
        assert!(removed[0].deleted);
        // Un cambio posterior sí lo devuelve (deshacer el borrado).
        let (back, _) = a
            .store
            .append(&a.sk, &a.pq, log, put(2, "dos"), 40)
            .unwrap();
        assert!(give(&mut b, &back).effective);
        assert_eq!(board(&b).len(), 2);
    }

    #[test]
    fn los_enlaces_se_recogen_con_su_vista_previa() {
        let mut a = peer();
        let other = peer();
        let log = a.store.ensure_dm(&a.id, &other.id, 1).unwrap();
        let send = |a: &mut Peer, payload: Payload, ts: u64| {
            a.store.append(&a.sk, &a.pq, log, payload, ts).unwrap().0.id
        };
        send(&mut a, message("sin nada"), 10);
        let first = send(
            &mut a,
            message("mira https://ejemplo.org/a y https://otro.es"),
            11,
        );
        send(&mut a, message("la receta: https://cocina.es/paella"), 12);
        let urls = |a: &Peer, q: &str| -> Vec<String> {
            a.store
                .links(&log, &DM_CHANNEL, &a.id, q, None, 10)
                .unwrap()
                .into_iter()
                .map(|l| l.link.url)
                .collect()
        };
        assert_eq!(
            urls(&a, ""),
            [
                "https://cocina.es/paella",
                "https://ejemplo.org/a",
                "https://otro.es"
            ]
        );
        assert_eq!(urls(&a, "RECETA"), ["https://cocina.es/paella"]);
        assert_eq!(a.store.media_counts(&log, &DM_CHANNEL).unwrap().links, 3);
        // Una página no parte los enlaces de un mismo mensaje.
        let page = a
            .store
            .links(&log, &DM_CHANNEL, &a.id, "", Some(12), 1)
            .unwrap();
        assert_eq!(page.len(), 2);

        // La vista previa llega después, de quien escribió el mensaje, y
        // solo vale para enlaces que están en él.
        let preview = |url: &str, title: &str| LinkPreview {
            url: url.into(),
            title: title.into(),
            description: "Descripción".into(),
            site: "Ejemplo".into(),
            image: Vec::new(),
        };
        send(
            &mut a,
            Payload::Links {
                target: first,
                previews: vec![
                    preview("https://ejemplo.org/a", "Página de ejemplo"),
                    preview("https://ajeno.es", "No está en el mensaje"),
                ],
            },
            13,
        );
        let view = a.store.message_view(&log, &first, &a.id).unwrap().unwrap();
        assert_eq!(view.links.len(), 1);
        assert_eq!(view.links[0].title, "Página de ejemplo");
        assert_eq!(view.links[0].host, "ejemplo.org");
        assert_eq!(urls(&a, "pagina de ejemplo"), ["https://ejemplo.org/a"]);

        // Al editar, el enlace que sigue conserva su vista previa.
        send(
            &mut a,
            Payload::Edit {
                target: first,
                text: "mejor solo https://ejemplo.org/a".into(),
            },
            14,
        );
        let view = a.store.message_view(&log, &first, &a.id).unwrap().unwrap();
        assert_eq!(view.links.len(), 1);
        assert_eq!(urls(&a, "").len(), 2);

        // Una base anterior a esta pestaña recoge los enlaces al abrirse.
        a.store
            .db
            .execute_batch("DELETE FROM links; DELETE FROM meta WHERE key = 'links_indexed_2';")
            .unwrap();
        let path = a.dir.path().join("t.db");
        drop(a.store);
        a.store = Store::open(&path, None).unwrap();
        assert_eq!(urls(&a, "").len(), 2);

        // Al borrar el mensaje desaparecen sus enlaces.
        send(&mut a, Payload::Delete { target: first }, 15);
        assert_eq!(urls(&a, ""), ["https://cocina.es/paella"]);
    }

    #[test]
    fn los_adjuntos_se_listan_por_tipo_y_se_buscan() {
        let mut a = peer();
        let other = peer();
        let log = a.store.ensure_dm(&a.id, &other.id, 1).unwrap();
        let attach = |name: &str, mime: &str, text: &str| Payload::File {
            channel: DM_CHANNEL,
            text: text.into(),
            reply_to: None,
            file: FileRef {
                id: rand::random(),
                key: rand::random(),
                name: name.into(),
                mime: mime.into(),
                size: 10,
                thumb: Vec::new(),
                width: 0,
                height: 0,
            },
        };
        let sent = [
            attach("playa.jpg", "image/jpeg", "vacaciones"),
            message("sin adjunto"),
            attach("Cóndor.png", "image/png", ""),
            attach("clip.mp4", "video/mp4", ""),
            attach("informe.pdf", "application/pdf", "el del cóndor"),
        ];
        for (i, payload) in sent.into_iter().enumerate() {
            a.store
                .append(&a.sk, &a.pq, log, payload, 10 + i as u64)
                .unwrap();
        }
        let list = |kind: &str, q: &str, before, limit| -> Vec<String> {
            a.store
                .media(&log, &DM_CHANNEL, &a.id, kind, q, before, limit)
                .unwrap()
                .into_iter()
                .map(|m| m.file.unwrap().name)
                .collect()
        };
        assert_eq!(list("image", "", None, 10), ["Cóndor.png", "playa.jpg"]);
        assert_eq!(list("image", "", None, 1), ["Cóndor.png"]);
        assert_eq!(list("image", "", Some(12), 10), ["playa.jpg"]);
        assert_eq!(list("video", "", None, 10), ["clip.mp4"]);
        assert_eq!(list("file", "", None, 10), ["informe.pdf"]);
        // Por nombre, por el texto que lo acompaña, sin acentos.
        assert_eq!(list("image", "condor", None, 10), ["Cóndor.png"]);
        assert_eq!(list("image", "VACACIONES", None, 10), ["playa.jpg"]);
        assert_eq!(list("file", "condor", None, 10), ["informe.pdf"]);
        assert!(list("video", "condor", None, 10).is_empty());

        let counts = a.store.media_counts(&log, &DM_CHANNEL).unwrap();
        assert_eq!((counts.images, counts.videos, counts.files), (2, 1, 1));

        // Contar no lee los mensajes: le basta el índice.
        let plan: String = a
            .store
            .db
            .query_row(
                "EXPLAIN QUERY PLAN SELECT file_kind, COUNT(*) FROM messages
                 WHERE log = ?1 AND channel = ?2 AND file_kind IS NOT NULL GROUP BY file_kind",
                params![log, DM_CHANNEL],
                |r| r.get(3),
            )
            .unwrap();
        assert!(plan.contains("COVERING INDEX messages_media"), "{plan}");

        // Una base anterior a la columna la recibe rellena al abrirse.
        a.store
            .db
            .execute_batch(
                "DROP INDEX messages_media;
                 ALTER TABLE messages DROP COLUMN file_kind;",
            )
            .unwrap();
        let Peer { store, dir, .. } = a;
        drop(store);
        let store = Store::open(&dir.path().join("t.db"), None).unwrap();
        let counts = store.media_counts(&log, &DM_CHANNEL).unwrap();
        assert_eq!((counts.images, counts.videos, counts.files), (2, 1, 1));
    }

    #[test]
    fn se_busca_sin_acentos_y_se_salta_a_un_mensaje() {
        let mut a = peer();
        let other = peer();
        let log = a.store.ensure_dm(&a.id, &other.id, 1).unwrap();
        let texts = [
            "Qué CANCIÓN tan buena",
            "nada que ver",
            "otra cancion, peor",
            "fin",
        ];
        for (i, text) in texts.iter().enumerate() {
            a.store
                .append(&a.sk, &a.pq, log, message(text), 10 + i as u64)
                .unwrap();
        }
        let find = |q: &str, before, limit| -> Vec<String> {
            a.store
                .search(&log, &DM_CHANNEL, &a.id, q, before, limit)
                .unwrap()
                .into_iter()
                .map(|m| m.text)
                .collect()
        };
        // Del más reciente al más antiguo, sin mirar mayúsculas ni acentos.
        assert_eq!(find("canción", None, 10), [texts[2], texts[0]]);
        assert_eq!(find("CANCION que", None, 10), [texts[0]]);
        assert_eq!(find("cancion", None, 1), [texts[2]]);
        assert_eq!(find("cancion", Some(12), 10), [texts[0]]);
        assert!(find("   ", None, 10).is_empty());
        assert!(find("inexistente", None, 10).is_empty());

        let hit = a
            .store
            .search(&log, &DM_CHANNEL, &a.id, "nada", None, 1)
            .unwrap()
            .remove(0);
        let id: Id32 = data_encoding::HEXLOWER
            .decode(hit.id.as_bytes())
            .unwrap()
            .try_into()
            .unwrap();
        let around: Vec<String> = a
            .store
            .messages_from(&log, &DM_CHANNEL, &a.id, &id, 1)
            .unwrap()
            .into_iter()
            .map(|m| m.text)
            .collect();
        assert_eq!(around, texts);
        let tail = a
            .store
            .messages_from(&log, &DM_CHANNEL, &a.id, &id, 0)
            .unwrap();
        assert_eq!(tail.len(), 3);
    }

    #[test]
    fn lo_de_una_version_nueva_se_guarda_y_se_aplica_al_actualizar() {
        let (mut a, mut b) = (peer(), peer());
        let log = a.store.ensure_dm(&a.id, &b.id, 1).unwrap();
        b.store.ensure_dm(&b.id, &a.id, 1).unwrap();
        let give = |b: &mut Peer, ev: &Event| {
            let event = Event::verify(ev.raw.clone()).expect("debe aceptarse");
            match b.store.ingest(&event, &b.id, 20).unwrap() {
                Ingest::Applied(applied) => applied,
                _ => panic!("debía guardarse"),
            }
        };

        let (first, applied) = a
            .store
            .append(&a.sk, &a.pq, log, message("uno"), 10)
            .unwrap();
        b.store
            .add_epoch(&log, &applied.new_epoch.unwrap(), 10)
            .unwrap();
        assert!(give(&mut b, &first).effective);

        // El segundo evento de Ana lleva un tipo de contenido que aquí no
        // existe (la variante 200), como si viniera de una versión futura.
        let mut body = postcard::to_stdvec(&(log, a.id, 2u64, 11u64)).unwrap();
        body.extend_from_slice(&[200, 1, 7, 7, 7]);
        let future = Event::verify(Event::sign_raw(&a.sk, &a.pq, body)).unwrap();
        assert_eq!(future.body.payload, Payload::Unknown);
        assert!(future.pq_ok(a.pq.public()));
        assert!(give(&mut a, &future).unknown);
        let applied = give(&mut b, &future);
        assert!(applied.unknown && !applied.effective);
        assert!(b.store.has_unknown().unwrap());

        // Lo que Ana escribe después sigue llegando.
        let (third, _) = a
            .store
            .append(&a.sk, &a.pq, log, message("tres"), 12)
            .unwrap();
        assert_eq!(third.body.seq, 3);
        assert!(give(&mut b, &third).effective);

        // Reintentar sin haber actualizado no cambia nada.
        b.store.retry_unknown(&b.id, 30).unwrap();
        assert!(b.store.has_unknown().unwrap());

        // Tras actualizar, ese contenido ya se entiende: aquí se simula
        // poniendo en su sitio un mensaje normal.
        let known = postcard::to_stdvec(&EventBody {
            log,
            author: a.id,
            seq: 2,
            ts: 11,
            payload: message("dos"),
        })
        .unwrap();
        b.store
            .db
            .execute(
                "UPDATE events SET body = ?1 WHERE id = ?2",
                params![known, future.id],
            )
            .unwrap();
        b.store.retry_unknown(&b.id, 30).unwrap();
        assert!(!b.store.has_unknown().unwrap());
        let seen = b
            .store
            .messages(&log, &DM_CHANNEL, &b.id, None, 10)
            .unwrap();
        let mut texts: Vec<&str> = seen.iter().map(|m| m.text.as_str()).collect();
        texts.sort();
        assert_eq!(texts, ["dos", "tres", "uno"]);
        drop((a.dir, b.dir));
    }

    #[test]
    fn un_contenido_cifrado_no_vale_en_otro_sitio() {
        let (mut a, b) = (peer(), peer());
        let log = a.store.ensure_dm(&a.id, &b.id, 1).unwrap();
        let (event, applied) = a
            .store
            .append(&a.sk, &a.pq, log, message("hola"), 10)
            .unwrap();
        let key = applied.new_epoch.unwrap();
        let Payload::Sealed { data, .. } = &event.body.payload else {
            panic!("debía ir cifrado");
        };
        assert!(open_payload(&key, &log, &a.id, 1, data).is_some());
        // Otro número de secuencia, otro autor u otro registro.
        assert!(open_payload(&key, &log, &a.id, 2, data).is_none());
        assert!(open_payload(&key, &log, &b.id, 1, data).is_none());
        assert!(open_payload(&key, &b.id, &a.id, 1, data).is_none());
    }

    #[test]
    fn firmas_post_cuanticas_y_clave_fijada() {
        let (mut a, mut b, mut x) = (peer(), peer(), peer());
        let log = a.store.ensure_dm(&a.id, &b.id, 1).unwrap();
        let (event, _) = a
            .store
            .append(&a.sk, &a.pq, log, message("hola"), 10)
            .unwrap();

        // Un evento solo vale con la firma post-cuántica de su autor.
        assert!(event.pq_ok(a.pq.public()));
        assert!(!event.pq_ok(x.pq.public()));
        let mut forged = event.clone();
        forged.raw.pq_sig = pq_sign_event(&x.pq, &forged.raw.body);
        assert!(Event::verify(forged.raw.clone()).is_some());
        assert!(!forged.pq_ok(a.pq.public()));

        // El primer perfil fija la clave post-cuántica de Ana para Beto.
        let profile = |pq: &PqSigner, ts| {
            SignedProfile::create(&a.sk, pq, "Ana".into(), None, 0, String::new(), ts)
        };
        let real = profile(&a.pq, 100);
        assert!(real.is_valid());
        assert_eq!(b.store.upsert_profile(&real).unwrap(), (true, true));
        assert_eq!(
            b.store.pq_key(&a.id).unwrap().as_deref(),
            Some(a.pq.public())
        );

        // Otro perfil más reciente con otra clave se rechaza, aunque lleve
        // la firma clásica de Ana.
        let swapped = profile(&x.pq, 200);
        assert!(swapped.is_valid());
        assert_eq!(b.store.upsert_profile(&swapped).unwrap(), (false, false));
        assert_eq!(
            b.store.upsert_profile(&profile(&a.pq, 300)).unwrap(),
            (true, false)
        );

        // Un perfil alterado deja de ser válido.
        let mut altered = profile(&a.pq, 400);
        altered.name = "Otra".into();
        assert!(!altered.is_valid());
        let mut unsigned = profile(&a.pq, 400);
        unsigned.pq_sig = swapped.pq_sig.clone();
        assert!(!unsigned.is_valid());

        // La huella del código de contacto manda sobre el primer perfil.
        assert!(
            x.store
                .set_pq_pin(&a.id, &crate::event::pq_pin(x.pq.public()))
                .unwrap()
        );
        assert_eq!(x.store.upsert_profile(&real).unwrap(), (false, false));
        assert!(
            !b.store
                .set_pq_pin(&a.id, &crate::event::pq_pin(x.pq.public()))
                .unwrap()
        );
        assert!(
            b.store
                .set_pq_pin(&a.id, &crate::event::pq_pin(a.pq.public()))
                .unwrap()
        );
    }

    #[test]
    fn mis_eventos_antiguos_reciben_firma_post_cuantica() {
        let (mut a, b) = (peer(), peer());
        let log = a.store.ensure_dm(&a.id, &b.id, 1).unwrap();
        a.store
            .append(&a.sk, &a.pq, log, message("antiguo"), 10)
            .unwrap();
        a.store
            .db
            .execute("UPDATE events SET pq_sig = NULL", [])
            .unwrap();
        assert!(a.store.events_after(&log, &[]).unwrap().is_empty());

        a.store.resign_own(&a.id, &a.pq).unwrap();
        let events = a.store.events_after(&log, &[]).unwrap();
        assert_eq!(events.len(), 1);
        assert!(
            Event::verify(events[0].clone())
                .unwrap()
                .pq_ok(a.pq.public())
        );
    }

    #[test]
    fn el_canal_de_video_es_de_voz_para_una_version_anterior() {
        let (mut a, mut b) = (peer(), peer());
        let nonce = [5u8; 16];
        let log = server_log_id(&a.id, &nonce);
        let (video, voz) = ([1u8; 16], [2u8; 16]);
        b.store.add_pending_join(&log, &[0u8; 16], &a.id).unwrap();
        let payloads = [
            Payload::ServerCreate {
                name: "Amikos".into(),
                nonce,
            },
            Payload::MemberAdd { member: b.id },
            Payload::VoiceChannelCreate {
                channel: video,
                name: "Cámaras".into(),
            },
            Payload::ChannelVideo { channel: video },
            Payload::VoiceChannelCreate {
                channel: voz,
                name: "Voz".into(),
            },
            Payload::ChannelRename {
                channel: video,
                name: "Caras".into(),
            },
            Payload::ChannelOrder {
                channels: vec![voz, video],
            },
        ];
        for (i, payload) in payloads.into_iter().enumerate() {
            let (event, applied) = a
                .store
                .append(&a.sk, &a.pq, log, payload, 10 + i as u64)
                .unwrap();
            assert!(applied.effective);
            // Beto tiene una versión que no conoce los canales de vídeo.
            let mut event = Event::verify(event.raw).unwrap();
            let newer = matches!(event.body.payload, Payload::ChannelVideo { .. });
            if newer {
                event.body.payload = Payload::Unknown;
            }
            let Ingest::Applied(applied) = b.store.ingest(&event, &b.id, 50).unwrap() else {
                panic!("debía guardarse");
            };
            assert_eq!(applied.unknown, newer);
        }
        let list = |store: &Store| -> Vec<(String, &str)> {
            let channels = store.channels(&log).unwrap();
            channels.into_iter().map(|c| (c.name, c.kind)).collect()
        };
        let now = [("Voz".to_string(), "voice"), ("Caras".to_string(), "video")];
        assert_eq!(list(&a.store), now);
        // Para Beto es uno de voz, con su nombre y su sitio, y puede entrar.
        let before = [("Voz".to_string(), "voice"), ("Caras".to_string(), "voice")];
        assert_eq!(list(&b.store), before);
        assert!(b.store.is_voice_channel(&log, &video).unwrap());

        // Al actualizar, la base recibe la columna y el canal pasa a vídeo.
        b.store
            .db
            .execute_batch("ALTER TABLE channels DROP COLUMN video;")
            .unwrap();
        let Peer { store, dir, id, .. } = b;
        drop(store);
        let mut store = Store::open(&dir.path().join("t.db"), None).unwrap();
        assert_eq!(list(&store), before);
        store.retry_unknown(&id, 60).unwrap();
        assert_eq!(list(&store), now);
        assert!(!store.has_unknown().unwrap());

        // Un canal de texto no se convierte, ni nadie sin permiso lo hace.
        let texto = [3u8; 16];
        let create = Payload::ChannelCreate {
            channel: texto,
            name: "general".into(),
        };
        a.store.append(&a.sk, &a.pq, log, create, 70).unwrap();
        let (_, applied) = a
            .store
            .append(&a.sk, &a.pq, log, Payload::ChannelVideo { channel: texto }, 71)
            .unwrap();
        assert!(!applied.effective);
        assert_eq!(a.store.channels(&log).unwrap()[2].kind, "text");
    }

    #[test]
    fn una_skill_es_un_articulo_para_una_version_anterior() {
        let (mut a, mut b) = (peer(), peer());
        let nonce = [6u8; 16];
        let log = server_log_id(&a.id, &nonce);
        let channel = [1u8; 16];
        b.store.add_pending_join(&log, &[0u8; 16], &a.id).unwrap();
        // Lo que escribe Ana le llega a Beto, que no conoce las skills: lo
        // que hay dentro de lo cifrado no lo sabe leer.
        let send = |a: &mut Peer, b: &mut Peer, payload: Payload, ts: u64| -> Id32 {
            let newer = matches!(payload, Payload::WikiSkill { .. });
            let (event, applied) = a.store.append(&a.sk, &a.pq, log, payload, ts).unwrap();
            assert!(applied.effective);
            if let Some(key) = applied.new_epoch {
                b.store.add_epoch(&log, &key, ts).unwrap();
            }
            let mut event = Event::verify(event.raw).unwrap();
            if newer {
                event.body.payload = Payload::Unknown;
            }
            let Ingest::Applied(applied) = b.store.ingest(&event, &b.id, 90).unwrap() else {
                panic!("debía guardarse");
            };
            assert_eq!(applied.unknown, newer);
            event.id
        };
        let name = "Amikos".to_string();
        send(&mut a, &mut b, Payload::ServerCreate { name, nonce }, 10);
        let member = b.id;
        send(&mut a, &mut b, Payload::MemberAdd { member }, 11);
        let name = "general".to_string();
        send(&mut a, &mut b, Payload::ChannelCreate { channel, name }, 12);
        let add = |title: &str, body: &str| Payload::WikiAdd {
            channel,
            title: title.into(),
            body: body.into(),
        };
        let skill = |target: Id32, lead: &str, trail: &str| Payload::WikiSkill {
            target,
            lead: lead.into(),
            trail: trail.into(),
        };
        let article = send(&mut a, &mut b, add("Normas", "Sé amable."), 13);
        let target = send(&mut a, &mut b, add("Revisar", "uno"), 14);
        send(&mut a, &mut b, skill(target, "\n", "  \n"), 15);
        let edit = Payload::WikiEdit {
            target,
            title: "Revisar".into(),
            body: "dos".into(),
        };
        send(&mut a, &mut b, edit, 16);
        send(&mut a, &mut b, skill(target, "", "\n"), 17);

        let seen = |store: &Store, id: &Id32| {
            let view = store.wiki_article(&log, id, &[0u8; 32]).unwrap().unwrap();
            (view.kind, view.body)
        };
        assert_eq!(seen(&a.store, &target), ("skill", "dos\n".into()));
        assert_eq!(seen(&b.store, &target), ("article", "dos".into()));

        // Al actualizar, la base recibe las columnas y la skill lo es.
        b.store
            .db
            .execute_batch(
                "ALTER TABLE wiki DROP COLUMN skill;
                 ALTER TABLE wiki DROP COLUMN lead;
                 ALTER TABLE wiki DROP COLUMN trail;",
            )
            .unwrap();
        let Peer { store, dir, id, .. } = b;
        drop(store);
        let mut store = Store::open(&dir.path().join("t.db"), None).unwrap();
        assert_eq!(seen(&store, &target), ("article", "dos".into()));
        store.retry_unknown(&id, 95).unwrap();
        assert!(!store.has_unknown().unwrap());
        assert_eq!(seen(&store, &target), ("skill", "dos\n".into()));
        // Lo que ya era un artículo lo sigue siendo.
        assert_eq!(seen(&store, &article), ("article", "Sé amable.".into()));
        // Alrededor del texto no caben más que espacios.
        let (_, applied) = a
            .store
            .append(&a.sk, &a.pq, log, skill(target, "cuela", ""), 18)
            .unwrap();
        assert!(!applied.effective);
        // Nadie convierte en skill lo de otro.
        let sneaky = apply_content(
            &a.store.db.transaction().unwrap(),
            &log,
            &id,
            &[9u8; 32],
            &skill(article, "", ""),
            true,
            19,
        );
        assert!(matches!(sneaky, Ok(Outcome::Ignored)));
    }

    /// Los borradores como (sitio, texto), para comparar.
    fn drafts_of(store: &Store) -> Vec<(Option<String>, Option<String>, Option<String>, Option<String>, String)> {
        store
            .drafts()
            .unwrap()
            .into_iter()
            .map(|d| (d.chat, d.channel, d.thread, d.kind, d.text))
            .collect()
    }

    #[test]
    fn cada_borrador_tiene_su_sitio() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("t.db");
        let key = [9u8; 32];
        let mut store = Store::open(&path, Some(&key)).unwrap();
        let me = *store.secret_key().unwrap().public().as_bytes();
        let log = store.ensure_dm(&me, &[2u8; 32], 1).unwrap();
        // Mensajes de los que cuelgan conversaciones.
        for id in [[3u8; 32], [4u8; 32]] {
            store
                .db
                .execute(
                    "INSERT INTO messages(id, log, channel, author, ts, text)
                     VALUES(?1, ?2, ?3, ?4, 1, 'raíz')",
                    params![id, log, DM_CHANNEL, me],
                )
                .unwrap();
        }
        // Todas las combinaciones: ninguna pisa a otra.
        let mut places = vec![DraftPlace { kind: Some("profile"), ..Default::default() }];
        for channel in [None, Some([1u8; 16]), Some([5u8; 16])] {
            for thread in [None, Some([3u8; 32]), Some([4u8; 32])] {
                for kind in [None, Some("skill"), Some("article")] {
                    places.push(DraftPlace { log: Some(log), channel, thread, kind });
                }
            }
        }
        // Un chat con el que aún no se ha hablado.
        places.push(DraftPlace { log: Some([8u8; 32]), ..Default::default() });
        for round in ["uno", "secreto"] {
            for (n, place) in places.iter().enumerate() {
                let text = format!("{round} {n}");
                store.set_draft(place, &text, n as u32, Some(&[7u8; 32])).unwrap();
            }
            let saved = store.drafts().unwrap();
            assert_eq!(saved.len(), places.len());
            for (n, (d, p)) in saved.iter().zip(&places).enumerate() {
                assert_eq!(d.chat, p.log.map(|id| hex(&id)));
                assert_eq!(d.channel, p.channel.map(|id| hex(&id)));
                assert_eq!(d.thread, p.thread.map(|id| hex(&id)));
                assert_eq!(d.kind.as_deref(), p.kind);
                assert_eq!((d.text.clone(), d.caret), (format!("{round} {n}"), n as u32));
                assert_eq!(d.reply_to, Some(hex(&[7u8; 32])));
            }
        }
        // Al sustituirlo también cambia a qué responde.
        store.set_draft(&places[1], "sin respuesta", 0, None).unwrap();
        assert_eq!(store.drafts().unwrap()[1].reply_to, None);
        // Sin texto desaparece el suyo y ninguno más.
        store.set_draft(&places[0], "", 0, None).unwrap();
        store.set_draft(&places[5], "", 3, Some(&[7u8; 32])).unwrap();
        store.set_draft(&places[5], "", 0, None).unwrap();
        let saved = drafts_of(&store);
        assert_eq!(saved.len(), places.len() - 2);
        assert!(saved.iter().all(|d| d.4 != "secreto 0" && d.4 != "secreto 5"));
        // No son eventos: no hay nada que firmar ni que enviar.
        let events: i64 = store
            .db
            .query_row("SELECT COUNT(*) FROM events", [], |r| r.get(0))
            .unwrap();
        assert_eq!(events, 0);
        // Siguen al volver a abrir, y en el disco no se leen.
        drop(store);
        for file in std::fs::read_dir(dir.path()).unwrap() {
            assert!(!contains(&std::fs::read(file.unwrap().path()).unwrap(), b"secreto"));
        }
        assert_eq!(drafts_of(&Store::open(&path, Some(&key)).unwrap()), saved);
    }

    #[test]
    fn una_base_sin_borradores_se_abre_con_todo() {
        let mut a = peer();
        let log = a.store.ensure_dm(&a.id, &[2u8; 32], 1).unwrap();
        a.store.append(&a.sk, &a.pq, log, message("hola"), 10).unwrap();
        a.store.set_setting("x", Some("y")).unwrap();
        a.store.db.execute_batch("DROP TABLE drafts").unwrap();
        let Peer { store, dir, id, .. } = a;
        drop(store);
        let mut store = Store::open(&dir.path().join("t.db"), None).unwrap();
        assert_eq!(*store.secret_key().unwrap().public().as_bytes(), id);
        assert_eq!(store.setting("x").unwrap().as_deref(), Some("y"));
        let messages = store.messages(&log, &DM_CHANNEL, &id, None, 10).unwrap();
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].text, "hola");
        assert!(store.drafts().unwrap().is_empty());
        let place = DraftPlace { log: Some(log), ..Default::default() };
        store.set_draft(&place, "a medias", 3, None).unwrap();
        assert_eq!(drafts_of(&store).len(), 1);
    }
}
