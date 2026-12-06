//! Compresor H.264 que usa la gráfica del equipo.
//!
//! Recibe imágenes NV12 en memoria normal y devuelve los paquetes
//! comprimidos en formato Annex B, listos para enviar. Cada sistema y cada
//! gráfica tienen su compresor; se prueban por orden y vale el primero que
//! abre:
//!
//! - Linux: VA-API (Intel y AMD) y, si no, NVENC (NVIDIA).
//! - Windows: NVENC, AMF (AMD), Quick Sync (Intel) y, si no, el que trae el
//!   propio sistema (Media Foundation).
//!
//! Con VA-API el caudal se gobierna desde fuera moviendo la calidad; los
//! demás lo llevan ellos, a partir del caudal que se les pide.

use std::{
    ffi::{CStr, CString, c_int},
    ptr,
};

use ffmpeg_sys_next as ff;

use crate::{Error, Result};

#[derive(Debug, Clone)]
pub struct EncoderConfig {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    /// Calidad fija, de 1 (mejor, más pesado) a 51. La gráfica de muchos
    /// portátiles no ofrece otro control: el caudal se gobierna moviendo
    /// este valor desde fuera.
    pub quality: u32,
    /// Caudal, en bits por segundo, para los compresores que lo llevan
    /// ellos mismos (todos menos VA-API).
    pub bitrate: u64,
    /// Cada cuántas imágenes va una completa, que se entiende por sí sola.
    pub keyframe_every: u32,
    /// Dispositivo de la gráfica; `None` deja elegir a FFmpeg.
    pub device: Option<String>,
}

/// Compresores que toman las imágenes de la memoria normal, por orden de
/// preferencia, con sus ajustes para una llamada: sin retraso y a caudal
/// constante. Los ajustes que uno no conozca se quedan sin usar.
#[cfg(target_os = "linux")]
const DIRECT: &[&CStr] = &[c"h264_nvenc"];
#[cfg(target_os = "windows")]
const DIRECT: &[&CStr] = &[c"h264_nvenc", c"h264_amf", c"h264_qsv", c"h264_mf"];
#[cfg(not(any(target_os = "linux", target_os = "windows")))]
const DIRECT: &[&CStr] = &[c"h264_videotoolbox"];

fn direct_options(name: &CStr) -> &'static [(&'static CStr, &'static CStr)] {
    match name.to_bytes() {
        b"h264_nvenc" => &[
            (c"preset", c"p3"),
            (c"tune", c"ull"),
            (c"rc", c"cbr"),
            (c"zerolatency", c"1"),
            (c"delay", c"0"),
            (c"forced-idr", c"1"),
        ],
        b"h264_amf" => &[
            (c"usage", c"ultralowlatency"),
            (c"quality", c"speed"),
            (c"rc", c"cbr"),
            (c"forced_idr", c"1"),
        ],
        b"h264_qsv" => &[
            (c"preset", c"veryfast"),
            (c"async_depth", c"1"),
            (c"look_ahead", c"0"),
            (c"forced_idr", c"1"),
        ],
        b"h264_mf" => &[(c"rate_control", c"cbr"), (c"scenario", c"video_conference")],
        b"h264_videotoolbox" => &[(c"realtime", c"1")],
        // Compresores por programa, solo para pruebas.
        b"libx264" => &[
            (c"preset", c"veryfast"),
            (c"tune", c"zerolatency"),
            (c"forced-idr", c"1"),
        ],
        _ => &[],
    }
}

/// Variable de entorno que fuerza un compresor de FFmpeg por su nombre,
/// para diagnosticar un equipo o probar sin gráfica.
const FORCE_ENV: &str = "FRIENDZZ_VIDEO_ENCODER";

/// Una imagen comprimida.
#[derive(Debug, Clone)]
pub struct Packet {
    pub data: Vec<u8>,
    /// Número de la imagen, en el orden en que se entregaron.
    pub index: i64,
    /// Si se entiende sin las anteriores.
    pub key: bool,
}

