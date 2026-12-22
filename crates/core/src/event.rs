//! Eventos firmados: la unidad que se guarda y se sincroniza entre nodos.

use iroh::{PublicKey, SecretKey, Signature};
use serde::{Deserialize, Serialize};

use crate::{
    crypto::{self, Key, PqSigner},
    files::{FileRef, PackRef},
    links::LinkPreview,
};

pub type Id32 = [u8; 32];

/// Clave pública de un equipo: con la que firma y la que tiene en la red. Es
/// un tipo aparte, y no un `Id32`, para que confundir a la persona con uno de
/// sus equipos no compile. La del primero de cada persona es la que le da
/// nombre: `DeviceId::first_of`. Ocupa lo mismo que un `Id32` en la red y en
/// disco. No se puede guardar en la base sin escribir `.0`, para que se vea
/// qué columnas llevan un equipo.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DeviceId(pub [u8; 32]);

impl DeviceId {
    /// El equipo con el que nació la identidad de esa persona, que usa su
    /// misma clave.
    pub fn first_of(person: &Id32) -> DeviceId {
        DeviceId(*person)
    }
}

impl std::fmt::Debug for DeviceId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "equipo {}", data_encoding::HEXLOWER.encode(&self.0[..6]))
    }
}

/// Quién escribe un evento: una persona desde uno de sus equipos. Para el
/// primero es su clave, como siempre; para los demás sale de `By`. No es una
/// dirección de red: a un autor no se le puede llamar.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AuthorId(pub [u8; 32]);

impl AuthorId {
    /// Lo que escribe una persona desde su primer equipo.
    pub fn first_of(person: &Id32) -> AuthorId {
        AuthorId(*person)
    }
}

impl std::fmt::Debug for AuthorId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "autor {}", data_encoding::HEXLOWER.encode(&self.0[..6]))
    }
}

/// Quién firma un evento que no sale del primer equipo de su persona. Va en
/// la firma: de quién es no depende de lo que cada cual sepa.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct By {
    pub person: Id32,
    pub device: DeviceId,
    /// Huella de la clave post-cuántica del equipo.
    pub pin: Id32,
}

impl By {
    /// Un evento firmado por `person` desde `device`, o nada si es su primer
    /// equipo, que firma sin decirlo.
    pub fn new(person: &Id32, device: DeviceId, pq: &[u8]) -> Option<By> {
        (device != DeviceId::first_of(person)).then(|| By {
            person: *person,
            device,
            pin: pq_pin(pq),
        })
    }

    fn bytes(&self) -> Vec<u8> {
        [self.person, self.device.0, self.pin].concat()
    }

    pub fn author(&self) -> AuthorId {
        AuthorId(crypto::derive("friendzz autor v1", &self.bytes()))
    }

    /// Lo que va detrás de los 64 bytes de la firma.
    fn read(rest: &[u8]) -> Option<By> {
        let rest: &[u8; 96] = rest.try_into().ok()?;
        let part = |i: usize| -> Id32 { rest[i * 32..][..32].try_into().expect("32 bytes") };
        let by = By { person: part(0), device: DeviceId(part(1)), pin: part(2) };
        (by.person != by.device.0).then_some(by)
    }
}

pub type ChannelId = [u8; 16];
/// Identificador de una época de cifrado: se deriva de su clave.
pub type EpochId = [u8; 16];

/// Canal implícito de una conversación directa.
pub const DM_CHANNEL: ChannelId = [0; 16];
pub type BoardItemId = [u8; 16];
/// El tablero colaborativo, el único artefacto que hay por ahora.
pub const ARTIFACT_BOARD: &str = "board";
/// La lista de tareas de un canal de un servidor.
pub const ARTIFACT_TASKS: &str = "tasks";
/// Artefacto «calendario»: eventos con fecha, que lleva el dueño del servidor.
pub const ARTIFACT_CALENDAR: &str = "calendar";
pub const MAX_CALENDAR_TITLE_CHARS: usize = 120;
pub const MAX_CALENDAR_NOTE_CHARS: usize = 2000;
/// A cuántas personas se puede reservar un evento del calendario.
pub const MAX_CALENDAR_AUDIENCE: usize = 256;
/// Colores entre los que se elige el de un evento.
pub const CALENDAR_COLORS: u8 = 8;
/// Artefacto «wiki»: artículos que escriben los miembros y validan entre todos.
pub const ARTIFACT_WIKI: &str = "wiki";
/// Artefacto «conversor» de archivos. Convierte la interfaz de cada persona:
/// aquí solo se sabe que la pestaña está activada.
pub const ARTIFACT_CONVERTER: &str = "converter";
pub const MAX_WIKI_TITLE_CHARS: usize = 120;
pub const MAX_WIKI_BODY_CHARS: usize = 20_000;
/// Con cuántas validaciones de ventaja basta siempre, por grande que sea el
/// servidor.
pub const WIKI_VOTES_CAP: u32 = 10;
pub const MAX_TASK_TITLE_CHARS: usize = 200;
pub const MAX_TASK_NOTE_CHARS: usize = 2000;
pub const MAX_ARTIFACT_KIND: usize = 32;
/// Límites de un cambio en el tablero: elementos, tamaño de cada uno y total.
pub const MAX_BOARD_ITEMS: usize = 256;
pub const MAX_BOARD_ITEM_BYTES: usize = 48 * 1024;
pub const MAX_BOARD_BATCH_BYTES: usize = 160 * 1024;
/// Tamaño máximo de un aviso efímero del tablero (cursor, trazo a medias).
pub const MAX_BOARD_LIVE_BYTES: usize = 24 * 1024;

pub const MAX_TEXT_CHARS: usize = 4000;
/// Límites de una encuesta: opciones y largo de la pregunta y de cada opción.
pub const MIN_POLL_OPTIONS: usize = 2;
pub const MAX_POLL_OPTIONS: usize = 10;
pub const MAX_POLL_QUESTION_CHARS: usize = 300;
pub const MAX_POLL_OPTION_CHARS: usize = 100;
pub const MAX_NAME_CHARS: usize = 64;

