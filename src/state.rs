use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OptionalExtension, params};
use std::path::Path;

pub fn edit_lock(path: &Path) -> Result<std::fs::File> {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    if let Some(parent) = path.parent() {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)?;
    }
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(path.with_extension("edit.lock"))?;
    file.lock()?;
    Ok(file)
}

pub fn open(path: &Path) -> Result<Connection> {
    let connection = crate::cache::writer(path)?;
    connection.execute_batch(
        "CREATE TABLE IF NOT EXISTS reference (
            slug TEXT PRIMARY KEY,
            task_uid TEXT NOT NULL,
            message_id TEXT NOT NULL,
            UNIQUE(task_uid, message_id)
        );",
    )?;
    Ok(connection)
}

pub fn reference(connection: &Connection, uid: &str, message_id: &str) -> Result<String> {
    for _ in 0..10 {
        connection.execute(
            "INSERT OR IGNORE INTO reference VALUES
             ('n-' || lower(hex(randomblob(4))), ?1, ?2)",
            params![uid, message_id],
        )?;
        if let Some(slug) = connection
            .query_row(
                "SELECT slug FROM reference WHERE task_uid=?1 AND message_id=?2",
                params![uid, message_id],
                |row| row.get(0),
            )
            .optional()?
        {
            return Ok(slug);
        }
    }
    bail!("could not allocate an unused notification reference")
}

pub fn resolve(path: &Path, slug: &str) -> Result<(String, String)> {
    // A typo must not create empty persistent state.
    let connection = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .context("opening notification state")?;
    connection
        .query_row(
            "SELECT task_uid, message_id FROM reference WHERE slug=?1",
            [slug],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?
        .with_context(|| format!("unknown notification reference: {slug}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn references_survive_reopening_and_are_never_reassigned() {
        let dir = crate::test_dir();
        let path = dir.path().join("state.sqlite3");
        let connection = open(&path).unwrap();
        let slug = reference(&connection, "uid-1", "mid-1").unwrap();
        assert_eq!(slug.len(), 10);
        assert_eq!(reference(&connection, "uid-1", "mid-1").unwrap(), slug);
        let second = reference(&connection, "uid-2", "mid-1").unwrap();
        assert_ne!(slug, second);
        drop(connection);
        assert_eq!(
            resolve(&path, &slug).unwrap(),
            ("uid-1".into(), "mid-1".into())
        );
        assert_eq!(
            resolve(&path, "n-typo").unwrap_err().to_string(),
            "unknown notification reference: n-typo"
        );
    }

    #[test]
    fn task_edits_use_a_stable_lock_across_atomic_file_replacements() {
        let dir = crate::test_dir();
        let path = dir.path().join("state.sqlite3");
        let lock = edit_lock(&path).unwrap();
        let second = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(path.with_extension("edit.lock"))
            .unwrap();
        let error = second.try_lock().unwrap_err();
        let std::fs::TryLockError::WouldBlock = error else {
            panic!("unexpected error: {error:?}");
        };
        drop(lock);
        second.try_lock().unwrap();
    }
}
