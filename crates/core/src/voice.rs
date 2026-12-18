//! Motor de voz: del micrófono a la red y de la red a los altavoces.
//!
//! El audio se trata siempre como mono a 48 kHz en tramas de 20 ms,
//! codificadas con Opus. El motor vive en un hilo propio (los dispositivos
//! de audio no se pueden mover entre hilos) y no sabe nada de la red: entrega
//! los paquetes ya codificados a quien lo creó y recibe de él los de los
//! demás, que ordena y mezcla.

use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, mpsc},
    time::Duration,
};

#[cfg(not(target_family = "wasm"))]
use std::thread;

use opus_pure::{Application, OpusDecoder, OpusEncoder};

use crate::event::Id32;
use crate::rt::Instant;

pub const SAMPLE_RATE: usize = 48_000;
/// Muestras de una trama de 20 ms.
pub const FRAME: usize = SAMPLE_RATE / 50;
/// Personas que caben en un canal de voz: cada una envía su audio a todas
/// las demás, así que no escala más allá.
pub const MAX_VOICE_MEMBERS: usize = 8;

const BITRATE: i32 = 32_000;
const MAX_PACKET: usize = 1000;
/// Audio que se mantiene en cola hacia los altavoces.
const PLAYOUT_TARGET: usize = 3 * FRAME;
/// Paquetes que se esperan antes de empezar a reproducir a alguien, para
/// absorber la irregularidad de la red.
const JITTER_START: usize = 3;
const JITTER_MAX: usize = 50;
/// Tramas seguidas sin paquete tras las que se da el tramo por terminado.
const MAX_CONCEALED: u32 = 10;
/// Nivel a partir del cual se considera que alguien habla (unos −40 dBFS).
const SPEAKING_LEVEL: f32 = 0.01;
const SPEAKING_HOLD: Duration = Duration::from_millis(350);
const TICK: Duration = Duration::from_millis(5);
const LEVEL_EVERY: Duration = Duration::from_millis(80);

// ── Dispositivos ──────────────────────────────────────────────────────

/// Nombres de los dispositivos de audio del equipo.
#[derive(Debug, Clone, Default)]
pub struct AudioDevices {
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
}

/// Acceso al audio del equipo. La app usa el real; las pruebas, uno falso.
pub trait AudioHost: Send + Sync + 'static {
    fn devices(&self) -> AudioDevices;
    /// Abre micrófono y altavoces (los elegidos, o los del sistema). Se
    /// llama desde el hilo del motor. Lo que no se pueda abrir queda en
    /// `None`, con la explicación en `error`.
    fn open(&self, input: Option<&str>, output: Option<&str>, playback: bool) -> AudioIo;
}

#[derive(Default)]
pub struct AudioIo {
    pub capture: Option<Box<dyn Capture>>,
    pub playback: Option<Box<dyn Playback>>,
    pub error: Option<String>,
}

pub trait Capture {
    /// Añade a `out` lo grabado desde la última llamada (mono, 48 kHz).
    fn read(&mut self, out: &mut Vec<f32>);
}

pub trait Playback {
    /// Muestras entregadas que aún no han sonado.
    fn queued(&self) -> usize;
    /// Encola audio (mono, 48 kHz).
    fn write(&mut self, samples: &[f32]);
}

/// Audio que no suena ni graba nada, para equipos o entornos sin sonido.
pub struct SilentHost;

impl AudioHost for SilentHost {
    fn devices(&self) -> AudioDevices {
        AudioDevices::default()
    }

    fn open(&self, _: Option<&str>, _: Option<&str>, playback: bool) -> AudioIo {
        AudioIo {
            capture: Some(Box::new(Paced::new())),
            playback: playback.then(|| Box::new(Paced::new()) as Box<dyn Playback>),
            error: None,
        }
    }
}

/// Dispositivo simulado que avanza al ritmo del reloj.
pub struct Paced {
    start: Instant,
    /// Muestras entregadas (captura) o recibidas (reproducción).
    moved: usize,
}

