//! De dónde salen las imágenes: una cámara del equipo, una de sus pantallas
//! o una imagen de prueba.
//!
//! Todas se entregan en NV12 (un plano de luz y otro de color entrelazado),
//! que es lo que come el compresor.

use std::{
    ffi::{CString, c_int},
    ptr,
    time::{Duration, Instant},
};

use ffmpeg_sys_next as ff;

use crate::{Error, Result, ScreenInfo, encoder::check};

/// Nombre de dispositivo que da la imagen de prueba en vez de una cámara.
pub const TEST_DEVICE: &str = "prueba";

#[derive(Debug, Clone)]
pub struct SourceConfig {
    /// Cámara que abrir; `None` es la primera del equipo y [`TEST_DEVICE`],
    /// la imagen de prueba.
    pub device: Option<String>,
    /// En vez de una cámara, se mira una pantalla: `device` es su nombre
    /// (`None`, la principal).
    pub screen: bool,
    /// Lo que se pide. La cámara da lo más parecido que tenga; la pantalla
    /// se reduce, sin deformarla, hasta caber en ese tamaño.
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

pub enum Source {
    Camera(Camera),
    Pattern(Pattern),
}

impl Source {
    pub fn open(config: &SourceConfig) -> Result<Self> {
        match config.device.as_deref() {
            Some(TEST_DEVICE) => Ok(Source::Pattern(Pattern::new(config))),
            screen if config.screen => Ok(Source::Camera(Camera::open_screen(screen, config)?)),
            device => Ok(Source::Camera(Camera::open(device, config)?)),
        }
    }

    /// Tamaño real de las imágenes, siempre par.
    pub fn size(&self) -> (u32, u32) {
        match self {
            Source::Camera(c) => (c.width as u32, c.height as u32),
            Source::Pattern(p) => (p.width as u32, p.height as u32),
        }
    }

    pub fn fps(&self) -> u32 {
        match self {
            Source::Camera(c) => c.fps,
            Source::Pattern(p) => p.fps,
        }
    }

    /// Espera a la siguiente imagen y la devuelve: luz y color.
    pub fn read(&mut self) -> Result<(&[u8], &[u8])> {
        match self {
            Source::Camera(c) => c.read(),
            Source::Pattern(p) => Ok(p.read()),
        }
    }
}

/// Imagen de prueba: un fondo que cambia despacio y unos bloques que se
/// mueven. Va a su ritmo, como una cámara.
pub struct Pattern {
    width: usize,
    height: usize,
    fps: u32,
    luma: Vec<u8>,
    chroma: Vec<u8>,
    count: usize,
    started: Instant,
}

impl Pattern {
    fn new(config: &SourceConfig) -> Self {
        let width = (config.width.clamp(160, 1920) & !1) as usize;
        let height = (config.height.clamp(120, 1080) & !1) as usize;
        Pattern {
            width,
            height,
            fps: config.fps.clamp(1, 60),
            luma: vec![0; width * height],
            chroma: vec![128; width * height / 2],
            count: 0,
            started: Instant::now(),
        }
    }