const EVENT_DOMAIN: &[u8] = b"friendzz-event-v1";
/// Los que no firma el primer equipo de la persona.
const EVENT_BY_DOMAIN: &[u8] = b"friendzz-event-v2";
const PROFILE_DOMAIN: &[u8] = b"friendzz-profile-v1";
const PROFILE_AVATAR_DOMAIN: &[u8] = b"friendzz-profile-v2";
const PROFILE_STATUS_DOMAIN: &[u8] = b"friendzz-profile-v3";
const PROFILE_PQ_DOMAIN: &[u8] = b"friendzz-profile-v4";
/// El que firma un equipo de una persona que tiene varios.
const DEVICE_PROFILE_DOMAIN: &[u8] = b"friendzz-device-profile-v1";

/// Contenido de un evento. Las variantes nuevas se añaden siempre al final,
/// justo antes de `Unknown`, y las que ya existen no cambian nunca: así una
/// versión anterior sigue entendiendo todo lo que ya conocía.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Payload {
    /// Primer evento del registro de un servidor; lo firma su dueño.
    ServerCreate {
        name: String,
        nonce: [u8; 16],
    },
    ChannelCreate {
        channel: ChannelId,
        name: String,
    },
    MemberAdd {
        member: Id32,
    },
    Message {
        channel: ChannelId,
        text: String,
    },
    /// Mensaje que cita a otro del mismo registro.
    Reply {
        channel: ChannelId,
        text: String,
        reply_to: Id32,
    },
    /// Sustituye el texto de un mensaje propio.
    Edit {
        target: Id32,
        text: String,
    },
    /// Elimina un mensaje propio.
    Delete {
        target: Id32,
    },
    /// Pone (`on`) o quita una reacción a un mensaje.
    React {
        target: Id32,
        emoji: String,
        on: bool,
    },
    /// Cambia el nombre del servidor; solo su dueño.
    ServerRename {
        name: String,
    },
    /// Pone o quita el icono del servidor; solo su dueño.
    ServerIcon {
        icon: Option<Id32>,
    },
    /// Contenido (mensaje, respuesta, edición, borrado o reacción) cifrado
    /// con la clave de una época de su autor. Solo los miembros del registro
    /// reciben esa clave.
    Sealed {
        epoch: EpochId,
        data: Vec<u8>,
    },
    /// Mensaje con un archivo adjunto; el texto puede ir vacío.
    File {
        channel: ChannelId,
        text: String,
        reply_to: Option<Id32>,
        file: FileRef,
    },
    /// Crea un canal de voz; solo el dueño del servidor.
    VoiceChannelCreate {
        channel: ChannelId,
        name: String,
    },
    /// Activa un artefacto en un canal (por ahora solo `board`, el tablero).
    /// En un servidor, solo su dueño.
    ArtifactAdd {
        channel: ChannelId,
        kind: String,
    },
    /// Pone o sustituye elementos del tablero de un canal. Cada elemento es
    /// JSON que solo interpreta la interfaz; si dos personas cambian el
    /// mismo, queda el cambio más reciente.
    BoardPut {
        channel: ChannelId,
        items: Vec<(BoardItemId, String)>,
    },
    /// Quita elementos del tablero de un canal.
    BoardDel {
        channel: ChannelId,
        ids: Vec<BoardItemId>,
    },
    /// Vistas previas de los enlaces de un mensaje propio. Las saca quien
    /// lo envió, para que nadie más tenga que visitar esas páginas.
    Links {
        target: Id32,
        previews: Vec<LinkPreview>,
    },
    /// Un sticker: una imagen pequeña que se muestra sin globo, con el pack
    /// del que sale.
    Sticker {
        channel: ChannelId,
        reply_to: Option<Id32>,
        file: FileRef,
        pack: PackRef,
    },
    /// Cambia la descripción del servidor (vacía para quitarla); solo su
    /// dueño.
    ServerDescribe {
        text: String,
    },
    /// Cambia el nombre de un canal; solo el dueño del servidor.
    ChannelRename {
        channel: ChannelId,
        name: String,
    },
    /// Elimina un canal con todo lo que tenía; solo el dueño del servidor.
    /// Siempre queda al menos un canal de texto.
    ChannelDelete {
        channel: ChannelId,
    },
    /// Pone los canales en este orden; los que no estén van después. Solo
    /// el dueño del servidor.
    ChannelOrder {
        channels: Vec<ChannelId>,
    },
    /// Quien lo firma sale del servidor. Su dueño no puede.
    MemberLeave,
    /// Expulsa a un miembro; solo el dueño. Para volver necesita otra
    /// invitación.
    MemberRemove {
        member: Id32,
    },
    /// Nombra (`admin`) o cesa a un administrador; solo el dueño. Vale para
    /// los eventos del miembro posteriores a `seq`, el último que el dueño
    /// le conocía al firmarlo: así todos coinciden en qué hizo con permiso.
    MemberRole {
        member: Id32,
        admin: bool,
        seq: u64,
    },
    /// Quién puede invitar: cualquier miembro (`open`) o solo el dueño y
    /// los administradores. Lo cambian estos.
    InvitePolicy {
        open: bool,
    },
    /// Una encuesta: un mensaje con una pregunta y varias opciones a elegir.
    Poll {
        channel: ChannelId,
        question: String,
        options: Vec<String>,
        /// Si se puede elegir más de una opción.
        multiple: bool,
    },
    /// Mi voto en una encuesta: las opciones que elijo, por su posición.
    /// Sustituye al anterior; vacío lo retira.
    PollVote {
        target: Id32,
        options: Vec<u8>,
    },
    /// Cierra una encuesta propia: los votos posteriores no cuentan.
    PollClose {
        target: Id32,
    },
    /// Elimina un mensaje de cualquiera; el dueño y los administradores.
    /// Los mensajes del dueño solo los quita él.
    MessageRemove {
        target: Id32,
    },
    /// Veta (`on`) a alguien o le levanta el veto; solo el dueño. Quien
    /// está vetado sale del servidor y no vuelve ni con invitación.
    MemberBan {
        member: Id32,
        on: bool,
    },
    /// Silencia a un miembro hasta `until` (milisegundos Unix; 0 deja de
    /// silenciarlo): lo que escriba mientras tanto no cuenta. El dueño y
    /// los administradores; al dueño no se le silencia.
    MemberMute {
        member: Id32,
        until: u64,
    },
    /// Elimina el servidor para todos; solo su dueño.
    ServerDelete,
    /// El @ de quien lo firma, tal como lo eligió. Lo publica en cada
    /// registro en el que está; si dos miembros de un servidor coinciden,
    /// lo conserva quien lo tenía antes.
    Handle {
        handle: String,
    },
    /// A quién menciona un mensaje propio y en qué tramos de su texto.
    /// Sustituye a las menciones anteriores de ese mensaje.
    Mentions {
        target: Id32,
        items: Vec<Mention>,
    },
    /// El dueño pone el @ con el que se ve en su servidor a un miembro cuyo
    /// @ estaba repetido. Deja de valer cuando ese miembro elige otro.
    MemberHandle {
        member: Id32,
        handle: String,
    },
    /// Un mensaje dentro de la conversación que cuelga de otro (`root`),
    /// que no sale en el chat. Lo de dentro es un mensaje, una respuesta, un
    /// archivo o un sticker del mismo canal.
    Thread {
        root: Id32,
        inner: Box<Payload>,
    },
    /// El servidor se aloja en el equipo de `host`, o en ninguno. Lo decide
    /// el dueño, y hoy solo puede ser el suyo: ese equipo lo guarda entero y
    /// deja entrar a los invitados de cualquier miembro.
    ServerHost { host: Option<DeviceId> },
    /// Lo más que puede ocupar cada archivo que se envíe al servidor desde
    /// ahora. Lo decide el dueño.
    ServerFileLimit { bytes: u64 },
    /// Una tarea nueva en la lista de un canal, para `assignee`. Solo el
    /// dueño del servidor. El identificador del evento es el de la tarea, y
    /// de él cuelga su conversación, como de un mensaje.
    TaskAdd {
        channel: ChannelId,
        title: String,
        note: String,
        assignee: Id32,
    },
    /// Cambia el texto de una tarea; quien la creó.
    TaskEdit {
        target: Id32,
        title: String,
        note: String,
    },
    /// Pasa una tarea a otra persona; quien la creó.
    TaskAssign { target: Id32, assignee: Id32 },
    /// Marca una tarea como hecha o por hacer: quien la tiene asignada o
    /// quien la creó.
    TaskDone { target: Id32, done: bool },
    /// Quita una tarea y su conversación; quien la creó.
    TaskDelete { target: Id32 },
    /// Quién puede enviar archivos al servidor desde ahora: cualquier miembro
    /// (`open`) o solo el dueño y los administradores. Lo decide el dueño.
    ServerFilePolicy { open: bool },
    /// Pone o cambia un evento del calendario de un canal; solo el dueño del
    /// servidor. `id` lo elige él al crearlo y vale para los cambios. `start`
    /// y `end` son instantes (milisegundos Unix); con `all_day` son la
    /// medianoche UTC del primer y del último día. Con `audience`, el evento
    /// es solo para esas personas y viaja dentro de un `Private`.
    CalendarPut {
        channel: ChannelId,
        id: Id32,
        title: String,
        note: String,
        start: u64,
        end: u64,
        all_day: bool,
        color: u8,
        audience: Vec<Id32>,
    },
    /// Quita un evento del calendario; quien lo creó.
    CalendarDelete { id: Id32 },
    /// Contenido reservado a unas personas: va cifrado con una clave propia
    /// (`secret` la identifica) que solo ellas reciben, por el canal cifrado
    /// entre equipos. Los demás miembros lo guardan sin poder leerlo.
    Private { secret: EpochId, data: Vec<u8> },
    /// Un artículo nuevo en la wiki de un canal; cualquier miembro. El
    /// identificador del evento es el del artículo, y de él cuelga su
    /// conversación, como de un mensaje.
    WikiAdd {
        channel: ChannelId,
        title: String,
        body: String,
    },
    /// Cambia el texto de un artículo; quien lo escribió. Los votos que
    /// tenía dejan de contar: eran para el texto anterior.
    WikiEdit {
        target: Id32,
        title: String,
        body: String,
    },
    /// Lo que opina un miembro de un artículo: 1 lo valida, -1 lo marca como
    /// falso y 0 retira lo dicho. `rev` es la hora del texto que leyó: solo
    /// cuenta mientras el artículo siga siendo ese.
    WikiVote { target: Id32, rev: u64, vote: i8 },
    /// Quita un artículo y su conversación: quien lo escribió, el dueño del
    /// servidor o un administrador.
    WikiDelete { target: Id32 },
    /// Hace de vídeo un canal de voz: el mismo canal, pensado para entrar
    /// con cámara. Va justo detrás de su `VoiceChannelCreate`, así una
    /// versión anterior lo ve como uno de voz y puede entrar igual. El
    /// dueño y los administradores.
    ChannelVideo { channel: ChannelId },
    /// Hace skill un artículo propio de la wiki: un documento `.md` que se
    /// guarda exacto. Va detrás de su `WikiAdd`, que una versión anterior ve
    /// como un artículo más. Como esa solo admite textos sin espacios en los
    /// extremos, los de la skill van aquí, y se repite si cambian al editar.
    WikiSkill {
        target: Id32,
        lead: String,
        trail: String,
    },
    /// Reservado: aquí estuvo `MemberRoles`, que no llegó a publicarse. Ocupa
    /// su número para que no lo tome otro tipo: un perfil de pruebas que lo
    /// usó lo leería como ese otro. No se crea nunca y no tiene efecto.
    Reserved,
    /// La declaración `Root` del dueño, firmada como las de la cuenta
    /// (`SignedClaim` en postcard). La escribe una vez en cada servidor suyo
    /// al apuntar sus palabras: desde ahí borrar y ceder piden las palabras.
    OwnerRoot { claim: Vec<u8> },
    /// El dueño propone cederlo a `to`; con `None` retira la propuesta.
    OwnerOffer { to: Option<Id32> },
    /// Quien recibe la propuesta la acepta con su propia declaración `Root`,
    /// o se retira con `None`.
    OwnerAnswer { offer: Id32, claim: Option<Vec<u8>> },
    /// Lo que decide el dueño con sus palabras: borrar o ceder. Lo firma su
    /// principal (`account::ServerAct`).
    ServerAct { body: Vec<u8>, sig: Vec<u8>, pq_sig: Vec<u8> },
    /// Fija, con la lista de quien la firma, hasta dónde cuenta lo de
    /// `member`, que está fuera por `order`: una orden sin lista (de la
    /// versión anterior) que solo lo sabía por la hora. No saca ni deja
    /// entrar a nadie: lo decide `order`, y un alta que no conocía esta
    /// orden sigue valiendo. Solo el dueño, al volver a firmar lo de la
    /// versión anterior (`Store::resign_stale`).
    MemberSeal { member: Id32, order: Id32 },
    /// Contenido de una versión más nueva que esta. No viaja ni se crea: es
    /// como se ve aquí un evento que no se sabe leer. Se guarda tal cual
    /// llegó y se vuelve a intentar al actualizar.
    #[serde(skip)]
    Unknown,
}

