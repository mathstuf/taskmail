//! Local VTODO storage. Synchronization is deliberately outside this module.
use anyhow::{Context as _, Result, bail, ensure};
use icalendar::parser::{Calendar, Component, Property, read_calendar, unfold};
use rayon::prelude::*;
use std::collections::BTreeSet;
use std::io::Write as _;
use std::path::{Path, PathBuf};

/// A repeatable RFC 5545 TEXT property anchoring one watched message.
pub const LINK_PROPERTY: &str = "X-TASK-MAIL-MESSAGE-ID";

/// One independently identified VTODO; serialized in `refresh --json` snapshots.
#[derive(Clone, Debug, serde::Serialize)]
pub struct Task {
    pub path: PathBuf,
    pub uid: String,
    pub summary: String,
    pub active: bool,
    pub message_ids: BTreeSet<String>,
}

fn value<'a>(component: &'a Component<'_>, name: &str) -> Option<&'a str> {
    component
        .properties
        .iter()
        .find(|property| property.name.as_str().eq_ignore_ascii_case(name))
        .map(|property| property.val.as_str())
}

fn link_value(property: &Property<'_>) -> Result<String> {
    // The application defines this X-property as TEXT; the generic parser
    // needs that type supplied when the property does not declare VALUE.
    let text = if let Some(parameter) = property
        .params
        .iter()
        .find(|parameter| parameter.key.as_str().eq_ignore_ascii_case("VALUE"))
    {
        ensure!(
            parameter
                .val
                .as_ref()
                .is_some_and(|value| value.as_str().eq_ignore_ascii_case("TEXT")),
            "{LINK_PROPERTY} must have a TEXT value"
        );
        property.val.clone()
    } else {
        property.val.clone().unescape_text()
    };
    crate::email::message_id(text.as_str())
}

impl Task {
    /// Read all VTODOs from a calendar, preserving each independent UID.
    pub fn read_all(path: &Path) -> Result<Vec<Self>> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("reading task {}", path.display()))?;
        Self::parse_all(path, &text)
    }

    /// Read a file that the task frontend identifies as a single task.
    pub fn read(path: &Path) -> Result<Option<Self>> {
        let mut tasks = Self::read_all(path)?;
        ensure!(
            tasks.len() <= 1,
            "frontend path contains multiple tasks; select one with uid:UID"
        );
        Ok(tasks.pop())
    }

    /// Re-read the selected UID after acquiring locks, retaining concurrent sync updates.
    pub fn reread(&self) -> Result<Self> {
        Self::read_all(&self.path)?
            .into_iter()
            .find(|task| task.uid == self.uid)
            .with_context(|| format!("task {} disappeared while acquiring its lock", self.uid))
    }

    fn parse_all(path: &Path, text: &str) -> Result<Vec<Self>> {
        let normalized = unfold(&text.replace("\r\n", "\n"));
        let calendar = read_calendar(&normalized)
            .map_err(anyhow::Error::msg)
            .with_context(|| format!("parsing {}", path.display()))?;
        Self::from_calendar(path, &calendar)
    }

    fn from_calendar(path: &Path, calendar: &Calendar<'_>) -> Result<Vec<Self>> {
        calendar
            .components
            .iter()
            .filter(|component| component.name.as_str().eq_ignore_ascii_case("VTODO"))
            .map(|component| {
                let uids: Vec<_> = component
                    .properties
                    .iter()
                    .filter(|property| property.name.as_str().eq_ignore_ascii_case("UID"))
                    .collect();
                let [uid] = uids.as_slice() else {
                    bail!("VTODO must contain one UID in {}", path.display());
                };
                let uid = uid.val.to_string();
                ensure!(!uid.is_empty(), "VTODO has no UID");
                let message_ids = component
                    .properties
                    .iter()
                    .filter(|property| property.name.as_str().eq_ignore_ascii_case(LINK_PROPERTY))
                    .map(link_value)
                    .collect::<Result<_>>()?;
                Ok(Self {
                    path: path.to_path_buf(),
                    uid,
                    summary: value(component, "SUMMARY").unwrap_or_default().to_owned(),
                    active: !value(component, "STATUS").is_some_and(|status| {
                        status.eq_ignore_ascii_case("COMPLETED")
                            || status.eq_ignore_ascii_case("CANCELLED")
                    }),
                    message_ids,
                })
            })
            .collect()
    }
}

