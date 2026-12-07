//! Archivos adjuntos: imágenes, vídeos y cualquier otro archivo.
//!
//! Cada archivo se cifra con una clave propia, que viaja dentro del mensaje
//! (ya cifrado) que lo adjunta. En disco y por la red solo existe el archivo
//! cifrado, identificado por su huella, así que cualquier miembro puede
//! guardarlo y servirlo, pero solo quien lee el mensaje puede abrirlo.
//!
//! El archivo cifrado es una secuencia de bloques: cada uno son hasta
//! `BLOCK` bytes en claro cifrados con XChaCha20-Poly1305, con su posición
//! como nonce y marcando cuál es el último, para que no se puedan
//! reordenar ni recortar.

use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{
    crypto::{self, Key},
    error::{Error, Result},
    event::{Id32, MAX_IMAGE_BYTES, hex, image_mime, unhex},
};

/// Bytes en claro de cada bloque cifrado.
pub const BLOCK: usize = 64 * 1024;
const TAG: usize = 16;
const SEALED_BLOCK: usize = BLOCK + TAG;
/// Bytes cifrados que se piden de cada vez a otro nodo.
pub const WIRE_CHUNK: usize = 4 * SEALED_BLOCK;
/// Bloques que la interfaz lee de cada vez.
pub const READ_BLOCKS: u64 = 16;

/// Lo más que puede ocupar un archivo, ponga lo que ponga un servidor.
pub const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// El máximo de una conversación directa, y el de un servidor mientras su
/// dueño no elija otro.
pub const DEFAULT_FILE_LIMIT: u64 = 100 * 1024 * 1024;
/// Los máximos entre los que elige el dueño de un servidor.
pub const FILE_LIMITS: [u64; 5] = [
    10 * 1024 * 1024,
    25 * 1024 * 1024,
    DEFAULT_FILE_LIMIT,
    500 * 1024 * 1024,
    MAX_FILE_BYTES,
];
/// Las imágenes hasta este tamaño se descargan solas.
pub const AUTO_IMAGE_BYTES: u64 = 10 * 1024 * 1024;
pub const MAX_THUMB_BYTES: usize = 32 * 1024;
const MAX_FILE_NAME_CHARS: usize = 255;
const MAX_MIME_CHARS: usize = 100;

/// Lo que un mensaje dice de su archivo adjunto.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileRef {
    /// Huella del archivo cifrado.
    pub id: Id32,
    pub key: Key,
    pub name: String,
    pub mime: String,
    /// Tamaño en claro.
    pub size: u64,
    /// Miniatura pequeña (JPEG, PNG o WebP), o vacío.
    pub thumb: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

impl FileRef {
    pub fn is_valid(&self) -> bool {
        valid_file_name(&self.name)
            && self.mime.chars().count() <= MAX_MIME_CHARS
            && !self.mime.chars().any(|c| c.is_control())
            && (1..=MAX_FILE_BYTES).contains(&self.size)
            && self.thumb.len() <= MAX_THUMB_BYTES
            && (self.thumb.is_empty() || image_mime(&self.thumb).is_some())
    }

    pub fn cipher_size(&self) -> u64 {
        cipher_size(self.size)
    }

    /// Cómo se muestra: `image`, `video` o `file`. Solo los formatos que la
    /// interfaz puede enseñar sin riesgo cuentan como imagen o vídeo.
    pub fn kind(&self) -> &'static str {
        match self.mime.as_str() {
            "image/jpeg" | "image/png" | "image/webp" | "image/gif" => "image",
            "video/mp4" | "video/webm" | "video/ogg" => "video",
            _ => "file",
        }
    }

    pub fn is_gif(&self) -> bool {
        self.mime == "image/gif"
    }

    pub fn auto_download(&self) -> bool {
        self.kind() == "image" && self.size <= AUTO_IMAGE_BYTES
    }
}

/// Lo más que ocupa un sticker.
pub const MAX_STICKER_BYTES: u64 = 2 * 1024 * 1024;
/// Stickers que caben en un pack.
pub const MAX_PACK_STICKERS: usize = 80;
const MAX_PACK_NAME_CHARS: usize = 40;
/// Lo más que ocupa la lista de stickers de un pack.
const MAX_PACK_LIST_BYTES: u64 = 64 * 1024;

/// Si un adjunto sirve de sticker: una imagen pequeña, sin miniatura.
pub fn valid_sticker(file: &FileRef) -> bool {
    file.is_valid()
        && file.kind() == "image"
        && file.size <= MAX_STICKER_BYTES
        && file.thumb.is_empty()
}