impl Paced {
    pub fn new() -> Self {
        Paced {
            start: Instant::now(),
            moved: 0,
        }
    }

    /// Muestras que han pasado en tiempo real desde que se creó.
    pub fn elapsed(&self) -> usize {
        (self.start.elapsed().as_secs_f64() * SAMPLE_RATE as f64) as usize
    }

    /// Cuántas muestras nuevas tocan desde la última llamada.
    pub fn due(&mut self) -> usize {
        let n = self.elapsed().saturating_sub(self.moved);
        self.moved += n;
        n
    }
}

impl Default for Paced {
    fn default() -> Self {
        Self::new()
    }
}

impl Capture for Paced {
    fn read(&mut self, out: &mut Vec<f32>) {
        let n = self.due();
        out.resize(out.len() + n, 0.0);
    }
}

impl Playback for Paced {
    fn queued(&self) -> usize {
        self.moved.saturating_sub(self.elapsed())
    }

    fn write(&mut self, samples: &[f32]) {
        // Lo que ya debería haber sonado no cuenta como cola.
        self.moved = self.moved.max(self.elapsed()) + samples.len();
    }
}

// ── Motor ─────────────────────────────────────────────────────────────

/// Lo que el motor cuenta a quien lo creó.
#[derive(Debug, Clone, PartialEq)]
pub enum EngineEvent {
    /// Alguien empieza o deja de hablar; `None` soy yo.
    Speaking { peer: Option<Id32>, on: bool },
    /// Nivel del micrófono entre 0 y 1, durante la prueba.
    Level(f32),
    /// No se pudo abrir el micrófono o los altavoces.
    Error(String),
}

/// Quien recibe cada paquete de voz listo para enviar, con su número.
pub type SendVoice = Box<dyn Fn(u32, &[u8]) + Send>;

pub struct EngineConfig {
    pub host: Arc<dyn AudioHost>,
    pub input: Option<String>,
    pub output: Option<String>,
    /// Solo medir el micrófono: ni se envía ni se reproduce nada.
    pub test: bool,
    pub muted: bool,
    pub deafened: bool,
    /// Recibe cada paquete de voz listo para enviar, con su número.
    pub send: SendVoice,
    pub events: Box<dyn Fn(EngineEvent) + Send>,
}

enum Cmd {
    Packet {
        peer: Id32,
        seq: u32,
        data: Vec<u8>,
    },
    /// Quién está ahora en el canal conmigo.
    Peers(Vec<Id32>),
    Mute(bool),
    Deafen(bool),
}

/// Manejador del hilo de voz. Al soltarlo, el hilo termina y se cierran
/// micrófono y altavoces.
pub struct Engine {
    tx: mpsc::Sender<Cmd>,
}

impl Engine {
    pub fn start(config: EngineConfig) -> Engine {
        let (tx, rx) = mpsc::channel();
        #[cfg(not(target_family = "wasm"))]
        thread::Builder::new()
            .name("friendzz-voz".into())
            .spawn(move || run(config, rx))
            .expect("crear el hilo de voz");
        // En el navegador no hay hilos: el motor es una tarea que despierta
        // cada `TICK`, en el mismo worker que el nodo.
        #[cfg(target_family = "wasm")]
        wasm_bindgen_futures::spawn_local(async move {
            let mut voice = Voice::new(config);
            loop {
                loop {
                    match rx.try_recv() {
                        Ok(cmd) => voice.command(cmd),
                        Err(mpsc::TryRecvError::Empty) => break,
                        Err(mpsc::TryRecvError::Disconnected) => return,
                    }
                }
                voice.step();
                crate::rt::sleep(TICK).await;
            }
        });
        Engine { tx }
    }

    pub fn packet(&self, peer: Id32, seq: u32, data: Vec<u8>) {
        let _ = self.tx.send(Cmd::Packet { peer, seq, data });
    }

    pub fn set_peers(&self, peers: Vec<Id32>) {
        let _ = self.tx.send(Cmd::Peers(peers));
    }

