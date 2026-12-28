use anyhow::{Context, Result, bail, ensure};
use std::collections::BTreeSet;
use std::io::{BufRead, Write};
use std::process::Stdio;

use crate::{config::Config, email::Message, vtodo::Task};

fn prompt(question: &str) -> Result<String> {
    let mut terminal = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/tty")
        .context("interactive selection needs a terminal; specify a task ID")?;
    terminal.write_all(question.as_bytes())?;
    terminal.flush()?;
    let mut answer = String::new();
    ensure!(
        std::io::BufReader::new(terminal).read_line(&mut answer)? != 0,
        "selection cancelled"
    );
    Ok(answer.trim().into())
}

pub fn link_target(
    config: &Config,
    task: Option<&str>,
    new: bool,
    list: Option<&str>,
    summary: Option<&str>,
    message: &Message,
) -> Result<Task> {
    if let Some(task) = task {
        return crate::navigation::resolve(config, task).map(|(task, _)| task);
    }
    if !new {
        let terminal = std::fs::OpenOptions::new()
            .write(true)
            .open("/dev/tty")
            .context("interactive selection needs a terminal; specify a task ID or --new")?;
        let status = crate::navigation::todo(config)
            .arg("list")
            .stdin(Stdio::null())
            .stdout(terminal.try_clone()?)
            .stderr(terminal)
            .status()?;
        ensure!(status.success(), "todo list failed");
        let choice = prompt("Task ID, uid:UID, or n for new (empty cancels): ")?;
        ensure!(!choice.is_empty(), "selection cancelled");
        if choice != "n" {
            return crate::navigation::resolve(config, &choice).map(|(task, _)| task);
        }
    }
    let default = crate::text::single_line(summary.or(message.subject.as_deref()).unwrap_or("(no subject)"));
    let summary = if new {
        default
    } else {
        let entered = prompt(&format!("Task summary [{default}]: "))?;
        if entered.is_empty() { default } else { entered }
    };
    ensure!(!summary.is_empty(), "task summary is empty");
    ensure!(
        !config.task_dirs.is_empty(),
        "task_dirs must be configured before creating tasks"
    );
    let previous: BTreeSet<_> = crate::vtodo::discover(&config.task_dirs)?
        .into_iter()
        .map(|task| task.uid)
        .collect();
    let mut command = crate::navigation::todo(config);
    // Todoman 4.7's porcelain input parser rejects an omitted priority. Normal
    // creation preserves configured defaults; identify the new UID from disk.
    command.arg("new");
    if let Some(list) = list {
        command.args(["--list", list]);
    }
    let result = command
        .arg("--")
        .arg(&summary)
        .stdin(Stdio::null())
        .output()?;
    ensure!(
        result.status.success(),
        "todo new failed: {}\n{}",
        String::from_utf8_lossy(&result.stderr),
        String::from_utf8_lossy(&result.stdout)
    );
    let mut created: Vec<_> = crate::vtodo::discover(&config.task_dirs)?
        .into_iter()
        .filter(|task| !previous.contains(&task.uid))
        .collect();
    ensure!(
        created.len() == 1,
        "created a task but could not identify one new UID in task_dirs; select its Todoman ID manually"
    );
    Ok(created.remove(0))
}

pub fn unlink_target(
    config: &Config,
    reference: Option<&str>,
    id: &str,
    thread: bool,
) -> Result<Task> {
    if let Some(reference) = reference {
        return crate::navigation::resolve(config, reference).map(|(task, _)| task);
    }
    let mut ids = BTreeSet::from([id.to_string()]);
    if thread {
        let query = crate::notmuch::thread_query(&ids)?;
        ids.extend(
            crate::notmuch::messages(config, &query)?
                .into_iter()
                .map(|message| message.id),
        );
    }
    let tasks: Vec<_> = crate::vtodo::discover(&config.task_dirs)?
        .into_iter()
        .filter(|task| !task.message_ids.is_disjoint(&ids))
        .collect();
    ensure!(
        !tasks.is_empty(),
        "this {} has no task links",
        if thread { "thread" } else { "message" }
    );
    let mut terminal = std::fs::OpenOptions::new()
        .write(true)
        .open("/dev/tty")
        .context("interactive selection needs a terminal; specify a task ID")?;
    for (index, task) in tasks.iter().enumerate() {
        writeln!(
            terminal,
            "{}: {} -- {}",
            index + 1,
            crate::text::single_line(&task.uid),
            crate::text::single_line(&task.summary)
        )?;
    }
    let choice = prompt("Remove link(s) from which task? (empty cancels): ")?;
    let Ok(index) = choice.parse::<usize>() else {
        bail!("selection cancelled")
    };
    tasks
        .into_iter()
        .nth(index.checked_sub(1).context("invalid selection")?)
        .context("invalid selection")
}
