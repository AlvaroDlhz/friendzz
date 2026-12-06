//! Qué cámaras tiene el equipo, para que el usuario elija.

/// Una cámara conectada.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CameraInfo {
    /// Nombre para enseñar. Si hay dos iguales, la segunda lleva «(2)».
    pub name: String,
    /// Con qué abrirla en [`SourceConfig`](crate::SourceConfig).
    pub device: String,
}

/// Las cámaras conectadas ahora, integradas o por USB, en el orden en que
/// las numera el sistema.
pub fn cameras() -> Vec<CameraInfo> {
    let mut found = list();
    found.sort_by_key(|(number, _, _)| *number);
    let mut out: Vec<CameraInfo> = Vec::new();
    for (_, name, device) in found {
        let same = out
            .iter()
            .filter(|c| c.name == name || c.name.starts_with(&format!("{name} (")))
            .count();
        let name = if same == 0 {
            name
        } else {
            format!("{name} ({})", same + 1)
        };
        out.push(CameraInfo { name, device });
    }
    out
}

/// Número, nombre y ruta de cada cámara.
#[cfg(target_os = "linux")]
fn list() -> Vec<(u32, String, String)> {
    let Ok(entries) = std::fs::read_dir("/sys/class/video4linux") else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let node = entry.file_name().into_string().ok()?;
            let number: u32 = node.strip_prefix("video")?.parse().ok()?;
            // Cada cámara aparece varias veces: la primera es la que da
            // imagen; las demás, datos sueltos.
            let index = std::fs::read_to_string(entry.path().join("index")).ok()?;
            if index.trim() != "0" {
                return None;
            }
            let name = std::fs::read_to_string(entry.path().join("name")).ok()?;
            Some((number, tidy(name.trim()), format!("/dev/{node}")))
        })
        .collect()
}

/// En Windows las da DirectShow, a través de FFmpeg. Se abren por su
/// nombre interno, que no se repite aunque haya dos cámaras iguales.
#[cfg(target_os = "windows")]
fn list() -> Vec<(u32, String, String)> {
    use std::ffi::CStr;

    use ffmpeg_sys_next as ff;

    let mut out = Vec::new();
    // SAFETY: FFmpeg crea la lista y aquí solo se lee antes de liberarla.
    unsafe {
        ff::avdevice_register_all();
        let format = ff::av_find_input_format(c"dshow".as_ptr());
        if format.is_null() {
            return out;
        }
        let mut list: *mut ff::AVDeviceInfoList = std::ptr::null_mut();
        let count = ff::avdevice_list_input_sources(
            format,
            std::ptr::null(),
            std::ptr::null_mut(),
            &mut list,
        );
        if count < 0 || list.is_null() {
            return out;
        }
        for n in 0..(*list).nb_devices.max(0) as usize {
            let info = &**(*list).devices.add(n);
            // La misma lista trae también los micrófonos.
            let video = (0..info.nb_media_types.max(0) as usize)
                .any(|t| *info.media_types.add(t) == ff::AVMediaType::AVMEDIA_TYPE_VIDEO);
            if !video || info.device_name.is_null() {
                continue;
            }
            let device = CStr::from_ptr(info.device_name).to_string_lossy();
            let name = if info.device_description.is_null() {
                device.clone()
            } else {
                CStr::from_ptr(info.device_description).to_string_lossy()
            };
            out.push((n as u32, tidy(&name), format!("video={device}")));
        }
        ff::avdevice_free_list_devices(&mut list);
    }
    out
}

/// En los demás sistemas todavía no se listan: se usa la primera.
#[cfg(not(any(target_os = "linux", target_os = "windows")))]
fn list() -> Vec<(u32, String, String)> {
    Vec::new()
}

/// Muchas cámaras repiten su nombre: «Cámara: Cámara».
#[cfg_attr(not(any(target_os = "linux", target_os = "windows")), allow(dead_code))]
fn tidy(name: &str) -> String {
    match name.split_once(": ") {
        Some((a, b)) if a == b => a.to_string(),
        _ => name.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn los_nombres_repetidos_se_acortan() {
        assert_eq!(tidy("VGA WebCam: VGA WebCam"), "VGA WebCam");
        assert_eq!(tidy("Logi: C920"), "Logi: C920");
    }
}
