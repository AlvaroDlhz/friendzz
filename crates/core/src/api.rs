//! Punto de entrada único para la interfaz: un nombre de orden y sus
//! argumentos en JSON. Lo usan tanto la app de escritorio como el servidor
//! de desarrollo, de modo que ambas exponen exactamente lo mismo.

use data_encoding::BASE64;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    error::{Error, Result},
    event::{Mention, unhex},
    node::{Attachment, Node},
    views::{ChannelKind, DraftView},
};

/// Respuesta HTTP con un adjunto o un tramo suyo.
#[derive(Debug)]
pub struct FileResponse {
    /// 200 con el archivo entero, 206 con un tramo.
    pub status: u16,
    pub mime: String,
    /// Tamaño del archivo entero.
    pub size: u64,
    /// Primer y último byte que van en `body`.
    pub range: (u64, u64),
    pub body: Vec<u8>,
}

/// Lo más que se devuelve de una vez cuando se pide un tramo: quien
/// reproduce un vídeo va pidiendo los siguientes según avanza.
const MAX_RANGE: u64 = 2 * 1024 * 1024;

/// Un adjunto ya descargado, para mostrarlo en la interfaz. `range` es la
/// cabecera `Range` de la petición, si la trae; con ella solo se lee y se
/// descifra el tramo pedido. `Error::Invalid` indica un tramo imposible.
pub fn file(node: &Node, id: &str, range: Option<&str>) -> Result<FileResponse> {
    // Un identificador mal escrito es, para quien pide, un archivo que no hay.
    let (size, mime) = node.file_meta(id).map_err(|_| Error::NotFound)?;
    let (status, start, end) = match range {
        None => (200, 0, size - 1),
        Some(range) => {
            let (start, end) = parse_range(range, size).ok_or(Error::Invalid("tramo no válido"))?;
            (206, start, end.min(start + MAX_RANGE - 1))
        }
    };
    let body = node.read_range(id, start, end - start + 1)?;
    Ok(FileResponse {
        status,
        mime,
        size,
        range: (start, end),
        body,
    })
}

/// Primer y último byte de `bytes=a-b`, `bytes=a-` o `bytes=-n`.
fn parse_range(header: &str, size: u64) -> Option<(u64, u64)> {
    let spec = header.trim().strip_prefix("bytes=")?;
    // Varios tramos a la vez no se atienden: vale el primero.
    let (from, to) = spec.split(',').next()?.trim().split_once('-')?;
    let (start, end) = match (from.trim(), to.trim()) {
        ("", n) => (
            size.checked_sub(n.parse::<u64>().ok()?.min(size))?,
            size - 1,
        ),
        (a, "") => (a.parse().ok()?, size - 1),
        (a, b) => (a.parse().ok()?, b.parse::<u64>().ok()?.min(size - 1)),
    };
    (start <= end && start < size).then_some((start, end))
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Args {
    name: Option<String>,
    code: Option<String>,
    server: Option<String>,
    chat: Option<String>,
    channel: Option<String>,
    text: Option<String>,
    id: Option<String>,
    emoji: Option<String>,
    reply_to: Option<String>,
    /// Mensaje en cuya conversación se escribe.
    thread: Option<String>,
    /// Dónde estaba el cursor en un borrador.
    caret: Option<u32>,
    /// Imagen en base64; ausente para quitarla.
    data: Option<String>,
    status: Option<String>,
    upload: Option<String>,
    mime: Option<String>,
    thumb: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    part: Option<u64>,
    kind: Option<String>,
    muted: Option<bool>,
    deafened: Option<bool>,
    input: Option<String>,
    output: Option<String>,
    on: Option<bool>,
    bytes: Option<u64>,
    /// Título y nota de una tarea, y a quién le toca.
    title: Option<String>,
    start: Option<u64>,
    end: Option<u64>,
    all_day: Option<bool>,
    color: Option<u8>,
    members: Option<Vec<String>>,
    note: Option<String>,
    member: Option<String>,
    device: Option<String>,
    before: Option<u64>,
    limit: Option<u32>,
    /// Elementos del tablero: identificador y JSON.
    items: Option<Vec<BoardItemArg>>,
    ids: Option<Vec<String>>,
    /// Segundos que vale una invitación, y cuántas personas pueden usarla.
    expires_in: Option<u64>,
    max_uses: Option<u32>,
    pack: Option<String>,
    /// Cuánto dura un silencio; ausente, hasta que se levante.
    seconds: Option<u64>,
    /// Opciones de una encuesta nueva, y si se pueden elegir varias.
    options: Option<Vec<String>>,
    multiple: Option<bool>,
    /// Posiciones de las opciones que se votan.
    choices: Option<Vec<u8>>,
    /// A quién menciona el texto de un mensaje.
    mentions: Option<Vec<MentionArg>>,
    /// Imágenes ya entregadas que pasan a ser stickers.
    stickers: Option<Vec<StickerArg>>,
}

#[derive(Debug, Deserialize)]
struct StickerArg {
    upload: String,
    name: String,
    #[serde(default)]
    mime: String,
    #[serde(default)]
    width: u32,
    #[serde(default)]
    height: u32,
}

fn stickers(args: &Option<Vec<StickerArg>>) -> Vec<Attachment<'_>> {
    args.iter()
        .flatten()
        .map(|s| Attachment {
            upload: &s.upload,
            name: &s.name,
            mime: &s.mime,
            thumb: None,
            width: s.width,
            height: s.height,
        })
        .collect()
}

