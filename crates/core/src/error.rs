use thiserror::Error;

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, Error)]
pub enum Error {
    #[error("base de datos: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("red: {0}")]
    Net(String),
    #[error("código no válido")]
    BadCode,
    #[error("{0}")]
    Invalid(&'static str),
    #[error("no encontrado")]
    NotFound,
    #[error("sin permiso")]
    Forbidden,
    #[error("no se pudo contactar con quien te invitó; se completará cuando esté en línea")]
    JoinPending,
    #[error("la invitación ya no es válida")]
    JoinDenied,
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
}
