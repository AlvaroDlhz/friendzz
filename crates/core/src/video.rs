//! Vídeo de una llamada: de la cámara o la pantalla a la red y de la red a
//! la interfaz.
//!
//! Las imágenes se comprimen aquí (con `friendzz-video`, si esta compilación
//! lo incluye) y viajan ya comprimidas; quien las recibe se las pasa tal
//! cual a la interfaz, que es la que las descomprime y las pinta.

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
    #[cfg(feature = "video")]
    {
        friendzz_video::cameras()
            .into_iter()
            .map(|c| (c.name, c.device))
            .collect()
    }
    #[cfg(not(feature = "video"))]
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
    #[cfg(feature = "video")]
    {
        Ok(friendzz_video::screens()
            .map_err(|e| Error::Net(e.to_string()))?
            .into_iter()
            .map(|s| Screen {
                name: s.name,
                width: s.width,
                height: s.height,
                primary: s.primary,
            })
            .collect())
    }
    #[cfg(not(feature = "video"))]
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

/// Lo que se pide a la cámara; da lo más parecido que tenga.
#[cfg(feature = "video")]
const WANT: (u32, u32, u32) = (1920, 1080, 60);
/// La pantalla se reduce hasta caber aquí. Va más despacio que la cámara:
/// lo que importa es que el texto se lea.
#[cfg(feature = "video")]
const WANT_SCREEN: (u32, u32, u32) = (1920, 1080, 30);
/// Caudal de partida, en bits por píxel y segundo, y sus límites.
#[cfg(feature = "video")]
const BITS_PER_PIXEL: f64 = 0.1;
#[cfg(feature = "video")]
const BITRATE_RANGE: (u64, u64) = (400_000, 8_000_000);
/// Caudal que le toca a un vídeo de ese tamaño y ritmo.
#[cfg(feature = "video")]
fn bitrate_for(width: u32, height: u32, fps: u32) -> u64 {
    ((width as f64 * height as f64 * fps as f64 * BITS_PER_PIXEL) as u64)
        .clamp(BITRATE_RANGE.0, BITRATE_RANGE.1)
}
/// Tiempo mínimo entre dos imágenes completas pedidas fuera de turno.
#[cfg(feature = "video")]
const KEY_EVERY: std::time::Duration = std::time::Duration::from_millis(700);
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

/// La cámara encendida o la pantalla que se comparte: un hilo que lee,
/// comprime y entrega. Al soltarlo, para.
pub struct Camera {
    stop: Arc<AtomicBool>,
    key: Arc<AtomicBool>,
    #[cfg(not(target_family = "wasm"))]
    thread: Option<std::thread::JoinHandle<()>>,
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

    /// Enciende la cámara o empieza a mirar la pantalla. `send` recibe cada
    /// imagen comprimida, con `peer` sin rellenar; `failed`, el motivo si
    /// deja de funcionar a medias.
    #[cfg(feature = "video")]
    pub fn start(
        feed: Feed,
        send: impl Fn(VideoFrame) + Send + 'static,
        failed: impl FnOnce(String) + Send + 'static,
    ) -> Result<Camera> {
        use friendzz_video::{Encoder, EncoderConfig, RateControl, Source, SourceConfig};
        use std::time::Instant;

        let screen = feed.is_screen();
        // La pantalla parte de más calidad y no baja tanto: es texto.
        let (start_quality, quality_range) = if screen { (24, (16, 42)) } else { (28, (18, 46)) };
        let want = if screen { WANT_SCREEN } else { WANT };
        let (Feed::Camera(device) | Feed::Screen(device)) = feed;
        let stop = Arc::new(AtomicBool::new(false));
        let key = Arc::new(AtomicBool::new(false));
        let (ready, opened) = std::sync::mpsc::sync_channel::<Result<()>>(1);
        let (stopping, wants_key) = (stop.clone(), key.clone());
        let thread = std::thread::Builder::new()
            .name("video".into())
            .spawn(move || {
                // La cámara y el compresor se abren en su hilo, que es donde
                // viven; quien encendió espera a saber si se pudo.
                let open = || -> std::result::Result<_, friendzz_video::Error> {
                    let source = Source::open(&SourceConfig {
                        device,
                        screen,
                        width: want.0,
                        height: want.1,
                        fps: want.2,
                    })?;
                    let ((width, height), fps) = (source.size(), source.fps());
                    let encoder = Encoder::open(&EncoderConfig {
                        width,
                        height,
                        fps,
                        quality: start_quality,
                        bitrate: bitrate_for(width, height, fps),
                        keyframe_every: fps * 4,
                        device: None,
                    })?;
                    Ok((source, encoder))
                };
                let (mut source, mut encoder) = match open() {
                    Ok(opened) => {
                        let _ = ready.send(Ok(()));
                        opened
                    }
                    Err(e) => {
                        let _ = ready.send(Err(Error::Net(e.to_string())));
                        return;
                    }
                };
                let ((width, height), fps) = (source.size(), source.fps());
                let bitrate = bitrate_for(width, height, fps);
                let mut rate = RateControl::new(bitrate, fps, start_quality, quality_range);
                let mut seq = 0u32;
                let mut last_key = Instant::now();
                let mut step = || -> std::result::Result<(), friendzz_video::Error> {
                    let (luma, chroma) = source.read()?;
                    let force =
                        wants_key.load(Ordering::Relaxed) && last_key.elapsed() >= KEY_EVERY;
                    for packet in encoder.encode(luma, chroma, force)? {
                        if packet.key {
                            wants_key.store(false, Ordering::Relaxed);
                            last_key = Instant::now();
                        }
                        encoder.set_quality(rate.frame(packet.data.len(), packet.key));
                        send(VideoFrame {
                            peer: [0; 32],
                            seq,
                            key: packet.key,
                            end: false,
                            screen,
                            width: width as u16,
                            height: height as u16,
                            data: packet.data,
                        });
                        seq = seq.wrapping_add(1);
                    }
                    Ok(())
                };
                while !stopping.load(Ordering::Relaxed) {
                    if let Err(e) = step() {
                        failed(e.to_string());
                        return;
                    }
                }
            })
            .map_err(Error::Io)?;
        opened
            .recv()
            .map_err(|_| Error::Net("el vídeo no respondió".into()))??;
        Ok(Camera {
            stop,
            key,
            thread: Some(thread),
        })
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
            stop: Arc::new(AtomicBool::new(false)),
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

    #[cfg(all(not(feature = "video"), not(target_family = "wasm")))]
    pub fn start(
        _feed: Feed,
        _send: impl Fn(VideoFrame) + Send + 'static,
        _failed: impl FnOnce(String) + Send + 'static,
    ) -> Result<Camera> {
        Err(Error::Invalid("esta versión no incluye vídeo"))
    }
}

impl Drop for Camera {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        #[cfg(not(target_family = "wasm"))]
        if let Some(thread) = self.thread.take()
            && thread.thread().id() != std::thread::current().id()
        {
            let _ = thread.join();
        }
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
