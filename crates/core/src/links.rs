//! Enlaces de los mensajes y su vista previa.
//!
//! La vista previa la saca quien envía el enlace, visitando la página, y
//! viaja cifrada como el resto del chat: quien la recibe no contacta con
//! ningún sitio, así que un enlace no sirve para averiguar la dirección de
//! quienes lo leen.

use std::net::IpAddr;
#[cfg(not(target_family = "wasm"))]
use std::{
    net::SocketAddr,
    sync::{Arc, OnceLock},
    time::Duration,
};

#[cfg(not(target_family = "wasm"))]
use reqwest::{dns, header, redirect};
use url::Url;
use serde::{Deserialize, Serialize};

use crate::{event::image_mime, files::MAX_THUMB_BYTES};

/// Enlaces que se recogen de un mensaje, como mucho.
pub const MAX_LINKS: usize = 8;
/// Vistas previas que acompañan a un mensaje, como mucho.
pub const MAX_PREVIEWS: usize = 3;
pub const MAX_URL_CHARS: usize = 2000;
const MAX_TITLE_CHARS: usize = 200;
const MAX_DESCRIPTION_CHARS: usize = 300;
const MAX_SITE_CHARS: usize = 80;

/// Cuánto se lee de una página y de su imagen, y cuánto se espera.
const MAX_PAGE_BYTES: usize = 512 * 1024;
const MAX_IMAGE_BYTES: usize = 6 * 1024 * 1024;
#[cfg(not(target_family = "wasm"))]
const TIMEOUT: Duration = Duration::from_secs(8);
#[cfg(not(target_family = "wasm"))]
const MAX_REDIRECTS: usize = 5;
/// Lado mayor de la imagen que se guarda, y los que se prueban si no cabe.
const IMAGE_SIDES: [u32; 3] = [480, 360, 240];

/// Lo que se enseña de un enlace sin tener que visitarlo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkPreview {
    /// El enlace tal como aparece en el mensaje.
    pub url: String,
    pub title: String,
    pub description: String,
    /// Nombre del sitio, si lo dice.
    pub site: String,
    /// Imagen pequeña (JPEG, PNG o WebP), o vacío.
    pub image: Vec<u8>,
}

impl LinkPreview {
    pub fn is_valid(&self) -> bool {
        let text =
            |s: &str, max: usize| s.chars().count() <= max && !s.chars().any(char::is_control);
        is_link(&self.url)
            && text(&self.title, MAX_TITLE_CHARS)
            && text(&self.description, MAX_DESCRIPTION_CHARS)
            && text(&self.site, MAX_SITE_CHARS)
            && (!self.title.is_empty() || !self.image.is_empty())
            && self.image.len() <= MAX_THUMB_BYTES
            && (self.image.is_empty() || image_mime(&self.image).is_some())
    }
}

/// Si `url` es un enlace web bien formado y de tamaño razonable.
pub fn is_link(url: &str) -> bool {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"));
    rest.is_some_and(|rest| {
        url.chars().count() <= MAX_URL_CHARS
            && rest
                .chars()
                .next()
                .is_some_and(|c| c.is_alphanumeric() || c == '[')
            && !url.chars().any(|c| c.is_whitespace() || c.is_control())
    })
}

/// Terminaciones con las que una palabra como «ejemplo.org» se toma por un
/// enlace aunque no lleve `https://`. No están las que coinciden con tipos
/// de archivo corrientes (`.rs`, `.py`, `.md`…).
const ENDINGS: &[&str] = &[
    "com", "org", "net", "edu", "gov", "info", "biz", "io", "dev", "app", "ai", "tv", "gg", "fm",
    "xyz", "online", "site", "tech", "store", "shop", "blog", "cloud", "wiki", "news", "live",
    "link", "page", "club", "art", "design", "es", "mx", "ar", "cl", "pe", "ve", "uy", "ec", "bo",
    "cr", "gt", "hn", "ni", "pa", "sv", "cu", "co", "us", "uk", "de", "fr", "pt", "br", "ca", "au",
    "jp", "cn", "ru", "nl", "ch", "se", "dk", "fi", "ie", "eu", "cat", "gal", "eus",
];
/// Terminaciones que también son palabras («no», «me», «it»…): solo cuentan
/// si detrás viene una ruta, como en «youtu.be/abc» o «t.me/canal».
const ENDINGS_WITH_PATH: &[&str] = &[
    "be", "me", "ly", "to", "it", "in", "at", "do", "no", "is", "so", "cc", "pl", "sh", "rs", "py",
    "md", "ps", "gl", "im", "st", "la",
];

