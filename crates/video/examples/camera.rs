//! Abre la cámara (o la imagen de prueba), la comprime un par de segundos y
//! dice qué da. No guarda ni enseña ninguna imagen.
//!
//!     cargo run -p friendzz-video --release --example camera -- [dispositivo|prueba|pantalla] [segundos]
//!
//! Con `pantalla` lista los monitores y comprime el principal.

use std::time::Instant;

use friendzz_video::{Encoder, EncoderConfig, RateControl, Source, SourceConfig};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let device = args.first().cloned();
    let seconds: f64 = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(2.0);

    let screen = device.as_deref() == Some("pantalla");
    if screen {
        for s in friendzz_video::screens()? {
            let main = if s.primary { " (principal)" } else { "" };
            println!("pantalla {}: {}x{} en {},{}{main}", s.name, s.width, s.height, s.x, s.y);
        }
    }
    let mut source = Source::open(&SourceConfig {
        device: device.filter(|_| !screen),
        screen,
        width: 1920,
        height: 1080,
        fps: if screen { 30 } else { 60 },
    })?;
    let ((width, height), fps) = (source.size(), source.fps());
    println!("fuente: {width}x{height} a {fps} fps");

    let mut encoder = Encoder::open(&EncoderConfig {
        width,
        height,
        fps,
        quality: 28,
        bitrate: 1_500_000,
        keyframe_every: fps * 2,
        device: None,
    })?;
    println!("compresor: {}", encoder.name());
    let mut rate = RateControl::new(1_500_000, fps, 28, (18, 46));
    let (mut frames, mut bytes, mut keys) = (0usize, 0usize, 0usize);
    let started = Instant::now();
    while started.elapsed().as_secs_f64() < seconds {
        let (luma, chroma) = source.read()?;
        // Cada segundo se pide una completa fuera de turno, como en una llamada.
        let force = frames > 0 && frames % fps as usize == 0;
        for packet in encoder.encode(luma, chroma, force)? {
            bytes += packet.data.len();
            keys += packet.key as usize;
            encoder.set_quality(rate.frame(packet.data.len(), packet.key));
        }
        frames += 1;
    }
    let elapsed = started.elapsed().as_secs_f64();
    println!(
        "{frames} imágenes ({keys} completas) en {elapsed:.1} s: {:.1} fps reales, {:.2} Mbps",
        frames as f64 / elapsed,
        bytes as f64 * 8.0 / elapsed / 1e6
    );
    Ok(())
}