pub fn valid_pack_name(name: &str) -> bool {
    let n = name.chars().count();
    (1..=MAX_PACK_NAME_CHARS).contains(&n)
        && name.trim() == name
        && !name.chars().any(|c| c.is_control())
}

/// Lo que un sticker dice de su pack: dónde está la lista de sus stickers,
/// que es un archivo cifrado más, para que quien lo recibe pueda guardarlo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackRef {
    /// Huella de la lista cifrada; identifica al pack.
    pub id: Id32,
    pub key: Key,
    /// Tamaño en claro de la lista.
    pub size: u64,
    pub name: String,
}

impl PackRef {
    pub fn is_valid(&self) -> bool {
        valid_pack_name(&self.name) && (1..=MAX_PACK_LIST_BYTES).contains(&self.size)
    }

    /// La lista, vista como el archivo que es.
    pub fn file(&self) -> FileRef {
        FileRef {
            id: self.id,
            key: self.key,
            name: "pack".into(),
            mime: "application/octet-stream".into(),
            size: self.size,
            thumb: Vec::new(),
            width: 0,
            height: 0,
        }
    }
}

/// La lista de stickers de un pack, como viaja.
pub fn pack_list(stickers: &[FileRef]) -> Vec<u8> {
    postcard::to_stdvec(stickers).expect("serializar pack")
}

/// Lee la lista de un pack; `None` si no es una lista válida.
pub fn read_pack_list(raw: &[u8]) -> Option<Vec<FileRef>> {
    let stickers: Vec<FileRef> = postcard::from_bytes(raw).ok()?;
    let ok = (1..=MAX_PACK_STICKERS).contains(&stickers.len())
        && stickers.iter().all(valid_sticker);
    ok.then_some(stickers)
}

pub fn valid_file_name(name: &str) -> bool {
    let n = name.chars().count();
    (1..=MAX_FILE_NAME_CHARS).contains(&n)
        && name.trim() == name
        && name != "."
        && name != ".."
        && !name
            .chars()
            .any(|c| c.is_control() || turns_text(c) || matches!(c, '/' | '\\'))
}

/// Caracteres invisibles que cambian el sentido en que se lee el texto. En
/// un nombre de archivo sirven para esconder su extensión: con uno delante,
/// `fotoexe.jpg` puede ser en realidad un `.exe`.
fn turns_text(c: char) -> bool {
    matches!(
        c,
        '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
    )
}

/// Deja un nombre de archivo en algo admisible.
pub fn clean_file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|c| !turns_text(*c))
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let cleaned: String = cleaned.trim().chars().take(MAX_FILE_NAME_CHARS).collect();
    let cleaned = cleaned.trim().to_string();
    if valid_file_name(&cleaned) {
        cleaned
    } else {
        "archivo".into()
    }
}

fn blocks(plain: u64) -> u64 {
    plain.div_ceil(BLOCK as u64).max(1)
}

pub fn cipher_size(plain: u64) -> u64 {
    plain + blocks(plain) * TAG as u64
}

/// Carpeta del perfil donde viven los archivos cifrados.
#[derive(Debug, Clone)]
pub struct FileStore {
    dir: PathBuf,
}

impl FileStore {
    pub fn open(dir: PathBuf) -> Result<Self> {
        fs::create_dir_all(&dir)?;
        // Restos de envíos que no llegaron a terminar.
        for entry in fs::read_dir(&dir)?.flatten() {
            if entry.file_name().to_string_lossy().ends_with(".subiendo") {
                let _ = fs::remove_file(entry.path());
            }
        }
        Ok(FileStore { dir })
    }

    fn path(&self, id: &Id32) -> PathBuf {
        self.dir.join(hex(id))
    }

    fn part_path(&self, id: &Id32) -> PathBuf {
        self.dir.join(format!("{}.parte", hex(id)))
    }

    pub fn has(&self, id: &Id32) -> bool {
        self.path(id).is_file()
    }

    /// Lo que ocupa en este equipo un archivo ya completo.
    pub fn stored_bytes(&self, id: &Id32) -> u64 {
        fs::metadata(self.path(id)).map_or(0, |m| m.len())
    }