    fn read(&mut self) -> (&[u8], &[u8]) {
        let due = self.started + Duration::from_secs_f64(self.count as f64 / self.fps as f64);
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        let (w, h, i) = (self.width, self.height, self.count);
        for y in 0..h {
            let shade = (50 + (y * 90 / h + i / 2) % 90) as u8;
            self.luma[y * w..(y + 1) * w].fill(shade);
        }
        for n in 0..6usize {
            let size = h / 6 + n * 8;
            let x0 = (n * 211 + i * (3 + n)) % (w - size);
            let y0 = (n * 97 + i * (2 + n % 3)) % (h - size);
            for y in y0..y0 + size {
                self.luma[y * w + x0..y * w + x0 + size].fill((140 + n * 18) as u8);
            }
        }
        // El color recorre la rueda poco a poco: se nota que está vivo.
        let (u, v) = (
            (128.0 + 70.0 * (i as f64 / 90.0).sin()) as u8,
            (128.0 + 70.0 * (i as f64 / 90.0).cos()) as u8,
        );
        for pair in self.chroma.chunks_exact_mut(2) {
            pair[0] = u;
            pair[1] = v;
        }
        self.count += 1;
        (&self.luma, &self.chroma)
    }
}

/// Una cámara o una pantalla del equipo, leída con FFmpeg.
pub struct Camera {
    input: *mut ff::AVFormatContext,
    decoder: *mut ff::AVCodecContext,
    packet: *mut ff::AVPacket,
    frame: *mut ff::AVFrame,
    scaler: *mut ff::SwsContext,
    stream: c_int,
    width: usize,
    height: usize,
    fps: u32,
    /// Al cambiar de tamaño se cuida más el detalle: es texto.
    sharp: bool,
    luma: Vec<u8>,
    chroma: Vec<u8>,
}

// Los punteros son de uso exclusivo de quien tiene la cámara.
unsafe impl Send for Camera {}

use std::ffi::CStr;

#[cfg(target_os = "linux")]
const INPUT_FORMAT: &CStr = c"v4l2";
#[cfg(target_os = "windows")]
const INPUT_FORMAT: &CStr = c"dshow";
#[cfg(not(any(target_os = "linux", target_os = "windows")))]
const INPUT_FORMAT: &CStr = c"avfoundation";

/// Cómo se le pide MJPEG a la cámara al abrirla, donde se puede.
#[cfg(target_os = "linux")]
const COMPRESSED: Option<(&CStr, &CStr)> = Some((c"input_format", c"mjpeg"));
#[cfg(target_os = "windows")]
const COMPRESSED: Option<(&CStr, &CStr)> = Some((c"vcodec", c"mjpeg"));
#[cfg(not(any(target_os = "linux", target_os = "windows")))]
const COMPRESSED: Option<(&CStr, &CStr)> = None;

/// La cámara que se abre si no se elige ninguna.
fn default_device() -> Result<String> {
    // En Windows no hay una ruta fija: vale la primera que haya.
    if cfg!(target_os = "windows") {
        return crate::cameras()
            .into_iter()
            .next()
            .map(|c| c.device)
            .ok_or_else(|| Error::Unsupported("no hay ninguna cámara conectada".into()));
    }
    Ok(if cfg!(target_os = "linux") { "/dev/video0" } else { "0" }.to_string())
}

/// Con qué lee FFmpeg la pantalla en este sistema, y cómo se llaman las
/// opciones que dicen dónde empieza el trozo que se quiere.
#[cfg(target_os = "linux")]
const SCREEN: Option<(&CStr, &CStr, &CStr)> = Some((c"x11grab", c"grab_x", c"grab_y"));
#[cfg(target_os = "windows")]
const SCREEN: Option<(&CStr, &CStr, &CStr)> = Some((c"gdigrab", c"offset_x", c"offset_y"));
#[cfg(not(any(target_os = "linux", target_os = "windows")))]
const SCREEN: Option<(&CStr, &CStr, &CStr)> = None;

/// Imágenes rotas seguidas que se le perdonan a una cámara.
const MAX_BROKEN: u32 = 60;

impl Camera {
    fn empty(config: &SourceConfig) -> Self {
        Camera {
            input: ptr::null_mut(),
            decoder: ptr::null_mut(),
            packet: ptr::null_mut(),
            frame: ptr::null_mut(),
            scaler: ptr::null_mut(),
            stream: -1,
            width: 0,
            height: 0,
            fps: config.fps.max(1),
            sharp: false,
            luma: Vec::new(),
            chroma: Vec::new(),
        }
    }

    fn open(device: Option<&str>, config: &SourceConfig) -> Result<Self> {
        let mut this = Self::empty(config);
        let device = match device {
            Some(device) => device.to_string(),
            None => default_device()?,
        };
        // Si algo falla a medias, `Drop` libera lo que ya se había abierto.
        // SAFETY: llamadas a FFmpeg con punteros recién creados y comprobados.
        unsafe {
            this.open_camera(&device, config)?;
            this.prepare(None)?;
        }
        Ok(this)
    }

    /// Abre la pantalla `name` (`None`: la principal).
    fn open_screen(name: Option<&str>, config: &SourceConfig) -> Result<Self> {
        let screen = crate::screens::find(name)?;
        let mut this = Self::empty(config);
        this.sharp = true;
        // SAFETY: como en `open`.
        unsafe {
            this.open_grab(&screen, config)?;
            this.prepare(Some((config.width, config.height)))?;
        }
        Ok(this)
    }

