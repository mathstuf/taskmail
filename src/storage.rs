//! Shared private storage for annotation and durable-state databases.
use anyhow::Result;
use rusqlite::Connection;
use std::path::Path;
use std::time::Duration;

/// Create missing parent directories with private permissions on Unix.
pub fn create_parent(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt as _;
            builder.mode(0o700)
        };
        #[cfg(not(unix))]
        unimplemented!("Who uses mutt, notmuch, and todoman on Windows?");
        builder.create(parent)?;
    }
    Ok(())
}

/// Create/open a file with private Unix permissions.
pub fn open_file(path: &Path, create_new: bool) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true).write(true).truncate(false);
    if create_new {
        options.create_new(true);
    } else {
        options.create(true);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600)
    };
    #[cfg(not(unix))]
    unimplemented!("Who uses mutt, notmuch, and todoman on Windows?");
    options.open(path)
}

/// Open a writable SQLite database; never used by repeated Mutt lookups.
pub fn writer(path: &Path) -> Result<Connection> {
    create_parent(path)?;
    match open_file(path, true) {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error.into()),
    }
    let connection = Connection::open(path)?;
    connection.busy_timeout(Duration::from_secs(5))?;
    connection.pragma_update(None, "journal_mode", "WAL")?;
    Ok(connection)
}