    /// Empieza a cifrar un archivo nuevo.
    pub fn upload(&self) -> Result<Upload> {
        let tmp = self
            .dir
            .join(format!("{}.subiendo", hex(&crypto::random::<16>())));
        let file = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        Ok(Upload {
            dir: self.dir.clone(),
            tmp,
            file: Some(file),
            key: crypto::random(),
            hasher: blake3::Hasher::new(),
            buffer: Vec::new(),
            index: 0,
            size: 0,
        })
    }

    /// Un tramo del archivo cifrado, para enviarlo a otro nodo.
    pub fn read_cipher(&self, id: &Id32, offset: u64) -> Result<Option<Vec<u8>>> {
        let mut file = match File::open(self.path(id)) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        if offset >= file.metadata()?.len() {
            return Ok(None);
        }
        file.seek(SeekFrom::Start(offset))?;
        let mut data = Vec::with_capacity(WIRE_CHUNK);
        file.take(WIRE_CHUNK as u64).read_to_end(&mut data)?;
        Ok(Some(data))
    }

    /// Descifra `count` bloques a partir del bloque `from`.
    pub fn read_plain(&self, file: &FileRef, from: u64, count: u64) -> Result<Vec<u8>> {
        let bad = || Error::Invalid("el archivo está dañado");
        let total = blocks(file.size);
        if from >= total {
            return Err(Error::Invalid("fuera del archivo"));
        }
        let mut input = File::open(self.path(&file.id)).map_err(|_| Error::NotFound)?;
        input.seek(SeekFrom::Start(from * SEALED_BLOCK as u64))?;
        let mut out = Vec::new();
        let mut sealed = vec![0u8; SEALED_BLOCK];
        for index in from..(from + count).min(total) {
            let last = index + 1 == total;
            let len = if last {
                (file.size - index * BLOCK as u64) as usize + TAG
            } else {
                SEALED_BLOCK
            };
            input.read_exact(&mut sealed[..len]).map_err(|_| bad())?;
            let plain =
                crypto::open_block(&file.key, index, last, &sealed[..len]).ok_or_else(bad)?;
            out.extend_from_slice(&plain);
        }
        Ok(out)
    }

    /// Guarda el archivo descifrado en `dest`.
    pub fn export(&self, file: &FileRef, dest: &Path) -> Result<()> {
        let mut out = File::create(dest)?;
        let total = blocks(file.size);
        let mut from = 0;
        while from < total {
            out.write_all(&self.read_plain(file, from, READ_BLOCKS)?)?;
            from += READ_BLOCKS;
        }
        out.flush()?;
        Ok(())
    }

    /// Abre (o retoma) la descarga de un archivo. Devuelve el archivo
    /// parcial y cuántos bytes tiene ya.
    pub fn open_part(&self, id: &Id32) -> Result<(File, u64)> {
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.part_path(id))?;
        let len = file.metadata()?.len();
        let done = len - len % WIRE_CHUNK as u64;
        file.set_len(done)?;
        file.seek(SeekFrom::Start(done))?;
        Ok((file, done))
    }

    /// Da por buena una descarga completa si su huella coincide.
    pub fn finish_part(&self, id: &Id32) -> Result<bool> {
        let part = self.part_path(id);
        let mut hasher = blake3::Hasher::new();
        std::io::copy(&mut File::open(&part)?, &mut hasher)?;
        if hasher.finalize().as_bytes() != id {
            let _ = fs::remove_file(&part);
            return Ok(false);
        }
        fs::rename(&part, self.path(id))?;
        Ok(true)
    }

    pub fn remove_part(&self, id: &Id32) {
        let _ = fs::remove_file(self.part_path(id));
    }

    /// Borra los archivos que ningún mensaje usa ya.
    pub fn gc(&self, keep: &HashSet<Id32>) -> Result<()> {
        for entry in fs::read_dir(&self.dir)?.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let stem = name.strip_suffix(".parte").unwrap_or(&name);
            if let Some(id) = unhex::<32>(stem)
                && !keep.contains(&id)
            {
                let _ = fs::remove_file(entry.path());
            }
        }
        Ok(())
    }
}

/// Un archivo que se está cifrando para enviarlo.
pub struct Upload {
    dir: PathBuf,
    tmp: PathBuf,
    file: Option<File>,
    key: Key,
    hasher: blake3::Hasher,
    buffer: Vec<u8>,
    index: u64,
    size: u64,
}

