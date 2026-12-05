//! Micrófono y altavoces reales del equipo, mediante cpal.
//!
//! El resto del programa trabaja en mono a 48 kHz; aquí se adapta a lo que
//! cada dispositivo admita (canales, frecuencia y formato de muestra).

use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};

use cpal::{
    FromSample, Sample, SampleFormat, SizedSample, Stream, StreamConfig, SupportedStreamConfig,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use tracing::debug;

use crate::voice::{AudioDevices, AudioHost, AudioIo, Capture, Playback, SAMPLE_RATE};

/// Cola máxima entre el dispositivo y el motor: medio segundo.
const MAX_QUEUE: usize = SAMPLE_RATE / 2;

pub struct SystemAudio;

/// El sistema de sonido del equipo.
fn host() -> cpal::Host {
    #[cfg(target_os = "linux")]
    if let Ok(host) = cpal::host_from_id(cpal::HostId::PulseAudio) {
        return host;
    }
    cpal::default_host()
}

type Queue = Arc<Mutex<VecDeque<f32>>>;

fn device_name(device: &cpal::Device) -> Option<String> {
    Some(device.description().ok()?.name().to_string())
}

impl AudioHost for SystemAudio {
    fn devices(&self) -> AudioDevices {
        let host = host();
        let names = |devices: Option<Vec<cpal::Device>>| {
            let mut names: Vec<String> = devices
                .unwrap_or_default()
                .iter()
                .filter_map(device_name)
                .collect();
            names.dedup();
            names
        };
        AudioDevices {
            // Los «Monitor of …» graban lo que suena, no un micrófono.
            inputs: names(host.input_devices().ok().map(Iterator::collect))
                .into_iter()
                .filter(|n| !n.starts_with("Monitor of "))
                .collect(),
            outputs: names(host.output_devices().ok().map(Iterator::collect)),
        }
    }

    fn open(&self, input: Option<&str>, output: Option<&str>, playback: bool) -> AudioIo {
        let host = host();
        let mut io = AudioIo::default();
        let mut problems = Vec::new();

        let mic = input
            .and_then(|name| {
                host.input_devices()
                    .ok()?
                    .find(|d| device_name(d).as_deref() == Some(name))
            })
            .or_else(|| host.default_input_device());
        match mic
            .ok_or_else(|| "no hay micrófono".to_string())
            .and_then(open_capture)
        {
            Ok(capture) => io.capture = Some(Box::new(capture)),
            Err(e) => problems.push(format!("No se pudo abrir el micrófono: {e}.")),
        }

        if playback {
            let speakers = output
                .and_then(|name| {
                    host.output_devices()
                        .ok()?
                        .find(|d| device_name(d).as_deref() == Some(name))
                })
                .or_else(|| host.default_output_device());
            match speakers
                .ok_or_else(|| "no hay salida de audio".to_string())
                .and_then(open_playback)
            {
                Ok(playback) => io.playback = Some(Box::new(playback)),
                Err(e) => problems.push(format!("No se pudo abrir la salida de audio: {e}.")),
            }
        }
        if !problems.is_empty() {
            io.error = Some(problems.join(" "));
        }
        io
    }
}

/// La configuración admitida más cercana a mono 48 kHz en coma flotante.
fn pick(
    ranges: impl Iterator<Item = cpal::SupportedStreamConfigRange>,
    fallback: impl FnOnce() -> Result<SupportedStreamConfig, cpal::Error>,
) -> Result<SupportedStreamConfig, String> {
    let usable =
        |f: SampleFormat| matches!(f, SampleFormat::F32 | SampleFormat::I16 | SampleFormat::U16);
    let best = ranges
        .filter(|r| usable(r.sample_format()))
        .filter_map(|r| r.try_with_sample_rate(SAMPLE_RATE as u32))
        .min_by_key(|c| {
            (
                c.sample_format() != SampleFormat::F32,
                // Mejor mono o estéreo que configuraciones de muchos canales.
                c.channels().max(2),
                c.channels(),
            )
        });
    match best {
        Some(config) => Ok(config),
        None => {
            let config = fallback().map_err(|e| e.to_string())?;
            if usable(config.sample_format()) {
                Ok(config)
            } else {
                Err("formato de audio no admitido".into())
            }
        }
    }
}

// ── Captura ───────────────────────────────────────────────────────────

struct SystemCapture {
    queue: Queue,
    _stream: Stream,
}

impl Capture for SystemCapture {
    fn read(&mut self, out: &mut Vec<f32>) {
        out.extend(self.queue.lock().unwrap().drain(..));
    }
}

fn open_capture(device: cpal::Device) -> Result<SystemCapture, String> {
    let ranges = device
        .supported_input_configs()
        .map_err(|e| e.to_string())?;
    let supported = pick(ranges, || device.default_input_config())?;
    let config: StreamConfig = supported.config();
    let queue: Queue = Arc::default();
    let stream = match supported.sample_format() {
        SampleFormat::F32 => capture_stream::<f32>(&device, config, queue.clone()),
        SampleFormat::I16 => capture_stream::<i16>(&device, config, queue.clone()),
        _ => capture_stream::<u16>(&device, config, queue.clone()),
    }?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(SystemCapture {
        queue,
        _stream: stream,
    })
}

fn capture_stream<T>(
    device: &cpal::Device,
    config: StreamConfig,
    queue: Queue,
) -> Result<Stream, String>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let channels = config.channels.max(1) as usize;
    let mut resampler = Resampler::new(config.sample_rate as f64 / SAMPLE_RATE as f64);
    let mut mono = Vec::new();
    device
        .build_input_stream(
            config,
            move |data: &[T], _: &cpal::InputCallbackInfo| {
                mono.clear();
                for frame in data.chunks_exact(channels) {
                    let sum: f32 = frame.iter().map(|s| f32::from_sample(*s)).sum();
                    resampler.push(sum / channels as f32, &mut mono);
                }
                let mut queue = queue.lock().unwrap();
                queue.extend(mono.iter().copied());
                // Si nadie lo recoge, se conserva solo lo más reciente.
                let extra = queue.len().saturating_sub(MAX_QUEUE);
                queue.drain(..extra);
            },
            |e| debug!("micrófono: {e}"),
            None,
        )
        .map_err(|e| e.to_string())
}

