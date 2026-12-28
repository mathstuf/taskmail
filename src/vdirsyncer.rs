//! Optional coordination with vdirsyncer 0.20's collection item transactions.
//!
//! `sync/status.py::_exclusive_transaction` uses BEGIN EXCLUSIVE, and
//! `sync/__init__.py::sync` holds it across item reads and writes. Acquiring a
//! competing SQLite write transaction therefore excludes ordinary item sync.
use anyhow::{Context as _, Result, ensure};
use rusqlite::{Connection, OpenFlags};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::config::Config;

/// Held SQLite transactions. Dropping them rolls back without changing records.
#[derive(Default)]
pub struct Locks {
    connections: Vec<Connection>,
}

impl Locks {
    /// Lock the configured collections containing a task, after the standalone lock.
    pub fn for_task(config: &Config, path: &Path) -> Result<Self> {
        if config.vdirsyncer_locks.is_empty() {
            return Ok(Self::default());
        }
        let task = path
            .canonicalize()
            .with_context(|| format!("locating {}", path.display()))?;
        let mut databases = BTreeSet::new();
        for binding in &config.vdirsyncer_locks {
            let directory = binding
                .task_dir
                .canonicalize()
                .with_context(|| format!("locating collection {}", binding.task_dir.display()))?;
            if task.starts_with(directory) {
                databases.insert(binding.status_database.canonicalize().with_context(|| {
                    format!(
                        "opening existing vdirsyncer status {}; run its initial sync first",
                        binding.status_database.display()
                    )
                })?);
            }
        }
        Self::acquire(databases)
    }

    /// Lock all configured collections around frontend creation whose path is not yet known.
    pub fn all(config: &Config) -> Result<Self> {
        let databases = config
            .vdirsyncer_locks
            .iter()
            .map(|binding| {
                binding.status_database.canonicalize().with_context(|| {
                    format!(
                        "opening existing vdirsyncer status {}; run its initial sync first",
                        binding.status_database.display()
                    )
                })
            })
            .collect::<Result<BTreeSet<_>>>()?;
        Self::acquire(databases)
    }

    fn acquire(databases: BTreeSet<PathBuf>) -> Result<Self> {
        // Validate read-only first: SQLite may initialize an empty file when a
        // write transaction starts. Use SQLite handles, not raw file descriptors;
        // arbitrary descriptor closure can release another SQLite POSIX lock.
        for path in &databases {
            let probe = Connection::open_with_flags(
                path,
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )
            .with_context(|| format!("opening vdirsyncer status {}", path.display()))?;
            probe.busy_timeout(Duration::ZERO)?;
            Self::check_schema(&probe, path).map_err(|error| busy_context(error, path))?;
        }
        let mut locks = Self::default();
        for path in databases {
            let connection = Connection::open_with_flags(
                &path,
                OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )
            .with_context(|| format!("opening vdirsyncer status {}", path.display()))?;
            connection.busy_timeout(Duration::ZERO)?;
            // IMMEDIATE conflicts with EXCLUSIVE in rollback mode and with
            // other writers in WAL mode. Nonblocking acquisition avoids holding
            // one collection while waiting for another held by a sync job.
            connection
                .execute_batch("BEGIN IMMEDIATE")
                .with_context(|| {
                    format!("acquiring vdirsyncer status transaction {}", path.display())
                })
                .map_err(|error| busy_context(error, &path))?;
            Self::check_schema(&connection, &path)?;
            locks.connections.push(connection);
        }
        Ok(locks)
    }

    fn check_schema(connection: &Connection, path: &Path) -> Result<()> {
        let version = connection
            .query_row("SELECT version FROM meta", [], |row| row.get::<_, i64>(0))
            .with_context(|| {
                format!(
                    "{} is not a supported vdirsyncer item-status database",
                    path.display()
                )
            })?;
        ensure!(
            version == 1,
            "unsupported vdirsyncer status schema {version}: {}",
            path.display()
        );
        let tables: i64 = connection.query_row(
            "SELECT count(*) FROM sqlite_master WHERE type='table' AND name IN ('status','new_status')",
            [], |row| row.get(0))?;
        ensure!(
            tables == 2,
            "vdirsyncer item-status tables missing in {}",
            path.display()
        );
        Ok(())
    }
}

fn busy_context(error: anyhow::Error, path: &Path) -> anyhow::Error {
    if error
        .downcast_ref::<rusqlite::Error>()
        .and_then(rusqlite::Error::sqlite_error_code)
        .is_some_and(|code| {
            matches!(
                code,
                rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked
            )
        })
    {
        error.context(format!(
            "vdirsyncer status {} is busy; no task edit was made; retry after synchronization",
            path.display()
        ))
    } else {
        error
    }
}

impl Drop for Locks {
    fn drop(&mut self) {
        for connection in &self.connections {
            if let Err(error) = connection.execute_batch("ROLLBACK") {
                eprintln!("taskmailctl: releasing vdirsyncer status lock: {error}");
            }
        }
    }
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "Fixture operations must succeed")]
#[expect(clippy::panic, reason = "Unexpected error variants must fail the test")]
mod tests {
    use super::*;

