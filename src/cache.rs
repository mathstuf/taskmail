use anyhow::Result;
use rusqlite::params;
use rusqlite::{Connection, OpenFlags};
use std::path::Path;
use std::time::Duration;

/// How a message is associated with a task.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Association {
    Direct,
    Thread,
}

impl Association {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::Thread => "thread",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Annotation {
    pub message_id: String,
    pub task_uid: String,
    pub summary: String,
    pub association: Association,
}

/// Only explicitly invoked refreshes replace the annotation snapshot.
pub fn replace(path: &Path, annotations: &[Annotation]) -> Result<()> {
    let mut connection = crate::storage::writer(path)?;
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
                annotation.association == Association::Direct,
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
    connection.busy_timeout(Duration::ZERO)?;
    let mut statement = connection.prepare(
        "SELECT task_uid, summary, direct FROM annotation
         WHERE message_id=?1 ORDER BY task_uid",
    )?;
    let rows = statement.query_map([message_id.trim().trim_matches(['<', '>'])], |row| {
        Ok(Annotation {
            message_id: message_id.to_owned(),
            task_uid: row.get(0)?,
            summary: row.get(1)?,
            association: if row.get(2)? {
                Association::Direct
            } else {
                Association::Thread
            },
        })
    })?;
    Ok(rows.collect::<std::result::Result<_, _>>()?)
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "Fixture operations must succeed")]
#[expect(clippy::panic, reason = "Unexpected error variants must fail the test")]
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
            association: Association::Direct,
        };
        let mut indirect = direct.clone();
        indirect.association = Association::Thread;
        replace(&path, &[direct.clone(), indirect]).unwrap();
        assert_eq!(lookup(&path, "a@example.org").unwrap(), vec![direct]);
        assert_eq!(lookup(&path, "missing").unwrap(), Vec::<Annotation>::new());
        replace(&path, &[]).unwrap();
        assert_eq!(
            lookup(&path, "a@example.org").unwrap(),
            Vec::<Annotation>::new()
        );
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
