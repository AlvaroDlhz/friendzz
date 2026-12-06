//! Códigos que se copian y pegan: el de amigo y la invitación a un servidor.

use data_encoding::BASE64URL_NOPAD;
use iroh::EndpointAddr;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{
    error::{Error, Result},
    event::Id32,
};

const FRIEND_PREFIX: &str = "fzu_";
const INVITE_PREFIX: &str = "fzs_";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FriendCode {
    pub addr: EndpointAddr,
    /// Huella de la clave post-cuántica de quien da el código.
    pub pq: Id32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerInvite {
    pub server: Id32,
    pub token: [u8; 16],
    pub inviter: EndpointAddr,
    /// Huella de la clave post-cuántica de quien invita.
    pub inviter_pq: Id32,
}

impl FriendCode {
    pub fn encode(&self) -> String {
        encode(FRIEND_PREFIX, self)
    }
    pub fn decode(s: &str) -> Result<Self> {
        decode(FRIEND_PREFIX, s)
    }
}

impl ServerInvite {
    pub fn encode(&self) -> String {
        encode(INVITE_PREFIX, self)
    }
    pub fn decode(s: &str) -> Result<Self> {
        decode(INVITE_PREFIX, s)
    }
}

fn encode<T: Serialize>(prefix: &str, value: &T) -> String {
    let bytes = postcard::to_stdvec(value).expect("serializar código");
    format!("{prefix}{}", BASE64URL_NOPAD.encode(&bytes))
}

fn decode<T: DeserializeOwned>(prefix: &str, s: &str) -> Result<T> {
    let s = s.trim();
    let body = s.strip_prefix(prefix).ok_or_else(|| misplaced(s))?;
    let bytes = BASE64URL_NOPAD
        .decode(body.as_bytes())
        .map_err(|_| Error::BadCode)?;
    postcard::from_bytes(&bytes).map_err(|_| Error::BadCode)
}

/// Un código bueno pegado donde no toca merece decir dónde va.
fn misplaced(s: &str) -> Error {
    if s.starts_with(INVITE_PREFIX) {
        Error::Invalid(
            "esto es una invitación a un servidor, no el código de una persona; \
             pégala en «Unirme a un servidor»",
        )
    } else if s.starts_with(FRIEND_PREFIX) {
        Error::Invalid(
            "esto es el código de una persona, no una invitación a un servidor; \
             pégalo en «Añadir contacto»",
        )
    } else {
        Error::BadCode
    }
}
