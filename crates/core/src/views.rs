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
    pub icon: Option<String>,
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
pub struct MemberView {
    pub id: String,
    pub name: String,
    pub online: bool,
    pub is_owner: bool,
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
    /// Alguien usa una versión más nueva: hay cosas que no se pueden ver.
    Outdated,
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
    /// Si el ajuste ya está en uso; cambia al reiniciar.
    pub relay_only_active: bool,
    /// En red local de pruebas no hay relay y el ajuste no se aplica.
    pub public_network: bool,
}
