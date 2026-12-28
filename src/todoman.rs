//! Adapter for Todoman's task identifiers and stable command output.
use crate::{config::Config, vtodo::Task};
use anyhow::{Context as _, Result, ensure};
use std::path::PathBuf;
use std::process::Command;

/// Construct a frontend invocation without passing arguments through a shell.
#[must_use]
pub fn command(config: &Config) -> Command {
    let mut command = Command::new(&config.todo);
    if let Some(path) = &config.todo_config {
        command.arg("--config").arg(path);
    }
    command
}

/// Resolve a generic UID selector or a frontend-specific numeric task identifier.
pub fn resolve(config: &Config, reference: &str) -> Result<Task> {
    if let Some(uid) = reference.strip_prefix("uid:") {
        return crate::vtodo::discover(&config.task_dirs)?
            .into_iter()
            .find(|task| task.uid == uid)
            .with_context(|| format!("unknown task UID: {uid}"));
    }
    ensure!(
        !reference.is_empty() && reference.bytes().all(|byte| byte.is_ascii_digit()),
        "expected a Todoman numeric task ID or uid:UID"
    );
    let output = command(config).args(["path", "--", reference]).output()?;
    ensure!(
        output.status.success(),
        "todo path failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let path = PathBuf::from(String::from_utf8(output.stdout)?.trim());
    Task::read(&path)?.context("Todoman path does not contain a VTODO")
}

/// Parse the ID Todoman prints at the start of its newly-created task details.
pub fn created_id(output: &str) -> Result<String> {
    let line = output
        .lines()
        .find(|line| !line.trim().is_empty())
        .context("todo new printed no task")?;
    let body = line.trim_start();
    let body = if body.starts_with('[') {
        body.split_once(']')
            .context("todo new printed an incomplete task status")?
            .1
            .trim_start()
    } else {
        body
    };
    let token = body
        .split(|character: char| !character.is_ascii_digit())
        .next()
        .unwrap_or_default();
    ensure!(
        !token.is_empty(),
        "cannot read task ID from todo new output: {line:?}"
    );
    Ok(token.to_owned())
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "Fixture operations must succeed")]
mod tests {
    #[test]
    fn reads_frontend_task_details_without_scanning_calendars() {
        assert_eq!(
            super::created_id("42. [ ] New task\nMore details").unwrap(),
            "42"
        );
        assert_eq!(
            super::created_id("[ ] 42  (no due date) New task\n").unwrap(),
            "42"
        );
        assert_eq!(
            super::created_id("Task created\n").unwrap_err().to_string(),
            "cannot read task ID from todo new output: \"Task created\""
        );
    }
}
