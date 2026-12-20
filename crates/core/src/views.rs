//! Tipos que el núcleo expone a la interfaz. Los identificadores van en hex.

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Me {
    pub id: String,
    /// Vacío hasta que el usuario elige un nombre.
    pub name: String,
    /// Huella de la foto de perfil, si tiene y está descargada.
    pub avatar: Option<String>,
    /// `online`, `away`, `dnd` o `invisible`.
    pub status: &'static str,
    pub status_text: String,
    /// Mi @, sin la arroba.
    pub handle: String,
    /// Lo elegí yo; si no, sale de mi nombre.
    pub handle_set: bool,
    /// A qué juego ahora, tal como lo ven los demás.
    pub activity: Option<ActivityView>,
}

/// Juego en marcha y desde cuándo.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivityView {
    pub name: String,
    pub since: u64,
}

/// Alguien que conozco y que está jugando ahora.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerView {
    pub id: String,
    pub name: String,
    pub avatar: Option<String>,
    pub game: String,
    pub since: u64,
    /// Mi conversación directa con esa persona, si es contacto.
    pub chat: Option<String>,
    /// Servidores que comparto con esa persona.
    pub servers: Vec<String>,
}

/// Juego añadido a mano: cualquier programa con ese nombre de archivo.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GameView {
    pub name: String,
    pub exe: String,
}

/// Lo que este equipo sabe de a qué se juega en él.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GamesView {
    /// Si se enseña a los demás.
    pub enabled: bool,
    /// Si este programa puede mirar los programas abiertos.
    pub available: bool,
    /// Lo que se ha detectado, se enseñe o no.
    pub playing: Option<ActivityView>,
    /// Juegos de las tiendas que se reconocen solos.
    pub known: usize,
    pub manual: Vec<GameView>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactView {
    /// Identificador del usuario.
    pub id: String,
    /// Identificador de la conversación directa con él.
    pub chat: String,
    pub name: String,
    pub online: bool,
    pub last_ts: u64,
    pub avatar: Option<String>,
    /// `online`, `away`, `dnd` u `offline`.
    pub status: &'static str,
    /// Vacío si está desconectado.
    pub status_text: String,
    /// Me escribió sin que yo lo hubiera añadido y aún no he abierto su chat.
    pub is_new: bool,
    /// Su @; con `#` y unas letras de su clave si otro contacto lo repite.
    pub handle: String,
    /// A qué juega ahora.
    pub activity: Option<ActivityView>,
    #[serde(skip)]
    pub raw: [u8; 32],
}

/// Alguien de mis servidores, al buscarlo por su @.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonView {
    pub id: String,
    pub name: String,
    pub avatar: Option<String>,
    pub handle: String,
    /// Su @ es justo el buscado, no solo empieza igual.
    pub exact: bool,
    /// Servidores que comparto con esa persona.
    pub servers: Vec<String>,
    pub is_contact: bool,
}

/// Lo último de una conversación o de un canal, y cuánto queda por leer.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxView {
    /// La conversación directa o el servidor.
    pub chat: String,
    /// El canal, si es de un servidor.
    pub channel: Option<String>,
    pub channel_name: Option<String>,
    /// Mensajes de otros que llegaron después de la última vez que lo abrí.
    pub unread: u32,
    /// Cuántos de ellos me mencionan.
    pub mentions: u32,
    pub last: Option<PreviewView>,
}

/// Un mensaje resumido, para enseñarlo en una lista.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewView {
    pub author_name: String,
    pub mine: bool,
    pub ts: u64,
    pub text: String,
    /// `image`, `video`, `file`, `gif` o `sticker` si lleva adjunto, o
    /// `poll` si es una encuesta.
    pub attachment: Option<&'static str>,
}

/// Algo a medio escribir. Solo está en este equipo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftView {
    /// Ausente en el perfil.
    pub chat: Option<String>,
    /// Ausente en los mensajes directos.
    pub channel: Option<String>,
    /// El mensaje, la tarea o el artículo del que cuelga.
    pub thread: Option<String>,
    /// `skill`, `article` o `profile`; ausente si es un mensaje.
    pub kind: Option<String>,
    pub text: String,
    /// Dónde estaba el cursor, como lo cuenta la interfaz.
    pub caret: u32,
    /// El mensaje al que se responde, aunque ya no exista.
    pub reply_to: Option<String>,
}

