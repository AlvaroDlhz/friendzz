//! Archivos de los adjuntos, estén donde estén.
//!
//! En el escritorio es el disco, tal cual. En el navegador no hay sistema de
//! archivos: se guardan en una base SQLite del sitio, con las mismas operaciones, así
//! que `files` no distingue un caso del otro.

#[cfg(not(target_family = "wasm"))]
mod imp {
    use std::{
        fs::{self, File, OpenOptions},
        io,
        path::{Path, PathBuf},
    };

    pub type DiskFile = File;

    pub fn create_dir_all(dir: &Path) -> io::Result<()> {
        fs::create_dir_all(dir)
    }

    /// Nombres y rutas de lo que hay en `dir`.
    pub fn list(dir: &Path) -> io::Result<Vec<(String, PathBuf)>> {
        Ok(fs::read_dir(dir)?
            .flatten()
            .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
            .collect())
    }

    pub fn is_file(path: &Path) -> bool {
        path.is_file()
    }

    pub fn len(path: &Path) -> io::Result<u64> {
        Ok(fs::metadata(path)?.len())
    }

    pub fn file_len(file: &DiskFile) -> io::Result<u64> {
        Ok(file.metadata()?.len())
    }

    pub fn open(path: &Path) -> io::Result<DiskFile> {
        File::open(path)
    }

    pub fn create(path: &Path) -> io::Result<DiskFile> {
        File::create(path)
    }

    pub fn create_new(path: &Path) -> io::Result<DiskFile> {
        OpenOptions::new().write(true).create_new(true).open(path)
    }

    /// Para leer y escribir, creándolo si no está y sin vaciarlo.
    pub fn open_rw(path: &Path) -> io::Result<DiskFile> {
        OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
    }

    /// En el disco no hay nada que preparar.
    pub fn mount(_dir: &Path) -> io::Result<()> {
        Ok(())
    }

    pub fn rename(from: &Path, to: &Path) -> io::Result<()> {
        fs::rename(from, to)
    }

    pub fn remove(path: &Path) -> io::Result<()> {
        fs::remove_file(path)
    }
}

#[cfg(target_family = "wasm")]
mod imp {
    //! En el navegador, los archivos van por trozos a una base SQLite propia
    //! dentro del almacenamiento privado del sitio (OPFS), que sí perdura.
    //! No hace falta cifrarla: lo que se guarda ya está cifrado, igual que en
    //! el disco del escritorio.
    use std::{
        io::{self, Read, Seek, SeekFrom, Write},
        path::{Path, PathBuf},
        sync::{Mutex, MutexGuard, OnceLock},
    };

    use rusqlite::{Connection, OptionalExtension, params};

    /// Bytes de cada trozo guardado.
    const CHUNK: u64 = 256 * 1024;

    static DB: OnceLock<Mutex<Connection>> = OnceLock::new();

    fn io_err(e: rusqlite::Error) -> io::Error {
        io::Error::other(e.to_string())
    }

    fn not_found() -> io::Error {
        io::Error::new(io::ErrorKind::NotFound, "no existe")
    }

    /// Abre la base de los archivos dentro de la carpeta del perfil.
    pub fn mount(dir: &Path) -> io::Result<()> {
        if DB.get().is_some() {
            return Ok(());
        }
        let db = Connection::open(dir.join("archivos.db")).map_err(io_err)?;
        db.execute_batch(
            "PRAGMA journal_mode = TRUNCATE;
             PRAGMA synchronous = NORMAL;
             CREATE TABLE IF NOT EXISTS files (
                 id INTEGER PRIMARY KEY,
                 path TEXT NOT NULL UNIQUE,
                 len INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS chunks (
                 file INTEGER NOT NULL,
                 idx INTEGER NOT NULL,
                 data BLOB NOT NULL,
                 PRIMARY KEY (file, idx)
             );",
        )
        .map_err(io_err)?;
        let _ = DB.set(Mutex::new(db));
        Ok(())
    }

    fn db() -> io::Result<MutexGuard<'static, Connection>> {
        DB.get()
            .map(|db| db.lock().unwrap_or_else(|e| e.into_inner()))
            .ok_or_else(|| io::Error::other("almacenamiento sin abrir"))
    }

