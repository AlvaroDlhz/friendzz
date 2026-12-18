//! Lo que depende de dónde corre el nodo: tareas, temporizadores y reloj.
//!
//! En el escritorio es tokio con varios hilos. En el navegador
//! (`wasm32-unknown-unknown`) no hay hilos ni reloj del sistema: las tareas
//! van en el bucle de eventos de la página y la hora sale de JavaScript.
//! El resto del núcleo usa solo esto, así que no sabe dónde está.

use std::future::Future;

pub use n0_future::time::{Duration, Instant, sleep, timeout};

pub use n0_future::task::JoinHandle;

/// Lanza una tarea que sigue sola; con lo que devuelve se puede cortar.
pub fn spawn<F>(fut: F) -> JoinHandle<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    n0_future::task::spawn(fut)
}

/// Grupo de tareas que se esperan juntas.
pub use n0_future::task::JoinSet;

/// Trabajo pesado que no debe frenar la red. En el escritorio va a un hilo
/// aparte; en el navegador no hay hilos y se hace en el momento.
#[cfg(not(target_family = "wasm"))]
pub async fn blocking<T, F>(f: F) -> T
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    match tokio::task::spawn_blocking(f).await {
        Ok(v) => v,
        Err(e) => std::panic::resume_unwind(e.into_panic()),
    }
}

#[cfg(target_family = "wasm")]
pub async fn blocking<T, F>(f: F) -> T
where
    F: FnOnce() -> T + Send + 'static,
    T: Send + 'static,
{
    f()
}

/// Para lanzar tareas desde fuera de una (hilos de audio o de vídeo).
#[derive(Clone)]
pub struct Handle {
    #[cfg(not(target_family = "wasm"))]
    inner: tokio::runtime::Handle,
}

impl Handle {
    /// El del contexto actual; hay que llamarlo desde dentro de una tarea.
    pub fn current() -> Handle {
        Handle {
            #[cfg(not(target_family = "wasm"))]
            inner: tokio::runtime::Handle::current(),
        }
    }

    pub fn spawn<F>(&self, fut: F)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        #[cfg(not(target_family = "wasm"))]
        {
            self.inner.spawn(fut);
        }
        #[cfg(target_family = "wasm")]
        {
            n0_future::task::spawn(fut);
        }
    }
}

/// Milisegundos Unix de ahora.
pub fn now_ms() -> u64 {
    #[cfg(not(target_family = "wasm"))]
    {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
    }
    #[cfg(target_family = "wasm")]
    {
        js_sys::Date::now() as u64
    }
}
