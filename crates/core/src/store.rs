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
        ChannelId, DM_CHANNEL, EpochId, Event, EventBody, Id32, Payload, STATUS_INVISIBLE,
        SignedEvent, SignedProfile, decode_body, dm_log_id, epoch_id, hex, open_payload,
        pq_sign_event, seal_payload, server_log_id, status_name, valid_emoji, valid_name,
        valid_text,
    },
    files::{FileRef, FileStore, thumb_mime},
    proto::LogClock,
    views::{
        ChannelView, ContactView, FileView, MemberView, MessageView, ReactionView, ReplyView,
        ServerView,
    },
};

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
    icon BLOB
);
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
    file_id BLOB
);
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
    log BLOB NOT NULL
);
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

/// Resultado de aplicar un evento de mensajería.
enum Outcome {
    Applied,
    /// No era válido o no cambió nada.
    Ignored,
    /// El mensaje al que se refiere no está.
    NoTarget,
    /// Falta algo anterior, como el canal.
    NotReady,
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

#[derive(Debug, Clone)]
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
pub fn has_encrypted_db(dir: &Path) -> Result<bool> {
    let path = dir.join("friendzz.db");
    Ok(path.exists() && std::fs::metadata(&path)?.len() > 0 && !is_plain_db(&path)?)
}

impl Store {
    /// Abre la base. Con `key` queda cifrada en disco (SQLCipher); una base
    /// anterior sin cifrar se convierte en el momento.
    pub fn open(path: &Path, key: Option<&Key>) -> Result<Self> {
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
        db.pragma_update(None, "journal_mode", "WAL")?;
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
        db.execute_batch(
            "CREATE INDEX IF NOT EXISTS messages_file ON messages(file_id) WHERE file_id IS NOT NULL",
        )?;
        Ok(Store { db, files: None })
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
        Ok(None)
    }

    /// Huellas de todos los adjuntos que algún mensaje usa.
    pub fn file_ids(&self) -> Result<HashSet<Id32>> {
        let mut q = self
            .db
            .prepare("SELECT file_id FROM messages WHERE file_id IS NOT NULL")?;
        let ids = q
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(ids)
    }