/// Si `word` es una dirección escrita sin `https://`: «ejemplo.org/pagina».
fn is_bare(word: &str) -> bool {
    let cut = word.find(['/', '?', '#']).unwrap_or(word.len());
    let (name, rest) = (word[..cut].to_ascii_lowercase(), &word[cut..]);
    let labels: Vec<&str> = name.split('.').collect();
    let well_formed = labels.len() >= 2
        && labels.iter().all(|label| {
            !label.is_empty()
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        });
    if !well_formed {
        return false;
    }
    let ending = labels[labels.len() - 1];
    if !ending.chars().all(|c| c.is_ascii_alphabetic()) || ending.len() < 2 {
        return false;
    }
    (labels[0] == "www" && labels.len() >= 3)
        || ENDINGS.contains(&ending)
        || (ENDINGS_WITH_PATH.contains(&ending) && rest.len() > 1 && rest.starts_with('/'))
}

/// La puntuación del final suele ser de la frase, no del enlace; un
/// paréntesis de cierre solo se conserva si se abrió dentro.
fn trim_end(mut link: &str) -> &str {
    while let Some(last) = link.chars().next_back() {
        let closes = match last {
            ')' => Some('('),
            ']' => Some('['),
            '}' => Some('{'),
            _ => None,
        };
        let drop = match closes {
            Some(open) => link.matches(open).count() < link.matches(last).count(),
            None => ".,;:!?'»…*_~".contains(last),
        };
        if !drop {
            break;
        }
        link = &link[..link.len() - last.len_utf8()];
    }
    link
}

/// Los enlaces web que hay en un texto, sin repetir y en su orden. Valen
/// tanto los completos como los escritos sin `https://` («ejemplo.org»),
/// que se devuelven ya completos.
pub fn extract(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let words = text.split(|c: char| c.is_whitespace() || c.is_control() || "<>\"`".contains(c));
    for word in words {
        if !word.contains('.') {
            continue;
        }
        // Un enlace completo puede empezar a media palabra, tras un signo.
        let scheme = ["https://", "http://"].iter().find_map(|s| {
            let at = word.find(s)?;
            let starts = !word[..at]
                .chars()
                .next_back()
                .is_some_and(char::is_alphanumeric);
            starts.then_some(at)
        });
        let link = match scheme {
            Some(at) => trim_end(&word[at..]).to_string(),
            None => {
                let bare = trim_end(word.trim_start_matches(|c: char| "([{¿¡'«*_~".contains(c)));
                if !is_bare(bare) {
                    continue;
                }
                format!("https://{bare}")
            }
        };
        if is_link(&link) && !out.contains(&link) {
            out.push(link);
            if out.len() >= MAX_LINKS {
                break;
            }
        }
    }
    out
}

/// El sitio de un enlace para enseñarlo: «ejemplo.org».
pub fn host(url: &str) -> String {
    Url::parse(url)
        .ok()
        .and_then(|u| {
            u.host_str()
                .map(|h| h.trim_start_matches("www.").to_string())
        })
        .unwrap_or_default()
}

// ── Descarga ────────────────────────────────────────────────────────────

/// Direcciones a las que no se va a buscar una vista previa: las de este
/// equipo y las de la red de casa o de la oficina. Un enlace no debe servir
/// para hacer peticiones a lo que hay detrás del router.
#[cfg_attr(target_family = "wasm", allow(dead_code))]
fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            !(v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_multicast()
                || v4.is_documentation()
                || o[0] == 0
                || (o[0] == 100 && (o[1] & 0xc0) == 64)
                || (o[0] == 192 && o[1] == 0 && o[2] == 0)
                || (o[0] == 198 && (o[1] & 0xfe) == 18)
                || o[0] >= 240)
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_public(IpAddr::V4(v4));
            }
            let first = v6.segments()[0];
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (first & 0xfe00) == 0xfc00
                || (first & 0xffc0) == 0xfe80
                || (first == 0x2001 && v6.segments()[1] == 0x0db8))
        }
    }
}