    fn status(path: &Path, journal: &str) -> Connection {
        let connection = Connection::open(path).unwrap();
        connection
            .pragma_update(None, "journal_mode", journal)
            .unwrap();
        connection
            .execute_batch(
                "CREATE TABLE meta(version INTEGER PRIMARY KEY);
             INSERT INTO meta VALUES(1);
             CREATE TABLE status(ident TEXT PRIMARY KEY);
             CREATE TABLE new_status(ident TEXT PRIMARY KEY);",
            )
            .unwrap();
        connection
    }

    #[test]
    fn excludes_sync_in_rollback_and_wal_modes_without_changing_records() {
        for journal in ["DELETE", "WAL"] {
            let dir = crate::test_dir();
            let path = dir.path().join("tasks.items");
            let competitor = status(&path, journal);
            competitor.busy_timeout(Duration::ZERO).unwrap();
            let locks = Locks::acquire(BTreeSet::from([path])).unwrap();
            let error = competitor.execute_batch("BEGIN EXCLUSIVE").unwrap_err();
            let rusqlite::Error::SqliteFailure(code, message) = error else {
                panic!("unexpected error: {error:?}");
            };
            assert_eq!(code.code, rusqlite::ErrorCode::DatabaseBusy);
            assert_eq!(message.as_deref(), Some("database is locked"));
            drop(locks);
            competitor
                .execute_batch("BEGIN EXCLUSIVE; ROLLBACK")
                .unwrap();
            let count: i64 = competitor
                .query_row("SELECT count(*) FROM status", [], |row| row.get(0))
                .unwrap();
            assert_eq!(count, 0);
        }
    }

    #[test]
    fn busy_collection_leaves_other_collections_unlocked() {
        let dir = crate::test_dir();
        let first = dir.path().join("a.items");
        let second = dir.path().join("b.items");
        // WAL permits schema probes during sync, exercising release of the
        // first write transaction when acquisition of the second fails.
        let first_connection = status(&first, "WAL");
        let second_connection = status(&second, "WAL");
        second_connection.execute_batch("BEGIN EXCLUSIVE").unwrap();
        let error = Locks::acquire(BTreeSet::from([first, second.clone()]))
            .err()
            .unwrap();
        assert_eq!(
            error.to_string(),
            format!(
                "vdirsyncer status {} is busy; no task edit was made; retry after synchronization",
                second.display()
            )
        );
        first_connection.busy_timeout(Duration::ZERO).unwrap();
        first_connection
            .execute_batch("BEGIN EXCLUSIVE; ROLLBACK")
            .unwrap();
        second_connection.execute_batch("ROLLBACK").unwrap();
    }

    #[test]
    fn refuses_missing_or_wrong_status_files() {
        let dir = crate::test_dir();
        let missing = dir.path().join("missing.items");
        let error = Locks::acquire(BTreeSet::from([missing.clone()]))
            .err()
            .unwrap();
        assert_eq!(
            error.to_string(),
            format!("opening vdirsyncer status {}", missing.display())
        );
        assert!(!missing.exists());
        let path = dir.path().join("wrong.items");
        Connection::open(&path).unwrap();
        let before = std::fs::read(&path).unwrap();
        let error = Locks::acquire(BTreeSet::from([path.clone()]))
            .err()
            .unwrap();
        assert_eq!(
            error.to_string(),
            format!(
                "{} is not a supported vdirsyncer item-status database",
                path.display()
            )
        );
        assert_eq!(std::fs::read(path).unwrap(), before);
    }

    #[test]
    fn maps_nested_tasks_and_deduplicates_collection_bindings() {
        let dir = crate::test_dir();
        let collection = dir.path().join("tasks");
        let nested = collection.join("nested");
        std::fs::create_dir_all(&nested).unwrap();
        let task = nested.join("task.ics");
        std::fs::write(&task, "").unwrap();
        let database = dir.path().join("tasks.items");
        let competitor = status(&database, "DELETE");
        competitor.busy_timeout(Duration::ZERO).unwrap();
        let binding = crate::config::VdirsyncerLock {
            task_dir: collection,
            status_database: database,
        };
        let config = Config {
            vdirsyncer_locks: vec![binding.clone(), binding],
            ..Config::default()
        };
        let locks = Locks::for_task(&config, &task).unwrap();
        assert_eq!(locks.connections.len(), 1);
        drop(locks);

        // A sibling sharing the directory-name prefix is not a descendant.
        let sibling = dir.path().join("tasks-other");
        std::fs::create_dir_all(&sibling).unwrap();
        let outside = sibling.join("task.ics");
        std::fs::write(&outside, "").unwrap();
        let locks = Locks::for_task(&config, &outside).unwrap();
        assert!(locks.connections.is_empty());
        competitor
            .execute_batch("BEGIN EXCLUSIVE; ROLLBACK")
            .unwrap();
    }

    #[test]
    fn refuses_newer_status_schemas_without_modification() {
        let dir = crate::test_dir();
        let path = dir.path().join("tasks.items");
        let connection = status(&path, "DELETE");
        connection.execute("UPDATE meta SET version=2", []).unwrap();
        let before = std::fs::read(&path).unwrap();
        let error = Locks::acquire(BTreeSet::from([path.clone()]))
            .err()
            .unwrap();
        assert_eq!(
            error.to_string(),
            format!("unsupported vdirsyncer status schema 2: {}", path.display())
        );
        assert_eq!(std::fs::read(path).unwrap(), before);
    }
}