impl Payload {
    /// Variantes de mensajería, las que viajan cifradas dentro de `Sealed`.
    pub fn is_content(&self) -> bool {
        matches!(
            self,
            Payload::Message { .. }
                | Payload::Reply { .. }
                | Payload::Edit { .. }
                | Payload::Delete { .. }
                | Payload::React { .. }
                | Payload::File { .. }
                | Payload::ArtifactAdd { .. }
                | Payload::BoardPut { .. }
                | Payload::BoardDel { .. }
                | Payload::Links { .. }
                | Payload::Sticker { .. }
                | Payload::Poll { .. }
                | Payload::PollVote { .. }
                | Payload::PollClose { .. }
                | Payload::Handle { .. }
                | Payload::Mentions { .. }
                | Payload::Thread { .. }
                | Payload::TaskAdd { .. }
                | Payload::TaskEdit { .. }
                | Payload::TaskAssign { .. }
                | Payload::TaskDone { .. }
                | Payload::TaskDelete { .. }
                | Payload::CalendarPut { .. }
                | Payload::CalendarDelete { .. }
                | Payload::Private { .. }
                | Payload::WikiAdd { .. }
                | Payload::WikiEdit { .. }
                | Payload::WikiVote { .. }
                | Payload::WikiDelete { .. }
                | Payload::WikiSkill { .. }
        )
    }