/// Si se puede pedir esa dirección: web, y no un equipo de la red propia
/// escrito por su número. Los nombres se filtran al resolverlos.
#[cfg_attr(target_family = "wasm", allow(dead_code))]
fn allowed(url: &Url) -> bool {
    if !matches!(url.scheme(), "http" | "https") || !url.username().is_empty() {
        return false;
    }
    match url.host() {
        Some(url::Host::Ipv4(ip)) => is_public(IpAddr::V4(ip)),
        Some(url::Host::Ipv6(ip)) => is_public(IpAddr::V6(ip)),
        Some(url::Host::Domain(name)) => {
            let name = name.trim_end_matches('.').to_ascii_lowercase();
            name.contains('.') && !name.ends_with(".local") && !name.ends_with(".internal")
        }
        None => false,
    }
}

/// Resuelve nombres descartando las direcciones que no son públicas.
#[cfg(not(target_family = "wasm"))]
struct PublicOnly;

#[cfg(not(target_family = "wasm"))]
impl dns::Resolve for PublicOnly {
    fn resolve(&self, name: dns::Name) -> dns::Resolving {
        Box::pin(async move {
            let found = tokio::net::lookup_host((name.as_str(), 0)).await?;
            let public: Vec<SocketAddr> = found.filter(|a| is_public(a.ip())).collect();
            if public.is_empty() {
                return Err("dirección no pública".into());
            }
            Ok(Box::new(public.into_iter()) as dns::Addrs)
        })
    }
}

// El proveedor de cifrado es el mismo que ya usa la red entre equipos.
#[allow(deprecated)]
#[cfg(not(target_family = "wasm"))]
fn client() -> Option<&'static reqwest::Client> {
    static CLIENT: OnceLock<Option<reqwest::Client>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            let roots =
                rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
            let tls = rustls::ClientConfig::builder_with_provider(Arc::new(
                rustls::crypto::ring::default_provider(),
            ))
            .with_safe_default_protocol_versions()
            .ok()?
            .with_root_certificates(roots)
            .with_no_client_auth();
            let mut headers = header::HeaderMap::new();
            headers.insert(
                header::ACCEPT_LANGUAGE,
                header::HeaderValue::from_static("es,en;q=0.8"),
            );
            reqwest::Client::builder()
                .use_preconfigured_tls(tls)
                .dns_resolver(Arc::new(PublicOnly))
                .redirect(redirect::Policy::custom(|attempt| {
                    if attempt.previous().len() >= MAX_REDIRECTS || !allowed(attempt.url()) {
                        attempt.stop()
                    } else {
                        attempt.follow()
                    }
                }))
                .timeout(TIMEOUT)
                .connect_timeout(Duration::from_secs(5))
                // Nombre genérico: muchos sitios solo dan su ficha a quien
                // parece un programa de vistas previas.
                .user_agent("Mozilla/5.0 (compatible; LinkPreview/1.0)")
                .default_headers(headers)
                .no_proxy()
                .build()
                .ok()
        })
        .as_ref()
}

/// Descarga `url` hasta `max` bytes. Devuelve el tipo que dice el
/// servidor, la dirección final y el contenido.
#[cfg(not(target_family = "wasm"))]
async fn download(url: Url, max: usize) -> Option<(String, Url, Vec<u8>)> {
    if !allowed(&url) {
        return None;
    }
    let mut response = client()?.get(url).send().await.ok()?;
    if !response.status().is_success() || !allowed(response.url()) {
        return None;
    }
    let kind = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let last = response.url().clone();
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        let room = max - body.len();
        body.extend_from_slice(&chunk[..chunk.len().min(room)]);
        if body.len() >= max {
            break;
        }
    }
    Some((kind, last, body))
}

/// En el navegador las páginas ajenas no se dejan leer (CORS), y pasar por
/// un intermediario le enseñaría los enlaces: no hay vistas previas.
#[cfg(target_family = "wasm")]
async fn download(_url: Url, _max: usize) -> Option<(String, Url, Vec<u8>)> {
    None
}