/// Un servidor que he quitado de mi lista. Sigo siendo miembro.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HiddenServerView {
    pub id: String,
    pub name: String,
    pub icon: Option<String>,
    pub is_owner: bool,
    /// Se aloja en este equipo, y sigue haciéndolo.
    pub hosted_here: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerView {
    pub id: String,
    pub name: String,
    pub owner: String,
    pub is_owner: bool,
    /// Soy administrador: gestiono canales e invitaciones.
    pub is_admin: bool,
    pub icon: Option<String>,
    pub description: String,
    /// No aviso de lo nuevo de este servidor.
    pub muted: bool,
    /// Aviso de cada mensaje de este servidor, no solo de las menciones.
    pub notify_all: bool,
    /// Cualquier miembro puede invitar, no solo dueño y administradores.
    pub invites_open: bool,
    pub can_invite: bool,
    /// Me han silenciado: no puedo escribir aquí.
    pub silenced: bool,
    /// Hasta cuándo, si tiene fin.
    pub silenced_until: Option<u64>,
    /// Mi @ en este servidor.
    pub handle: String,
    /// Otro miembro lo tenía antes: aquí se me ve con la marca de mi clave.
    pub handle_clash: bool,
    /// El equipo que aloja el servidor, si su dueño lo ha puesto a alojar.
    pub host: Option<HostView>,
    /// Lo más que puede ocupar cada archivo que se envíe, en bytes.
    pub file_limit: u64,
    /// Cualquier miembro puede enviar archivos, no solo dueño y administradores.
    pub files_open: bool,
    pub can_send_files: bool,
    #[serde(skip)]
    pub raw: [u8; 32],
}

/// Quien aloja un servidor en su equipo: lo guarda entero y lo da a los
/// demás mientras tenga la app abierta.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostView {
    pub id: String,
    pub name: String,
    /// Es este equipo. Esto y `online` los rellena el nodo.
    pub mine: bool,
    /// Está conectado ahora mismo.
    pub online: bool,
    #[serde(skip)]
    pub(crate) raw: crate::event::DeviceId,
}

/// Una invitación mía que sigue valiendo, o que se anuló sin que yo lo
/// pidiera.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InviteView {
    pub id: String,
    pub code: String,
    pub created: u64,
    pub expires: Option<u64>,
    pub max_uses: Option<u32>,
    pub uses: u32,
    /// Ya no vale: se anuló al quitar un dispositivo, mío o del dueño.
    pub voided: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelView {
    pub id: String,
    pub name: String,
    /// `text`, `voice` o `video`.
    pub kind: &'static str,
}

/// De qué tipo se crea un canal. El de vídeo es uno de voz pensado para
/// entrar con cámara.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelKind {
    Text,
    Voice,
    Video,
}

impl ChannelKind {
    /// Sin tipo es de texto; `None` si no se conoce.
    pub fn parse(kind: Option<&str>) -> Option<ChannelKind> {
        match kind {
            None | Some("text") => Some(ChannelKind::Text),
            Some("voice") => Some(ChannelKind::Voice),
            Some("video") => Some(ChannelKind::Video),
            Some(_) => None,
        }
    }
}