    /// El mensaje en sí, esté o no dentro de una conversación.
    pub fn flat(&self) -> &Payload {
        match self {
            Payload::Thread { inner, .. } => inner,
            other => other,
        }
    }
}

/// Una mención dentro del texto de un mensaje.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mention {
    /// Dónde empieza y cuánto ocupa, en unidades UTF-16 del texto.
    pub start: u16,
    pub len: u16,
    /// A quién; `None` es a todos los del canal.
    pub who: Option<Id32>,
}

pub fn epoch_id(key: &Key) -> EpochId {
    let hash = crypto::derive("friendzz época v1", key);
    hash[..16].try_into().expect("16 bytes")
}

/// Datos que atan un contenido cifrado a su sitio exacto en el registro.
fn seal_aad(log: &Id32, author: &AuthorId, seq: u64) -> Vec<u8> {
    let mut aad = Vec::with_capacity(72);
    aad.extend_from_slice(log);
    aad.extend_from_slice(&author.0);
    aad.extend_from_slice(&seq.to_le_bytes());
    aad
}

pub fn seal_payload(key: &Key, log: &Id32, author: &AuthorId, seq: u64, payload: &Payload) -> Payload {
    let plain = postcard::to_stdvec(payload).expect("serializar contenido");
    Payload::Sealed {
        epoch: epoch_id(key),
        data: crypto::seal(key, &seal_aad(log, author, seq), &plain),
    }
}

/// Datos que atan un contenido reservado a su registro y a la persona. No
/// llevan el número del evento, que al cifrarlo aún no se sabe.
fn private_aad(log: &Id32, author: &Id32) -> Vec<u8> {
    let mut aad = Vec::with_capacity(84);
    aad.extend_from_slice(b"friendzz reservado v1");
    aad.extend_from_slice(log);
    aad.extend_from_slice(author);
    aad
}

/// Cifra un contenido para quienes tengan `key`, dentro de un `Private`.
pub fn seal_private(key: &Key, log: &Id32, author: &Id32, payload: &Payload) -> Payload {
    let plain = postcard::to_stdvec(payload).expect("serializar contenido");
    Payload::Private {
        secret: epoch_id(key),
        data: crypto::seal(key, &private_aad(log, author), &plain),
    }
}

/// Abre un contenido reservado. `None` si la clave no corresponde, si se
/// alteró o si lo de dentro no se entiende o es otro `Private`.
pub fn open_private(key: &Key, log: &Id32, author: &Id32, data: &[u8]) -> Option<Payload> {
    let plain = crypto::open(key, &private_aad(log, author), data)?;
    postcard::from_bytes::<Payload>(&plain)
        .ok()
        .filter(|p| p.is_content() && !matches!(p, Payload::Private { .. }))
}