pub struct Encoder {
    ctx: *mut ff::AVCodecContext,
    /// Solo con VA-API: la gráfica y sus imágenes.
    device: *mut ff::AVBufferRef,
    frames: *mut ff::AVBufferRef,
    /// Imagen en memoria normal y, con VA-API, su copia en la gráfica.
    soft: *mut ff::AVFrame,
    hard: *mut ff::AVFrame,
    /// Nombre del compresor de FFmpeg que se abrió.
    name: String,
    packet: *mut ff::AVPacket,
    width: usize,
    height: usize,
    next: i64,
    /// Calidad con la que se abrió el compresor y la que se quiere ahora.
    base_quality: i32,
    quality: i32,
}

// Los punteros son de uso exclusivo de quien tiene el compresor.
unsafe impl Send for Encoder {}

pub(crate) fn detail(code: c_int) -> String {
    let mut buf = [0 as std::ffi::c_char; 128];
    // SAFETY: el búfer es válido y FFmpeg lo termina en cero.
    unsafe {
        ff::av_strerror(code, buf.as_mut_ptr(), buf.len());
        CStr::from_ptr(buf.as_ptr()).to_string_lossy().into_owned()
    }
}

pub(crate) fn check(code: c_int, what: &'static str) -> Result<c_int> {
    if code < 0 {
        Err(Error::Ffmpeg {
            what,
            detail: detail(code),
        })
    } else {
        Ok(code)
    }
}

impl Encoder {
    pub fn open(config: &EncoderConfig) -> Result<Self> {
        if config.width == 0
            || config.height == 0
            || !config.width.is_multiple_of(2)
            || !config.height.is_multiple_of(2)
        {
            return Err(Error::Invalid(
                "el tamaño del vídeo debe ser par y mayor que cero",
            ));
        }
        if config.fps == 0 || !(1..=51).contains(&config.quality) {
            return Err(Error::Invalid(
                "imágenes por segundo o calidad fuera de rango",
            ));
        }
        let forced = std::env::var(FORCE_ENV)
            .ok()
            .filter(|name| !name.is_empty())
            .and_then(|name| CString::new(name).ok());
        let direct: Vec<&CStr> = match &forced {
            Some(name) => vec![name.as_c_str()],
            None => DIRECT.to_vec(),
        };
        let vaapi = cfg!(target_os = "linux") && forced.as_ref().is_none_or(|f| f.as_c_str() == c"h264_vaapi");
        let mut tried = Vec::new();
        let ways = vaapi
            .then_some(None)
            .into_iter()
            .chain(direct.into_iter().filter(|n| *n != c"h264_vaapi").map(Some));
        for way in ways {
            let name = way.unwrap_or(c"h264_vaapi").to_string_lossy().into_owned();
            let mut this = Encoder {
                ctx: ptr::null_mut(),
                device: ptr::null_mut(),
                frames: ptr::null_mut(),
                soft: ptr::null_mut(),
                hard: ptr::null_mut(),
                name: name.clone(),
                packet: ptr::null_mut(),
                width: config.width as usize,
                height: config.height as usize,
                next: 0,
                base_quality: config.quality as i32,
                quality: config.quality as i32,
            };
            // Si algo falla a medias, `Drop` libera lo que ya se había creado.
            // SAFETY: llamadas a FFmpeg con punteros recién creados y comprobados.
            let opened = unsafe {
                match way {
                    None => this.init_vaapi(config),
                    Some(codec) => this.init_direct(codec, config),
                }
                .and_then(|()| this.init_buffers())
            };
            match opened {
                Ok(()) => return Ok(this),
                Err(Error::Unsupported(why)) => tried.push(format!("{name}: {why}")),
                Err(e) => tried.push(format!("{name}: {e}")),
            }
        }
        Err(Error::Unsupported(format!(
            "la gráfica de este equipo no comprime vídeo H.264 ({})",
            tried.join("; ")
        )))
    }

