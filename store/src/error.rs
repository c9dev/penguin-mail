use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("corrupt value in {column}: {value}")]
    Corrupt { column: &'static str, value: String },
    #[error("the database worker stopped")]
    Closed,
    /// A message tried to take the row of one the server holds, by naming
    /// the same draft. The hold has to be called back first, or the server
    /// sends the message as well.
    #[error("the server holds this message until it is called back")]
    Held,
    #[error("could not copy the mail store before updating it: {0}")]
    SafetyCopy(String),
    /// The store file is empty but a copy taken before a migration lies
    /// beside it, so the empty file is not a new store.
    #[error("the mail store is empty, but {} lies beside it and may hold the mail; move the empty store away to open that copy", .copy.display())]
    EmptyBesideCopy { copy: PathBuf },
    /// A migration failed and the copy taken before it was put back.
    #[error("could not update the mail store to version {version}; the copy at {} was put back: {reason}", .kept.display())]
    Migration {
        version: usize,
        kept: PathBuf,
        reason: String,
    },
}

pub type Result<T, E = StoreError> = std::result::Result<T, E>;

/// Whether `err` is SQLite saying the disk holding the store has no room.
pub fn is_disk_full(err: &(dyn std::error::Error + 'static)) -> bool {
    err.downcast_ref::<rusqlite::Error>()
        .or_else(|| match err.downcast_ref::<StoreError>() {
            Some(StoreError::Sqlite(sqlite)) => Some(sqlite),
            _ => None,
        })
        .is_some_and(|sqlite| sqlite.sqlite_error_code() == Some(rusqlite::ErrorCode::DiskFull))
}