/// Descifra un contenido. Devuelve `None` si la clave no corresponde, si se
/// alteró o si dentro no hay un evento de mensajería, y `Payload::Unknown`
/// si lo que hay dentro es de una versión más nueva.
pub fn open_payload(
    key: &Key,
    log: &Id32,
    author: &AuthorId,
    seq: u64,
    data: &[u8],
) -> Option<Payload> {
    let plain = crypto::open(key, &seal_aad(log, author, seq), data)?;
    match postcard::from_bytes::<Payload>(&plain) {
        Ok(payload) => payload.is_content().then_some(payload),
        Err(_) => Some(Payload::Unknown),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventBody {
    pub log: Id32,
    /// Quién lo escribe y desde qué equipo.
    pub author: AuthorId,
    /// Numeración por autor dentro del registro, empezando en 1 y sin huecos.
    pub seq: u64,
    /// Milisegundos Unix según el reloj del autor.
    pub ts: u64,
    pub payload: Payload,
}

/// Cabecera de un evento: lo que precede al contenido.
#[derive(Deserialize)]
struct EventHeader {
    log: Id32,
    author: AuthorId,
    seq: u64,
    ts: u64,
}

/// Decodifica un evento. Si la cabecera se entiende pero el contenido no,
/// es de una versión más nueva: se acepta con contenido desconocido para
/// que la numeración de su autor siga avanzando.
pub fn decode_body(bytes: &[u8]) -> Option<EventBody> {
    if let Ok(body) = postcard::from_bytes::<EventBody>(bytes) {
        return Some(body);
    }
    let (head, rest) = postcard::take_from_bytes::<EventHeader>(bytes).ok()?;
    (!rest.is_empty()).then_some(EventBody {
        log: head.log,
        author: head.author,
        seq: head.seq,
        ts: head.ts,
        payload: Payload::Unknown,
    })
}

/// Lo que conocía quien firma una orden, un alta o una salida: de cada
/// autor, hasta qué número y la huella de su historia hasta ahí. Va detrás
/// del cuerpo del evento, dentro de lo firmado: la versión publicada lo
/// ignora y lo reenvía tal cual. Lo que se añada en el futuro irá detrás de
/// esto, nunca cambiándolo.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Known {
    pub authors: Vec<(AuthorId, u64, [u8; 32])>,
}

/// Cuántos autores caben en una lista.
pub const MAX_KNOWN: usize = 256;

/// Lo que va detrás del cuerpo de un evento ya serializado: `None` si no
/// lleva nada. Si lleva algo que no se entiende, es una lista vacía: quien
/// firma dijo tener lista, pero no conoce nada comprobable.
pub fn known_of(bytes: &[u8]) -> Option<Known> {
    let (_, rest) = postcard::take_from_bytes::<EventBody>(bytes).ok()?;
    if rest.is_empty() {
        return None;
    }
    Some(postcard::take_from_bytes::<Known>(rest).map(|(k, _)| k).unwrap_or_default())
}

/// Huella de la historia de un autor hasta el evento `id`, sabiendo la del
/// anterior (ceros antes del primero).
pub fn chain_next(prev: &[u8; 32], id: &Id32) -> [u8; 32] {
    let mut h = blake3::Hasher::new();
    h.update(b"friendzz-cadena-v1");
    h.update(prev);
    h.update(id);
    *h.finalize().as_bytes()
}

/// Forma en que un evento viaja por la red y se guarda en disco.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedEvent {
    pub body: Vec<u8>,
    /// Firma Ed25519. Si no es del primer equipo de la persona, detrás va
    /// `By`.
    pub sig: Vec<u8>,
    /// Firma ML-DSA-65 del mismo contenido.
    pub pq_sig: Vec<u8>,
}

/// Evento con la firma ya comprobada.
#[derive(Debug, Clone)]
pub struct Event {
    pub id: Id32,
    pub body: EventBody,
    /// Quién lo firma, si no es el primer equipo de su persona.
    pub by: Option<By>,
    pub raw: SignedEvent,
}

/// Lo que se firma de un evento.
fn signed_bytes(by: Option<&By>, body: &[u8]) -> Vec<u8> {
    match by {
        None => with_domain(EVENT_DOMAIN, body),
        Some(by) => [EVENT_BY_DOMAIN, &by.bytes(), body].concat(),
    }
}

impl Event {
    #[cfg(test)]
    pub fn create(sk: &SecretKey, pq: &PqSigner, by: Option<By>, body: EventBody) -> Event {
        Self::create_with(sk, pq, by, body, None)
    }

    /// Como `create`, con lo que conocía quien firma detrás del cuerpo.
    pub fn create_with(
        sk: &SecretKey,
        pq: &PqSigner,
        by: Option<By>,
        body: EventBody,
        known: Option<&Known>,
    ) -> Event {
        let mut bytes = postcard::to_stdvec(&body).expect("serializar evento");
        if let Some(known) = known {
            bytes.extend(postcard::to_stdvec(known).expect("serializar lista"));
        }
        Event {
            id: *blake3::hash(&bytes).as_bytes(),
            body,
            by,
            raw: Self::sign_raw(sk, pq, by, bytes),
        }
    }

    /// La persona que lo escribe.
    pub fn person(&self) -> Id32 {
        self.by.map_or(self.body.author.0, |by| by.person)
    }

    /// El equipo que lo firma.
    pub fn device(&self) -> DeviceId {
        self.by.map_or(DeviceId(self.body.author.0), |by| by.device)
    }

    /// Un evento que ya comprobé y guardé.
    pub fn stored(id: Id32, body: EventBody, raw: SignedEvent) -> Event {
        Event { id, body, by: raw.sig.get(64..).and_then(By::read), raw }
    }

    /// Firma un evento ya serializado.
    pub fn sign_raw(sk: &SecretKey, pq: &PqSigner, by: Option<By>, body: Vec<u8>) -> SignedEvent {
        let signed = signed_bytes(by.as_ref(), &body);
        let mut sig = sk.sign(&signed).to_bytes().to_vec();
        sig.extend(by.iter().flat_map(By::bytes));
        SignedEvent {
            sig,
            pq_sig: pq.sign(&signed),
            body,
        }
    }

    /// Decodifica y comprueba la firma Ed25519. Devuelve `None` si algo no
    /// cuadra. La firma post-cuántica se comprueba aparte con `pq_ok`,
    /// porque hace falta la clave que el autor publicó en su perfil, o la de
    /// su certificado si no es el primer equipo de la persona.
    pub fn verify(raw: SignedEvent) -> Option<Event> {
        let body = decode_body(&raw.body)?;
        let (sig, rest) = raw.sig.split_at_checked(64)?;
        let by = match rest {
            [] => None,
            rest => Some(By::read(rest).filter(|by| by.author() == body.author)?),
        };
        let key = by.map_or(body.author.0, |by| by.device.0);
        check_sig(&key, &[], &signed_bytes(by.as_ref(), &raw.body), sig)?;
        Some(Event {
            id: *blake3::hash(&raw.body).as_bytes(),
            body,
            by,
            raw,
        })
    }

    pub fn pq_ok(&self, pq_key: &[u8]) -> bool {
        self.by.is_none_or(|by| by.pin == pq_pin(pq_key))
            && crypto::pq_verify(
                pq_key,
                &signed_bytes(self.by.as_ref(), &self.raw.body),
                &self.raw.pq_sig,
            )
    }
}

