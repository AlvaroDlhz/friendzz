//! Mensajes que dos nodos intercambian por una conexión.
//!
//! Cada conexión usa un único stream bidireccional. Tras acordar claves
//! (`handshake`), todo son tramas `longitud (u32 BE) + cifrado(postcard(Msg))`.
//! El protocolo es simétrico.

use iroh::{
    EndpointAddr,
    endpoint::{RecvStream, SendStream},
};
use serde::{Deserialize, Serialize};

use crate::{
    account::SignedClaim,
    crypto::{self, Key, Stream},
    error::{Error, Result},
    event::{AuthorId, ChannelId, DeviceId, DeviceProfile, EpochId, Id32, SignedEvent, SignedProfile},
};

pub const ALPN: &[u8] = b"friendzz/1";

/// Versión del protocolo que habla este programa. Sube en uno cada vez que
/// se añade un mensaje o un tipo de evento, para que quien se quedó atrás
/// sepa que le conviene actualizar.
pub const PROTO_VERSION: u32 = 8;
/// Primera versión que sabe recibir vídeo.
pub const VIDEO_VERSION: u32 = 2;
/// Primera versión que entiende a qué juega cada uno.
pub const ACTIVITY_VERSION: u32 = 3;
/// Primera versión que sabe recibir la pantalla de otro.
pub const SCREEN_VERSION: u32 = 4;

/// Primera versión que entiende de quién es cada equipo.
pub const CLAIMS_VERSION: u32 = 6;
/// Primera versión que recibe claves de los registros donde alguien ha
/// cambiado de equipos.
pub const KEYS_VERSION: u32 = 7;

const MAX_FRAME: usize = 8 * 1024 * 1024;
/// Tamaño orientativo de cada lote de eventos al sincronizar.
pub const BATCH_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogClock {
    pub log: Id32,
    /// Último número de secuencia que tengo de cada autor.
    pub clock: Vec<(AuthorId, u64)>,
}

/// Los mensajes nuevos se añaden siempre al final, justo antes de `Unknown`,
/// y los que ya existen no cambian nunca (tampoco los tipos que llevan
/// dentro): una versión anterior ignora lo que no conoce y sigue hablando.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Msg {
    /// Primera trama: cómo alcanzarme la próxima vez.
    Hello {
        addr: EndpointAddr,
    },
    Profiles(Vec<SignedProfile>),
    /// Direcciones de otros miembros de los servidores que compartimos.
    Addrs(Vec<EndpointAddr>),
    /// Qué tengo de cada registro. Con `full`, los registros compartidos que
    /// no aparecen son registros que no tengo en absoluto.
    Summary {
        full: bool,
        logs: Vec<LogClock>,
    },
    /// Respuesta a un `Summary`: eventos que al otro le faltan.
    Events(Vec<SignedEvent>),
    /// Evento recién creado o recién recibido, difundido en vivo.
    Push(SignedEvent),
    Join {
        server: Id32,
        token: [u8; 16],
    },
    JoinDenied {
        server: Id32,
    },
    /// Pide imágenes (fotos de perfil o iconos) por su huella.
    BlobRequest(Vec<Id32>),
    /// Una imagen pedida; quien la recibe comprueba su huella.
    Blob(Vec<u8>),
    /// Pide los perfiles de unos usuarios, para poder comprobar sus firmas.
    ProfileRequest(Vec<Id32>),
    /// Pide claves de épocas de un registro que no puedo descifrar.
    KeyRequest {
        log: Id32,
        epochs: Vec<EpochId>,
    },
    /// Claves de épocas de un registro. Solo se envían a sus miembros, por
    /// este canal ya cifrado; nunca se guardan en el registro.
    Keys {
        log: Id32,
        keys: Vec<Key>,
    },
    /// Pide un tramo de un archivo adjunto cifrado, desde `offset`.
    FileRequest {
        id: Id32,
        offset: u64,
    },
    FileChunk {
        id: Id32,
        offset: u64,
        data: Vec<u8>,
    },
    /// No tengo ese archivo, o no te corresponde.
    FileMissing(Id32),
    /// En qué canal de voz estoy (`None`: en ninguno). No se guarda: vale
    /// mientras dure la conexión.
    VoiceState {
        server: Id32,
        channel: Option<ChannelId>,
        muted: bool,
        deafened: bool,
    },
    /// Qué versión del protocolo hablo; se envía al conectar.
    Version(u32),
    /// Algo pasajero del tablero de un canal: dónde tengo el cursor, qué
    /// estoy dibujando. No se guarda; solo lo interpreta la interfaz.
    BoardLive {
        log: Id32,
        channel: ChannelId,
        data: String,
    },
    /// A qué estoy jugando y desde cuándo, o que ya no juego a nada. No se
    /// guarda: vale mientras dure la conexión.
    Activity { game: Option<String>, since: u64 },
    /// Mis invitaciones a un servidor que siguen valiendo, para el equipo
    /// que lo aloja: así deja entrar a mis invitados aunque yo no esté. Van
    /// todas cada vez; las que falten dejan de valer. De cada una, su
    /// contraseña, cuándo caduca y cuántas veces sirve.
    Invites {
        server: Id32,
        invites: Vec<([u8; 16], Option<u64>, Option<u32>)>,
    },
    /// Pide claves de contenidos reservados de un registro (`Private`) que
    /// tengo guardados sin poder leer.
    SecretRequest {
        log: Id32,
        ids: Vec<EpochId>,
    },
    /// Claves de contenidos reservados. Solo se envían a las personas a las
    /// que van dirigidos, por este canal ya cifrado.
    Secrets {
        log: Id32,
        keys: Vec<Key>,
    },
    /// Qué equipos son de cada persona: declaraciones firmadas de quienes
    /// comparten algo con quien las recibe.
    Claims(Vec<SignedClaim>),
    /// De qué persona soy, si no soy su primer equipo: su principal y mi
    /// certificado. Va antes que `Version`, una sola vez; sin él, la persona
    /// es la de la clave con la que conecto.
    Iam {
        person: Id32,
        root: SignedClaim,
        device: SignedClaim,
    },
    /// Perfiles de quien tiene más de un equipo. Van detrás de las
    /// declaraciones: sin saber de quién es cada equipo no se guardan.
    DeviceProfiles(Vec<DeviceProfile>),
    /// Mensaje de una versión más nueva que esta. No viaja: es como se lee
    /// aquí uno que no se entiende.
    #[serde(skip)]
    Unknown,
}