    fn key(path: &Path) -> String {
        path.to_string_lossy().into_owned()
    }

    fn find(db: &Connection, path: &Path) -> io::Result<Option<(i64, u64)>> {
        db.query_row(
            "SELECT id, len FROM files WHERE path = ?1",
            [key(path)],
            |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as u64)),
        )
        .optional()
        .map_err(io_err)
    }

    fn drop_file(db: &Connection, id: i64) -> io::Result<()> {
        db.execute("DELETE FROM chunks WHERE file = ?1", [id]).map_err(io_err)?;
        db.execute("DELETE FROM files WHERE id = ?1", [id]).map_err(io_err)?;
        Ok(())
    }

    fn make(db: &Connection, path: &Path) -> io::Result<i64> {
        db.execute("INSERT INTO files (path, len) VALUES (?1, 0)", [key(path)])
            .map_err(io_err)?;
        Ok(db.last_insert_rowid())
    }

    /// Un archivo abierto. Guarda en memoria el trozo en el que está, y lo
    /// escribe al pasar a otro, al hacer `flush` y al cerrarse.
    pub struct DiskFile {
        id: i64,
        pos: u64,
        len: u64,
        chunk: Option<Chunk>,
    }

    struct Chunk {
        idx: u64,
        data: Vec<u8>,
        dirty: bool,
    }

    impl DiskFile {
        fn new(id: i64, len: u64) -> Self {
            DiskFile {
                id,
                pos: 0,
                len,
                chunk: None,
            }
        }

        /// Pone a mano el trozo `idx`, guardando antes el que hubiera.
        fn load(&mut self, idx: u64) -> io::Result<&mut Chunk> {
            if self.chunk.as_ref().is_some_and(|c| c.idx != idx) {
                self.save()?;
                self.chunk = None;
            }
            if self.chunk.is_none() {
                let data: Option<Vec<u8>> = db()?
                    .query_row(
                        "SELECT data FROM chunks WHERE file = ?1 AND idx = ?2",
                        params![self.id, idx as i64],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(io_err)?;
                self.chunk = Some(Chunk {
                    idx,
                    data: data.unwrap_or_default(),
                    dirty: false,
                });
            }
            Ok(self.chunk.as_mut().expect("recién puesto"))
        }

        fn save(&mut self) -> io::Result<()> {
            let db = db()?;
            if let Some(c) = self.chunk.as_mut().filter(|c| c.dirty) {
                db.execute(
                    "INSERT OR REPLACE INTO chunks (file, idx, data) VALUES (?1, ?2, ?3)",
                    params![self.id, c.idx as i64, c.data],
                )
                .map_err(io_err)?;
                c.dirty = false;
            }
            db.execute(
                "UPDATE files SET len = ?2 WHERE id = ?1",
                params![self.id, self.len as i64],
            )
            .map_err(io_err)?;
            Ok(())
        }

        pub fn set_len(&mut self, len: u64) -> io::Result<()> {
            self.save()?;
            self.chunk = None;
            let db = db()?;
            let keep = len.div_ceil(CHUNK);
            db.execute(
                "DELETE FROM chunks WHERE file = ?1 AND idx >= ?2",
                params![self.id, keep as i64],
            )
            .map_err(io_err)?;
            if !len.is_multiple_of(CHUNK) && len < self.len {
                // El último trozo que queda se recorta.
                db.execute(
                    "UPDATE chunks SET data = substr(data, 1, ?3) WHERE file = ?1 AND idx = ?2",
                    params![self.id, (keep - 1) as i64, (len % CHUNK) as i64],
                )
                .map_err(io_err)?;
            }
            drop(db);
            self.len = len;
            self.save()
        }

        pub fn flush(&mut self) -> io::Result<()> {
            self.save()
        }
    }

    impl Drop for DiskFile {
        fn drop(&mut self) {
            if self.chunk.as_ref().is_some_and(|c| c.dirty) {
                let _ = self.save();
            }
        }
    }

    impl Read for DiskFile {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.pos >= self.len || buf.is_empty() {
                return Ok(0);
            }
            let (idx, off) = (self.pos / CHUNK, (self.pos % CHUNK) as usize);
            let left = (self.len - self.pos) as usize;
            let chunk = self.load(idx)?;
            // Lo que no llegó a escribirse se lee como ceros.
            let want = buf.len().min(left).min(CHUNK as usize - off);
            let have = chunk.data.len().saturating_sub(off).min(want);
            buf[..have].copy_from_slice(&chunk.data[off..off + have]);
            buf[have..want].fill(0);
            self.pos += want as u64;
            Ok(want)
        }
    }

    impl Write for DiskFile {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            if buf.is_empty() {
                return Ok(0);
            }
            let (idx, off) = (self.pos / CHUNK, (self.pos % CHUNK) as usize);
            let n = buf.len().min(CHUNK as usize - off);
            let chunk = self.load(idx)?;
            if chunk.data.len() < off + n {
                chunk.data.resize(off + n, 0);
            }
            chunk.data[off..off + n].copy_from_slice(&buf[..n]);
            chunk.dirty = true;
            self.pos += n as u64;
            self.len = self.len.max(self.pos);
            Ok(n)
        }

        fn flush(&mut self) -> io::Result<()> {
            self.save()
        }
    }

    impl Seek for DiskFile {
        fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
            let pos = match to {
                SeekFrom::Start(p) => p as i64,
                SeekFrom::End(d) => self.len as i64 + d,
                SeekFrom::Current(d) => self.pos as i64 + d,
            };
            if pos < 0 {
                return Err(io::Error::new(io::ErrorKind::InvalidInput, "antes del inicio"));
            }
            self.pos = pos as u64;
            Ok(self.pos)
        }
    }

    pub fn create_dir_all(_dir: &Path) -> io::Result<()> {
        Ok(())
    }

    pub fn list(dir: &Path) -> io::Result<Vec<(String, PathBuf)>> {
        let db = db()?;
        let mut stmt = db.prepare("SELECT path FROM files").map_err(io_err)?;
        let paths = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(io_err)?
            .flatten()
            .map(PathBuf::from)
            .filter(|p| p.parent() == Some(dir))
            .filter_map(|p| Some((p.file_name()?.to_string_lossy().into_owned(), p.clone())))
            .collect();
        Ok(paths)
    }

    pub fn is_file(path: &Path) -> bool {
        db().ok().and_then(|db| find(&db, path).ok().flatten()).is_some()
    }

    pub fn len(path: &Path) -> io::Result<u64> {
        Ok(find(&*db()?, path)?.ok_or_else(not_found)?.1)
    }

    pub fn file_len(file: &DiskFile) -> io::Result<u64> {
        Ok(file.len)
    }

    pub fn open(path: &Path) -> io::Result<DiskFile> {
        let (id, len) = find(&*db()?, path)?.ok_or_else(not_found)?;
        Ok(DiskFile::new(id, len))
    }

    pub fn create(path: &Path) -> io::Result<DiskFile> {
        let db = db()?;
        if let Some((id, _)) = find(&db, path)? {
            drop_file(&db, id)?;
        }
        Ok(DiskFile::new(make(&db, path)?, 0))
    }

    pub fn create_new(path: &Path) -> io::Result<DiskFile> {
        let db = db()?;
        if find(&db, path)?.is_some() {
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, "ya existe"));
        }
        Ok(DiskFile::new(make(&db, path)?, 0))
    }

    pub fn open_rw(path: &Path) -> io::Result<DiskFile> {
        let db = db()?;
        Ok(match find(&db, path)? {
            Some((id, len)) => DiskFile::new(id, len),
            None => DiskFile::new(make(&db, path)?, 0),
        })
    }

    pub fn rename(from: &Path, to: &Path) -> io::Result<()> {
        let db = db()?;
        let (id, _) = find(&db, from)?.ok_or_else(not_found)?;
        if let Some((old, _)) = find(&db, to)? {
            drop_file(&db, old)?;
        }
        db.execute("UPDATE files SET path = ?2 WHERE id = ?1", params![id, key(to)])
            .map_err(io_err)?;
        Ok(())
    }

    pub fn remove(path: &Path) -> io::Result<()> {
        let db = db()?;
        let (id, _) = find(&db, path)?.ok_or_else(not_found)?;
        drop_file(&db, id)
    }
}

pub use imp::*;