// ── Reproducción ──────────────────────────────────────────────────────

struct SystemPlayback {
    queue: Queue,
    _stream: Stream,
}

impl Playback for SystemPlayback {
    fn queued(&self) -> usize {
        self.queue.lock().unwrap().len()
    }

    fn write(&mut self, samples: &[f32]) {
        let mut queue = self.queue.lock().unwrap();
        queue.extend(samples.iter().copied());
        let extra = queue.len().saturating_sub(MAX_QUEUE);
        queue.drain(..extra);
    }
}

fn open_playback(device: cpal::Device) -> Result<SystemPlayback, String> {
    let ranges = device
        .supported_output_configs()
        .map_err(|e| e.to_string())?;
    let supported = pick(ranges, || device.default_output_config())?;
    let config: StreamConfig = supported.config();
    let queue: Queue = Arc::default();
    let stream = match supported.sample_format() {
        SampleFormat::F32 => playback_stream::<f32>(&device, config, queue.clone()),
        SampleFormat::I16 => playback_stream::<i16>(&device, config, queue.clone()),
        _ => playback_stream::<u16>(&device, config, queue.clone()),
    }?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(SystemPlayback {
        queue,
        _stream: stream,
    })
}

fn playback_stream<T>(
    device: &cpal::Device,
    config: StreamConfig,
    queue: Queue,
) -> Result<Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = config.channels.max(1) as usize;
    let mut resampler = Resampler::new(SAMPLE_RATE as f64 / config.sample_rate as f64);
    device
        .build_output_stream(
            config,
            move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
                let mut queue = queue.lock().unwrap();
                for frame in data.chunks_exact_mut(channels) {
                    // Sin audio pendiente suena silencio.
                    let sample = resampler.pull(|| queue.pop_front().unwrap_or(0.0));
                    frame.fill(T::from_sample(sample));
                }
            },
            |e| debug!("salida de audio: {e}"),
            None,
        )
        .map_err(|e| e.to_string())
}