impl Upload {
    pub fn push(&mut self, data: &[u8]) -> Result<()> {
        if self.size + data.len() as u64 > MAX_FILE_BYTES {
            return Err(Error::Invalid("el archivo supera los 2 GB"));
        }
        self.size += data.len() as u64;
        self.buffer.extend_from_slice(data);
        // El último bloque no se cifra hasta saber que lo es.
        let mut start = 0;
        while self.buffer.len() - start > BLOCK {
            let block = self.buffer[start..start + BLOCK].to_vec();
            self.write_block(&block, false)?;
            start += BLOCK;
        }
        self.buffer.drain(..start);
        Ok(())
    }

    fn write_block(&mut self, plain: &[u8], last: bool) -> Result<()> {
        let sealed = crypto::seal_block(&self.key, self.index, last, plain);
        self.index += 1;
        self.hasher.update(&sealed);
        self.file
            .as_mut()
            .expect("envío abierto")
            .write_all(&sealed)?;
        Ok(())
    }

    /// Termina el archivo y lo deja disponible. Devuelve su huella, su clave
    /// y su tamaño en claro.
    pub fn finish(mut self) -> Result<(Id32, Key, u64)> {
        if self.size == 0 {
            return Err(Error::Invalid("el archivo está vacío"));
        }
        let rest = std::mem::take(&mut self.buffer);
        self.write_block(&rest, true)?;
        if let Some(mut file) = self.file.take() {
            file.flush()?;
        }
        let id = *self.hasher.finalize().as_bytes();
        fs::rename(&self.tmp, self.dir.join(hex(&id)))?;
        Ok((id, self.key, self.size))
    }
}

impl Drop for Upload {
    fn drop(&mut self) {
        // Tras `finish` ya no existe con ese nombre.
        let _ = fs::remove_file(&self.tmp);
    }
}

/// Miniatura lista para la interfaz, si es una imagen admisible.
pub fn thumb_mime(thumb: &[u8]) -> Option<&'static str> {
    if thumb.is_empty() || thumb.len() > MAX_THUMB_BYTES.max(MAX_IMAGE_BYTES) {
        return None;
    }
    image_mime(thumb)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cifrar_leer_y_exportar() {
        let dir = tempfile::TempDir::new().unwrap();
        let store = FileStore::open(dir.path().join("files")).unwrap();
        for size in [1usize, BLOCK - 1, BLOCK, BLOCK + 1, 3 * BLOCK + 77] {
            let plain: Vec<u8> = (0..size).map(|i| (i * 31 % 251) as u8).collect();
            let mut up = store.upload().unwrap();
            for piece in plain.chunks(50_000) {
                up.push(piece).unwrap();
            }
            let (id, key, len) = up.finish().unwrap();
            assert_eq!(len as usize, size);
            let file = FileRef {
                id,
                key,
                name: "a.bin".into(),
                mime: String::new(),
                size: len,
                thumb: Vec::new(),
                width: 0,
                height: 0,
            };
            assert!(file.is_valid());
            assert_eq!(
                fs::metadata(store.path(&id)).unwrap().len(),
                file.cipher_size()
            );
            let dest = dir.path().join("salida");
            store.export(&file, &dest).unwrap();
            assert_eq!(fs::read(&dest).unwrap(), plain);

            // Copia por tramos, como entre dos nodos.
            let other = FileStore::open(dir.path().join("otro")).unwrap();
            let (mut part, mut done) = other.open_part(&id).unwrap();
            while let Some(chunk) = store.read_cipher(&id, done).unwrap() {
                part.write_all(&chunk).unwrap();
                done += chunk.len() as u64;
            }
            drop(part);
            assert!(other.finish_part(&id).unwrap());
            assert_eq!(other.read_plain(&file, 0, 1000).unwrap(), plain);

            // Con otra clave no se abre.
            let wrong = FileRef {
                key: [1; 32],
                ..file.clone()
            };
            assert!(store.read_plain(&wrong, 0, 1).is_err());
            store.gc(&HashSet::new()).unwrap();
            assert!(!store.has(&id));
        }
    }

    #[test]
    fn nombres_de_archivo() {
        assert!(valid_file_name("foto de la playa.jpg"));
        assert!(!valid_file_name("../../etc/passwd"));
        assert!(!valid_file_name(".."));
        // Con el carácter que invierte el texto, esto se leería `fotoexe.jpg`.
        assert!(!valid_file_name("foto\u{202E}gpj.exe"));
        assert_eq!(clean_file_name("foto\u{202E}gpj.exe"), "fotogpj.exe");
        assert_eq!(clean_file_name("a/b\\c.txt"), "a_b_c.txt");
        assert_eq!(clean_file_name("  "), "archivo");
    }
}