/// Firma post-cuántica para un evento propio que se guardó sin ella.
pub fn pq_sign_event(pq: &PqSigner, body: &[u8]) -> Vec<u8> {
    pq.sign(&with_domain(EVENT_DOMAIN, body))
}

/// Nombre y foto públicos de un usuario, firmados por él.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedProfile {
    pub id: Id32,
    pub name: String,
    pub ts: u64,
    /// Huella de la foto de perfil; la imagen viaja aparte.
    pub avatar: Option<Id32>,
    /// Estado elegido: uno de los `STATUS_*`.
    pub status: u8,
    /// Frase de estado opcional.
    pub status_text: String,
    /// Clave pública ML-DSA-65 con la que también firma sus eventos. Vacía
    /// en perfiles creados antes de que existiera.
    pub pq_key: Vec<u8>,
    /// Firma Ed25519.
    pub sig: Vec<u8>,
    /// Firma ML-DSA-65, hecha con `pq_key`.
    pub pq_sig: Vec<u8>,
}

impl SignedProfile {
    pub fn create(
        sk: &SecretKey,
        pq: &PqSigner,
        name: String,
        avatar: Option<Id32>,
        status: u8,
        status_text: String,
        ts: u64,
    ) -> Self {
        let mut profile = SignedProfile {
            id: *sk.public().as_bytes(),
            name,
            ts,
            avatar,
            status,
            status_text,
            pq_key: pq.public().to_vec(),
            sig: Vec::new(),
            pq_sig: Vec::new(),
        };
        let (domain, bytes) = profile.signed_bytes();
        let signed = with_domain(domain, &bytes);
        profile.sig = sk.sign(&signed).to_bytes().to_vec();
        profile.pq_sig = pq.sign(&signed);
        profile
    }

    pub fn is_valid(&self) -> bool {
        let (domain, bytes) = self.signed_bytes();
        valid_name(&self.name)
            && valid_status(self.status, &self.status_text)
            && check_sig(&self.id, domain, &bytes, &self.sig).is_some()
            && if self.pq_key.is_empty() {
                self.pq_sig.is_empty()
            } else {
                crypto::pq_verify(&self.pq_key, &with_domain(domain, &bytes), &self.pq_sig)
            }
    }

    /// Huella de la clave post-cuántica, la que se incluye en los códigos
    /// de contacto para fijarla desde el primer momento.
    pub fn pq_pin(&self) -> Option<Id32> {
        (!self.pq_key.is_empty()).then(|| pq_pin(&self.pq_key))
    }

    /// Los perfiles que no usan lo más nuevo (foto, estado, clave
    /// post-cuántica) se firman como antes de que existiera, para que los
    /// ya guardados sigan siendo válidos.
    fn signed_bytes(&self) -> (&'static [u8], Vec<u8>) {
        let (id, name, ts) = (&self.id, &self.name, self.ts);
        let bytes = |v: postcard::Result<Vec<u8>>| v.expect("serializar perfil");
        if !self.pq_key.is_empty() {
            (
                PROFILE_PQ_DOMAIN,
                bytes(postcard::to_stdvec(&(
                    id,
                    name,
                    ts,
                    &self.avatar,
                    self.status,
                    &self.status_text,
                    &self.pq_key,
                ))),
            )
        } else if self.status != STATUS_ONLINE || !self.status_text.is_empty() {
            (
                PROFILE_STATUS_DOMAIN,
                bytes(postcard::to_stdvec(&(
                    id,
                    name,
                    ts,
                    &self.avatar,
                    self.status,
                    &self.status_text,
                ))),
            )
        } else if let Some(avatar) = &self.avatar {
            (
                PROFILE_AVATAR_DOMAIN,
                bytes(postcard::to_stdvec(&(id, name, ts, avatar))),
            )
        } else {
            (PROFILE_DOMAIN, bytes(postcard::to_stdvec(&(id, name, ts))))
        }
    }
}

/// El perfil de una persona con más de un equipo, firmado por cualquiera de
/// ellos. El contenido viaja tal como se firmó, para que una versión nueva
/// pueda añadirle algo detrás y esta lo guarde y lo reenvíe intacto.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceProfile {
    /// Un `ProfileBody`.
    pub body: Vec<u8>,
    /// Firma Ed25519 del equipo.
    pub sig: Vec<u8>,
    /// Su firma ML-DSA-65.
    pub pq_sig: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileBody {
    pub person: Id32,
    pub device: DeviceId,
    /// Huella de la clave post-cuántica del equipo.
    pub pin: Id32,
    pub ts: u64,
    pub name: String,
    pub avatar: Option<Id32>,
    pub status: u8,
    pub status_text: String,
}

/// Lo más que puede ocupar el contenido de un `DeviceProfile`, con lo que le
/// añadan versiones futuras.
pub const MAX_PROFILE_BYTES: usize = 4096;

impl DeviceProfile {
    pub fn create(sk: &SecretKey, pq: &PqSigner, body: &ProfileBody) -> Self {
        let body = postcard::to_stdvec(body).expect("serializar perfil");
        let signed = with_domain(DEVICE_PROFILE_DOMAIN, &body);
        DeviceProfile {
            sig: sk.sign(&signed).to_bytes().to_vec(),
            pq_sig: pq.sign(&signed),
            body,
        }
    }

    /// Lo que dice, sin comprobar quién lo firmó.
    pub fn body(&self) -> Option<ProfileBody> {
        if self.body.len() > MAX_PROFILE_BYTES {
            return None;
        }
        let body: ProfileBody = postcard::from_bytes(&self.body).ok()?;
        (valid_name(&body.name) && valid_status(body.status, &body.status_text)).then_some(body)
    }

    /// Si lo firmó ese equipo. `pq_key` es la clave con la que se le conoce.
    pub fn signed_by(&self, device: &DeviceId, pq_key: &[u8]) -> bool {
        check_sig(&device.0, DEVICE_PROFILE_DOMAIN, &self.body, &self.sig).is_some()
            && crypto::pq_verify(pq_key, &with_domain(DEVICE_PROFILE_DOMAIN, &self.body), &self.pq_sig)
    }
}

pub fn pq_pin(pq_key: &[u8]) -> Id32 {
    crypto::derive("friendzz huella de clave post-cuántica v1", pq_key)
}