/// Discover calendars without following nested symlinks and parse files in parallel.
pub fn discover(directories: &[PathBuf]) -> Result<Vec<Task>> {
    let mut paths = Vec::new();
    for directory in directories {
        for entry in walkdir::WalkDir::new(directory).follow_links(false) {
            let entry = entry.with_context(|| format!("reading {}", directory.display()))?;
            if !entry.file_type().is_symlink()
                && entry.metadata()?.is_file()
                && entry
                    .path()
                    .extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("ics"))
            {
                paths.push(entry.into_path());
            }
        }
    }
    let mut tasks: Vec<_> = paths
        .par_iter()
        .map(|path| Task::read_all(path))
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .flatten()
        .collect();
    tasks.sort_by(|left, right| left.uid.cmp(&right.uid));
    for pair in tasks.windows(2) {
        let [left, right] = pair else { continue };
        ensure!(
            left.uid != right.uid,
            "ambiguous task UID (including recurrence instances): {}",
            left.uid
        );
    }
    Ok(tasks)
}

fn read_for_edit(path: &Path) -> Result<(std::fs::File, String)> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    #[cfg(not(unix))]
    unimplemented!("Who uses mutt, notmuch, and todoman on Windows?");
    let file = options
        .open(path)
        .with_context(|| format!("opening task {}", path.display()))?;
    let text = std::io::read_to_string(&file)?;
    Ok((file, text))
}

/// Edit the selected UID and let the calendar writer serialize RFC 5545 content.
///
/// Callers must hold the standalone and configured synchronization locks.
/// The final content check is best-effort detection of uncoordinated changes,
/// not an atomic compare-and-swap with unrelated writers.
pub fn set_links(task: &Task, message_ids: &BTreeSet<String>) -> Result<()> {
    let (source, original) = read_for_edit(&task.path)?;
    let normalized = unfold(&original.replace("\r\n", "\n"));
    let mut calendar = read_calendar(&normalized).map_err(anyhow::Error::msg)?;
    let tasks = Task::from_calendar(&task.path, &calendar)?;
    let matching: Vec<_> = tasks
        .iter()
        .enumerate()
        .filter(|(_, current)| current.uid == task.uid)
        .collect();
    let [(index, current)] = matching.as_slice() else {
        bail!("task UID missing or ambiguous while editing");
    };
    ensure!(
        current.message_ids == task.message_ids,
        "task changed while editing; retry"
    );
    if &current.message_ids == message_ids {
        return Ok(());
    }
    let component = calendar
        .components
        .iter_mut()
        .filter(|component| component.name.as_str().eq_ignore_ascii_case("VTODO"))
        .nth(*index)
        .context("selected VTODO disappeared")?;
    component
        .properties
        .retain(|property| !property.name.as_str().eq_ignore_ascii_case(LINK_PROPERTY));
    for id in message_ids {
        let id = crate::email::message_id(id)?;
        component.properties.push(
            icalendar::Property::new(LINK_PROPERTY, id)
                .add_parameter("VALUE", "TEXT")
                .done()
                .into(),
        );
    }
    let output = calendar.to_string();
    let parent = task.path.parent().context("task has no parent directory")?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    temporary
        .as_file()
        .set_permissions(source.metadata()?.permissions())?;
    temporary.write_all(output.as_bytes())?;
    temporary.as_file().sync_all()?;
    if read_for_edit(&task.path)?.1 != original {
        bail!("task changed while editing; retry");
    }
    temporary.persist(&task.path)?;
    #[cfg(unix)]
    std::fs::File::open(parent)?.sync_all()?;
    Ok(())
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "Fixture operations must succeed")]
#[expect(
    clippy::indexing_slicing,
    reason = "Test fixtures have known dimensions"
)]
#[expect(clippy::panic, reason = "Unexpected error variants must fail the test")]
#[expect(
    clippy::non_ascii_literal,
    reason = "Unicode fixtures exercise calendar folding"
)]
mod tests {
    use super::*;

