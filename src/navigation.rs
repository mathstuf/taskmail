use anyhow::{Context as _, Result, ensure};
use std::collections::BTreeSet;
use std::io::Write as _;
use std::process::{Command, Stdio};

use crate::{config::Config, vtodo::Task};

pub fn resolve(config: &Config, reference: &str) -> Result<(Task, Option<String>)> {
    if reference.starts_with("n-") {
        let (uid, id) = crate::state::resolve(&config.state, reference)?;
        return Ok((
            crate::todoman::resolve(config, &format!("uid:{uid}"))?,
            Some(id),
        ));
    }
    Ok((crate::todoman::resolve(config, reference)?, None))
}

#[must_use]
pub fn todo(config: &Config) -> Command {
    crate::todoman::command(config)
}

/// Frontend action for a resolved task.
#[derive(Clone, Copy)]
pub enum TaskAction {
    Show,
    Edit,
}

impl TaskAction {
    #[must_use]
    pub const fn subcommand(self) -> &'static str {
        match self {
            Self::Show => "show",
            Self::Edit => "edit",
        }
    }
}

pub fn task(config: &Config, reference: &str, action: TaskAction) -> Result<()> {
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
        let Some(id) = item.get("id").and_then(serde_json::Value::as_u64) else {
            continue;
        };
        let id = id.to_string();
        if crate::todoman::resolve(config, &id)?.uid == task.uid {
            let _edit_lock = if matches!(action, TaskAction::Edit) {
                Some(crate::state::edit_lock(&config.state)?)
            } else {
                None
            };
            let _sync_lock = if matches!(action, TaskAction::Edit) {
                Some(crate::vdirsyncer::Locks::for_task(config, &task.path)?)
            } else {
                None
            };
            let status = todo(config)
                .args([action.subcommand(), &id])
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
    let parent = config
        .cache
        .parent()
        .context("cache has no parent")?
        .join("views");
    std::fs::create_dir_all(&parent)?;
    let view = tempfile::tempdir_in(parent)?;
    let maildir = view.path().join("results");
    // notmuch-mutt owns Maildir layout, duplicate removal, and query quoting.
    let mut prepare = Command::new(&config.notmuch_mutt);
    prepare
        .arg("--output-dir")
        .arg(&maildir)
        .arg("--remove-dups");
    if let Some(path) = &config.notmuch_config {
        prepare.env("NOTMUCH_CONFIG", path);
    }
    if let Some(id) = focus.as_ref() {
        let mut child = prepare.arg("thread").stdin(Stdio::piped()).spawn()?;
        child
            .stdin
            .take()
            .context("notmuch-mutt stdin is unavailable")?
            .write_all(format!("Message-ID: <{id}>\n\n").as_bytes())?;
        ensure!(child.wait()?.success(), "notmuch-mutt thread failed");
    } else {
        ensure!(
            prepare.arg("search").arg(query).status()?.success(),
            "notmuch-mutt search failed"
        );
    }
    ensure!(
        std::fs::read_dir(maildir.join("cur"))?.next().is_some(),
        "linked messages are not indexed by notmuch"
    );
    let mut mutt = Command::new(&config.mutt);
    // notmuch-mutt's view contains symlinks to source messages, not copies.
    mutt.arg("-R")
        .arg("-f")
        .arg(&maildir)
        .args(["-e", "set sort=threads"]);
    if let Some(id) = focus {
        // Two Mutt parsers consume this: the push command, then the search pattern.
        let pattern = format!("=i {}", mutt_quote(&format!("<{id}>")));
        let keys = format!("<search>{pattern}<enter>");
        mutt.arg("-e").arg(format!("push {}", mutt_quote(&keys)));
    }
    let status = mutt.stdin(Stdio::inherit()).status()?;
    ensure!(status.success(), "mutt exited with {status}");
    Ok(())
}

/// Quote for Mutt's configuration lexer, which expands `$` and backticks inside double quotes.
fn mutt_quote(value: &str) -> String {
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
    fn frontend_actions_name_their_subcommands() {
        assert_eq!(TaskAction::Show.subcommand(), "show");
        assert_eq!(TaskAction::Edit.subcommand(), "edit");
    }

    #[test]
    fn quotes_mutt_commands_without_allowing_command_delimiters_to_escape() {
        assert_eq!(mutt_quote("a\";b\\c`$"), "\"a\\\";b\\\\c\\`\\$\"");
    }
}