pub const STATUS_ONLINE: u8 = 0;
pub const STATUS_AWAY: u8 = 1;
pub const STATUS_DND: u8 = 2;
/// Los demás me ven como desconectado.
pub const STATUS_INVISIBLE: u8 = 3;
pub const MAX_STATUS_CHARS: usize = 80;

pub fn valid_status(status: u8, text: &str) -> bool {
    status <= STATUS_INVISIBLE && text.trim() == text && text.chars().count() <= MAX_STATUS_CHARS
}

pub fn status_name(status: u8) -> &'static str {
    match status {
        STATUS_AWAY => "away",
        STATUS_DND => "dnd",
        STATUS_INVISIBLE => "invisible",
        _ => "online",
    }
}

pub fn parse_status(name: &str) -> Option<u8> {
    (STATUS_ONLINE..=STATUS_INVISIBLE).find(|s| status_name(*s) == name)
}

/// Tamaño máximo de una foto de perfil o icono de servidor.
pub const MAX_IMAGE_BYTES: usize = 128 * 1024;

/// Tipo MIME de una imagen admitida (JPEG, PNG o WebP), según su cabecera.
pub fn image_mime(data: &[u8]) -> Option<&'static str> {
    if data.is_empty() || data.len() > MAX_IMAGE_BYTES {
        None
    } else if data.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if data.len() > 12 && data.starts_with(b"RIFF") && &data[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

pub fn blob_hash(data: &[u8]) -> Id32 {
    *blake3::hash(data).as_bytes()
}

fn with_domain(domain: &[u8], bytes: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(domain.len() + bytes.len());
    v.extend_from_slice(domain);
    v.extend_from_slice(bytes);
    v
}

fn check_sig(author: &Id32, domain: &[u8], bytes: &[u8], sig: &[u8]) -> Option<()> {
    let key = PublicKey::from_bytes(author).ok()?;
    let sig: [u8; 64] = sig.try_into().ok()?;
    key.verify(&with_domain(domain, bytes), &Signature::from_bytes(&sig))
        .ok()
}

/// Identificador del registro de la conversación directa entre dos usuarios.
pub fn dm_log_id(a: &Id32, b: &Id32) -> Id32 {
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    let mut h = blake3::Hasher::new();
    h.update(b"friendzz-dm-v1");
    h.update(lo);
    h.update(hi);
    *h.finalize().as_bytes()
}

/// Identificador de un servidor. Al derivarse del dueño, cualquiera puede
/// comprobar quién lo creó a partir del primer evento.
pub fn server_log_id(owner: &Id32, nonce: &[u8; 16]) -> Id32 {
    let mut h = blake3::Hasher::new();
    h.update(b"friendzz-server-v1");
    h.update(owner);
    h.update(nonce);
    *h.finalize().as_bytes()
}

pub fn valid_name(name: &str) -> bool {
    let n = name.trim();
    !n.is_empty() && n == name && name.chars().count() <= MAX_NAME_CHARS
}

pub const MAX_DESCRIPTION_CHARS: usize = 200;
/// Canales que caben en la lista que los ordena.
pub const MAX_CHANNELS: usize = 500;

/// Descripción de un servidor: corta, de una línea; vacía es no tenerla.
pub fn valid_description(text: &str) -> bool {
    text.trim() == text
        && text.chars().count() <= MAX_DESCRIPTION_CHARS
        && !text.chars().any(|c| c.is_control())
}

pub const MIN_HANDLE_CHARS: usize = 3;
pub const MAX_HANDLE_CHARS: usize = 20;
/// Lo más que se menciona en un mensaje.
pub const MAX_MENTIONS: usize = 50;
/// Nombres que no se pueden elegir: son los de mencionar a todos.
const RESERVED_HANDLES: [&str; 7] = ["todos", "all", "everyone", "here", "tous", "alle", "tutti"];

/// Un @: de 3 a 20 letras minúsculas sin acento, números, `_` o `.`.
pub fn valid_handle(handle: &str) -> bool {
    (MIN_HANDLE_CHARS..=MAX_HANDLE_CHARS).contains(&handle.len())
        && handle
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'.')
        && !RESERVED_HANDLES.contains(&handle)
}

/// El @ de quien aún no ha elegido uno: sale de su nombre.
pub fn handle_from_name(name: &str, id: &Id32) -> String {
    use unicode_normalization::UnicodeNormalization;
    let mut out: String = name
        .nfd()
        .flat_map(char::to_lowercase)
        .map(|c| if c == ' ' || c == '-' { '_' } else { c })
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '_' || *c == '.')
        .take(MAX_HANDLE_CHARS)
        .collect();
    if !valid_handle(&out) {
        out = format!("usuario_{}", &hex(id)[..4]);
    }
    out
}

/// Lo que distingue a dos personas con el mismo @: sale de su clave.
pub fn handle_suffix(id: &Id32) -> String {
    hex(&id[..2])
}

/// Tramos con algo dentro, en orden y sin pisarse. Que quepan en el texto
/// se comprueba al enseñarlos.
pub fn valid_mentions(items: &[Mention]) -> bool {
    !items.is_empty()
        && items.len() <= MAX_MENTIONS
        && items.iter().all(|m| m.len > 0)
        && items
            .windows(2)
            .all(|w| w[0].start as u32 + w[0].len as u32 <= w[1].start as u32)
}

pub fn valid_text(text: &str) -> bool {
    !text.trim().is_empty() && text.chars().count() <= MAX_TEXT_CHARS
}

/// Una pregunta y de dos a diez opciones distintas, cada una en una línea.
pub fn valid_poll(question: &str, options: &[String]) -> bool {
    let line = |s: &str, max: usize| {
        !s.trim().is_empty() && s.chars().count() <= max && !s.contains(['\n', '\r'])
    };
    line(question, MAX_POLL_QUESTION_CHARS)
        && (MIN_POLL_OPTIONS..=MAX_POLL_OPTIONS).contains(&options.len())
        && options.iter().all(|o| line(o, MAX_POLL_OPTION_CHARS))
        && options
            .iter()
            .enumerate()
            .all(|(i, o)| !options[..i].contains(o))
}