/// Estado de la voz: dónde estoy yo y quién hay en cada canal.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceView {
    pub current: Option<VoiceCurrent>,
    pub participants: Vec<VoiceParticipant>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceCurrent {
    pub server: String,
    pub channel: String,
    pub muted: bool,
    pub deafened: bool,
    /// Por qué no funciona el micrófono o los altavoces, si falla alguno.
    pub error: Option<String>,
    /// Si tengo la cámara encendida.
    pub video: bool,
    /// Por qué se apagó la cámara, si falló.
    pub video_error: Option<String>,
    /// Si estoy compartiendo mi pantalla.
    pub screen: bool,
    /// Por qué se dejó de compartir, si falló.
    pub screen_error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceParticipant {
    pub server: String,
    pub channel: String,
    pub id: String,
    pub muted: bool,
    pub deafened: bool,
    pub speaking: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioView {
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
    /// Elegidos por el usuario; `None` usa los del sistema.
    pub input: Option<String>,
    pub output: Option<String>,
}

/// Una pantalla del equipo que se puede compartir.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScreenView {
    /// Nombre que le da el sistema; con él se elige.
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub primary: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CamerasView {
    /// Las cámaras conectadas ahora, por su nombre.
    pub cameras: Vec<String>,
    /// La elegida por el usuario; `None` usa la primera.
    pub camera: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemberView {
    pub id: String,
    pub name: String,
    pub online: bool,
    pub is_owner: bool,
    pub is_admin: bool,
    pub is_me: bool,
    pub avatar: Option<String>,
    pub status: &'static str,
    pub status_text: String,
    /// Silenciado ahora mismo: no puede escribir.
    pub silenced: bool,
    /// Hasta cuándo, si tiene fin.
    pub silenced_until: Option<u64>,
    /// Su @ en este servidor.
    pub handle: String,
    /// Otro miembro tenía ese @ antes: se le ve con la marca de su clave.
    pub handle_clash: bool,
    /// Ese @ se lo puso el dueño.
    pub handle_fixed: bool,
    /// A qué juega ahora.
    pub activity: Option<ActivityView>,
    #[serde(skip)]
    pub raw: [u8; 32],
}

/// Alguien vetado en un servidor.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BanView {
    pub id: String,
    pub name: String,
    pub avatar: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageView {
    pub id: String,
    pub author: String,
    pub author_name: String,
    pub ts: u64,
    pub text: String,
    pub mine: bool,
    pub edited: bool,
    pub reply_to: Option<ReplyView>,
    pub reactions: Vec<ReactionView>,
    pub file: Option<FileView>,
    /// Si es un sticker (su imagen va en `file`), de qué pack.
    pub sticker: Option<StickerRefView>,
    /// Vistas previas de sus enlaces, si quien lo envió las adjuntó.
    pub links: Vec<LinkView>,
    /// Si es una encuesta (la pregunta va en `text`), sus opciones y votos.
    pub poll: Option<PollView>,
    /// A quién menciona y en qué tramos del texto.
    pub mentions: Vec<MentionView>,
    /// Me menciona a mí (o a todos) y no es mío.
    pub mentions_me: bool,
    /// Si va dentro de una conversación, el mensaje del que cuelga.
    pub thread_root: Option<String>,
    /// La conversación que cuelga de este mensaje, si tiene alguna; en un
    /// mensaje de dentro, la suya.
    pub thread: Option<ThreadView>,
}

/// Resumen de la conversación que cuelga de un mensaje.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadView {
    pub count: u32,
    /// Cuándo se escribió lo último.
    pub last: u64,
    /// Cuántos mensajes de otros no he visto.
    pub unread: u32,
    /// Es cosa mía: el mensaje del que cuelga es mío o he escrito en ella.
    pub involved: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MentionView {
    /// Dónde empieza y cuánto ocupa, en unidades UTF-16 del texto.
    pub start: u32,
    pub len: u32,
    /// A quién; `None` es a todos.
    pub id: Option<String>,
    /// Soy yo, o es a todos.
    pub me: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PollView {
    pub options: Vec<PollOptionView>,
    /// Si se puede elegir más de una opción.
    pub multiple: bool,
    /// Cerrada por su autor: ya no se vota.
    pub closed: bool,
    /// Cuántas personas han votado.
    pub voters: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PollOptionView {
    pub text: String,
    pub votes: u32,
    /// Si es una de las que elegí yo.
    pub mine: bool,
    /// Nombres de quienes la eligieron.
    pub voters: Vec<String>,
}

/// De qué pack es el sticker de un mensaje.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StickerRefView {
    pub pack: String,
    pub pack_name: String,
}

/// Un pack de stickers mío o guardado.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StickerPackView {
    pub id: String,
    pub name: String,
    /// Lo creé yo: puedo cambiarlo.
    pub mine: bool,
    /// Ya se sabe qué stickers tiene (al guardar uno ajeno tarda un momento).
    pub ready: bool,
    pub stickers: Vec<StickerView>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StickerView {
    pub id: String,
    pub name: String,
    pub width: u32,
    pub height: u32,
    /// Si la imagen ya está en este equipo.
    pub ready: bool,
}

/// Un enlace de un mensaje, con lo que se sabe de él sin visitarlo.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkView {
    pub url: String,
    /// El sitio, para enseñarlo: «ejemplo.org».
    pub host: String,
    pub title: String,
    pub description: String,
    pub site: String,
    /// Imagen como URL de datos.
    pub image: Option<String>,
}

/// Un enlace de un chat, con el mensaje en el que se envió.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkItem {
    pub message: String,
    pub author: String,
    pub author_name: String,
    pub mine: bool,
    pub ts: u64,
    /// El texto del mensaje.
    pub text: String,
    pub link: LinkView,
}

/// Archivo adjunto a un mensaje.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileView {
    pub id: String,
    pub name: String,
    pub mime: String,
    pub size: u64,
    /// `image`, `video` o `file`.
    pub kind: &'static str,
    /// Miniatura como URL de datos.
    pub thumb: Option<String>,
    pub width: u32,
    pub height: u32,
    /// Si ya está descargado en este equipo.
    pub ready: bool,
    /// Si de quien lo envió se aceptan imágenes sin pedirlas, según quién es
    /// y lo que tengo elegido en los ajustes: sus imágenes pequeñas se
    /// descargan solas y sus miniaturas se enseñan.
    pub trusted: bool,
}

/// Un GIF de mis chats o de mis favoritos.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GifView {
    pub file: FileView,
    pub favorite: bool,
}

