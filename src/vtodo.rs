use anyhow::{Context, Result, bail, ensure};
use std::collections::BTreeSet;
use std::io::Write;
use std::ops::Range;
use std::path::{Path, PathBuf};

pub const LINK_PROPERTY: &str = "X-TASK-MAIL-MESSAGE-ID";

#[derive(Clone, Debug, serde::Serialize)]
pub struct Task {
    pub path: PathBuf,
    pub uid: String,
    pub summary: String,
    pub active: bool,
    pub message_ids: BTreeSet<String>,
}

struct Line {
    raw: Range<usize>,
    text: String,
}

fn lines(text: &str) -> Vec<Line> {
    let mut result: Vec<Line> = Vec::new();
    let mut offset = 0;
    for physical in text.split_inclusive('\n') {
        let content = physical.trim_end_matches(['\r', '\n']);
        if content.starts_with([' ', '\t'])
            && let Some(previous) = result.last_mut()
        {
            previous.text.push_str(&content[1..]);
            previous.raw.end += physical.len();
        } else {
            result.push(Line {
                raw: offset..offset + physical.len(),
                text: content.to_string(),
            });
        }
        offset += physical.len();
    }
    result
}

fn property(line: &str) -> Option<(&str, &str)> {
    let mut quoted = false;
    for (offset, character) in line.char_indices() {
        if character == '"' {
            quoted = !quoted;
        } else if character == ':' && !quoted {
            let name = line[..offset].split(';').next()?;
            return Some((name, &line[offset + 1..]));
        }
    }
    None
}

fn unescape(value: &str) -> String {
    let mut result = String::new();
    let mut characters = value.chars();
    while let Some(character) = characters.next() {
        if character == '\\' {
            match characters.next() {
                Some('n' | 'N') => result.push('\n'),
                Some(character) => result.push(character),
                None => result.push('\\'),
            }
        } else {
            result.push(character);
        }
    }
    result
}

fn escape(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace(';', "\\;")
        .replace(',', "\\,")
        .replace('\n', "\\n")
}

fn fold(line: &str, newline: &str) -> String {
    let mut output = String::new();
    let mut column = 0;
    for character in line.chars() {
        if column + character.len_utf8() > 75 {
            output.push_str(newline);
            output.push(' ');
            column = 1;
        }
        output.push(character);
        column += character.len_utf8();
    }
    output.push_str(newline);
    output
}

impl Task {
    pub fn read(path: &Path) -> Result<Option<Self>> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("reading task {}", path.display()))?;
        Self::parse(path, &text)
    }

    fn parse(path: &Path, text: &str) -> Result<Option<Self>> {
        let mut stack: Vec<String> = Vec::new();
        let mut tasks = 0;
        let mut uid = None;
        let mut summary = String::new();
        let mut active = true;
        let mut message_ids = BTreeSet::new();
        for line in lines(text) {
            let Some((name, value)) = property(&line.text) else {
                continue;
            };
            if name.eq_ignore_ascii_case("BEGIN") {
                let component = value.to_ascii_uppercase();
                if component == "VTODO" {
                    ensure!(stack == ["VCALENDAR"], "VTODO must be inside VCALENDAR");
                    tasks += 1;
                    ensure!(
                        tasks == 1,
                        "multiple VTODO components in {}",
                        path.display()
                    );
                }
                stack.push(component);
            } else if name.eq_ignore_ascii_case("END") {
                ensure!(
                    stack.pop().as_deref() == Some(value.to_ascii_uppercase().as_str()),
                    "unbalanced iCalendar components in {}",
                    path.display()
                );
            } else if stack == ["VCALENDAR", "VTODO"] {
                match name.to_ascii_uppercase().as_str() {
                    "UID" => {
                        ensure!(uid.is_none(), "duplicate UID in {}", path.display());
                        uid = Some(unescape(value));
                    }
                    "SUMMARY" => summary = unescape(value),
                    "STATUS"
                        if value.eq_ignore_ascii_case("COMPLETED")
                            || value.eq_ignore_ascii_case("CANCELLED") =>
                    {
                        active = false;
                    }
                    LINK_PROPERTY => {
                        message_ids.insert(crate::email::message_id(&unescape(value))?);
                    }
                    _ => {}
                }
            }
        }
        ensure!(
            stack.is_empty(),
            "unclosed iCalendar component in {}",
            path.display()
        );
        if tasks == 0 {
            return Ok(None);
        }
        let uid = uid
            .filter(|uid| !uid.is_empty())
            .context("VTODO has no UID")?;
        Ok(Some(Self {
            path: path.to_path_buf(),
            uid,
            summary,
            active,
            message_ids,
        }))
    }
}

