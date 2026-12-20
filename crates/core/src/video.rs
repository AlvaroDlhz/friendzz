//! Vídeo de una llamada: de la cámara o la pantalla a la red y de la red a
//! la interfaz.
//!
//! Las imágenes las comprime la página y viajan ya comprimidas; quien las
//! recibe se las pasa tal cual a la interfaz, que es la que las descomprime y
//! las pinta. Fuera del navegador no hay con qué abrir una cámara.

use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use crate::{
    error::{Error, Result},
    event::Id32,
};

/// Las cámaras conectadas ahora: nombre para enseñar y con qué abrirla.
pub fn cameras() -> Vec<(String, String)> {
    Vec::new()
}

/// Una pantalla del equipo que se puede compartir.
#[derive(Debug, Clone)]
pub struct Screen {
    /// Nombre que le da el sistema; con él se elige.
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub primary: bool,
}

/// Las pantallas del equipo, la principal primero. Falla si este equipo no
/// deja compartirlas.
pub fn screens() -> Result<Vec<Screen>> {
    Err(Error::Invalid("esta versión no incluye vídeo"))
}

/// De dónde sale un vídeo mío.
#[derive(Debug, Clone)]
pub enum Feed {
    /// Una cámara (`None`: la primera).
    Camera(Option<String>),
    /// Una pantalla, por su nombre (`None`: la principal).
    Screen(Option<String>),
}

impl Feed {
    pub fn is_screen(&self) -> bool {
        matches!(self, Feed::Screen(_))
    }
}

/// Imágenes fuera de orden que se guardan de alguien esperando la que falta.
const REORDER: usize = 90;
/// Tamaño máximo de una imagen comprimida que se acepta de la red.
pub const MAX_FRAME_BYTES: usize = 4 * 1024 * 1024;

const FLAG_KEY: u8 = 1;
const FLAG_END: u8 = 2;
const FLAG_SCREEN: u8 = 4;

/// Una imagen comprimida (H.264, formato Annex B) de la cámara o de la
/// pantalla de alguien.
#[derive(Debug, Clone)]
pub struct VideoFrame {
    pub peer: Id32,
    pub seq: u32,
    /// Se entiende sin las anteriores.
    pub key: bool,
    /// No trae imagen: esa persona apagó la cámara o dejó de compartir.
    pub end: bool,
    /// Es de su pantalla, no de su cámara.
    pub screen: bool,
    pub width: u16,
    pub height: u16,
    pub data: Vec<u8>,
}

impl VideoFrame {
    /// Como viaja por la red, sin decir de quién es (eso lo da la conexión)
    /// ni si es su pantalla (eso lo dice la marca del flujo).
    pub fn to_wire(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(10 + self.data.len());
        out.push(self.flags());
        out.extend_from_slice(&self.seq.to_le_bytes());
        out.extend_from_slice(&self.width.to_le_bytes());
        out.extend_from_slice(&self.height.to_le_bytes());
        out.extend_from_slice(&self.data);
        out
    }

    pub fn from_wire(peer: Id32, screen: bool, wire: &[u8]) -> Option<Self> {
        let (head, data) = wire.split_first_chunk::<9>()?;
        Some(VideoFrame {
            peer,
            seq: u32::from_le_bytes(head[1..5].try_into().ok()?),
            key: head[0] & FLAG_KEY != 0,
            end: head[0] & FLAG_END != 0,
            screen,
            width: u16::from_le_bytes([head[5], head[6]]),
            height: u16::from_le_bytes([head[7], head[8]]),
            data: data.to_vec(),
        })
    }

    /// Como se entrega a la interfaz: quién, y después lo mismo que por la
    /// red; las marcas dicen si es su pantalla.
    pub fn to_ui(&self) -> Vec<u8> {
        let mut out = self.peer.to_vec();
        out.extend(self.to_wire());
        out
    }

    fn flags(&self) -> u8 {
        (self.key as u8 * FLAG_KEY)
            | (self.end as u8 * FLAG_END)
            | (self.screen as u8 * FLAG_SCREEN)
    }
}

/// Pone en orden las imágenes de una persona. Cada una viaja por su cuenta
/// y pueden adelantarse; el descompresor las necesita seguidas. Si falta
/// alguna (quien envía se salta imágenes cuando la red no da), lo siguiente
/// que vale es una completa.
#[derive(Default)]
pub struct Reorder {
    next: Option<u32>,
    held: BTreeMap<u32, VideoFrame>,
}

impl Reorder {
    /// Entrega la imagen y devuelve las que ya se pueden mostrar, en orden.
    pub fn push(&mut self, frame: VideoFrame) -> Vec<VideoFrame> {
        if frame.end {
            *self = Reorder::default();
            return vec![frame];
        }
        let seq = frame.seq;
        match self.next {
            Some(next) if seq < next => return Vec::new(),
            Some(next) if seq == next => {}
            // Una completa más nueva que lo esperado: se sigue desde ella.
            _ if frame.key => self.held.retain(|held, _| *held > seq),
            _ => {
                self.held.insert(seq, frame);
                // Demasiadas esperando: se suelta lo viejo hasta una completa.
                while self.held.len() > REORDER {
                    self.held.pop_first();
                }
                return match self.held.iter().find(|(_, f)| f.key).map(|(seq, _)| *seq) {
                    Some(key) if self.next.is_none() || self.held.len() >= REORDER => {
                        let frame = self.held.remove(&key).expect("recién vista");
                        self.held.retain(|held, _| *held > key);
                        self.run(frame)
                    }
                    _ => Vec::new(),
                };
            }
        }
        self.run(frame)
    }