/// Mensaje citado por otro.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplyView {
    pub id: String,
    pub author_name: String,
    /// Comienzo del texto citado.
    pub text: String,
    /// El mensaje citado se eliminó o aún no ha llegado.
    pub missing: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReactionView {
    pub emoji: String,
    pub count: u32,
    pub mine: bool,
}

/// Cuántos adjuntos de cada tipo hay en un chat.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaCounts {
    pub images: u32,
    pub videos: u32,
    pub files: u32,
    pub links: u32,
}

/// Una tarea de la lista de un canal.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskView {
    pub id: String,
    pub title: String,
    pub note: String,
    /// A quién le toca.
    pub assignee: String,
    pub assignee_name: String,
    /// Me toca a mí.
    pub mine: bool,
    pub done: bool,
    pub done_at: Option<u64>,
    pub created: u64,
    /// La conversación que cuelga de ella, si alguien ha escrito.
    pub thread: Option<ThreadView>,
}

/// Un artículo de la wiki de un canal.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WikiArticleView {
    pub id: String,
    /// `article` o `skill`.
    pub kind: &'static str,
    pub title: String,
    /// El texto entero; vacío en las listas, que llevan `excerpt`.
    pub body: String,
    /// El comienzo del texto o, al buscar, el trozo donde aparece lo buscado.
    pub excerpt: String,
    pub author: String,
    pub author_name: String,
    pub mine: bool,
    pub created: u64,
    /// Cuándo se escribió el texto actual.
    pub edited: u64,
    /// "validated", "false" o "unverified".
    pub status: String,
    /// Quiénes lo validan y quiénes lo marcan como falso.
    pub up: u32,
    pub down: u32,
    /// Votos de ventaja que hacen falta para un veredicto.
    pub need: u32,
    /// Lo que dije yo: 1, -1 o 0.
    pub my_vote: i8,
    pub can_delete: bool,
    /// La conversación que cuelga de él, si alguien ha escrito.
    pub thread: Option<ThreadView>,
}

/// Un evento del calendario de un canal.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarEventView {
    pub id: String,
    pub title: String,
    pub note: String,
    /// Instantes en milisegundos Unix. Si dura todo el día, la medianoche
    /// UTC del primer y del último día.
    pub start: u64,
    pub end: u64,
    pub all_day: bool,
    pub color: u8,
    /// Solo lo ven las personas de `audience` y quien lo creó.
    pub private: bool,
    pub audience: Vec<CalendarPersonView>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarPersonView {
    pub id: String,
    pub name: String,
}

/// Un elemento del tablero de un canal.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardItemView {
    pub id: String,
    /// JSON del elemento; vacío si está eliminado.
    pub data: String,
    pub deleted: bool,
}