    /// Nombre del compresor de FFmpeg en uso, para diagnóstico.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Un compresor que toma las imágenes tal cual, de la memoria normal.
    unsafe fn init_direct(&mut self, name: &CStr, config: &EncoderConfig) -> Result<()> {
        unsafe {
            let codec = ff::avcodec_find_encoder_by_name(name.as_ptr());
            if codec.is_null() {
                return Err(Error::Unsupported("este FFmpeg no lo trae".into()));
            }
            self.ctx = ff::avcodec_alloc_context3(codec);
            if self.ctx.is_null() {
                return Err(Error::Invalid("sin memoria"));
            }
            let ctx = &mut *self.ctx;
            ctx.width = config.width as c_int;
            ctx.height = config.height as c_int;
            ctx.time_base = ff::AVRational {
                num: 1,
                den: config.fps as c_int,
            };
            ctx.framerate = ff::AVRational {
                num: config.fps as c_int,
                den: 1,
            };
            ctx.pix_fmt = ff::AVPixelFormat::AV_PIX_FMT_NV12;
            ctx.gop_size = config.keyframe_every.max(1) as c_int;
            ctx.max_b_frames = 0;
            let bitrate = config.bitrate.clamp(100_000, 50_000_000) as i64;
            ctx.bit_rate = bitrate;
            ctx.rc_max_rate = bitrate;
            // Medio segundo de margen: los picos no se alejan del caudal.
            ctx.rc_buffer_size = (bitrate / 2) as c_int;
            ctx.flags |= ff::AV_CODEC_FLAG_LOW_DELAY as c_int;

            let mut options: *mut ff::AVDictionary = ptr::null_mut();
            for (key, value) in direct_options(name) {
                ff::av_dict_set(&mut options, key.as_ptr(), value.as_ptr(), 0);
            }
            let code = ff::avcodec_open2(self.ctx, codec, &mut options);
            ff::av_dict_free(&mut options);
            if code < 0 {
                return Err(Error::Unsupported(format!(
                    "no abre a {}x{} ({})",
                    config.width,
                    config.height,
                    detail(code)
                )));
            }
            Ok(())
        }
    }

    /// Lo que usa cualquier compresor: la imagen de entrada y el paquete.
    unsafe fn init_buffers(&mut self) -> Result<()> {
        unsafe {
            self.soft = ff::av_frame_alloc();
            self.packet = ff::av_packet_alloc();
            if self.soft.is_null() || self.packet.is_null() {
                return Err(Error::Invalid("sin memoria"));
            }
            let soft = &mut *self.soft;
            soft.format = ff::AVPixelFormat::AV_PIX_FMT_NV12 as c_int;
            soft.width = self.width as c_int;
            soft.height = self.height as c_int;
            check(ff::av_frame_get_buffer(self.soft, 0), "reservar la imagen")?;
            if !self.frames.is_null() {
                self.hard = ff::av_frame_alloc();
                if self.hard.is_null() {
                    return Err(Error::Invalid("sin memoria"));
                }
            }
            Ok(())
        }
    }

