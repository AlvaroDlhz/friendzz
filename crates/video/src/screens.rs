//! Qué pantallas tiene el equipo, para que el usuario elija cuál compartir.

use crate::{Error, Result};

/// Una pantalla (un monitor) del equipo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenInfo {
    /// Nombre que le da el sistema: también sirve para abrirla en
    /// [`SourceConfig`](crate::SourceConfig).
    pub name: String,
    /// Dónde empieza dentro del escritorio, que las junta todas.
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    /// La principal del equipo.
    pub primary: bool,
}

/// Las pantallas conectadas ahora: primero la principal y después las demás,
/// de izquierda a derecha.
pub fn screens() -> Result<Vec<ScreenInfo>> {
    let mut found = list()?;
    found.retain(|s| s.width >= 16 && s.height >= 16);
    found.sort_by_key(|s| (!s.primary, s.x, s.y));
    if found.is_empty() {
        return Err(Error::Unsupported("no se encontró ninguna pantalla".into()));
    }
    Ok(found)
}

/// La pantalla `name`, o la principal si no se dice o ya no está.
pub(crate) fn find(name: Option<&str>) -> Result<ScreenInfo> {
    let mut all = screens()?;
    let at = name
        .and_then(|name| all.iter().position(|s| s.name == name))
        .unwrap_or(0);
    Ok(all.swap_remove(at))
}

/// En Linux las da el servidor gráfico X11. Con Wayland las ventanas no
/// pueden mirar la pantalla por su cuenta: hace falta otro camino, que
/// todavía no está.
#[cfg(target_os = "linux")]
fn list() -> Result<Vec<ScreenInfo>> {
    use x11rb::{
        connection::Connection,
        protocol::{randr::ConnectionExt as _, xproto::ConnectionExt as _},
    };

    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
        || std::env::var("XDG_SESSION_TYPE").is_ok_and(|v| v == "wayland");
    if wayland {
        return Err(Error::Unsupported(
            "compartir pantalla todavía no funciona con Wayland".into(),
        ));
    }
    let unreachable = || Error::Unsupported("no se pudo consultar las pantallas".into());
    let (conn, number) = x11rb::connect(None).map_err(|_| unreachable())?;
    let root = &conn.setup().roots[number];
    let whole = ScreenInfo {
        name: "X11".into(),
        x: 0,
        y: 0,
        width: root.width_in_pixels as u32,
        height: root.height_in_pixels as u32,
        primary: true,
    };
    // Sin la extensión que reparte el escritorio en monitores, hay uno solo.
    let Some(monitors) = conn
        .randr_get_monitors(root.root, true)
        .ok()
        .and_then(|cookie| cookie.reply().ok())
    else {
        return Ok(vec![whole]);
    };
    let mut out = Vec::new();
    for (n, monitor) in monitors.monitors.iter().enumerate() {
        let name = conn
            .get_atom_name(monitor.name)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .map(|reply| String::from_utf8_lossy(&reply.name).into_owned())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| format!("X11-{}", n + 1));
        out.push(ScreenInfo {
            name,
            x: monitor.x as i32,
            y: monitor.y as i32,
            width: monitor.width as u32,
            height: monitor.height as u32,
            primary: monitor.primary,
        });
    }
    if out.is_empty() {
        out.push(whole);
    }
    Ok(out)
}

/// En Windows las da el propio sistema.
#[cfg(target_os = "windows")]
fn list() -> Result<Vec<ScreenInfo>> {
    use std::ffi::c_void;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }
    /// `MONITORINFOEXW`, tal como la define Windows.
    #[repr(C)]
    struct MonitorInfo {
        size: u32,
        monitor: Rect,
        work: Rect,
        flags: u32,
        device: [u16; 32],
    }
    const PRIMARY: u32 = 1;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn EnumDisplayMonitors(
            hdc: *mut c_void,
            clip: *const Rect,
            each: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut Rect, isize) -> i32,
            data: isize,
        ) -> i32;
        fn GetMonitorInfoW(monitor: *mut c_void, info: *mut MonitorInfo) -> i32;
    }

    unsafe extern "system" fn each(
        monitor: *mut c_void,
        _hdc: *mut c_void,
        _rect: *mut Rect,
        data: isize,
    ) -> i32 {
        // SAFETY: `data` es la lista que se pasó abajo, viva durante toda la
        // llamada; `info` tiene el tamaño que Windows espera.
        unsafe {
            let out = &mut *(data as *mut Vec<ScreenInfo>);
            let mut info: MonitorInfo = std::mem::zeroed();
            info.size = std::mem::size_of::<MonitorInfo>() as u32;
            if GetMonitorInfoW(monitor, &mut info) != 0 {
                let end = info.device.iter().position(|c| *c == 0).unwrap_or(32);
                out.push(ScreenInfo {
                    name: String::from_utf16_lossy(&info.device[..end]),
                    x: info.monitor.left,
                    y: info.monitor.top,
                    width: (info.monitor.right - info.monitor.left).max(0) as u32,
                    height: (info.monitor.bottom - info.monitor.top).max(0) as u32,
                    primary: info.flags & PRIMARY != 0,
                });
            }
        }
        1
    }

    let mut out: Vec<ScreenInfo> = Vec::new();
    // SAFETY: la función recorre los monitores llamando a `each` y vuelve.
    unsafe {
        EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            each,
            &mut out as *mut Vec<ScreenInfo> as isize,
        );
    }
    Ok(out)
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
fn list() -> Result<Vec<ScreenInfo>> {
    Err(Error::Unsupported(
        "compartir pantalla todavía no funciona en este sistema".into(),
    ))
}
