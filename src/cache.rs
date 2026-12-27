use anyhow::Result;
use rusqlite::params;
use rusqlite::{Connection, OpenFlags};
use std::path::Path;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Annotation {
    pub message_id: String,
    pub task_uid: String,
    pub summary: String,
    pub direct: bool,
}

/// Only the explicitly invoked refresh path may create or write this database.
pub fn writer(path: &Path) -> Result<Connection> {
    if let Some(parent) = path.parent() {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)?;
    }
    use std::os::unix::fs::OpenOptionsExt;
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
    {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error.into()),
    }
    let connection = Connection::open(path)?;
    connection.busy_timeout(Duration::from_secs(5))?;
    connection.pragma_update(None, "journal_mode", "WAL")?;
    Ok(connection)
}

pub fn replace(path: &Path, annotations: &[Annotation]) -> Result<()> {
    let mut connection = writer(path)?;
    connection.execute_batch(
        "CREATE TABLE IF NOT EXISTS annotation (
            message_id TEXT NOT NULL,
            task_uid TEXT NOT NULL,
            summary TEXT NOT NULL,
            direct INTEGER NOT NULL,
            PRIMARY KEY (message_id, task_uid)
        ) WITHOUT ROWID;",
    )?;
    let transaction = connection.transaction()?;
    transaction.execute("DELETE FROM annotation", [])?;
    {
        let mut insert = transaction.prepare(
            "INSERT INTO annotation VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(message_id, task_uid) DO UPDATE SET
               summary=excluded.summary, direct=MAX(direct, excluded.direct)",
        )?;
        for annotation in annotations {
            insert.execute(params![
                annotation.message_id,
                annotation.task_uid,
                annotation.summary,
                annotation.direct,
            ])?;
        }
    }
    transaction.commit()?;
    Ok(())
}

pub fn lookup(path: &Path, message_id: &str) -> Result<Vec<Annotation>> {
    let connection = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    // UI helpers must not wait behind a refresh or another process holding a lock.
    connection.busy_timeout(Duration::from_millis(5))?;
    let mut statement = connection.prepare(
        "SELECT task_uid, summary, direct FROM annotation
         WHERE message_id=?1 ORDER BY task_uid",
    )?;
    let rows = statement.query_map([message_id.trim().trim_matches(['<', '>'])], |row| {
        Ok(Annotation {
            message_id: message_id.to_string(),
            task_uid: row.get(0)?,
            summary: row.get(1)?,
            direct: row.get(2)?,
        })
    })?;
    Ok(rows.collect::<std::result::Result<_, _>>()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indexes_messages_and_preserves_direct_associations() {
        let dir = crate::test_dir();
        let path = dir.path().join("cache.sqlite3");
        let direct = Annotation {
            message_id: "a@example.org".into(),
            task_uid: "task-1".into(),
            summary: "An update".into(),
            direct: true,
        };
        let mut indirect = direct.clone();
        indirect.direct = false;
        replace(&path, &[direct.clone(), indirect]).unwrap();
        assert_eq!(lookup(&path, "a@example.org").unwrap(), vec![direct]);
        assert!(lookup(&path, "missing").unwrap().is_empty());
        replace(&path, &[]).unwrap();
        assert!(lookup(&path, "a@example.org").unwrap().is_empty());
    }

    #[test]
    fn missing_lookup_never_creates_a_database() {
        let dir = crate::test_dir();
        let path = dir.path().join("missing");
        let error = lookup(&path, "a").unwrap_err();
        let Some(rusqlite::Error::SqliteFailure(code, message)) =
            error.downcast_ref::<rusqlite::Error>()
        else {
            panic!("unexpected error: {error:?}");
        };
        assert_eq!(code.code, rusqlite::ErrorCode::CannotOpen);
        assert!(
            message
                .as_ref()
                .unwrap()
                .contains("unable to open database")
        );
        assert!(!path.exists());
    }
}