    unsafe fn init_vaapi(&mut self, config: &EncoderConfig) -> Result<()> {
        unsafe {
            let device = config
                .device
                .as_deref()
                .map(|d| CString::new(d).map_err(|_| Error::Invalid("dispositivo no válido")))
                .transpose()?;
            let code = ff::av_hwdevice_ctx_create(
                &mut self.device,
                ff::AVHWDeviceType::AV_HWDEVICE_TYPE_VAAPI,
                device.as_ref().map_or(ptr::null(), |d| d.as_ptr()),
                ptr::null_mut(),
                0,
            );
            if code < 0 {
                return Err(Error::Unsupported(format!(
                    "no hay gráfica con VA-API ({})",
                    detail(code)
                )));
            }

            let codec = ff::avcodec_find_encoder_by_name(c"h264_vaapi".as_ptr());
            if codec.is_null() {
                return Err(Error::Unsupported("este FFmpeg no trae h264_vaapi".into()));
            }
            self.ctx = ff::avcodec_alloc_context3(codec);
            if self.ctx.is_null() {
                return Err(Error::Invalid("sin memoria"));
            }
            let ctx = &mut *self.ctx;
            ctx.width = config.width as c_int;
            ctx.height = config.height as c_int;
            ctx.time_base = ff::AVRational {
                num: 1,
                den: config.fps as c_int,
            };
            ctx.framerate = ff::AVRational {
                num: config.fps as c_int,
                den: 1,
            };
            ctx.pix_fmt = ff::AVPixelFormat::AV_PIX_FMT_VAAPI;
            ctx.gop_size = config.keyframe_every.max(1) as c_int;
            // Sin imágenes que dependan de otras futuras: cada una sale en
            // cuanto entra, que es lo que pide una llamada.
            ctx.max_b_frames = 0;
            ctx.global_quality = config.quality as c_int;

            // Las imágenes viven en la gráfica; aquí se dice cómo son.
            self.frames = ff::av_hwframe_ctx_alloc(self.device);
            if self.frames.is_null() {
                return Err(Error::Invalid("sin memoria"));
            }
            let pool = &mut *((*self.frames).data as *mut ff::AVHWFramesContext);
            pool.format = ff::AVPixelFormat::AV_PIX_FMT_VAAPI;
            pool.sw_format = ff::AVPixelFormat::AV_PIX_FMT_NV12;
            pool.width = ctx.width;
            pool.height = ctx.height;
            pool.initial_pool_size = 8;
            check(
                ff::av_hwframe_ctx_init(self.frames),
                "preparar imágenes en la gráfica",
            )?;
            ctx.hw_frames_ctx = ff::av_buffer_ref(self.frames);

            let mut options: *mut ff::AVDictionary = ptr::null_mut();
            for (key, value) in [(c"rc_mode", c"CQP"), (c"async_depth", c"1")] {
                ff::av_dict_set(&mut options, key.as_ptr(), value.as_ptr(), 0);
            }
            let code = ff::avcodec_open2(self.ctx, codec, &mut options);
            ff::av_dict_free(&mut options);
            if code < 0 {
                return Err(Error::Unsupported(format!(
                    "la gráfica no abre H.264 a {}x{} ({})",
                    config.width,
                    config.height,
                    detail(code)
                )));
            }
            Ok(())
        }
    }

