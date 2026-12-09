//! Vídeo de friendzz: leer la cámara o la pantalla y comprimir H.264 con la gráfica del
//! equipo. Enviarlo y mostrarlo es cosa del núcleo y de la interfaz.
//!
//! Todo va sobre FFmpeg, que es quien sabe hablar con cada gráfica: aquí
//! queda encerrado el código inseguro que lo llama.

mod devices;
mod encoder;
mod rate;
mod screens;
mod source;

pub use devices::{CameraInfo, cameras};
pub use encoder::{Encoder, EncoderConfig, Packet};
pub use rate::RateControl;
pub use screens::{ScreenInfo, screens};
pub use source::{Source, SourceConfig, TEST_DEVICE};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Este equipo no tiene con qué comprimir de ese modo.
    #[error("este equipo no puede comprimir vídeo así: {0}")]
    Unsupported(String),
    #[error("vídeo: {what} ({detail})")]
    Ffmpeg { what: &'static str, detail: String },
    #[error("{0}")]
    Invalid(&'static str),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