/// Posiciones de opciones sin repetir; cuáles existen lo dice la encuesta.
pub fn valid_poll_vote(options: &[u8]) -> bool {
    options.len() <= MAX_POLL_OPTIONS
        && options.iter().all(|o| (*o as usize) < MAX_POLL_OPTIONS)
        && options
            .iter()
            .enumerate()
            .all(|(i, o)| !options[..i].contains(o))
}

pub fn valid_artifact(kind: &str) -> bool {
    !kind.is_empty()
        && kind.len() <= MAX_ARTIFACT_KIND
        && kind.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')
}

/// Un título en una línea y, si acaso, una nota.
pub fn valid_task(title: &str, note: &str) -> bool {
    !title.trim().is_empty()
        && title.trim() == title
        && title.chars().count() <= MAX_TASK_TITLE_CHARS
        && !title.chars().any(|c| c.is_control())
        && note.trim() == note
        && note.chars().count() <= MAX_TASK_NOTE_CHARS
}

/// Un artículo de la wiki: título en una línea y un texto que no esté vacío.
pub fn valid_wiki(title: &str, body: &str) -> bool {
    !title.trim().is_empty()
        && title.trim() == title
        && title.chars().count() <= MAX_WIKI_TITLE_CHARS
        && !title.chars().any(|c| c.is_control())
        && !body.is_empty()
        && body.trim() == body
        && body.chars().count() <= MAX_WIKI_BODY_CHARS
}

/// Separa el texto de una skill en los espacios del principio, lo de en
/// medio y los espacios del final. Los tres juntos son el texto exacto.
pub fn split_skill(text: &str) -> (&str, &str, &str) {
    let rest = text.trim_start();
    let body = rest.trim_end();
    (
        &text[..text.len() - rest.len()],
        body,
        &rest[body.len()..],
    )
}

/// Lo que rodea al texto de una skill: solo espacios y saltos.
pub fn valid_skill_edges(lead: &str, trail: &str) -> bool {
    lead.trim().is_empty()
        && trail.trim().is_empty()
        && lead.chars().count() + trail.chars().count() <= MAX_WIKI_BODY_CHARS
}

/// Cuántos votos de ventaja hacen falta para validar un artículo (o para
/// darlo por falso) en un servidor de `members` personas: más de la mitad de
/// quienes pueden votar, que son todos menos quien lo escribió, hasta un tope.
pub fn wiki_votes_needed(members: u32) -> u32 {
    let voters = members.saturating_sub(1).max(1);
    (voters / 2 + 1).min(WIKI_VOTES_CAP)
}

/// Un evento del calendario: título en una línea, nota opcional, que no
/// acabe antes de empezar, y sin repetir a nadie entre quienes lo ven.
pub fn valid_calendar(
    title: &str,
    note: &str,
    start: u64,
    end: u64,
    color: u8,
    audience: &[Id32],
) -> bool {
    !title.trim().is_empty()
        && title.trim() == title
        && title.chars().count() <= MAX_CALENDAR_TITLE_CHARS
        && !title.chars().any(|c| c.is_control())
        && note.trim() == note
        && note.chars().count() <= MAX_CALENDAR_NOTE_CHARS
        && start <= end
        && end <= i64::MAX as u64
        && color < CALENDAR_COLORS
        && audience.len() <= MAX_CALENDAR_AUDIENCE
        && audience
            .iter()
            .enumerate()
            .all(|(i, id)| !audience[..i].contains(id))
}

pub fn valid_board_put(items: &[(BoardItemId, String)]) -> bool {
    !items.is_empty()
        && items.len() <= MAX_BOARD_ITEMS
        && items
            .iter()
            .all(|(_, data)| !data.is_empty() && data.len() <= MAX_BOARD_ITEM_BYTES)
        && items.iter().map(|(_, data)| data.len()).sum::<usize>() <= MAX_BOARD_BATCH_BYTES
}

pub fn valid_emoji(emoji: &str) -> bool {
    !emoji.is_empty()
        && emoji.len() <= 32
        && !emoji
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || c.is_ascii())
}

pub fn hex(bytes: &[u8]) -> String {
    data_encoding::HEXLOWER.encode(bytes)
}

pub fn unhex<const N: usize>(s: &str) -> Option<[u8; N]> {
    data_encoding::HEXLOWER
        .decode(s.as_bytes())
        .ok()?
        .try_into()
        .ok()
}

pub use crate::rt::now_ms;

#[cfg(test)]
mod handle_tests {
    use super::{handle_from_name, handle_suffix, valid_handle};

    #[test]
    fn limites_y_caracteres_del_usuario() {
        assert!(!valid_handle("ab"));
        assert!(valid_handle("abc"));
        assert!(valid_handle("abcdefghijklmnopqrst"));
        assert!(!valid_handle("abcdefghijklmnopqrstu"));
        assert!(valid_handle("ana_2.dev"));
        for invalid in ["Ana", "josé", "a b", "ana🙂", "ana-maria"] {
            assert!(!valid_handle(invalid), "{invalid}");
        }
    }

    #[test]
    fn las_menciones_colectivas_estan_reservadas() {
        for reserved in ["todos", "all", "everyone", "here", "tous", "alle", "tutti"] {
            assert!(!valid_handle(reserved), "{reserved}");
        }
        assert!(valid_handle("todos_2"));
    }

    #[test]
    fn normaliza_y_recorta_el_nombre() {
        let id = [0; 32];
        assert_eq!(handle_from_name("José Pérez", &id), "jose_perez");
        assert_eq!(handle_from_name("Ana-María", &id), "ana_maria");
        assert_eq!(
            handle_from_name("ABCDEFGHIJKLMNOPQRSTUVWXYZ", &id),
            "abcdefghijklmnopqrst"
        );
    }

    #[test]
    fn el_usuario_alternativo_usa_el_sufijo_de_la_clave() {
        let mut id = [0xff; 32];
        id[..2].copy_from_slice(&[0x03, 0xab]);
        assert_eq!(handle_suffix(&id), "03ab");
        for name in ["李雷", "Jo", "Todos", ""] {
            let handle = handle_from_name(name, &id);
            assert_eq!(handle, "usuario_03ab", "{name}");
            assert!(valid_handle(&handle));
        }
    }
}