/// Visita `url` y saca su vista previa. `None` si no hay nada que enseñar
/// o el sitio no responde.
pub async fn fetch(url: &str) -> Option<LinkPreview> {
    let target = Url::parse(url).ok()?;
    let (kind, last, body) = download(target, MAX_PAGE_BYTES).await?;
    let mut preview = LinkPreview {
        url: url.to_string(),
        title: String::new(),
        description: String::new(),
        site: String::new(),
        image: Vec::new(),
    };
    let image_url = if kind.starts_with("image/") {
        // El enlace es una imagen: ella misma es la vista previa.
        preview.title = clean(
            last.path_segments()
                .and_then(|mut s| s.next_back())
                .unwrap_or(""),
            MAX_TITLE_CHARS,
        );
        Some(last.clone())
    } else if kind.is_empty() || kind.contains("html") {
        let page = parse_page(&String::from_utf8_lossy(&body));
        preview.title = clean(&page.title, MAX_TITLE_CHARS);
        preview.description = clean(&page.description, MAX_DESCRIPTION_CHARS);
        preview.site = clean(&page.site, MAX_SITE_CHARS);
        page.image.and_then(|src| last.join(&src).ok())
    } else {
        return None;
    };
    if let Some(image_url) = image_url
        && let Some((_, _, raw)) = download(image_url, MAX_IMAGE_BYTES).await
        && raw.len() < MAX_IMAGE_BYTES
    {
        preview.image = crate::rt::blocking(move || shrink(&raw))
            .await
            .unwrap_or_default();
    }
    preview.is_valid().then_some(preview)
}

/// Reduce una imagen a una miniatura JPEG que quepa en un mensaje.
fn shrink(raw: &[u8]) -> Option<Vec<u8>> {
    use image::{ImageReader, codecs::jpeg::JpegEncoder, imageops::FilterType};
    let mut reader = ImageReader::new(std::io::Cursor::new(raw))
        .with_guessed_format()
        .ok()?;
    // Una imagen diminuta en bytes puede decir que mide kilómetros.
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(12_000);
    limits.max_image_height = Some(12_000);
    limits.max_alloc = Some(192 * 1024 * 1024);
    reader.limits(limits);
    let decoded = reader.decode().ok()?;
    if decoded.width() < 48 || decoded.height() < 48 {
        return None;
    }
    for side in IMAGE_SIDES {
        // Lo transparente se ve sobre blanco.
        let small = decoded.resize(side, side, FilterType::Triangle).to_rgba8();
        let mut flat = image::RgbImage::new(small.width(), small.height());
        for (to, from) in flat.pixels_mut().zip(small.pixels()) {
            let alpha = from[3] as u32;
            for c in 0..3 {
                to[c] = ((from[c] as u32 * alpha + 255 * (255 - alpha)) / 255) as u8;
            }
        }
        for quality in [78, 62] {
            let mut out = Vec::new();
            JpegEncoder::new_with_quality(&mut out, quality)
                .encode_image(&flat)
                .ok()?;
            if out.len() <= MAX_THUMB_BYTES {
                return Some(out);
            }
        }
    }
    None
}

// ── Lectura de la página ────────────────────────────────────────────────

#[derive(Debug, Default, PartialEq, Eq)]
struct Page {
    title: String,
    description: String,
    site: String,
    image: Option<String>,
}

/// Saca de una página lo que ella misma declara para enseñarse fuera.
fn parse_page(html: &str) -> Page {
    let mut page = Page::default();
    // De cada dato se queda el de la fuente preferida: 0 es la mejor.
    let mut rank = [u8::MAX; 4];
    let mut put = |slot: usize, order: u8, value: &str, page: &mut Page| {
        let value = value.trim();
        if value.is_empty() || order >= rank[slot] {
            return;
        }
        rank[slot] = order;
        match slot {
            0 => page.title = value.to_string(),
            1 => page.description = value.to_string(),
            2 => page.site = value.to_string(),
            _ => page.image = Some(value.to_string()),
        }
    };
    let lower = html.to_ascii_lowercase();
    let mut at = 0;
    while let Some(found) = lower[at..].find('<') {
        let start = at + found;
        let rest = &lower[start..];
        if rest.starts_with("</head") || rest.starts_with("<body") {
            break;
        }
        if rest.starts_with("<!--") {
            at = rest.find("-->").map_or(html.len(), |end| start + end + 3);
            continue;
        }
        if rest.starts_with("<script") || rest.starts_with("<style") {
            let close = if rest.starts_with("<script") {
                "</script"
            } else {
                "</style"
            };
            at = rest.find(close).map_or(html.len(), |end| start + end + 1);
            continue;
        }
        if rest.starts_with("<title") {
            let open = rest.find('>').map(|end| start + end + 1);
            let close = rest.find("</title").map(|end| start + end);
            if let (Some(open), Some(close)) = (open, close)
                && open <= close
            {
                put(0, 2, &unescape(&html[open..close]), &mut page);
                at = close + 1;
                continue;
            }
        }
        if rest.starts_with("<meta")
            && rest[5..].starts_with(|c: char| c.is_whitespace() || c == '/')
        {
            let end = tag_end(rest).map_or(html.len(), |end| start + end);
            let attrs = attributes(&html[start + 5..end]);
            let get = |name: &str| {
                attrs
                    .iter()
                    .find(|(key, _)| key == name)
                    .map(|(_, value)| value.as_str())
            };
            if let Some(content) = get("content") {
                let key = get("property")
                    .or_else(|| get("name"))
                    .unwrap_or("")
                    .to_ascii_lowercase();
                match key.as_str() {
                    "og:title" => put(0, 0, content, &mut page),
                    "twitter:title" => put(0, 1, content, &mut page),
                    "og:description" => put(1, 0, content, &mut page),
                    "twitter:description" => put(1, 1, content, &mut page),
                    "description" => put(1, 2, content, &mut page),
                    "og:site_name" => put(2, 0, content, &mut page),
                    "application-name" => put(2, 1, content, &mut page),
                    "og:image:secure_url" => put(3, 0, content, &mut page),
                    "og:image" | "og:image:url" => put(3, 1, content, &mut page),
                    "twitter:image" | "twitter:image:src" => put(3, 2, content, &mut page),
                    _ => {}
                }
            }
            at = end.max(start + 1);
            continue;
        }
        at = start + 1;
    }
    page
}

