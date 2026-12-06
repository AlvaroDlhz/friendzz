//! Mide a cuántas imágenes por segundo comprime la gráfica de este equipo y
//! si el caudal sigue el objetivo.
//!
//!     cargo run -p friendzz-video --release --example bench -- [ancho alto fps segundos mbps salida.h264]
//!
//! Con `mbps` a 0 se comprime a calidad fija. La imagen de prueba imita una
//! cámara: fondo suave, cosas que se mueven y algo de grano; a mitad de la
//! prueba el movimiento se multiplica, para ver cómo reacciona el caudal.

use std::{
    io::Write,
    time::{Duration, Instant},
};

use friendzz_video::{Encoder, EncoderConfig, RateControl};

const START_QUALITY: u32 = 30;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let num = |i: usize, default: f64| args.get(i).and_then(|a| a.parse().ok()).unwrap_or(default);
    let (width, height, fps, seconds) = (
        num(0, 1920.0) as u32,
        num(1, 1080.0) as u32,
        num(2, 60.0) as u32,
        num(3, 10.0) as u32,
    );
    let mbps = num(4, 8.0);
    let output = args.get(5);

    let mut encoder = Encoder::open(&EncoderConfig {
        width,
        height,
        fps,
        quality: START_QUALITY,
        bitrate: 1_500_000,
        keyframe_every: fps * 2,
        device: None,
    })?;
    let mut rate =
        (mbps > 0.0).then(|| RateControl::new((mbps * 1e6) as u64, fps, START_QUALITY, (18, 46)));

    let (w, h) = (width as usize, height as usize);
    let mut luma = vec![0u8; w * h];
    let mut chroma = vec![128u8; w * h / 2];
    let total = (fps * seconds) as usize;
    let mut file = output.map(std::fs::File::create).transpose()?;
    let (mut bytes, mut packets) = (0usize, 0usize);
    let (mut drawing, mut slowest) = (Duration::ZERO, Duration::ZERO);
    let mut noise = 0x2545_f491u32;
    // Por segundo: bytes y calidades usadas.
    let mut per_second: Vec<(usize, u32, u32)> = vec![(0, 51, 0); seconds as usize];

    let started = Instant::now();
    for i in 0..total {
        let t = Instant::now();
        let busy = i >= total / 2;
        let speed = if busy { 23 } else { 3 };
        let grain = if busy { 15 } else { 3 };
        for y in 0..h {
            let row = &mut luma[y * w..(y + 1) * w];
            for (x, px) in row.iter_mut().enumerate() {
                noise ^= noise << 13;
                noise ^= noise >> 17;
                noise ^= noise << 5;
                let base = 60 + (x + y) * 120 / (w + h);
                *px = (base as u32 + noise % grain) as u8;
            }
        }
        // Rectángulos que se pasean por la imagen.
        for n in 0..12usize {
            let size = 80 + n * 14;
            let x0 = (n * 311 + i * speed * (1 + n % 3)) % (w - size);
            let y0 = (n * 173 + i * speed * (1 + n % 2) / 2) % (h - size);
            for y in y0..y0 + size {
                luma[y * w + x0..y * w + x0 + size].fill((30 + n * 18) as u8);
            }
        }
        for (n, px) in chroma.iter_mut().enumerate() {
            *px = (110 + (n % w) * 40 / w) as u8;
        }
        drawing += t.elapsed();

        let t = Instant::now();
        let used = encoder.quality();
        let out = encoder.encode(&luma, &chroma, false)?;
        slowest = slowest.max(t.elapsed());
        for packet in out {
            bytes += packet.data.len();
            packets += 1;
            let second = &mut per_second[(i / fps as usize).min(seconds as usize - 1)];
            second.0 += packet.data.len();
            second.1 = second.1.min(used);
            second.2 = second.2.max(used);
            if let Some(rate) = &mut rate {
                encoder.set_quality(rate.frame(packet.data.len(), packet.key));
            }
            if let Some(file) = &mut file {
                file.write_all(&packet.data)?;
            }
        }
    }
    for packet in encoder.finish()? {
        bytes += packet.data.len();
        packets += 1;
        if let Some(file) = &mut file {
            file.write_all(&packet.data)?;
        }
    }
    let compressing = started.elapsed() - drawing;

    println!(
        "{width}x{height} a {fps} fps, {seconds} s, objetivo {}",
        if mbps > 0.0 {
            format!("{mbps} Mbps")
        } else {
            format!("calidad fija {START_QUALITY}")
        }
    );
    println!("imágenes: {total} entregadas, {packets} comprimidas");
    println!(
        "comprimir: {:.0} fps ({:.1} ms por imagen, la más lenta {:.1} ms)",
        total as f64 / compressing.as_secs_f64(),
        compressing.as_secs_f64() * 1000.0 / total as f64,
        slowest.as_secs_f64() * 1000.0
    );
    println!(
        "caudal medio: {:.1} Mbps",
        bytes as f64 * 8.0 / seconds as f64 / 1e6
    );
    for (second, (bytes, low, high)) in per_second.iter().enumerate() {
        println!(
            "  s {:>2}: {:>5.1} Mbps, calidad {low}–{high}",
            second + 1,
            *bytes as f64 * 8.0 / 1e6
        );
    }
    Ok(())
}