    unsafe fn open_grab(&mut self, screen: &ScreenInfo, config: &SourceConfig) -> Result<()> {
        let Some((name, left, top)) = SCREEN else {
            return Err(Error::Unsupported(
                "compartir pantalla todavía no funciona en este sistema".into(),
            ));
        };
        unsafe {
            ff::avdevice_register_all();
            let format = ff::av_find_input_format(name.as_ptr());
            if format.is_null() {
                return Err(Error::Unsupported(
                    "este FFmpeg no sabe leer la pantalla".into(),
                ));
            }
            // En Linux se dice a qué servidor gráfico mirar; en Windows, que
            // se quiere el escritorio.
            let path = if cfg!(target_os = "linux") {
                std::env::var("DISPLAY").unwrap_or_else(|_| ":0".into())
            } else {
                "desktop".into()
            };
            let path = CString::new(path).map_err(|_| Error::Invalid("pantalla no válida"))?;
            let text = |value: String| CString::new(value).unwrap();
            let mut options: *mut ff::AVDictionary = ptr::null_mut();
            for (key, value) in [
                (c"video_size", text(format!("{}x{}", screen.width, screen.height))),
                (c"framerate", text(config.fps.max(1).to_string())),
                (left, text(screen.x.to_string())),
                (top, text(screen.y.to_string())),
            ] {
                ff::av_dict_set(&mut options, key.as_ptr(), value.as_ptr(), 0);
            }
            let code =
                ff::avformat_open_input(&mut self.input, path.as_ptr(), format, &mut options);
            ff::av_dict_free(&mut options);
            if code < 0 {
                return Err(Error::Unsupported(format!(
                    "no se pudo leer la pantalla ({})",
                    crate::encoder::detail(code)
                )));
            }
            Ok(())
        }
    }

    unsafe fn open_camera(&mut self, device: &str, config: &SourceConfig) -> Result<()> {
        unsafe {
            ff::avdevice_register_all();
            let format = ff::av_find_input_format(INPUT_FORMAT.as_ptr());
            if format.is_null() {
                return Err(Error::Unsupported(
                    "este FFmpeg no sabe leer cámaras".into(),
                ));
            }
            let path = CString::new(device).map_err(|_| Error::Invalid("cámara no válida"))?;
            let size = CString::new(format!("{}x{}", config.width, config.height)).unwrap();
            let rate = CString::new(config.fps.to_string()).unwrap();
            // Muchas cámaras solo dan su tamaño completo en MJPEG; sin
            // comprimir se quedan en 640x480, recortando la imagen. Por eso
            // se pide primero así, luego sin comprimir y al final lo que
            // ella quiera.
            let mut code = -1;
            for attempt in 0..3 {
                let mut options: *mut ff::AVDictionary = ptr::null_mut();
                if attempt == 0 {
                    let Some((key, value)) = COMPRESSED else {
                        continue;
                    };
                    ff::av_dict_set(&mut options, key.as_ptr(), value.as_ptr(), 0);
                }
                if attempt < 2 {
                    ff::av_dict_set(&mut options, c"video_size".as_ptr(), size.as_ptr(), 0);
                    ff::av_dict_set(&mut options, c"framerate".as_ptr(), rate.as_ptr(), 0);
                }
                code =
                    ff::avformat_open_input(&mut self.input, path.as_ptr(), format, &mut options);
                ff::av_dict_free(&mut options);
                if code >= 0 {
                    break;
                }
            }
            if code < 0 {
                return Err(Error::Unsupported(format!(
                    "no se pudo abrir la cámara ({})",
                    crate::encoder::detail(code)
                )));
            }
            Ok(())
        }
    }

    /// Lo que sigue a abrir la entrada, sea cámara o pantalla. Con `fit`,
    /// las imágenes se reducen hasta caber en ese tamaño.
    unsafe fn prepare(&mut self, fit: Option<(u32, u32)>) -> Result<()> {
        unsafe {
            // La pantalla dice su formato nada más abrirla; la cámara, tras
            // leer alguna imagen.
            if fit.is_none() {
                check(
                    ff::avformat_find_stream_info(self.input, ptr::null_mut()),
                    "leer el formato de la cámara",
                )?;
            }
            self.stream = check(
                ff::av_find_best_stream(
                    self.input,
                    ff::AVMediaType::AVMEDIA_TYPE_VIDEO,
                    -1,
                    -1,
                    ptr::null_mut(),
                    0,
                ),
                "buscar el vídeo de la cámara",
            )?;
            let stream = &**(*self.input).streams.add(self.stream as usize);
            let params = &*stream.codecpar;
            // Casi todas dan imágenes sin comprimir o en MJPEG; ambas se
            // leen igual, con su descompresor.
            let codec = ff::avcodec_find_decoder(params.codec_id);
            if codec.is_null() {
                return Err(Error::Unsupported("formato de cámara desconocido".into()));
            }
            self.decoder = ff::avcodec_alloc_context3(codec);
            if self.decoder.is_null() {
                return Err(Error::Invalid("sin memoria"));
            }
            check(
                ff::avcodec_parameters_to_context(self.decoder, params),
                "preparar la cámara",
            )?;
            check(
                ff::avcodec_open2(self.decoder, codec, ptr::null_mut()),
                "abrir el formato de la cámara",
            )?;
            let (mut width, mut height) = (params.width as f64, params.height as f64);
            if let Some((max_width, max_height)) = fit
                && width > 0.0
                && height > 0.0
            {
                let scale = (max_width as f64 / width)
                    .min(max_height as f64 / height)
                    .min(1.0);
                (width, height) = ((width * scale).round(), (height * scale).round());
            }
            self.width = (width as usize) & !1;
            self.height = (height as usize) & !1;
            if self.width == 0 || self.height == 0 {
                return Err(Error::Unsupported("la cámara no dice su tamaño".into()));
            }
            let rate = stream.avg_frame_rate;
            if rate.num > 0 && rate.den > 0 {
                self.fps = ((rate.num as f64 / rate.den as f64).round() as u32).clamp(1, 120);
            }
            self.luma = vec![0; self.width * self.height];
            self.chroma = vec![128; self.width * self.height / 2];
            self.packet = ff::av_packet_alloc();
            self.frame = ff::av_frame_alloc();
            if self.packet.is_null() || self.frame.is_null() {
                return Err(Error::Invalid("sin memoria"));
            }
            Ok(())
        }
    }