    /// Adjuntos recientes de un registro que deberían descargarse solos y
    /// aún no están.
    pub fn wanted_files(&self, log: &Id32) -> Result<Vec<Id32>> {
        let Some(files) = &self.files else {
            return Ok(Vec::new());
        };
        let mut q = self.db.prepare(
            "SELECT file FROM messages WHERE log = ?1 AND file IS NOT NULL
             ORDER BY ts DESC LIMIT 200",
        )?;
        let rows = q.query_map([log], |r| r.get::<_, Vec<u8>>(0))?;
        let mut out = Vec::new();
        for row in rows {
            if let Ok(file) = postcard::from_bytes::<FileRef>(&row?)
                && file.auto_download()
                && !files.has(&file.id)
            {
                out.push(file.id);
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
                    match apply_content(&tx, &b.log, &b.author, &id, &content, info.is_server, ts)?
                    {
                        Outcome::Applied => {
                            b.payload = content;
                            out.push((id, b));
                        }
                        Outcome::NoTarget if blocked => done = false,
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

    pub fn create_invite(&mut self, log: &Id32, token: &[u8; 16]) -> Result<()> {
        self.db.execute(
            "INSERT INTO invites(token, log) VALUES(?1, ?2)",
            params![token, log],
        )?;
        Ok(())
    }

    pub fn invite_ok(&self, log: &Id32, token: &[u8; 16]) -> Result<bool> {
        Ok(self
            .db
            .query_row(
                "SELECT 1 FROM invites WHERE token = ?1 AND log = ?2",
                params![token, log],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    pub fn add_pending_join(&mut self, log: &Id32, token: &[u8; 16], inviter: &Id32) -> Result<()> {
        ensure_peer(&self.db, inviter)?;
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

    pub fn contacts(&self, online: impl Fn(&Id32) -> bool) -> Result<Vec<ContactView>> {
        let mut q = self.db.prepare(&format!(
            "SELECT l.peer, l.id, p.name,
                    COALESCE((SELECT MAX(ts) FROM messages m WHERE m.log = l.id), l.created),
                    {avatar}, COALESCE(p.status, 0), COALESCE(p.status_text, '')
             FROM logs l LEFT JOIN peers p ON p.id = l.peer
             WHERE l.kind = 0
             ORDER BY 4 DESC",
            avatar = if_present("p.avatar")
        ))?;
        let rows = q.query_map([], |r| {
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
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn servers(&self, me: &Id32) -> Result<Vec<ServerView>> {
        let mut q = self.db.prepare(&format!(
            "SELECT id, name, owner, {icon} FROM logs WHERE kind = 1 ORDER BY created",
            icon = if_present("logs.icon")
        ))?;
        let rows = q.query_map([], |r| {
            let id: Id32 = r.get(0)?;
            let owner: Id32 = r.get(2)?;
            let icon: Option<Id32> = r.get(3)?;
            Ok(ServerView {
                id: hex(&id),
                name: r.get(1)?,
                is_owner: &owner == me,
                owner: hex(&owner),
                icon: icon.as_ref().map(|h| hex(h)),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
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
            .prepare("SELECT id, name, kind FROM channels WHERE log = ?1 ORDER BY created, id")?;
        let rows = q.query_map(params![log], |r| {
            let id: ChannelId = r.get(0)?;
            Ok(ChannelView {
                id: hex(&id),
                name: r.get(1)?,
                kind: if r.get::<_, i64>(2)? == CHANNEL_VOICE {
                    "voice"
                } else {
                    "text"
                },
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn is_voice_channel(&self, log: &Id32, channel: &ChannelId) -> Result<bool> {
        Ok(self
            .db
            .query_row(
                "SELECT 1 FROM channels WHERE log = ?1 AND id = ?2 AND kind = ?3",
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
                is_me: &id == me,
                id: hex(&id),
            })
        })?;
        let mut out: Vec<MemberView> = rows.collect::<rusqlite::Result<_>>()?;
        out.sort_by(|a, b| {
            (b.online, a.name.to_lowercase(), &a.id).cmp(&(a.online, b.name.to_lowercase(), &b.id))
        });
        Ok(out)
    }

    /// Los `limit` mensajes más recientes anteriores a `before`, del más
    /// antiguo al más nuevo.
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
             ORDER BY m.ts DESC, m.id DESC LIMIT ?4"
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
    fn finish_view(&self, row: MessageRow, me: &Id32) -> Result<MessageView> {
        let reply_to = match &row.reply_to {
            None => None,
            Some(target) => {
                let quoted: Option<(Id32, Option<String>, String)> = self
                    .db
                    .query_row(
                        "SELECT m.author, p.name, m.text, m.file
                         FROM messages m LEFT JOIN peers p ON p.id = m.author
                         WHERE m.log = ?1 AND m.id = ?2",
                        params![row.log, target],
                        |r| {
                            let text: String = r.get(2)?;
                            let file: Option<Vec<u8>> = r.get(3)?;
                            // De un adjunto sin texto se cita su nombre.
                            let text = match file {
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
        Ok(MessageView {
            id: hex(&row.id),
            author_name: row.name.unwrap_or_else(|| fallback_name(&row.author)),
            mine: &row.author == me,
            author: hex(&row.author),
            ts: row.ts,
            text: row.text,
            edited: row.edited,
            reply_to,
            reactions,
            file: row
                .file
                .and_then(|raw| postcard::from_bytes::<FileRef>(&raw).ok())
                .map(|f| FileView {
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
                }),
        })
    }
}

/// Longitud máxima del texto citado que se muestra en una respuesta.
const QUOTE_CHARS: usize = 140;

const MESSAGE_SELECT: &str =
    "SELECT m.id, m.log, m.author, p.name, m.ts, m.text, m.edited, m.reply_to, m.file
     FROM messages m LEFT JOIN peers p ON p.id = m.author";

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
    })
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
        match &b.payload {
            Payload::ServerCreate { .. } => effective = new_log,
            Payload::ChannelCreate { channel, name }
            | Payload::VoiceChannelCreate { channel, name } => {
                let kind = match b.payload {
                    Payload::VoiceChannelCreate { .. } => CHANNEL_VOICE,
                    _ => CHANNEL_TEXT,
                };
                if info.owner == Some(b.author) && valid_name(name) {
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
                effective = tx.execute(
                    "INSERT OR IGNORE INTO members(log, member) VALUES(?1, ?2)",
                    params![b.log, member],
                )? > 0;
            }
            _ => step = Some(content_step(tx, ev, true, ts)?),
        }
    } else {
        if &b.author != me && info.peer != Some(b.author) {
            return Ok(Effect::Stop(Ingest::Rejected));
        }
        step = Some(content_step(tx, ev, false, ts)?);
    }

    Ok(Effect::Go { effective, step })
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
fn content_step(tx: &Transaction, ev: &Event, is_server: bool, ts: u64) -> Result<Step> {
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
    Ok(
        match apply_content(tx, &b.log, &b.author, &ev.id, &payload, is_server, ts)? {
            Outcome::Applied => Step::Done {
                effective: true,
                content: sealed.then_some(payload),
            },
            Outcome::Ignored => ignored,
            Outcome::NotReady => Step::NotReady,
            // Puede referirse a un mensaje que aún no se pudo descifrar.
            Outcome::NoTarget if has_pending(tx, &b.log)? || has_unknown(tx, &b.log)? => {
                Step::Pending(None)
            }
            Outcome::NoTarget => ignored,
        },
    )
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
    let (channel, text, reply_to, file) = match payload {
        Payload::Message { channel, text } => (channel, text, None, None),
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
                 WHERE id = ?2 AND log = ?3 AND author = ?4",
                params![text, target, log, author],
            )?;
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
                tx.execute("DELETE FROM reactions WHERE message = ?1", params![target])?;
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
        _ => return Ok(Outcome::Ignored),
    };

    if is_server {
        let known = tx
            .query_row(
                "SELECT kind FROM channels WHERE log = ?1 AND id = ?2",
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
    // Con un adjunto, el texto puede faltar.
    let text_ok = match file {
        Some(file) => file.is_valid() && (text.is_empty() || valid_text(text)),
        None => valid_text(text),
    };
    if !text_ok {
        return Ok(Outcome::Ignored);
    }
    let raw = file.map(|f| postcard::to_stdvec(f).expect("serializar adjunto"));
    tx.execute(
        "INSERT OR IGNORE INTO messages(id, log, channel, author, ts, text, reply_to, file, file_id)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            id,
            log,
            channel,
            author,
            ts as i64,
            text,
            reply_to,
            raw,
            file.map(|f| f.id)
        ],
    )?;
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
}