/// Dónde acaba una etiqueta, saltando los `>` que van entre comillas.
fn tag_end(tag: &str) -> Option<usize> {
    let mut quote = None;
    for (i, c) in tag.char_indices() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), c) if c == q => quote = None,
            (None, '>') => return Some(i),
            _ => {}
        }
    }
    None
}

/// Atributos de una etiqueta: nombre en minúsculas y valor ya legible.
fn attributes(tag: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = tag;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '/');
        let stop = rest
            .find(|c: char| c.is_whitespace() || c == '=' || c == '/')
            .unwrap_or(rest.len());
        if stop == 0 {
            if rest.is_empty() {
                break;
            }
            rest = &rest[1..];
            continue;
        }
        let name = rest[..stop].to_ascii_lowercase();
        rest = rest[stop..].trim_start();
        let mut value = "";
        if let Some(after) = rest.strip_prefix('=') {
            let after = after.trim_start();
            match after.chars().next() {
                Some(q @ ('"' | '\'')) => {
                    let inner = &after[1..];
                    let end = inner.find(q).unwrap_or(inner.len());
                    value = &inner[..end];
                    rest = &inner[(end + 1).min(inner.len())..];
                }
                _ => {
                    let end = after
                        .find(|c: char| c.is_whitespace())
                        .unwrap_or(after.len());
                    value = &after[..end];
                    rest = &after[end..];
                }
            }
        }
        out.push((name, unescape(value)));
    }
    out
}

