use anyhow::{Context, Result, ensure};
use std::collections::BTreeSet;
use std::os::unix::fs::symlink;
use std::process::{Command, Stdio};

use crate::{config::Config, vtodo::Task};

pub fn resolve(config: &Config, reference: &str) -> Result<(Task, Option<String>)> {
    if reference.starts_with("n-") {
        let (uid, id) = crate::state::resolve(&config.state, reference)?;
        return Ok((
            crate::vtodo::resolve(config, &format!("uid:{uid}"))?,
            Some(id),
        ));
    }
    Ok((crate::vtodo::resolve(config, reference)?, None))
}

pub fn todo(config: &Config) -> Command {
    let mut command = Command::new(&config.todo);
    if let Some(path) = &config.todo_config {
        command.arg("--config").arg(path);
    }
    command
}

pub fn task(config: &Config, reference: &str, edit: bool) -> Result<()> {
    let (task, _) = resolve(config, reference)?;
    let result = todo(config)
        .args(["--porcelain", "list", "--status", "ANY"])
        .output()?;
    ensure!(
        result.status.success(),
        "todo list failed: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    let tasks: Vec<serde_json::Value> = serde_json::from_slice(&result.stdout)?;
    for item in tasks {
        let Some(id) = item["id"].as_u64() else {
            continue;
        };
        let id = id.to_string();
        if crate::vtodo::resolve(config, &id)?.uid == task.uid {
            let status = todo(config)
                .args([if edit { "edit" } else { "show" }, &id])
                .stdin(Stdio::inherit())
                .status()?;
            ensure!(status.success(), "todo exited with {status}");
            return Ok(());
        }
    }
    anyhow::bail!("task {} is not visible to Todoman", task.uid)
}

pub fn open(config: &Config, reference: &str) -> Result<()> {
    let (task, focus) = resolve(config, reference)?;
    let ids = focus
        .as_ref()
        .map(|id| BTreeSet::from([id.clone()]))
        .unwrap_or(task.message_ids);
    let query = crate::notmuch::thread_query(&ids)?;
    let files = crate::notmuch::files(config, &query)?;
    ensure!(
        !files.is_empty(),
        "linked messages are not indexed by notmuch"
    );
    let parent = config
        .cache
        .parent()
        .context("cache has no parent")?
        .join("views");
    std::fs::create_dir_all(&parent)?;
    let view = tempfile::tempdir_in(parent)?;
    for directory in ["cur", "new", "tmp"] {
        std::fs::create_dir(view.path().join(directory))?;
    }
    let mut seen = BTreeSet::new();
    for (index, path) in files.iter().enumerate() {
        let message = crate::email::read_message(path)?;
        if seen.insert(message.id) {
            symlink(
                std::fs::canonicalize(path)?,
                view.path().join(format!("cur/{index}:2,S")),
            )?;
        }
    }
    let mut mutt = Command::new(&config.mutt);
    mutt.arg("-f")
        .arg(view.path())
        .args(["-e", "set sort=threads"]);
    if let Some(id) = focus {
        let mut literal = String::new();
        for character in id.chars() {
            if r"\.^$|?*+(){}[]".contains(character) {
                literal.push('\\');
            }
            literal.push(character);
        }
        // Two Mutt parsers consume this: the push command, then the search pattern.
        let pattern = format!("~i {}", quote(&format!("^<?{literal}>?$")));
        let keys = format!("<search>{pattern}<enter>");
        mutt.arg("-e").arg(format!("push {}", quote(&keys)));
    }
    let status = mutt.stdin(Stdio::inherit()).status()?;
    ensure!(status.success(), "mutt exited with {status}");
    Ok(())
}

fn quote(value: &str) -> String {
    format!(
        "\"{}\"",
        value
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('`', "\\`")
            .replace('$', "\\$")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_mutt_commands_without_allowing_command_delimiters_to_escape() {
        assert_eq!(quote("a\";b\\c`$"), "\"a\\\";b\\\\c\\`\\$\"");
    }
}
