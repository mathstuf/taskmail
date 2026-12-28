use anyhow::{Context as _, Result, ensure};
use serde::Serialize;
use std::collections::{BTreeMap, btree_map::Entry};
use std::path::PathBuf;
use std::process::Command;

use crate::cache::{Annotation, Association};
use crate::config::Config;
use crate::email::Message;
use crate::vtodo::Task;

#[derive(Debug, Serialize)]
pub struct Watched {
    pub task: Task,
    pub messages: Vec<Message>,
}

#[must_use]
pub fn command(config: &Config) -> Command {
    let mut command = Command::new(&config.notmuch);
    if let Some(path) = &config.notmuch_config {
        command.arg("--config").arg(path);
    }
    command
}

/// Xapian boolean terms escape embedded quotes by doubling them, not with backslashes.
#[must_use]
pub fn term(prefix: &str, value: &str) -> String {
    format!("{prefix}:\"{}\"", value.replace('"', "\"\""))
}

pub fn thread_query<'a>(ids: impl IntoIterator<Item = &'a String>) -> Result<String> {
    let terms: Vec<_> = ids.into_iter().map(|id| term("id", id)).collect();
    ensure!(!terms.is_empty(), "no linked messages");
    Ok(term("thread", &format!("{{{}}}", terms.join(" or "))))
}

pub fn search(config: &Config, output: &str, query: &str) -> Result<Vec<String>> {
    let result = command(config)
        .args(["search", "--format=json", "--exclude=false"])
        .arg(format!("--output={output}"))
        .arg(query)
        .output()
        .with_context(|| format!("running {}", config.notmuch.display()))?;
    ensure!(
        result.status.success(),
        "notmuch search failed: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    serde_json::from_slice(&result.stdout).context("reading notmuch JSON search results")
}

pub fn files(config: &Config, query: &str) -> Result<Vec<PathBuf>> {
    Ok(search(config, "files", query)?
        .into_iter()
        .map(PathBuf::from)
        .collect())
}

pub fn messages(config: &Config, query: &str) -> Result<Vec<Message>> {
    let mut messages = BTreeMap::new();
    for path in files(config, query)? {
        match crate::email::read_message(&path) {
            Ok(message) => {
                // A sent copy may keep the postponed draft's Message-ID.
                // Prefer it regardless of notmuch's file ordering.
                match messages.entry(message.id.clone()) {
                    Entry::Vacant(entry) => {
                        entry.insert(message);
                    }
                    Entry::Occupied(mut entry) => {
                        if entry.get().draft && !message.draft {
                            entry.insert(message);
                        }
                    }
                }
            }
            Err(error) => eprintln!("taskmailctl: skipping {}: {error:#}", path.display()),
        }
    }
    Ok(messages.into_values().collect())
}

pub fn snapshot(config: &Config) -> Result<Vec<Watched>> {
    let mut watched = Vec::new();
    for task in crate::vtodo::discover(&config.task_dirs)? {
        if task.active && !task.message_ids.is_empty() {
            let query = thread_query(&task.message_ids)?;
            watched.push(Watched {
                messages: messages(config, &query)?,
                task,
            });
        }
    }
    Ok(watched)
}

pub fn refresh(config: &Config) -> Result<Vec<Watched>> {
    let watched = snapshot(config)?;
    let annotations: Vec<_> = watched
        .iter()
        .flat_map(|watch| {
            watch.messages.iter().map(|message| Annotation {
                message_id: message.id.clone(),
                task_uid: watch.task.uid.clone(),
                summary: watch.task.summary.clone(),
                association: if watch.task.message_ids.contains(&message.id) {
                    Association::Direct
                } else {
                    Association::Thread
                },
            })
        })
        .collect();
    crate::cache::replace(&config.cache, &annotations)?;
    Ok(watched)
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "Fixture operations must succeed")]
mod tests {
    use super::*;

    #[test]
    fn quotes_boolean_terms_and_expands_threads_dynamically() {
        let ids = vec!["a\"b@example.org".to_owned(), "other@example.org".into()];
        assert_eq!(
            thread_query(&ids).unwrap(),
            "thread:\"{id:\"\"a\"\"\"\"b@example.org\"\" or id:\"\"other@example.org\"\"}\""
        );
        assert_eq!(
            thread_query(std::iter::empty()).unwrap_err().to_string(),
            "no linked messages"
        );
    }
}