/// Deshace los escapes de HTML más comunes.
fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = rest[..rest.len().min(12)].find(';');
        let decoded = end.and_then(|end| {
            let name = &rest[1..end];
            let code = match name {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some(' '),
                _ => {
                    let number = name.strip_prefix('#')?;
                    let value = match number.strip_prefix(['x', 'X']) {
                        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                        None => number.parse().ok()?,
                    };
                    char::from_u32(value)
                }
            };
            code.map(|c| (c, end + 1))
        });
        match decoded {
            Some((c, used)) => {
                out.push(c);
                rest = &rest[used..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Texto en una línea, sin caracteres de control y de tamaño limitado.
fn clean(text: &str, max: usize) -> String {
    let joined = text
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if joined.chars().count() <= max {
        return joined;
    }
    let mut cut: String = joined.chars().take(max - 1).collect();
    cut.push('…');
    cut
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn los_enlaces_se_sacan_del_texto() {
        assert_eq!(
            extract("mira https://ejemplo.org/a?b=1, y (http://otro.es/x)."),
            ["https://ejemplo.org/a?b=1", "http://otro.es/x"]
        );
        // Los paréntesis propios del enlace se conservan.
        assert_eq!(
            extract("https://es.wikipedia.org/wiki/Rust_(lenguaje)"),
            ["https://es.wikipedia.org/wiki/Rust_(lenguaje)"]
        );
        // Sin repetir, y sin lo que no es un enlace.
        assert_eq!(
            extract("https://a.es https://a.es xhttps://b.es https:// http://").len(),
            1
        );
        assert!(extract("nada que ver, ni http ni https").is_empty());
        assert_eq!(extract("¿viste https://a.es/ñ?").len(), 1);
        assert_eq!(host("https://www.ejemplo.org/a"), "ejemplo.org");
    }

    #[test]
    fn tambien_valen_los_enlaces_sin_https() {
        assert_eq!(
            extract("entra en youtube.com, o en (www.raro.zz/x) y youtu.be/abc123."),
            [
                "https://youtube.com",
                "https://www.raro.zz/x",
                "https://youtu.be/abc123"
            ]
        );
        assert_eq!(
            extract("Ejemplo.ORG/Ruta?a=1"),
            ["https://Ejemplo.ORG/Ruta?a=1"]
        );
        // Lo que parece un enlace y no lo es.
        for text in [
            "escríbeme a ana@gmail.com",
            "abre main.rs y notas.md",
            "ya terminé.no vengo",
            "vale 3.14 o v1.2",
            "informe.pdf adjunto",
            "eso.es.",
            "hola...com",
            "-a.com x-.org",
        ] {
            let found = extract(text);
            let expected: &[&str] = if text == "eso.es." {
                &["https://eso.es"]
            } else {
                &[]
            };
            assert_eq!(found, expected, "{text}");
        }
    }

    #[test]
    fn la_pagina_dice_como_ensenarse() {
        let page = parse_page(
            r#"<!doctype html><html><head>
            <title>Título &amp; más</title>
            <script>var x = "<meta property='og:title' content='falso'>";</script>
            <meta name="description" content="Descripción normal">
            <meta property="og:title" content="Título bueno > todo">
            <meta content='Una &quot;ficha&quot;' property='og:description'/>
            <meta property=og:site_name content=Ejemplo>
            <meta name="twitter:image" content="/t.png">
            <meta property="og:image" content="/img/a.jpg">
            </head><body><meta property="og:title" content="tarde"></body>"#,
        );
        assert_eq!(page.title, "Título bueno > todo");
        assert_eq!(page.description, "Una \"ficha\"");
        assert_eq!(page.site, "Ejemplo");
        assert_eq!(page.image.as_deref(), Some("/img/a.jpg"));
        // Sin ficha, queda el título de la página.
        assert_eq!(
            parse_page("<title>\n Solo  esto </title>").title,
            "Solo  esto"
        );
        assert_eq!(clean("\n Solo  esto ", 50), "Solo esto");
        assert_eq!(clean("abcdef", 4), "abc…");
    }

    #[test]
    fn no_se_visita_la_red_propia() {
        let ok = |url: &str| allowed(&Url::parse(url).unwrap());
        assert!(ok("https://ejemplo.org/a"));
        assert!(ok("http://93.184.216.34/"));
        for url in [
            "http://localhost/",
            "http://127.0.0.1:8080/",
            "http://192.168.1.1/",
            "http://10.0.0.5/",
            "http://169.254.169.254/latest",
            "http://[::1]/",
            "http://[fd00::1]/",
            "http://[::ffff:192.168.0.1]/",
            "http://router.local/",
            "http://intranet/",
            "ftp://ejemplo.org/",
            "https://usuario@ejemplo.org/",
        ] {
            assert!(!ok(url), "{url}");
        }
    }

    #[test]
    fn la_vista_previa_tiene_limites() {
        let mut preview = LinkPreview {
            url: "https://ejemplo.org".into(),
            title: "Hola".into(),
            description: String::new(),
            site: String::new(),
            image: Vec::new(),
        };
        assert!(preview.is_valid());
        preview.image = vec![1, 2, 3];
        assert!(!preview.is_valid());
        preview.image.clear();
        preview.title = "x".repeat(MAX_TITLE_CHARS + 1);
        assert!(!preview.is_valid());
        preview.title.clear();
        assert!(!preview.is_valid());
        preview.title = "Hola".into();
        preview.url = "javascript:alert(1)".into();
        assert!(!preview.is_valid());
    }

    #[test]
    fn las_imagenes_se_reducen() {
        let mut big = image::RgbaImage::new(1600, 900);
        for (x, y, p) in big.enumerate_pixels_mut() {
            *p = image::Rgba([(x % 256) as u8, (y % 256) as u8, ((x * y) % 256) as u8, 255]);
        }
        let mut png = Vec::new();
        big.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let small = shrink(&png).unwrap();
        assert!(small.len() <= MAX_THUMB_BYTES);
        assert_eq!(image_mime(&small), Some("image/jpeg"));
        assert!(shrink(b"no es una imagen").is_none());
    }
}