pub fn discover(directories: &[PathBuf]) -> Result<Vec<Task>> {
    fn walk(directory: &Path, result: &mut Vec<Task>) -> Result<()> {
        for entry in std::fs::read_dir(directory)
            .with_context(|| format!("reading task directory {}", directory.display()))?
        {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_dir() {
                walk(&entry.path(), result)?;
            } else if kind.is_file()
                && entry
                    .path()
                    .extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("ics"))
                && let Some(task) = Task::read(&entry.path())?
            {
                result.push(task);
            }
        }
        Ok(())
    }
    let mut tasks = Vec::new();
    for directory in directories {
        walk(directory, &mut tasks)?;
    }
    tasks.sort_by(|left, right| left.uid.cmp(&right.uid));
    for pair in tasks.windows(2) {
        ensure!(
            pair[0].uid != pair[1].uid,
            "duplicate task UID: {}",
            pair[0].uid
        );
    }
    Ok(tasks)
}

pub fn resolve(config: &crate::config::Config, reference: &str) -> Result<Task> {
    if let Some(uid) = reference.strip_prefix("uid:") {
        return discover(&config.task_dirs)?
            .into_iter()
            .find(|task| task.uid == uid)
            .with_context(|| format!("unknown task UID: {uid}"));
    }
    ensure!(
        !reference.is_empty()
            && reference
                .chars()
                .all(|character| character.is_ascii_digit()),
        "expected a Todoman numeric task ID or uid:UID"
    );
    let mut command = std::process::Command::new(&config.todo);
    if let Some(path) = &config.todo_config {
        command.arg("--config").arg(path);
    }
    let output = command.args(["path", "--", reference]).output()?;
    ensure!(
        output.status.success(),
        "todo path failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let path = PathBuf::from(String::from_utf8(output.stdout)?.trim());
    Task::read(&path)?.context("Todoman path does not contain a VTODO")
}

/// Rewrite only link properties; preserve unrelated physical lines byte-for-byte.
pub fn set_links(task: &Task, message_ids: &BTreeSet<String>) -> Result<()> {
    ensure!(
        !std::fs::symlink_metadata(&task.path)?
            .file_type()
            .is_symlink(),
        "refusing to replace a symlink task file: {}",
        task.path.display()
    );
    let original = std::fs::read_to_string(&task.path)?;
    let current = Task::parse(&task.path, &original)?.context("file no longer contains a task")?;
    ensure!(
        current.uid == task.uid && current.message_ids == task.message_ids,
        "task changed while editing; retry"
    );
    let newline = if original.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut output = String::new();
    let mut stack = Vec::new();
    for line in lines(&original) {
        if let Some((name, value)) = property(&line.text) {
            if stack == ["VCALENDAR", "VTODO"] {
                if name.eq_ignore_ascii_case(LINK_PROPERTY) {
                    continue;
                }
                if name.eq_ignore_ascii_case("END") && value.eq_ignore_ascii_case("VTODO") {
                    for id in message_ids {
                        let id = crate::email::message_id(id)?;
                        output
                            .push_str(&fold(&format!("{LINK_PROPERTY}:{}", escape(&id)), newline));
                    }
                }
            }
            if name.eq_ignore_ascii_case("BEGIN") {
                stack.push(value.to_ascii_uppercase());
            } else if name.eq_ignore_ascii_case("END") {
                stack.pop();
            }
        }
        output.push_str(&original[line.raw]);
    }
    if output == original {
        return Ok(());
    }
    let parent = task.path.parent().context("task has no parent directory")?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    temporary
        .as_file()
        .set_permissions(std::fs::metadata(&task.path)?.permissions())?;
    temporary.write_all(output.as_bytes())?;
    temporary.as_file().sync_all()?;
    if std::fs::read_to_string(&task.path)? != original {
        bail!("task changed while editing; retry");
    }
    temporary.persist(&task.path)?;
    std::fs::File::open(parent)?.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORIGINAL: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VTODO\r\nUID:task-1\r\nSUMMARY:Deploy\\, safely\r\nDESCRIPTION:Keep this\r\n folded line\r\nX-OTHER:a\r\nX-OTHER:b\r\nX-TASK-MAIL-MESSAGE-ID:first@example.org\r\nX-TASK-MAIL-MESSAGE-ID:second@example.org\r\nBEGIN:VALARM\r\nACTION:DISPLAY\r\nDESCRIPTION:Alarm\r\nEND:VALARM\r\nEND:VTODO\r\nEND:VCALENDAR\r\n";

    #[test]
    fn preserves_repeated_unknown_properties_and_folded_descriptions() {
        let dir = crate::test_dir();
        let path = dir.path().join("task.ics");
        std::fs::write(&path, ORIGINAL).unwrap();
        let task = Task::read(&path).unwrap().unwrap();
        assert_eq!(task.summary, "Deploy, safely");
        assert_eq!(task.message_ids.len(), 2);
        let ids = BTreeSet::from(["new@example.org".into()]);
        set_links(&task, &ids).unwrap();
        let edited = std::fs::read_to_string(&path).unwrap();
        let expected = ORIGINAL
            .replace("X-TASK-MAIL-MESSAGE-ID:first@example.org\r\n", "")
            .replace("X-TASK-MAIL-MESSAGE-ID:second@example.org\r\n", "")
            .replace(
                "END:VTODO",
                "X-TASK-MAIL-MESSAGE-ID:new@example.org\r\nEND:VTODO",
            );
        assert_eq!(edited, expected);
        assert_eq!(Task::read(&path).unwrap().unwrap().message_ids, ids);
    }

    #[test]
    fn rejects_stale_link_edits() {
        let dir = crate::test_dir();
        let path = dir.path().join("task.ics");
        std::fs::write(&path, ORIGINAL).unwrap();
        let task = Task::read(&path).unwrap().unwrap();
        std::fs::write(
            &path,
            ORIGINAL.replace("first@example.org", "changed@example.org"),
        )
        .unwrap();
        assert_eq!(
            set_links(&task, &BTreeSet::new()).unwrap_err().to_string(),
            "task changed while editing; retry"
        );
    }

    #[test]
    fn marks_completed_and_cancelled_tasks_inactive() {
        for status in ["COMPLETED", "CANCELLED"] {
            let text = ORIGINAL.replace("UID:", &format!("STATUS:{status}\r\nUID:"));
            assert!(!Task::parse(Path::new("a"), &text).unwrap().unwrap().active);
        }
    }

    #[test]
    fn folds_long_properties_and_round_trips_text_escapes() {
        let dir = crate::test_dir();
        let path = dir.path().join("task.ics");
        std::fs::write(&path, ORIGINAL).unwrap();
        let task = Task::read(&path).unwrap().unwrap();
        let ids = BTreeSet::from([format!("{};,\\@example.org", "é".repeat(80))]);
        set_links(&task, &ids).unwrap();
        assert_eq!(Task::read(&path).unwrap().unwrap().message_ids, ids);
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .lines()
                .all(|line| line.len() <= 75)
        );
    }
}