    const ORIGINAL: &str = concat!(
        "BEGIN:VCALENDAR\r\n",
        "VERSION:2.0\r\n",
        "BEGIN:VTODO\r\n",
        "UID:task-1\r\n",
        "SUMMARY:Deploy\\, safely\r\n",
        "DESCRIPTION:Keep this\r\n",
        " folded line\r\n",
        "X-OTHER:a\r\n",
        "X-OTHER:b\r\n",
        "X-TASK-MAIL-MESSAGE-ID:first@example.org\r\n",
        "X-TASK-MAIL-MESSAGE-ID:second@example.org\r\n",
        "BEGIN:VALARM\r\n",
        "ACTION:DISPLAY\r\n",
        "DESCRIPTION:Alarm\r\n",
        "END:VALARM\r\n",
        "END:VTODO\r\n",
        "END:VCALENDAR\r\n",
    );

    const OTHER: &str = concat!(
        "BEGIN:VTODO\r\n",
        "UID:other\r\n",
        "X-OTHER:untouched\r\n",
        "END:VTODO\r\n",
    );

    #[cfg(unix)]
    #[test]
    fn unchanged_links_do_not_write_or_replace_the_task() {
        use std::os::unix::fs::MetadataExt as _;

        let dir = crate::test_dir();
        let path = dir.path().join("task.ics");
        for original in [
            ORIGINAL.to_owned(),
            ORIGINAL
                .lines()
                .filter(|line| !line.starts_with(LINK_PROPERTY))
                .collect::<Vec<_>>()
                .join("\n"),
        ] {
            std::fs::write(&path, &original).unwrap();
            std::fs::File::open(&path)
                .unwrap()
                .set_times(std::fs::FileTimes::new().set_modified(
                    std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(123_456_789),
                ))
                .unwrap();
            let task = Task::read(&path).unwrap().unwrap();
            let before = std::fs::metadata(&path).unwrap();
            let directory_before = std::fs::metadata(dir.path()).unwrap().modified().unwrap();
            set_links(&task, &task.message_ids).unwrap();
            let after = std::fs::metadata(&path).unwrap();
            assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
            assert_eq!(after.ino(), before.ino());
            assert_eq!(after.modified().unwrap(), before.modified().unwrap());
            assert_eq!(
                std::fs::metadata(dir.path()).unwrap().modified().unwrap(),
                directory_before
            );
        }
    }

    #[test]
    fn preserves_repeated_unknown_properties_and_description_values() {
        let dir = crate::test_dir();
        let path = dir.path().join("task.ics");
        std::fs::write(&path, ORIGINAL).unwrap();
        let task = Task::read(&path).unwrap().unwrap();
        assert_eq!(task.summary, "Deploy, safely");
        let ids = BTreeSet::from(["new@example.org".into()]);
        set_links(&task, &ids).unwrap();
        let before_text = unfold(&ORIGINAL.replace("\r\n", "\n"));
        let edited = std::fs::read_to_string(&path).unwrap();
        let after_text = unfold(&edited.replace("\r\n", "\n"));
        let mut before = read_calendar(&before_text).unwrap();
        let mut after = read_calendar(&after_text).unwrap();
        for calendar in [&mut before, &mut after] {
            calendar
                .components
                .first_mut()
                .unwrap()
                .properties
                .retain(|property| !property.name.as_str().eq_ignore_ascii_case(LINK_PROPERTY));
        }
        assert_eq!(before.components, after.components);
        assert_eq!(before.properties, after.properties);
        assert_eq!(Task::read(&path).unwrap().unwrap().message_ids, ids);
    }