/// Avisos que el nodo emite para que la interfaz se actualice.
#[derive(Debug, Clone, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum NodeEvent {
    Message {
        chat: String,
        channel: String,
        message: MessageView,
    },
    /// Un mensaje cambió: se editó o cambiaron sus reacciones.
    MessageUpdated {
        chat: String,
        message: MessageView,
    },
    MessageDeleted {
        chat: String,
        id: String,
    },
    PeerStatus {
        peer: String,
        online: bool,
    },
    /// Cambió algún nombre de usuario.
    Profile {
        peer: String,
        name: String,
    },
    /// Cambió la lista de contactos, servidores, canales o miembros.
    Changed,
    JoinDenied {
        server: String,
    },
    /// El dueño eliminó un servidor en el que estaba.
    ServerDeleted {
        server: String,
        name: String,
    },
    /// El dueño me expulsó de un servidor.
    Expelled {
        server: String,
        name: String,
    },
    /// Alguien me mencionó en un mensaje.
    Mentioned {
        chat: String,
        channel: String,
        message: MessageView,
    },
    /// El dueño de un servidor me puso otro @ allí porque el mío estaba
    /// repetido.
    HandleAssigned {
        server: String,
        name: String,
        handle: String,
    },
    /// Alguien usa una versión más nueva: hay cosas que no se pueden ver.
    Outdated,
    /// Se activó un artefacto en un canal.
    Artifacts {
        chat: String,
        channel: String,
    },
    /// Cambió la lista de tareas de un canal, o la conversación de alguna.
    Tasks {
        chat: String,
        channel: String,
    },
    /// Se quitó una tarea de algún canal de ese servidor.
    TasksGone {
        chat: String,
    },
    /// Cambió la wiki de un canal, o la conversación de algún artículo.
    Wiki {
        chat: String,
        channel: String,
    },
    /// Se quitó un artículo de la wiki de algún canal de ese servidor.
    WikiGone {
        chat: String,
    },
    /// Cambió el calendario de algún canal de ese servidor.
    Calendar {
        chat: String,
    },
    /// Me incluyeron en un evento del calendario reservado a unas personas.
    CalendarInvited {
        chat: String,
        channel: String,
        title: String,
        start: u64,
        all_day: bool,
        by: String,
    },
    /// Me asignaron una tarea.
    TaskAssigned {
        chat: String,
        channel: String,
        task: String,
        title: String,
        by: String,
    },
    /// Alguien completó una tarea que le asigné.
    TaskCompleted {
        chat: String,
        channel: String,
        task: String,
        title: String,
        by: String,
    },
    /// Cambiaron elementos del tablero de un canal.
    Board {
        chat: String,
        channel: String,
        items: Vec<BoardItemView>,
    },
    /// Aviso pasajero de alguien que tiene abierto el tablero.
    BoardLive {
        chat: String,
        channel: String,
        peer: String,
        data: String,
    },
    /// Cambiaron mis packs de stickers.
    Stickers,
    /// Cambió quién está en algún canal de voz, o mi propio estado.
    Voice,
    Speaking {
        peer: String,
        on: bool,
    },
    /// Nivel del micrófono (0 a 1) durante la prueba.
    MicLevel {
        level: f32,
    },
    /// Avance de la descarga de un archivo. `state` es `downloading`,
    /// `ready` o `failed`.
    File {
        id: String,
        done: u64,
        size: u64,
        state: &'static str,
    },
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Security {
    /// Dónde está la clave que cifra la base: `keyring`, `file` o `none`
    /// si la base no está cifrada.
    pub key_store: &'static str,
    /// Ajuste guardado de no usar conexiones directas.
    pub relay_only: bool,
    /// Si se sacan vistas previas de los enlaces que envío.
    pub link_previews: bool,
    /// De quién se descargan solas las imágenes: `all`, `contacts` o `none`.
    pub auto_images: &'static str,
    /// Si el ajuste ya está en uso; cambia al reiniciar.
    pub relay_only_active: bool,
    /// En red local de pruebas no hay relay y el ajuste no se aplica.
    pub public_network: bool,
}