    pub fn set_muted(&self, muted: bool) {
        let _ = self.tx.send(Cmd::Mute(muted));
    }

    pub fn set_deafened(&self, deafened: bool) {
        let _ = self.tx.send(Cmd::Deafen(deafened));
    }
}

#[cfg(not(target_family = "wasm"))]
fn run(config: EngineConfig, rx: mpsc::Receiver<Cmd>) {
    let mut voice = Voice::new(config);
    loop {
        match rx.recv_timeout(TICK) {
            Ok(cmd) => {
                voice.command(cmd);
                while let Ok(cmd) = rx.try_recv() {
                    voice.command(cmd);
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
        voice.step();
    }
}

/// El estado del motor entre una vuelta y la siguiente.
struct Voice {
    test: bool,
    muted: bool,
    deafened: bool,
    send: SendVoice,
    events: Box<dyn Fn(EngineEvent) + Send>,
    io: AudioIo,
    encoder: Option<OpusEncoder>,
    streams: HashMap<Id32, PeerStream>,
    captured: Vec<f32>,
    packet: Vec<u8>,
    seq: u32,
    me: Speaking,
    last_level: Instant,
    peak: f32,
    /// Sin altavoces, las colas de los demás se vacían al ritmo del reloj.
    clock: Paced,
}

impl Voice {
    fn new(config: EngineConfig) -> Voice {
        let EngineConfig {
            host,
            input,
            output,
            test,
            muted,
            deafened,
            send,
            events,
        } = config;
        let mut io = host.open(input.as_deref(), output.as_deref(), !test);
        if let Some(error) = io.error.take() {
            events(EngineEvent::Error(error));
        }
        Voice {
            test,
            muted,
            deafened,
            send,
            events,
            io,
            encoder: new_encoder(),
            streams: HashMap::new(),
            captured: Vec::new(),
            packet: vec![0u8; MAX_PACKET],
            seq: 0,
            me: Speaking::default(),
            last_level: Instant::now(),
            peak: 0.0,
            clock: Paced::new(),
        }
    }

    fn command(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Packet { peer, seq, data } => {
                if let Some(stream) = self.streams.get_mut(&peer) {
                    stream.push(seq, data);
                }
            }
            Cmd::Peers(peers) => {
                for (gone, _) in self.streams.extract_if(|p, _| !peers.contains(p)) {
                    (self.events)(EngineEvent::Speaking {
                        peer: Some(gone),
                        on: false,
                    });
                }
                for peer in peers {
                    self.streams.entry(peer).or_insert_with(PeerStream::new);
                }
            }
            Cmd::Mute(on) => self.muted = on,
            Cmd::Deafen(on) => self.deafened = on,
        }
    }

    fn step(&mut self) {
        let Voice {
            test,
            muted,
            deafened,
            send,
            events,
            io,
            encoder,
            streams,
            captured,
            packet,
            seq,
            me,
            last_level,
            peak,
            clock,
        } = self;
        let (test, muted, deafened) = (*test, *muted, *deafened);
        // Micrófono → red.
        if let Some(capture) = io.capture.as_mut() {
            capture.read(captured);
        }
        // Si el hilo se retrasó, lo viejo ya no interesa.
        if captured.len() > SAMPLE_RATE / 2 {
            let extra = captured.len() - FRAME;
            captured.drain(..extra - extra % FRAME);
        }
        let mut used = 0;
        while captured.len() - used >= FRAME {
            let frame = &captured[used..used + FRAME];
            used += FRAME;
            let level = rms(frame);
            *peak = peak.max(level);
            let silent = muted || deafened || test;
            if let Some(on) = me.update(!silent && level > SPEAKING_LEVEL) {
                events(EngineEvent::Speaking { peer: None, on });
            }
            if silent {
                continue;
            }
            match encoder
                .as_mut()
                .map(|e| e.encode(frame, FRAME, packet))
            {
                Some(Ok(n)) => {
                    send(*seq, &packet[..n]);
                    *seq = seq.wrapping_add(1);
                }
                Some(Err(e)) => tracing::debug!("no se pudo codificar la voz: {e}"),
                None => {}
            }
        }
        captured.drain(..used);
        if test && last_level.elapsed() >= LEVEL_EVERY {
            // Escala perceptual: −60 dBFS → 0, 0 dBFS → 1.
            let db = 20.0 * peak.max(1e-6).log10();
            events(EngineEvent::Level(((db + 60.0) / 60.0).clamp(0.0, 1.0)));
            *last_level = Instant::now();
            *peak = 0.0;
        }

        // Red → altavoces.
        let mut frames = match io.playback.as_ref() {
            Some(p) => PLAYOUT_TARGET.saturating_sub(p.queued()).div_ceil(FRAME),
            None => clock.due() / FRAME,
        };
        // Tras un parón no se intenta recuperar todo de golpe.
        frames = frames.min(5);
        for _ in 0..frames {
            let mut mix = [0f32; FRAME];
            for (peer, stream) in streams.iter_mut() {
                let level = match stream.pull() {
                    Some(pcm) => {
                        for (m, s) in mix.iter_mut().zip(pcm) {
                            *m += s;
                        }
                        rms(pcm)
                    }
                    None => 0.0,
                };
                if let Some(on) = stream.speaking.update(level > SPEAKING_LEVEL) {
                    events(EngineEvent::Speaking {
                        peer: Some(*peer),
                        on,
                    });
                }
            }
            if let Some(playback) = io.playback.as_mut() {
                if deafened {
                    mix = [0.0; FRAME];
                }
                for s in mix.iter_mut() {
                    *s = s.clamp(-1.0, 1.0);
                }
                playback.write(&mix);
            }
        }
    }
}

fn new_encoder() -> Option<OpusEncoder> {
    let mut encoder = OpusEncoder::new(SAMPLE_RATE as i32, 1, Application::Voip).ok()?;
    encoder.bitrate_bps = BITRATE;
    // Cada paquete lleva un resumen del anterior, por si ese se pierde.
    encoder.use_inband_fec = true;
    encoder.packet_loss_perc = 10;
    Some(encoder)
}

fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
}

/// Si alguien está hablando, con un margen para no parpadear entre sílabas.
#[derive(Default)]
struct Speaking {
    on: bool,
    last: Option<Instant>,
}

impl Speaking {
    /// Devuelve el nuevo estado solo cuando cambia.
    fn update(&mut self, voice: bool) -> Option<bool> {
        if voice {
            self.last = Some(Instant::now());
        }
        let on = self.last.is_some_and(|t| t.elapsed() < SPEAKING_HOLD);
        (on != self.on).then(|| {
            self.on = on;
            on
        })
    }
}

/// La voz de una persona: reordena sus paquetes y los decodifica al ritmo
/// de la reproducción, disimulando los que no llegan.
struct PeerStream {
    decoder: Option<OpusDecoder>,
    buffer: BTreeMap<u32, Vec<u8>>,
    /// Siguiente número a reproducir, cuando ya se está reproduciendo.
    next: Option<u32>,
    concealed: u32,
    pcm: [f32; FRAME],
    speaking: Speaking,
}

impl PeerStream {
    fn new() -> Self {
        PeerStream {
            decoder: OpusDecoder::new(SAMPLE_RATE as i32, 1).ok(),
            buffer: BTreeMap::new(),
            next: None,
            concealed: 0,
            pcm: [0.0; FRAME],
            speaking: Speaking::default(),
        }
    }

    fn push(&mut self, seq: u32, data: Vec<u8>) {
        if data.is_empty() || data.len() > MAX_PACKET {
            return;
        }
        // Lo que llega después de su turno ya no sirve.
        if let Some(next) = self.next
            && (seq.wrapping_sub(next) as i32) < 0
        {
            return;
        }
        self.buffer.insert(seq, data);
        if self.buffer.len() > JITTER_MAX {
            // Demasiado retraso acumulado: se salta a lo más reciente.
            while self.buffer.len() > JITTER_START {
                self.buffer.pop_first();
            }
            self.next = self.buffer.keys().next().copied();
        }
    }

    /// La siguiente trama de 20 ms, o `None` si ahora no hay voz suya.
    fn pull(&mut self) -> Option<&[f32]> {
        let decoder = self.decoder.as_mut()?;
        let next = match self.next {
            Some(next) => next,
            None => {
                if self.buffer.len() < JITTER_START {
                    return None;
                }
                *self.buffer.keys().next()?
            }
        };
        let decoded = match self.buffer.remove(&next) {
            Some(data) => {
                self.concealed = 0;
                decoder.decode(&data, FRAME, &mut self.pcm)
            }
            None => {
                self.concealed += 1;
                if self.concealed > MAX_CONCEALED {
                    // Dejó de hablar (o de llegar): se vuelve a esperar.
                    self.concealed = 0;
                    self.next = None;
                    self.buffer.clear();
                    return None;
                }
                // El paquete siguiente trae un resumen del que falta; si
                // tampoco está, el decodificador lo disimula.
                match self.buffer.get(&next.wrapping_add(1)) {
                    Some(after) => decoder.decode_fec(after, FRAME, &mut self.pcm),
                    None => decoder.decode(&[], FRAME, &mut self.pcm),
                }
            }
        };
        self.next = Some(next.wrapping_add(1));
        match decoded {
            Ok(n) if n == FRAME => Some(&self.pcm),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(frame: usize) -> Vec<f32> {
        (0..FRAME)
            .map(|i| {
                let t = (frame * FRAME + i) as f32 / SAMPLE_RATE as f32;
                0.4 * (2.0 * std::f32::consts::PI * 440.0 * t).sin()
            })
            .collect()
    }

    #[test]
    fn la_voz_sobrevive_a_perdidas_y_desorden() {
        let mut encoder = new_encoder().unwrap();
        let mut packet = vec![0u8; MAX_PACKET];
        let packets: Vec<Vec<u8>> = (0..100)
            .map(|i| {
                let n = encoder.encode(&tone(i), FRAME, &mut packet).unwrap();
                packet[..n].to_vec()
            })
            .collect();
        assert!(packets.iter().all(|p| p.len() < 300));

        let mut stream = PeerStream::new();
        let mut heard = 0;
        let mut energy = 0f32;
        // Llegan de dos en dos y cambiados de orden; uno de cada diez se pierde.
        for pair in (0..100u32).collect::<Vec<_>>().chunks(2) {
            for &seq in pair.iter().rev() {
                if seq % 10 != 7 {
                    stream.push(seq, packets[seq as usize].clone());
                }
            }
            for _ in 0..2 {
                if let Some(pcm) = stream.pull() {
                    heard += 1;
                    energy += rms(pcm);
                }
            }
        }
        assert!(heard >= 90, "solo se oyeron {heard} tramas");
        // El tono llega con un nivel parecido al original (0,4 de pico).
        let mean = energy / heard as f32;
        assert!((0.2..0.35).contains(&mean), "nivel medio {mean}");

        // Cuando deja de llegar audio, la persona deja de sonar.
        let mut silent = 0;
        for _ in 0..30 {
            if stream.pull().is_none() {
                silent += 1;
            }
        }
        assert!(silent >= 15);
    }

    #[test]
    fn dispositivo_simulado_va_a_tiempo_real() {
        let mut capture = Paced::new();
        let mut playback = Paced::new();
        std::thread::sleep(Duration::from_millis(100));
        let mut out = Vec::new();
        capture.read(&mut out);
        assert!((3800..8000).contains(&out.len()), "{}", out.len());
        playback.write(&[0.0; 4800]);
        assert!((4000..=4800).contains(&playback.queued()));
        std::thread::sleep(Duration::from_millis(120));
        assert_eq!(playback.queued(), 0);
    }
}
