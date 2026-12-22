//! Cuánto falta para poner al día una base anterior.
//!
//! Se avisa mientras se abre, cuando aún no hay nodo al que suscribirse, y
//! desde el mismo hilo que lo abre: en el navegador ese hilo no atiende nada
//! más hasta acabar.

use std::cell::RefCell;

type Hook = Box<dyn Fn(u64, u64)>;

thread_local! {
    static HOOK: RefCell<Option<Hook>> = const { RefCell::new(None) };
}

/// Quién recibe lo hecho y el total. Sustituye al anterior.
///
/// Con el total a 0 se está preparando y aún no se sabe cuánto hay; con los
/// dos iguales ya solo queda rematar. Si se cortó, el total es lo que queda.
pub fn on_update(hook: impl Fn(u64, u64) + 'static) {
    HOOK.with(|h| *h.borrow_mut() = Some(Box::new(hook)));
}

pub(crate) fn report(done: u64, total: u64) {
    HOOK.with(|h| {
        if let Some(hook) = &*h.borrow() {
            hook(done, total);
        }
    });
}