#[derive(Debug, Deserialize)]
struct MentionArg {
    start: u16,
    len: u16,
    /// Ausente para mencionar a todos.
    #[serde(default)]
    id: Option<String>,
}

fn mentions(args: &Option<Vec<MentionArg>>) -> Result<Vec<Mention>> {
    args.iter()
        .flatten()
        .map(|m| {
            let who = match &m.id {
                Some(id) => Some(unhex::<32>(id).ok_or(Error::Invalid("identificador no válido"))?),
                None => None,
            };
            Ok(Mention {
                start: m.start,
                len: m.len,
                who,
            })
        })
        .collect()
}

#[derive(Debug, Deserialize)]
struct BoardItemArg {
    id: String,
    data: String,
}

pub async fn call(node: &Node, cmd: &str, args: Value) -> Result<Value> {
    let a: Args = if args.is_null() {
        Args::default()
    } else {
        serde_json::from_value(args).map_err(|_| Error::Invalid("argumentos no válidos"))?
    };
    Ok(match cmd {
        "me" => json!(node.me()?),
        "security" => json!(node.security()?),
        "outdated" => json!(node.outdated()),
        "setRelayOnly" => {
            json!(node.set_relay_only(a.on.ok_or(Error::Invalid("falta un argumento"))?)?)
        }
        "setName" => json!(node.set_name(&need(a.name)?)?),
        "setStatus" => {
            json!(node.set_status(&need(a.status)?, a.text.as_deref().unwrap_or(""))?)
        }
        "setAvatar" => json!(node.set_avatar(image(&a.data)?.as_deref())?),
        "blob" => match node.blob(&need(a.id)?)? {
            Some((mime, data)) => json!(format!("data:{mime};base64,{}", BASE64.encode(&data))),
            None => Value::Null,
        },
        "renameServer" => json!(node.rename_server(&need(a.server)?, &need(a.name)?)?),
        "setServerIcon" => {
            json!(node.set_server_icon(&need(a.server)?, image(&a.data)?.as_deref())?)
        }
        "setServerDescription" => json!(
            node.set_server_description(&need(a.server)?, a.text.as_deref().unwrap_or(""))?
        ),
        "renameChannel" => json!(node.rename_channel(
            &need(a.server)?,
            &need(a.channel)?,
            &need(a.name)?
        )?),
        "deleteChannel" => json!(node.delete_channel(&need(a.server)?, &need(a.channel)?)?),
        "orderChannels" => json!(node.order_channels(
            &need(a.server)?,
            a.ids.as_deref().ok_or(Error::Invalid("faltan argumentos"))?,
        )?),
        "leaveServer" => json!(node.leave_server(&need(a.server)?)?),
        "setServerNotify" => {
            json!(node.set_server_notify(&need(a.server)?, &need(a.kind)?)?)
        }
        "setServerMuted" => json!(node.set_server_muted(
            &need(a.server)?,
            a.on.ok_or(Error::Invalid("falta un argumento"))?,
        )?),
        "setServerHidden" => json!(node.set_server_hidden(
            &need(a.server)?,
            a.on.ok_or(Error::Invalid("falta un argumento"))?,
        )?),
        "hiddenServers" => json!(node.hidden_servers()?),
        "friendCode" => json!(node.friend_code().await),
        "addContact" => json!(node.add_contact(&need(a.code)?)?),
        "contacts" => json!(node.contacts()?),
        "banMember" => json!(node.ban_member(&need(a.server)?, &need(a.id)?)?),
        "unbanMember" => json!(node.unban_member(&need(a.server)?, &need(a.id)?)?),
        "bans" => json!(node.bans(&need(a.server)?)?),
        "silenceMember" => json!(node.silence_member(&need(a.server)?, &need(a.id)?, a.seconds)?),
        "deleteServer" => json!(node.delete_server(&need(a.server)?)?),
        "setServerHosted" => json!(node.set_server_hosted(&need(a.server)?, a.on.unwrap_or(false))?),
        "setServerFileLimit" => {
            json!(node.set_server_file_limit(&need(a.server)?, a.bytes.ok_or(Error::Invalid("faltan argumentos"))?)?)
        }
        "setServerFilesOpen" => json!(node.set_server_files_open(
            &need(a.server)?,
            a.on.ok_or(Error::Invalid("falta un argumento"))?,
        )?),
        "serverStorage" => json!(node.server_storage(&need(a.server)?)?),
        "sendPoll" => json!(node.send_poll(
            &need(a.chat)?,
            a.channel.as_deref(),
            &need(a.text)?,
            &a.options.ok_or(Error::Invalid("faltan argumentos"))?,
            a.multiple.unwrap_or(false),
        )?),
        "votePoll" => json!(node.vote_poll(
            &need(a.chat)?,
            &need(a.id)?,
            &a.choices.ok_or(Error::Invalid("faltan argumentos"))?,
        )?),
        "closePoll" => json!(node.close_poll(&need(a.chat)?, &need(a.id)?)?),
        "inbox" => json!(node.inbox()?),
        "markRead" => json!(node.mark_read(&need(a.chat)?, a.channel.as_deref())?),
        "notes" => json!(node.notes()),
        "createServer" => json!(node.create_server(&need(a.name)?)?),
        "servers" => json!(node.servers()?),
        "createChannel" => json!(node.create_channel(
            &need(a.server)?,
            &need(a.name)?,
            ChannelKind::parse(a.kind.as_deref()).ok_or(Error::Invalid("tipo de canal no válido"))?,
        )?),
        "channels" => json!(node.channels(&need(a.server)?)?),
        "members" => json!(node.members(&need(a.server)?)?),
        "createInvite" => json!(
            node.create_invite(&need(a.server)?, a.expires_in, a.max_uses)
                .await?
        ),
        "invites" => json!(node.invites(&need(a.server)?).await?),
        "revokeInvite" => json!(node.revoke_invite(&need(a.server)?, &need(a.id)?)?),
        "setInvitesOpen" => json!(node.set_invites_open(
            &need(a.server)?,
            a.on.ok_or(Error::Invalid("falta un argumento"))?,
        )?),
        "expelMember" => json!(node.expel_member(&need(a.server)?, &need(a.id)?)?),
        "setAdmin" => json!(node.set_admin(
            &need(a.server)?,
            &need(a.id)?,
            a.on.ok_or(Error::Invalid("falta un argumento"))?,
        )?),
        "joinServer" => json!(node.join_server(&need(a.code)?).await?),
        "sendMessage" => json!(node.send_message_with(
            &need(a.chat)?,
            a.channel.as_deref(),
            &need(a.text)?,
            a.reply_to.as_deref(),
            a.thread.as_deref(),
            &mentions(&a.mentions)?,
        )?),
        "drafts" => json!(node.drafts()?),
        "setDraft" => json!(node.set_draft(&DraftView {
            chat: a.chat,
            channel: a.channel,
            thread: a.thread,
            kind: a.kind,
            text: need(a.text)?,
            caret: a.caret.unwrap_or(0),
            reply_to: a.reply_to,
        })?),
        "message" => json!(node.message(&need(a.chat)?, &need(a.id)?)?),
        "thread" => json!(node.thread(&need(a.chat)?, &need(a.id)?)?),
        "markThreadRead" => json!(node.mark_thread_read(&need(a.chat)?, &need(a.id)?)?),
        "voice" => json!(node.voice()),
        "voiceJoin" => json!(node.voice_join(&need(a.server)?, &need(a.channel)?)?),
        "voiceLeave" => json!(node.voice_leave()?),
        "voiceSet" => json!(node.voice_set(a.muted, a.deafened)?),
        "videoSet" => json!(node.video_set(a.on.unwrap_or(false), a.device.as_deref())?),
        "videoDevices" => json!(node.video_devices()?),
        "screens" => json!(node.screens()?),
        "screenSet" => json!(node.screen_set(a.on.unwrap_or(false), a.device.as_deref())?),
        "setVideoDevice" => json!(node.set_video_device(a.device.as_deref())?),
        "audioDevices" => json!(node.audio_devices()?),
        "setAudioDevices" => {
            json!(node.set_audio_devices(a.input.as_deref(), a.output.as_deref())?)
        }
        "micTest" => json!(node.mic_test(a.on.unwrap_or(false))?),
        "uploadBegin" => json!(node.upload_begin()?),
        "uploadAppend" => {
            let data = BASE64
                .decode(need(a.data)?.as_bytes())
                .map_err(|_| Error::Invalid("datos no válidos"))?;
            json!(node.upload_append(&need(a.upload)?, &data)?)
        }
        "uploadCancel" => json!(node.upload_cancel(&need(a.upload)?)?),
        "sendFile" => json!(node.send_file(
            &need(a.chat)?,
            a.channel.as_deref(),
            a.text.as_deref().unwrap_or(""),
            a.reply_to.as_deref(),
            a.thread.as_deref(),
            Attachment {
                upload: &need(a.upload)?,
                name: &need(a.name)?,
                mime: a.mime.as_deref().unwrap_or(""),
                thumb: image(&a.thumb)?,
                width: a.width.unwrap_or(0),
                height: a.height.unwrap_or(0),
            },
        )?),
        "stickerPacks" => json!(node.sticker_packs()?),
        "stickerPackCreate" => {
            json!(node.sticker_pack_create(&need(a.name)?, stickers(&a.stickers))?)
        }
        "stickerPackEdit" => json!(node.sticker_pack_edit(
            &need(a.pack)?,
            a.name.as_deref(),
            stickers(&a.stickers),
            a.ids.as_deref().unwrap_or(&[]),
        )?),
        "stickerPackDelete" => json!(node.sticker_pack_delete(&need(a.pack)?)?),
        "stickerPackSave" => json!(node.sticker_pack_save(&need(a.chat)?, &need(a.id)?)?),
        "sendSticker" => json!(node.send_sticker(
            &need(a.chat)?,
            a.channel.as_deref(),
            a.reply_to.as_deref(),
            a.thread.as_deref(),
            &need(a.pack)?,
            &need(a.id)?,
        )?),
        "gifs" => json!(node.gifs()?),
        "gifFavorite" => json!(node.gif_favorite(&need(a.id)?, a.on.unwrap_or(true))?),
        "sendGif" => json!(node.send_gif(
            &need(a.chat)?,
            a.channel.as_deref(),
            a.reply_to.as_deref(),
            a.thread.as_deref(),
            &need(a.id)?,
        )?),
        "download" => json!(node.download(&need(a.id)?)?),
        "readFile" => json!(BASE64.encode(&node.read_file(&need(a.id)?, a.part.unwrap_or(0))?)),
        "editMessage" => json!(node.edit_message_with(
            &need(a.chat)?,
            &need(a.id)?,
            &need(a.text)?,
            &mentions(&a.mentions)?,
        )?),
        "setHandle" => json!(node.set_handle(&need(a.text)?)?),
        "setMemberHandle" => {
            json!(node.set_member_handle(&need(a.server)?, &need(a.id)?, &need(a.text)?)?)
        }
        "findPeople" => json!(node.find_people(&need(a.text)?)?),
        "games" => json!(node.games()?),
        "playingNow" => json!(node.playing_now()?),
        "setGameActivity" => {
            json!(node.set_game_activity(a.on.ok_or(Error::Invalid("falta un argumento"))?)?)
        }
        "runningApps" => json!(node.running_apps().await?),
        "addGame" => json!(node.add_game(&need(a.name)?, &need(a.text)?)?),
        "removeGame" => json!(node.remove_game(&need(a.text)?)?),
        "addPerson" => json!(node.add_person(&need(a.id)?)?),
        "deleteMessage" => json!(node.delete_message(&need(a.chat)?, &need(a.id)?)?),
        "react" => json!(node.react(
            &need(a.chat)?,
            &need(a.id)?,
            &need(a.emoji)?,
            a.on.unwrap_or(true),
        )?),
        "messages" => json!(node.messages(
            &need(a.chat)?,
            a.channel.as_deref(),
            a.before,
            a.limit.unwrap_or(100),
        )?),
        "search" => json!(node.search(
            &need(a.chat)?,
            a.channel.as_deref(),
            &need(a.text)?,
            a.before,
            a.limit.unwrap_or(30),
        )?),
        "media" => json!(node.media(
            &need(a.chat)?,
            a.channel.as_deref(),
            &need(a.kind)?,
            a.text.as_deref().unwrap_or(""),
            a.before,
            a.limit.unwrap_or(60),
        )?),
        "links" => json!(node.links(
            &need(a.chat)?,
            a.channel.as_deref(),
            a.text.as_deref().unwrap_or(""),
            a.before,
            a.limit.unwrap_or(40),
        )?),
        "setAutoImages" => json!(node.set_auto_images(&need(a.kind)?)?),
        "setLinkPreviews" => {
            json!(node.set_link_previews(a.on.ok_or(Error::Invalid("falta un argumento"))?)?)
        }
        "mediaCounts" => json!(node.media_counts(&need(a.chat)?, a.channel.as_deref())?),
        "messagesFrom" => json!(node.messages_from(
            &need(a.chat)?,
            a.channel.as_deref(),
            &need(a.id)?,
            a.limit.unwrap_or(50),
        )?),
        "artifacts" => json!(node.artifacts(&need(a.chat)?, a.channel.as_deref())?),
        "addConverter" => json!(node.add_converter(&need(a.chat)?, a.channel.as_deref())?),
        "addBoard" => json!(node.add_board(&need(a.chat)?, a.channel.as_deref())?),
        "addCalendar" => json!(node.add_calendar(&need(a.chat)?, a.channel.as_deref())?),
        "calendar" => json!(node.calendar(&need(a.chat)?, a.channel.as_deref())?),
        "calendarPut" => json!(node.calendar_put(
            &need(a.chat)?,
            a.channel.as_deref(),
            a.id.as_deref(),
            &need(a.title)?,
            a.note.as_deref().unwrap_or(""),
            a.start.ok_or(Error::Invalid("faltan argumentos"))?,
            a.end.ok_or(Error::Invalid("faltan argumentos"))?,
            a.all_day.unwrap_or(false),
            a.color.unwrap_or(0),
            &a.members.unwrap_or_default(),
        )?),
        "calendarDelete" => json!(node.calendar_delete(&need(a.chat)?, &need(a.id)?)?),
        "addWiki" => json!(node.add_wiki(&need(a.chat)?, a.channel.as_deref())?),
        "wiki" => json!(node.wiki(
            &need(a.chat)?,
            a.channel.as_deref(),
            a.text.as_deref().unwrap_or(""),
        )?),
        "wikiArticle" => json!(node.wiki_article(&need(a.chat)?, &need(a.id)?)?),
        "wikiAdd" => json!(node.wiki_add(
            &need(a.chat)?,
            a.channel.as_deref(),
            &need(a.title)?,
            &need(a.text)?,
            match a.kind.as_deref() {
                None | Some("article") => false,
                Some("skill") => true,
                Some(_) => return Err(Error::Invalid("tipo de artículo no válido")),
            },
        )?),
        "wikiEdit" => json!(node.wiki_edit(
            &need(a.chat)?,
            &need(a.id)?,
            &need(a.title)?,
            &need(a.text)?,
        )?),
        "wikiVote" => json!(node.wiki_vote(&need(a.chat)?, &need(a.id)?, &need(a.kind)?)?),
        "wikiDelete" => json!(node.wiki_delete(&need(a.chat)?, &need(a.id)?)?),
        "addTasks" => json!(node.add_tasks(&need(a.chat)?, a.channel.as_deref())?),
        "tasks" => json!(node.tasks(&need(a.chat)?, a.channel.as_deref())?),
        "taskAdd" => json!(node.task_add(
            &need(a.chat)?,
            a.channel.as_deref(),
            &need(a.title)?,
            a.note.as_deref().unwrap_or(""),
            &need(a.member)?,
        )?),
        "taskEdit" => json!(node.task_edit(
            &need(a.chat)?,
            &need(a.id)?,
            &need(a.title)?,
            a.note.as_deref().unwrap_or(""),
            &need(a.member)?,
        )?),
        "taskDone" => json!(node.task_done(&need(a.chat)?, &need(a.id)?, a.on.unwrap_or(true))?),
        "taskDelete" => json!(node.task_delete(&need(a.chat)?, &need(a.id)?)?),
        "board" => json!(node.board(&need(a.chat)?, a.channel.as_deref())?),
        "boardPut" => json!(
            node.board_put(
                &need(a.chat)?,
                a.channel.as_deref(),
                a.items
                    .ok_or(Error::Invalid("faltan argumentos"))?
                    .into_iter()
                    .map(|i| (i.id, i.data))
                    .collect(),
            )?
        ),
        "boardDel" => json!(node.board_del(
            &need(a.chat)?,
            a.channel.as_deref(),
            a.ids.ok_or(Error::Invalid("faltan argumentos"))?,
        )?),
        "boardLive" => {
            json!(node.board_live(&need(a.chat)?, a.channel.as_deref(), need(a.data)?,)?)
        }
        _ => return Err(Error::Invalid("orden desconocida")),
    })
}

fn image(data: &Option<String>) -> Result<Option<Vec<u8>>> {
    data.as_ref()
        .map(|d| {
            BASE64
                .decode(d.as_bytes())
                .map_err(|_| Error::Invalid("imagen no válida"))
        })
        .transpose()
}

fn need(value: Option<String>) -> Result<String> {
    value.ok_or(Error::Invalid("faltan argumentos"))
}
