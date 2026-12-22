//! Núcleo de friendzz: un nodo P2P sin servidor central.
//!
//! Cada instancia guarda sus datos en SQLite y se sincroniza directamente con
//! otros nodos sobre iroh (QUIC). Todo lo que se comparte son eventos firmados
//! agrupados en registros ("logs"): uno por conversación directa y uno por
//! servidor.

mod account;
pub mod api;
#[cfg(feature = "audio")]
mod audio;
mod codes;
mod crypto;
mod disk;
mod error;
mod event;
mod files;
mod games;
mod links;
mod node;
mod phrase;
pub mod progress;
mod proto;
pub mod rt;
mod store;
pub mod video;
mod views;
pub mod voice;

pub use error::{Error, Result};
pub use event::Mention;
pub use node::{Attachment, Config, DbKey, KeyStore, Network, Node};
pub use views::*;
