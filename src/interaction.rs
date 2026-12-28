use anyhow::{Context as _, Result, bail, ensure};
use std::collections::BTreeSet;
use std::io::{BufRead as _, Write as _};
use std::process::Stdio;

use crate::{config::Config, email::Message, vtodo::Task};

fn prompt(question: &str) -> Result<String> {
    let mut terminal = terminal_output()?;
    terminal.write_all(question.as_bytes())?;
    terminal.flush()?;
    let mut answer = String::new();
    ensure!(
        std::io::BufReader::new(terminal_input()?).read_line(&mut answer)? != 0,
        "selection cancelled"
    );
    Ok(answer.trim().into())
}

const fn terminal_path() -> &'static str {
    #[cfg(unix)]
    {
        "/dev/tty"
    }
    #[cfg(not(unix))]
    {
        unimplemented!("Who uses mutt, notmuch, and todoman on Windows?")
    }
}

fn terminal_input() -> Result<std::fs::File> {
    std::fs::OpenOptions::new()
        .read(true)
        .open(terminal_path())
        .context("interactive selection needs a terminal; specify a task ID")
}

fn terminal_output() -> Result<std::fs::File> {
    std::fs::OpenOptions::new()
        .write(true)
        .open(terminal_path())
        .context("interactive selection needs a terminal; specify a task ID")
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
        let terminal = terminal_output()?;
        let status = crate::navigation::todo(config)
            .arg("list")
            .stdin(Stdio::null())
            .stdout(terminal.try_clone()?)
            .stderr(terminal)
            .status()?;
        ensure!(status.success(), "todo list failed");
        loop {
            let choice = prompt("Task ID, uid:UID, or n for new (empty cancels): ")?;
            ensure!(!choice.is_empty(), "selection cancelled");
            if choice == "n" {
                break;
            }
            match crate::navigation::resolve(config, &choice) {
                Ok((task, _)) => return Ok(task),
                Err(error) => {
                    let mut terminal = terminal_output()?;
                    writeln!(terminal, "Invalid selection: {error:#}")?;
                }
            }
        }
    }
    let default = crate::text::single_line(
        summary
            .or(message.subject.as_deref())
            .unwrap_or("(no subject)"),
    );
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
    let _edit_lock = crate::state::edit_lock(&config.state)?;
    let _sync_lock = crate::vdirsyncer::Locks::all(config)?;
    let mut command = crate::navigation::todo(config);
    command.args(["--color", "never", "new"]);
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
        "todo new failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    let output = String::from_utf8(result.stdout)?;
    let id = crate::todoman::created_id(&output)?;
    crate::todoman::resolve(config, &id)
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
    let mut ids = BTreeSet::from([id.to_owned()]);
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
    let mut terminal = terminal_output()?;
    for (index, task) in tasks.iter().enumerate() {
        writeln!(
            terminal,
            "{}: {} -- {}",
            index.saturating_add(1),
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
