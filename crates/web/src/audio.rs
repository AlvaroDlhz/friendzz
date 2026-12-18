//! El audio de las llamadas en el navegador.
//!
//! Un worker no puede usar el micrófono ni los altavoces: eso lo hace la
//! página (`app/src/lib/web/audio.ts`) con Web Audio, y le pasa al nodo un
//! `MessagePort` que conecta directamente con su procesador de audio. Por
//! él llegan las tramas del micrófono y salen las que hay que reproducir,
//! siempre mono a 48 kHz.

use std::cell::RefCell;

use friendzz_core::voice::{AudioDevices, AudioHost, AudioIo, Capture, Paced, Playback};
use js_sys::Float32Array;
use wasm_bindgen::{JsCast, closure::Closure};
use web_sys::{MessageEvent, MessagePort};

/// Micrófono que se guarda como mucho, si nadie lo recoge (un segundo).
const MAX_MIC: usize = 48_000;

struct Link {
    port: MessagePort,
    _on_message: Closure<dyn FnMut(MessageEvent)>,
}

thread_local! {
    static LINK: RefCell<Option<Link>> = const { RefCell::new(None) };
    static MIC: RefCell<Vec<f32>> = const { RefCell::new(Vec::new()) };
    static MIC_ERROR: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Conecta (o desconecta, con `None`) el audio de la página. `mic_error`
/// explica por qué no hay micrófono, si no lo hay.
pub fn connect(port: Option<MessagePort>, mic_error: Option<String>) {
    MIC.with(|m| m.borrow_mut().clear());
    MIC_ERROR.with(|e| *e.borrow_mut() = mic_error);
    let link = port.map(|port| {
        let on_message = Closure::<dyn FnMut(MessageEvent)>::new(|e: MessageEvent| {
            let Ok(frame) = e.data().dyn_into::<Float32Array>() else {
                return;
            };
            MIC.with(|m| {
                let mut mic = m.borrow_mut();
                let start = mic.len();
                mic.resize(start + frame.length() as usize, 0.0);
                frame.copy_to(&mut mic[start..]);
                if mic.len() > MAX_MIC {
                    let extra = mic.len() - MAX_MIC;
                    mic.drain(..extra);
                }
            });
        });
        port.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
        Link {
            port,
            _on_message: on_message,
        }
    });
    LINK.with(|l| {
        if let Some(old) = l.borrow_mut().take() {
            old.port.set_onmessage(None);
            old.port.close();
        }
        *l.borrow_mut() = link;
    });
}

/// El audio del navegador, a través de la página.
pub struct WebHost;

impl AudioHost for WebHost {
    fn devices(&self) -> AudioDevices {
        // El navegador elige los dispositivos (y deja cambiarlos él mismo).
        AudioDevices::default()
    }

    fn open(&self, _: Option<&str>, _: Option<&str>, playback: bool) -> AudioIo {
        let connected = LINK.with(|l| l.borrow().is_some());
        if !connected {
            return AudioIo {
                capture: None,
                playback: playback.then(|| Box::new(Paced::new()) as Box<dyn Playback>),
                error: Some("No se pudo abrir el micrófono".into()),
            };
        }
        MIC.with(|m| m.borrow_mut().clear());
        let error = MIC_ERROR.with(|e| e.borrow().clone());
        AudioIo {
            capture: error.is_none().then(|| Box::new(WebCapture) as Box<dyn Capture>),
            playback: playback.then(|| {
                Box::new(WebPlayback {
                    clock: Paced::new(),
                }) as Box<dyn Playback>
            }),
            error,
        }
    }
}

struct WebCapture;

impl Capture for WebCapture {
    fn read(&mut self, out: &mut Vec<f32>) {
        MIC.with(|m| out.append(&mut m.borrow_mut()));
    }
}

/// Envía el audio a la página. La página lo reproduce al ritmo de la
/// tarjeta de sonido, así que la cola se calcula con el reloj, igual que en
/// un dispositivo simulado.
struct WebPlayback {
    clock: Paced,
}

impl Playback for WebPlayback {
    fn queued(&self) -> usize {
        self.clock.queued()
    }

    fn write(&mut self, samples: &[f32]) {
        self.clock.write(samples);
        LINK.with(|l| {
            if let Some(link) = l.borrow().as_ref() {
                let frame = Float32Array::from(samples);
                let _ = link
                    .port
                    .post_message_with_transferable(&frame, &js_sys::Array::of1(&frame.buffer()));
            }
        });
    }
}