    fn read(&mut self) -> Result<(&[u8], &[u8])> {
        // SAFETY: los punteros se crearon en `init` y siguen vivos; el
        // conversor escribe en planos del tamaño exacto que se le indica.
        unsafe {
            // Una cámara suelta a veces una imagen rota, sobre todo al
            // arrancar: se salta. Solo es un fallo si no deja de pasar.
            let mut broken = 0;
            let mut tolerate = |code: c_int| -> Result<bool> {
                if code == ff::AVERROR_INVALIDDATA && broken < MAX_BROKEN {
                    broken += 1;
                    return Ok(true);
                }
                check(code, "leer la imagen de la cámara")?;
                Ok(false)
            };
            loop {
                let code = ff::avcodec_receive_frame(self.decoder, self.frame);
                if code >= 0 {
                    break;
                }
                if code != ff::AVERROR(ff::EAGAIN) {
                    tolerate(code)?;
                }
                loop {
                    // También la propia cámara avisa de imágenes rotas.
                    let read = ff::av_read_frame(self.input, self.packet);
                    if read < 0 {
                        tolerate(read)?;
                        continue;
                    }
                    let ours = (*self.packet).stream_index == self.stream;
                    if ours {
                        let sent = ff::avcodec_send_packet(self.decoder, self.packet);
                        ff::av_packet_unref(self.packet);
                        tolerate(sent)?;
                        break;
                    }
                    ff::av_packet_unref(self.packet);
                }
            }
            let frame = &*self.frame;
            if self.scaler.is_null() {
                self.scaler = ff::sws_getContext(
                    frame.width,
                    frame.height,
                    std::mem::transmute::<c_int, ff::AVPixelFormat>(frame.format),
                    self.width as c_int,
                    self.height as c_int,
                    ff::AVPixelFormat::AV_PIX_FMT_NV12,
                    // SWS_BICUBIC o SWS_BILINEAR; los nombres cambian de forma
                    // entre versiones de FFmpeg, los valores no.
                    if self.sharp { 4 } else { 2 },
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null(),
                );
                if self.scaler.is_null() {
                    return Err(Error::Unsupported("formato de imagen de la cámara".into()));
                }
            }
            let planes = [
                self.luma.as_mut_ptr(),
                self.chroma.as_mut_ptr(),
                ptr::null_mut(),
                ptr::null_mut(),
            ];
            let strides = [self.width as c_int, self.width as c_int, 0, 0];
            ff::sws_scale(
                self.scaler,
                frame.data.as_ptr() as *const *const u8,
                frame.linesize.as_ptr(),
                0,
                frame.height,
                planes.as_ptr(),
                strides.as_ptr(),
            );
            ff::av_frame_unref(self.frame);
        }
        Ok((&self.luma, &self.chroma))
    }
}

impl Drop for Camera {
    fn drop(&mut self) {
        // SAFETY: cada función acepta punteros nulos.
        unsafe {
            ff::sws_freeContext(self.scaler);
            ff::av_frame_free(&mut self.frame);
            ff::av_packet_free(&mut self.packet);
            ff::avcodec_free_context(&mut self.decoder);
            ff::avformat_close_input(&mut self.input);
        }
    }
}