// ── Cambio de frecuencia ──────────────────────────────────────────────

/// Interpolación lineal entre muestras: suficiente para voz cuando el
/// dispositivo no trabaja a 48 kHz. `step` es cuántas muestras de entrada
/// avanza cada muestra de salida.
struct Resampler {
    step: f64,
    pos: f64,
    prev: f32,
    cur: f32,
}

impl Resampler {
    fn new(step: f64) -> Self {
        Resampler {
            step,
            pos: 1.0,
            prev: 0.0,
            cur: 0.0,
        }
    }

    /// Entra una muestra; salen las que correspondan.
    fn push(&mut self, sample: f32, out: &mut Vec<f32>) {
        if self.step == 1.0 {
            out.push(sample);
            return;
        }
        self.prev = self.cur;
        self.cur = sample;
        self.pos -= 1.0;
        while self.pos < 1.0 {
            out.push(self.prev + (self.cur - self.prev) * self.pos.max(0.0) as f32);
            self.pos += self.step;
        }
    }

    /// Sale una muestra, pidiendo a `next` las de entrada que hagan falta.
    fn pull(&mut self, mut next: impl FnMut() -> f32) -> f32 {
        if self.step == 1.0 {
            return next();
        }
        while self.pos >= 1.0 {
            self.prev = self.cur;
            self.cur = next();
            self.pos -= 1.0;
        }
        let out = self.prev + (self.cur - self.prev) * self.pos as f32;
        self.pos += self.step;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Abre de verdad el micrófono del equipo un momento. Solo a mano:
    /// `cargo test -p friendzz-core --lib equipo_real -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn equipo_real() {
        let devices = SystemAudio.devices();
        println!(
            "entradas: {:?}\nsalidas: {:?}",
            devices.inputs, devices.outputs
        );
        let mut io = SystemAudio.open(None, None, false);
        println!("error: {:?}", io.error);
        let mut capture = io.capture.take().expect("micrófono");
        std::thread::sleep(std::time::Duration::from_millis(600));
        let mut out = Vec::new();
        capture.read(&mut out);
        println!("muestras en 600 ms: {}", out.len());
        assert!((10_000..40_000).contains(&out.len()));
    }

    #[test]
    fn cambio_de_frecuencia_conserva_duracion_y_tono() {
        let tone = |rate: f64, n: usize| -> Vec<f32> {
            (0..n)
                .map(|i| (2.0 * std::f64::consts::PI * 440.0 * i as f64 / rate).sin() as f32)
                .collect()
        };
        let crossings = |s: &[f32]| s.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count();

        // De 44,1 kHz a 48 kHz, como un micrófono que no admite 48.
        let mut up = Resampler::new(44_100.0 / 48_000.0);
        let mut out = Vec::new();
        for s in tone(44_100.0, 44_100) {
            up.push(s, &mut out);
        }
        assert!((47_990..=48_010).contains(&out.len()), "{}", out.len());
        assert!((438..=442).contains(&crossings(&out)));

        // De 48 kHz a 44,1 kHz, como unos altavoces que no admiten 48.
        let mut source = tone(48_000.0, 48_000).into_iter();
        let mut down = Resampler::new(48_000.0 / 44_100.0);
        let out: Vec<f32> = (0..44_000)
            .map(|_| down.pull(|| source.next().unwrap_or(0.0)))
            .collect();
        assert!((436..=442).contains(&crossings(&out)));
    }
}
