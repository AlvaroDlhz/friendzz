//! Códigos que se copian y pegan: el de amigo y la invitación a un servidor.
//!
//! Los dos nombran a una persona y dicen a qué equipos suyos llamar. Cada uno
//! tiene dos formas. En la de siempre, lo primero es la dirección del primer
//! equipo de esa persona, que es lo único que miran las versiones anteriores.
//! La otra es para cuando ese equipo está de baja o no existe: lleva otro
//! prefijo, para que una versión anterior no la entienda y no llame a quien
//! lo tenga ahora.

use data_encoding::BASE64URL_NOPAD;
use iroh::EndpointAddr;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{
    account::{Gone, card_ok},
    error::{Error, Result},
    event::Id32,
};

const FRIEND_PREFIX: &str = "fzu_";
const INVITE_PREFIX: &str = "fzs_";
/// Sin primer equipo.
const FRIEND2_PREFIX: &str = "fzu2_";
const INVITE2_PREFIX: &str = "fzs2_";

/// Direcciones que lleva un código, además de la del primer equipo.
pub const MAX_VIA: usize = 3;
const TAIL_VERSION: u8 = 1;

/// De quién es un código y cómo llegar a esa persona.
#[derive(Debug, Clone, PartialEq)]
pub struct Who {
    pub person: Id32,
    /// Huella de su clave post-cuántica.
    pub pq: Id32,
    /// La dirección de su primer equipo, si se le puede llamar.
    pub first: Option<EndpointAddr>,
    /// La huella de su principal, firmada por ella.
    pub card: Option<Card>,
    /// Sus demás equipos, empezando por el que conviene llamar.
    pub via: Vec<EndpointAddr>,
    /// Si el primero está de baja, la prueba.
    pub gone: Option<Gone>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Card {
    pub root: Id32,
    pub sig: Vec<u8>,
}

/// Lo que va detrás de la parte antigua, tras un byte de versión. Lo que se
/// añada irá detrás de esto: aquí no se mira lo que sobra.
#[derive(Serialize, Deserialize)]
struct Tail {
    card: Option<Card>,
    via: Vec<EndpointAddr>,
}

#[derive(Debug, Clone)]
pub struct FriendCode(pub Who);

#[derive(Debug, Clone)]
pub struct ServerInvite {
    pub server: Id32,
    pub token: [u8; 16],
    /// Quién aloja el servidor, o quien invita.
    pub who: Who,
}

// Las partes antiguas, tal como las leen las versiones anteriores.
#[derive(Serialize, Deserialize)]
struct OldFriend {
    addr: EndpointAddr,
    pq: Id32,
}

#[derive(Serialize, Deserialize)]
struct OldInvite {
    server: Id32,
    token: [u8; 16],
    inviter: EndpointAddr,
    inviter_pq: Id32,
}

impl Who {
    /// Todas las direcciones que lleva.
    pub fn addrs(&self) -> impl Iterator<Item = &EndpointAddr> {
        self.first.iter().chain(&self.via)
    }

    fn tail(&self) -> Vec<u8> {
        let mut out = vec![TAIL_VERSION];
        out.extend(bytes(&Tail {
            card: self.card.clone(),
            via: self.via.iter().take(MAX_VIA).cloned().collect(),
        }));
        if let Some(gone) = self.gone.as_ref().filter(|_| self.first.is_none()) {
            out.extend(bytes(gone));
        }
        out
    }

    /// Una tarjeta que no valga se ignora entera: no se fija ninguna
    /// principal porque lo diga un código.
    fn read(person: Id32, pq: Id32, first: Option<EndpointAddr>, rest: &[u8]) -> Who {
        let tail = match rest.split_first() {
            Some((&TAIL_VERSION, rest)) => postcard::take_from_bytes::<Tail>(rest).ok(),
            _ => None,
        };
        let (card, mut via, gone) = tail.map_or((None, Vec::new(), None), |(t, rest)| {
            let gone = postcard::take_from_bytes::<Gone>(rest).ok().map(|(gone, _)| gone);
            (t.card, t.via, gone.filter(|_| first.is_none()))
        });
        via.retain(|addr| *addr.id.as_bytes() != person);
        via.truncate(MAX_VIA);
        Who {
            person,
            pq,
            first,
            card: card.filter(|c| card_ok(&person, &pq, &c.root, &c.sig)),
            via,
            gone,
        }
    }
}

impl FriendCode {
    pub fn encode(&self) -> String {
        let who = &self.0;
        match &who.first {
            Some(addr) => {
                let old = OldFriend { addr: addr.clone(), pq: who.pq };
                encode(FRIEND_PREFIX, &old, who)
            }
            None => encode(FRIEND2_PREFIX, &(who.person, who.pq), who),
        }
    }