    #[test]
    fn edits_only_the_selected_uid_in_a_multi_task_calendar() {
        let dir = crate::test_dir();
        let path = dir.path().join("tasks.ics");
        std::fs::write(
            &path,
            ORIGINAL.replace("END:VCALENDAR", &format!("{OTHER}END:VCALENDAR")),
        )
        .unwrap();
        let tasks = Task::read_all(&path).unwrap();
        assert_eq!(tasks.len(), 2);
        set_links(&tasks[0], &BTreeSet::new()).unwrap();
        assert!(std::fs::read_to_string(&path).unwrap().contains(OTHER));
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
    fn rereads_current_links_for_the_selected_uid() {
        let dir = crate::test_dir();
        let path = dir.path().join("task.ics");
        std::fs::write(&path, ORIGINAL).unwrap();
        let selected = Task::read(&path).unwrap().unwrap();
        let updated = ORIGINAL
            .replace("first@example.org", "synced@example.org")
            .replace(
                "BEGIN:VTODO\r\nUID:task-1",
                &format!("{OTHER}BEGIN:VTODO\r\nUID:task-1"),
            );
        std::fs::write(&path, updated).unwrap();
        let current = selected.reread().unwrap();
        assert_eq!(current.uid, "task-1");
        assert_eq!(
            current.message_ids,
            BTreeSet::from(["synced@example.org".into(), "second@example.org".into()])
        );
        std::fs::write(&path, ORIGINAL.replace("UID:task-1", "UID:replacement")).unwrap();
        assert_eq!(
            selected.reread().unwrap_err().to_string(),
            "task task-1 disappeared while acquiring its lock"
        );
    }

    #[test]
    fn marks_completed_and_cancelled_tasks_inactive() {
        for status in ["COMPLETED", "CANCELLED"] {
            let text = ORIGINAL.replace("UID:", &format!("STATUS:{status}\r\nUID:"));
            assert!(!Task::parse_all(Path::new("a"), &text).unwrap()[0].active);
        }
    }

    #[test]
    fn rejects_non_text_link_properties() {
        let text = ORIGINAL.replace(
            "X-TASK-MAIL-MESSAGE-ID:first@example.org",
            "X-TASK-MAIL-MESSAGE-ID;VALUE=BINARY:first@example.org",
        );
        let error = Task::parse_all(Path::new("task.ics"), &text).unwrap_err();
        assert_eq!(
            error.to_string(),
            "X-TASK-MAIL-MESSAGE-ID must have a TEXT value"
        );
    }

    #[test]
    fn folds_long_properties_and_round_trips_text_escapes() {
        let dir = crate::test_dir();
        let path = dir.path().join("task.ics");
        std::fs::write(&path, ORIGINAL).unwrap();
        let task = Task::read(&path).unwrap().unwrap();
        let ids = BTreeSet::from([
            format!("{};,\\@example.org", "é".repeat(80)),
            r"literal\N@example.org".into(),
            r"literal\n@example.org".into(),
            r"literal\\n@example.org".into(),
        ]);
        set_links(&task, &ids).unwrap();
        assert_eq!(Task::read(&path).unwrap().unwrap().message_ids, ids);
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .lines()
                .all(|line| line.len() <= 75)
        );
    }

    #[test]
    fn canonicalizes_mixed_newlines_with_the_calendar_writer() {
        let dir = crate::test_dir();
        let path = dir.path().join("task.ics");
        let original = ORIGINAL
            .replace("\r\n", "\n")
            .replacen("X-OTHER:a\n", "X-OTHER:a\r\n", 1);
        std::fs::write(&path, &original).unwrap();
        let task = Task::read(&path).unwrap().unwrap();
        set_links(&task, &BTreeSet::from(["new@example.org".into()])).unwrap();
        let edited = std::fs::read_to_string(path).unwrap();
        assert!(edited.contains("X-TASK-MAIL-MESSAGE-ID;VALUE=TEXT:new@example.org\r\n"));
        assert!(edited.contains("X-OTHER:a\r\n"));
        assert_eq!(edited.matches('\n').count(), edited.matches("\r\n").count());
    }

    #[cfg(unix)]
    #[test]
    fn refuses_symlinks_without_replacing_the_link_or_target() {
        let dir = crate::test_dir();
        let target = dir.path().join("target.ics");
        let link = dir.path().join("link.ics");
        std::fs::write(&target, ORIGINAL).unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let task = Task::read(&link).unwrap().unwrap();
        let error = set_links(&task, &BTreeSet::new()).unwrap_err();
        assert_eq!(
            error.to_string(),
            format!("opening task {}", link.display())
        );
        let Some(source) = error.root_cause().downcast_ref::<std::io::Error>() else {
            panic!("unexpected error: {error:?}");
        };
        assert_eq!(source.raw_os_error(), Some(libc::ELOOP));
        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(std::fs::read_to_string(target).unwrap(), ORIGINAL);
    }

    #[cfg(unix)]
    #[test]
    fn retains_permissions_from_the_opened_task_file() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = crate::test_dir();
        let path = dir.path().join("task.ics");
        std::fs::write(&path, ORIGINAL).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
        let task = Task::read(&path).unwrap().unwrap();
        set_links(&task, &BTreeSet::new()).unwrap();
        assert_eq!(
            std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
            0o640
        );
    }
}
