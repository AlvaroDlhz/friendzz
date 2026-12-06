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
    /// Cualquier miembro puede invitar, no solo dueño y administradores.
    pub invites_open: bool,
    pub can_invite: bool,
}

/// Una invitación mía que sigue valiendo.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InviteView {
    pub id: String,
    pub code: String,
    pub created: u64,
    pub expires: Option<u64>,
    pub max_uses: Option<u32>,
    pub uses: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelView {
    pub id: String,
    pub name: String,
    /// `text` o `voice`.
    pub kind: &'static str,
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
    /// El dueño me expulsó de un servidor.
    Expelled {
        server: String,
        name: String,
    },
    /// Alguien usa una versión más nueva: hay cosas que no se pueden ver.
    Outdated,
    /// Se activó un artefacto en un canal.
    Artifacts {
        chat: String,
        channel: String,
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
    /// Si el ajuste ya está en uso; cambia al reiniciar.
    pub relay_only_active: bool,
    /// En red local de pruebas no hay relay y el ajuste no se aplica.
    pub public_network: bool,
}