    pub fn decode(s: &str) -> Result<Self> {
        if let Some((code, rest)) = body::<OldFriend>(FRIEND_PREFIX, s)? {
            let person = *code.addr.id.as_bytes();
            return Ok(FriendCode(Who::read(person, code.pq, Some(code.addr), &rest)));
        }
        if let Some(((person, pq), rest)) = body::<(Id32, Id32)>(FRIEND2_PREFIX, s)? {
            let who = Who::read(person, pq, None, &rest);
            return if who.via.is_empty() { Err(Error::BadCode) } else { Ok(FriendCode(who)) };
        }
        Err(misplaced(s))
    }
}

impl ServerInvite {
    pub fn encode(&self) -> String {
        let (server, token, who) = (self.server, self.token, &self.who);
        match &who.first {
            Some(addr) => {
                let (inviter, inviter_pq) = (addr.clone(), who.pq);
                let old = OldInvite { server, token, inviter, inviter_pq };
                encode(INVITE_PREFIX, &old, who)
            }
            None => encode(INVITE2_PREFIX, &(server, token, who.person, who.pq), who),
        }
    }

    pub fn decode(s: &str) -> Result<Self> {
        if let Some((code, rest)) = body::<OldInvite>(INVITE_PREFIX, s)? {
            let person = *code.inviter.id.as_bytes();
            return Ok(ServerInvite {
                server: code.server,
                token: code.token,
                who: Who::read(person, code.inviter_pq, Some(code.inviter), &rest),
            });
        }
        type New = (Id32, [u8; 16], Id32, Id32);
        if let Some(((server, token, person, pq), rest)) = body::<New>(INVITE2_PREFIX, s)? {
            let who = Who::read(person, pq, None, &rest);
            return if who.via.is_empty() {
                Err(Error::BadCode)
            } else {
                Ok(ServerInvite { server, token, who })
            };
        }
        Err(misplaced(s))
    }
}

fn bytes<T: Serialize>(value: &T) -> Vec<u8> {
    postcard::to_stdvec(value).expect("serializar código")
}

fn encode<T: Serialize>(prefix: &str, value: &T, who: &Who) -> String {
    let all = [bytes(value), who.tail()].concat();
    format!("{prefix}{}", BASE64URL_NOPAD.encode(&all))
}

/// Lo que lleva un código con ese prefijo, y lo que sobra. `None` si el
/// prefijo es otro.
fn body<T: DeserializeOwned>(prefix: &str, s: &str) -> Result<Option<(T, Vec<u8>)>> {
    let Some(body) = s.trim().strip_prefix(prefix) else {
        return Ok(None);
    };
    let bytes = BASE64URL_NOPAD
        .decode(body.as_bytes())
        .map_err(|_| Error::BadCode)?;
    let (value, rest) = postcard::take_from_bytes(&bytes).map_err(|_| Error::BadCode)?;
    Ok(Some((value, rest.to_vec())))
}

/// Un código bueno pegado donde no toca merece decir dónde va.
fn misplaced(s: &str) -> Error {
    let s = s.trim();
    if s.starts_with(INVITE_PREFIX) || s.starts_with(INVITE2_PREFIX) {
        Error::Invalid(
            "esto es una invitación a un servidor, no el código de una persona; \
             úsala en «Añadir servidor»",
        )
    } else if s.starts_with(FRIEND_PREFIX) || s.starts_with(FRIEND2_PREFIX) {
        Error::Invalid(
            "esto es el código de una persona, no una invitación a un servidor; \
             pégalo en «Añadir contacto»",
        )
    } else {
        Error::BadCode
    }
}
