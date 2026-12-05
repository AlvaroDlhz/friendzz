//! Punto de entrada único para la interfaz: un nombre de orden y sus
//! argumentos en JSON. Lo usan tanto la app de escritorio como el servidor
//! de desarrollo, de modo que ambas exponen exactamente lo mismo.

use data_encoding::BASE64;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    error::{Error, Result},
    node::{Attachment, Node},
};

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
    before: Option<u64>,
    limit: Option<u32>,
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
        "friendCode" => json!(node.friend_code().await),
        "addContact" => json!(node.add_contact(&need(a.code)?)?),
        "contacts" => json!(node.contacts()?),
        "createServer" => json!(node.create_server(&need(a.name)?)?),
        "servers" => json!(node.servers()?),
        "createChannel" => json!(node.create_channel(
            &need(a.server)?,
            &need(a.name)?,
            a.kind.as_deref() == Some("voice"),
        )?),
        "channels" => json!(node.channels(&need(a.server)?)?),
        "members" => json!(node.members(&need(a.server)?)?),
        "createInvite" => json!(node.create_invite(&need(a.server)?).await?),
        "joinServer" => json!(node.join_server(&need(a.code)?).await?),
        "sendMessage" => json!(node.send_message(
            &need(a.chat)?,
            a.channel.as_deref(),
            &need(a.text)?,
            a.reply_to.as_deref(),
        )?),
        "voice" => json!(node.voice()),
        "voiceJoin" => json!(node.voice_join(&need(a.server)?, &need(a.channel)?)?),
        "voiceLeave" => json!(node.voice_leave()?),
        "voiceSet" => json!(node.voice_set(a.muted, a.deafened)?),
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
            Attachment {
                upload: &need(a.upload)?,
                name: &need(a.name)?,
                mime: a.mime.as_deref().unwrap_or(""),
                thumb: image(&a.thumb)?,
                width: a.width.unwrap_or(0),
                height: a.height.unwrap_or(0),
            },
        )?),
        "download" => json!(node.download(&need(a.id)?)?),
        "readFile" => json!(BASE64.encode(&node.read_file(&need(a.id)?, a.part.unwrap_or(0))?)),
        "editMessage" => json!(node.edit_message(&need(a.chat)?, &need(a.id)?, &need(a.text)?)?),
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