    /// Comprime una imagen NV12: el plano de luz (`width * height` bytes) y
    /// el de color entrelazado (`width * height / 2`). Con `key`, sale
    /// completa aunque no tocara. Devuelve lo que la gráfica tenga listo,
    /// que con esta configuración es esa misma imagen.
    pub fn encode(&mut self, luma: &[u8], chroma: &[u8], key: bool) -> Result<Vec<Packet>> {
        let (w, h) = (self.width, self.height);
        if luma.len() != w * h || chroma.len() != w * h / 2 {
            return Err(Error::Invalid("la imagen no tiene el tamaño del vídeo"));
        }
        // SAFETY: los punteros se crearon en `init` y siguen vivos; las
        // copias no pasan de lo reservado por FFmpeg para cada plano.
        unsafe {
            check(ff::av_frame_make_writable(self.soft), "preparar la imagen")?;
            let soft = &mut *self.soft;
            for (plane, source, rows) in [(0, luma, h), (1, chroma, h / 2)] {
                let stride = soft.linesize[plane] as usize;
                for row in 0..rows {
                    ptr::copy_nonoverlapping(
                        source.as_ptr().add(row * w),
                        soft.data[plane].add(row * stride),
                        w,
                    );
                }
            }

            let index = self.next;
            self.next += 1;
            let picture = if key {
                ff::AVPictureType::AV_PICTURE_TYPE_I
            } else {
                ff::AVPictureType::AV_PICTURE_TYPE_NONE
            };
            if self.frames.is_null() {
                // El compresor la toma tal cual y lleva él el caudal.
                soft.pts = index;
                soft.pict_type = picture;
                check(ff::avcodec_send_frame(self.ctx, self.soft), "comprimir")?;
                return self.drain();
            }

            ff::av_frame_unref(self.hard);
            check(
                ff::av_hwframe_get_buffer(self.frames, self.hard, 0),
                "pedir sitio en la gráfica",
            )?;
            check(
                ff::av_hwframe_transfer_data(self.hard, self.soft, 0),
                "subir la imagen a la gráfica",
            )?;
            let hard = &mut *self.hard;
            hard.pts = index;
            hard.pict_type = picture;
            if self.quality != self.base_quality {
                let side = ff::av_frame_new_side_data(
                    self.hard,
                    ff::AVFrameSideDataType::AV_FRAME_DATA_REGIONS_OF_INTEREST,
                    size_of::<ff::AVRegionOfInterest>() as _,
                );
                if side.is_null() {
                    return Err(Error::Invalid("sin memoria"));
                }
                // FFmpeg convierte la fracción en pasos de calidad
                // multiplicándola por 51: así sale justo la diferencia.
                ptr::write(
                    (*side).data as *mut ff::AVRegionOfInterest,
                    ff::AVRegionOfInterest {
                        self_size: size_of::<ff::AVRegionOfInterest>() as u32,
                        top: 0,
                        bottom: h as c_int,
                        left: 0,
                        right: w as c_int,
                        qoffset: ff::AVRational {
                            num: self.quality - self.base_quality,
                            den: 51,
                        },
                    },
                );
            }
            check(ff::avcodec_send_frame(self.ctx, self.hard), "comprimir")?;
            self.drain()
        }
    }

    /// Cambia la calidad (1 a 51) de las imágenes que vengan. Solo cuenta
    /// con VA-API: la gráfica fija la suya al abrirse y el cambio se le pide
    /// imagen a imagen como una corrección sobre toda su superficie. Los
    /// demás compresores llevan ellos el caudal.
    pub fn set_quality(&mut self, quality: u32) {
        self.quality = quality.clamp(1, 51) as i32;
    }

    pub fn quality(&self) -> u32 {
        self.quality as u32
    }

    /// Lo que quedara por salir; llamar al terminar.
    pub fn finish(&mut self) -> Result<Vec<Packet>> {
        // SAFETY: un marco nulo le dice a FFmpeg que no hay más imágenes.
        unsafe {
            check(ff::avcodec_send_frame(self.ctx, ptr::null()), "terminar")?;
            self.drain()
        }
    }

    unsafe fn drain(&mut self) -> Result<Vec<Packet>> {
        let mut out = Vec::new();
        unsafe {
            loop {
                let code = ff::avcodec_receive_packet(self.ctx, self.packet);
                if code == ff::AVERROR(ff::EAGAIN) || code == ff::AVERROR_EOF {
                    break;
                }
                check(code, "recoger lo comprimido")?;
                let packet = &*self.packet;
                out.push(Packet {
                    data: std::slice::from_raw_parts(packet.data, packet.size as usize).to_vec(),
                    index: packet.pts,
                    key: packet.flags & ff::AV_PKT_FLAG_KEY != 0,
                });
                ff::av_packet_unref(self.packet);
            }
        }
        Ok(out)
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        // SAFETY: cada función acepta punteros nulos y los deja en nulo.
        unsafe {
            ff::av_packet_free(&mut self.packet);
            ff::av_frame_free(&mut self.hard);
            ff::av_frame_free(&mut self.soft);
            ff::avcodec_free_context(&mut self.ctx);
            ff::av_buffer_unref(&mut self.frames);
            ff::av_buffer_unref(&mut self.device);
        }
    }
}