/// Escribe una trama `longitud (u32 BE) + bytes`.
pub async fn write_frame(send: &mut SendStream, bytes: &[u8]) -> Result<()> {
    let len = (bytes.len() as u32).to_be_bytes();
    send.write_all(&len)
        .await
        .map_err(|e| Error::Net(e.to_string()))?;
    send.write_all(bytes)
        .await
        .map_err(|e| Error::Net(e.to_string()))?;
    Ok(())
}

/// Lee la siguiente trama. Devuelve `None` cuando el otro lado cierra.
pub async fn read_frame(recv: &mut RecvStream) -> Result<Option<Vec<u8>>> {
    let mut len = [0u8; 4];
    if recv.read_exact(&mut len).await.is_err() {
        return Ok(None);
    }
    let len = u32::from_be_bytes(len) as usize;
    if len > MAX_FRAME {
        return Err(Error::Net("trama demasiado grande".into()));
    }
    let mut buf = vec![0u8; len];
    recv.read_exact(&mut buf)
        .await
        .map_err(|e| Error::Net(e.to_string()))?;
    Ok(Some(buf))
}

/// Envía un mensaje cifrado con la clave de este sentido del canal.
pub async fn write_msg(send: &mut SendStream, cipher: &mut Stream, msg: &Msg) -> Result<()> {
    let bytes = postcard::to_stdvec(msg).map_err(|e| Error::Net(e.to_string()))?;
    write_frame(send, &cipher.seal(&bytes)).await
}

/// Lee y descifra el siguiente mensaje. Devuelve `None` cuando el otro lado
/// cierra, y `Msg::Unknown` si el mensaje es auténtico pero no se entiende.
pub async fn read_msg(recv: &mut RecvStream, cipher: &mut Stream) -> Result<Option<Msg>> {
    let Some(frame) = read_frame(recv).await? else {
        return Ok(None);
    };
    let bytes = cipher
        .open(&frame)
        .ok_or_else(|| Error::Net("trama que no se pudo descifrar".into()))?;
    Ok(Some(postcard::from_bytes(&bytes).unwrap_or(Msg::Unknown)))
}

/// Acuerda las claves del canal sobre un stream recién abierto, con un
/// intercambio híbrido X25519 + ML-KEM-768 de claves de un solo uso. Va por
/// dentro del TLS de iroh, que ya autentica a los dos extremos: así, quien
/// grabe hoy el tráfico no podrá leerlo aunque algún día rompa el TLS con
/// un ordenador cuántico. Devuelve los cifradores de `(envío, recepción)`.
pub async fn handshake(
    send: &mut SendStream,
    recv: &mut RecvStream,
    dialer: bool,
    me: &DeviceId,
    peer: &DeviceId,
) -> Result<Channel> {
    let bad = || Error::Net("acuerdo de claves no válido".into());
    let (from, to) = if dialer { (me, peer) } else { (peer, me) };
    let mut context = b"friendzz canal v1".to_vec();
    context.extend_from_slice(&from.0);
    context.extend_from_slice(&to.0);

    let key = if dialer {
        let (secret, public) = crypto::kem_generate();
        write_frame(send, &public).await?;
        let ct = read_frame(recv).await?.ok_or_else(bad)?;
        crypto::kem_decap(&secret, &ct, &context).ok_or_else(bad)?
    } else {
        let public = read_frame(recv).await?.ok_or_else(bad)?;
        let (ct, key) = crypto::kem_encap(&public, &context).ok_or_else(bad)?;
        write_frame(send, &ct).await?;
        key
    };
    let caller = Stream::new(crypto::derive("friendzz canal v1: quien llama", &key));
    let callee = Stream::new(crypto::derive("friendzz canal v1: quien recibe", &key));
    let voice_caller = crypto::derive("friendzz voz v1: quien llama", &key);
    let voice_callee = crypto::derive("friendzz voz v1: quien recibe", &key);
    Ok(if dialer {
        Channel {
            seal: caller,
            open: callee,
            voice_tx: voice_caller,
            voice_rx: voice_callee,
        }
    } else {
        Channel {
            seal: callee,
            open: caller,
            voice_tx: voice_callee,
            voice_rx: voice_caller,
        }
    })
}

/// Claves de una conexión, una por sentido: las de los mensajes y las de
/// los paquetes de voz.
pub struct Channel {
    pub seal: Stream,
    pub open: Stream,
    pub voice_tx: Key,
    pub voice_rx: Key,
}