    /// `frame` toca ya; detrás van las guardadas que le siguen sin hueco.
    fn run(&mut self, frame: VideoFrame) -> Vec<VideoFrame> {
        let mut next = frame.seq.wrapping_add(1);
        let mut out = vec![frame];
        while let Some(frame) = self.held.remove(&next) {
            next = next.wrapping_add(1);
            out.push(frame);
        }
        self.next = Some(next);
        out
    }
}

/// La cámara encendida o la pantalla que se comparte.
pub struct Camera {
    key: Arc<AtomicBool>,
    /// En el navegador las imágenes las comprime la página: aquí solo se
    /// numeran (ver [`Camera::frame`]).
    #[cfg(target_family = "wasm")]
    seq: std::sync::atomic::AtomicU32,
    #[cfg(target_family = "wasm")]
    screen: bool,
}

impl Camera {
    /// Pide que la próxima imagen sea completa: alguien acaba de llegar o
    /// se perdió algo por el camino.
    pub fn request_key(&self) {
        self.key.store(true, Ordering::Relaxed);
    }

    /// En el navegador no hay nada que abrir aquí: la cámara o la pantalla
    /// las abre la página, que entrega cada imagen ya comprimida.
    #[cfg(target_family = "wasm")]
    pub fn start(
        feed: Feed,
        _send: impl Fn(VideoFrame) + Send + 'static,
        _failed: impl FnOnce(String) + Send + 'static,
    ) -> Result<Camera> {
        Ok(Camera {
            // La primera ha de ser completa.
            key: Arc::new(AtomicBool::new(true)),
            seq: Default::default(),
            screen: feed.is_screen(),
        })
    }

    /// Una imagen comprimida por la página (H.264, Annex B), lista para
    /// enviar.
    #[cfg(target_family = "wasm")]
    pub fn frame(&self, key: bool, width: u16, height: u16, data: Vec<u8>) -> VideoFrame {
        if key {
            self.key.store(false, Ordering::Relaxed);
        }
        VideoFrame {
            peer: [0; 32],
            seq: self.seq.fetch_add(1, Ordering::Relaxed),
            key,
            end: false,
            screen: self.screen,
            width,
            height,
            data,
        }
    }

    /// Si alguien espera una imagen completa.
    #[cfg(target_family = "wasm")]
    pub fn wants_key(&self) -> bool {
        self.key.load(Ordering::Relaxed)
    }

    #[cfg(not(target_family = "wasm"))]
    pub fn start(
        _feed: Feed,
        _send: impl Fn(VideoFrame) + Send + 'static,
        _failed: impl FnOnce(String) + Send + 'static,
    ) -> Result<Camera> {
        Err(Error::Invalid("esta versión no incluye vídeo"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(seq: u32, key: bool) -> VideoFrame {
        VideoFrame {
            peer: [7; 32],
            seq,
            key,
            end: false,
            screen: false,
            width: 640,
            height: 480,
            data: vec![seq as u8; 3],
        }
    }

    fn seqs(frames: Vec<VideoFrame>) -> Vec<u32> {
        frames.into_iter().map(|f| f.seq).collect()
    }

    #[test]
    fn las_imagenes_se_ordenan_y_los_huecos_esperan_una_completa() {
        let mut order = Reorder::default();
        // Hasta la primera completa no hay nada que mostrar.
        assert!(order.push(frame(3, false)).is_empty());
        assert_eq!(seqs(order.push(frame(5, true))), [5]);
        // Las que se adelantan esperan a la que falta.
        assert!(order.push(frame(7, false)).is_empty());
        assert!(order.push(frame(8, false)).is_empty());
        assert_eq!(seqs(order.push(frame(6, false))), [6, 7, 8]);
        // Las repetidas o atrasadas se descartan.
        assert!(order.push(frame(6, false)).is_empty());
        // Quien envía se saltó imágenes: lo que vale es la siguiente completa.
        assert!(order.push(frame(12, false)).is_empty());
        assert!(order.push(frame(14, false)).is_empty());
        assert_eq!(seqs(order.push(frame(13, true))), [13, 14]);
        assert_eq!(seqs(order.push(frame(15, false))), [15]);
    }

    #[test]
    fn el_formato_de_red_se_lee_igual() {
        let sent = VideoFrame {
            key: true,
            ..frame(70_000, false)
        };
        let back = VideoFrame::from_wire([7; 32], false, &sent.to_wire()).unwrap();
        assert_eq!((back.seq, back.key, back.end), (70_000, true, false));
        // Que sea una pantalla lo dice quien la recibe, y así llega a la interfaz.
        let shared = VideoFrame::from_wire([7; 32], true, &sent.to_wire()).unwrap();
        assert_eq!((shared.screen, shared.to_ui()[32] & 4), (true, 4));
        assert_eq!(sent.to_ui()[32] & 4, 0);
        assert_eq!(
            (back.width, back.height, &back.data),
            (640, 480, &sent.data)
        );
        assert_eq!(&sent.to_ui()[..32], &[7; 32]);
        assert!(VideoFrame::from_wire([7; 32], false, &[1, 2, 3]).is_none());
    }
}
