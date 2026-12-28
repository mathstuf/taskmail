//! Per-profile configuration and operating-system directory conventions.
use anyhow::{Context as _, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Deployment settings for one independent collection of tasks and mail.
#[derive(Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct Config {
    /// Selected profile name, supplied by the file-level selector rather than TOML fields.
    #[serde(skip)]
    pub profile: String,
    /// Directories recursively searched for local iCalendar files.
    pub task_dirs: Vec<PathBuf>,
    /// Rebuildable annotation database; defaults to the OS cache directory/profile.
    pub cache: PathBuf,
    /// Durable references and handled-message database; defaults to OS state/profile.
    pub state: PathBuf,
    /// notmuch executable, either a program name or a path.
    pub notmuch: PathBuf,
    /// Optional notmuch configuration file.
    pub notmuch_config: Option<PathBuf>,
    /// notmuch-mutt executable used to prepare read-only search views.
    pub notmuch_mutt: PathBuf,
    /// Mutt executable used to open threads.
    pub mutt: PathBuf,
    /// Todoman executable used for numeric IDs, task creation, and task editing.
    pub todo: PathBuf,
    /// Optional Todoman configuration file.
    pub todo_config: Option<PathBuf>,
    /// Desktop notification sender executable.
    pub notify_send: PathBuf,
    /// Optional extra notmuch constraint identifying actually sent replies.
    /// When absent, own-address matching and reply ancestry are sufficient.
    pub sent_query: Option<String>,
    /// Static Mutt identity fragment defining From, alternates, and unalternates.
    pub identity_file: Option<PathBuf>,
    /// Optional collection mappings to vdirsyncer's existing SQLite item locks.
    pub vdirsyncer_locks: Vec<VdirsyncerLock>,
}

/// One local collection and the vdirsyncer item-status database protecting it.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct VdirsyncerLock {
    /// Local collection directory; task paths beneath it share this lock.
    pub task_dir: PathBuf,
    /// Existing SQLite `.items` file for the corresponding pair/collection.
    pub status_database: PathBuf,
}

/// The file-level profile selector. Unknown settings are accepted for upgrades.
#[derive(Debug, Default, Deserialize)]
struct Profiles {
    default_profile: Option<String>,
    #[serde(default)]
    profiles: BTreeMap<String, Config>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            profile: String::new(),
            task_dirs: Vec::new(),
            cache: PathBuf::new(),
            state: PathBuf::new(),
            notmuch: "notmuch".into(),
            notmuch_config: None,
            notmuch_mutt: "notmuch-mutt".into(),
            mutt: "mutt".into(),
            todo: "todo".into(),
            todo_config: None,
            notify_send: "notify-send".into(),
            sent_query: None,
            identity_file: None,
            vdirsyncer_locks: Vec::new(),
        }
    }
}

fn expand(path: &Path) -> PathBuf {
    PathBuf::from(shellexpand::tilde(&path.to_string_lossy()).as_ref())
}

fn resolve_path(path: &mut PathBuf, base: &Path) {
    *path = expand(path);
    if path.is_relative() {
        *path = base.join(&*path);
    }
}

fn resolve_program(path: &mut PathBuf, base: &Path) {
    if path.components().count() > 1 || path.starts_with("~") {
        resolve_path(path, base);
    }
}

impl Config {
    /// Load a named profile, an environment selection, or the file's default.
    pub fn load(path: Option<&Path>, profile: Option<&str>) -> Result<Self> {
        let path = path
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("TASKMAIL_CONFIG").map(PathBuf::from))
            .or_else(|| dirs::config_dir().map(|root| root.join("taskmail/config.toml")))
            .context("cannot determine the configuration directory; use --config")?;
        let path = expand(&path);
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("reading {}", path.display()))?;
        let selected = profile
            .map(str::to_owned)
            .or_else(|| std::env::var("TASKMAIL_PROFILE").ok());
        Self::parse(&text, &path, selected.as_deref())
    }

    fn parse(text: &str, path: &Path, selected: Option<&str>) -> Result<Self> {
        let mut file: Profiles =
            toml::from_str(text).with_context(|| format!("parsing {}", path.display()))?;
        let name = selected
            .or(file.default_profile.as_deref())
            .unwrap_or("default");
        ensure!(
            !name.is_empty()
                && name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')),
            "invalid profile name: {name}"
        );
        let mut config = file
            .profiles
            .remove(name)
            .with_context(|| format!("unknown profile: {name}"))?;
        name.clone_into(&mut config.profile);
        // Serde has no config-file location; relative paths need this explicit base.
        let base = path
            .parent()
            .context("configuration has no parent directory")?;
        if config.cache.as_os_str().is_empty() {
            config.cache = dirs::cache_dir()
                .context("cannot determine cache directory")?
                .join("taskmail")
                .join(name)
                .join("cache.sqlite3");
        }
        if config.state.as_os_str().is_empty() {
            config.state = dirs::state_dir()
                .or_else(dirs::data_local_dir)
                .context("cannot determine state directory")?
                .join("taskmail")
                .join(name)
                .join("state.sqlite3");
        }
        for path in config
            .task_dirs
            .iter_mut()
            .chain([&mut config.cache, &mut config.state])
            .chain(
                [
                    &mut config.notmuch_config,
                    &mut config.todo_config,
                    &mut config.identity_file,
                ]
                .into_iter()
                .flatten(),
            )
            .chain(
                config
                    .vdirsyncer_locks
                    .iter_mut()
                    .flat_map(|binding| [&mut binding.task_dir, &mut binding.status_database]),
            )
        {
            resolve_path(path, base);
        }
        for program in [
            &mut config.notmuch,
            &mut config.notmuch_mutt,
            &mut config.todo,
            &mut config.mutt,
            &mut config.notify_send,
        ] {
            resolve_program(program, base);
        }
        for binding in &config.vdirsyncer_locks {
            ensure!(
                binding.status_database != config.cache && binding.status_database != config.state,
                "vdirsyncer status_database must be separate from taskmail cache/state"
            );
        }
        Ok(config)
    }
}

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "Fixture operations must succeed")]
#[expect(
    clippy::indexing_slicing,
    reason = "Test fixtures have known dimensions"
)]
#[expect(clippy::panic, reason = "Unexpected error variants must fail the test")]
mod tests {
    use super::*;

    #[test]
    fn accepts_future_settings_and_selects_profiles() {
        let text = "default_profile='work'\nfuture=true\n[profiles.work]\nfuture_key=1\n\
                    [profiles.personal]\n";
        let work = Config::parse(text, Path::new("/config/taskmail.toml"), None).unwrap();
        let personal =
            Config::parse(text, Path::new("/config/taskmail.toml"), Some("personal")).unwrap();
        assert_ne!(work.cache, personal.cache);
        assert_ne!(work.state, personal.state);
        assert!(
            work.cache
                .components()
                .any(|component| component.as_os_str() == "work")
        );
    }

    #[test]
    fn expands_home_and_resolves_relative_paths() {
        let text = "[profiles.default]\ntask_dirs=['~/tasks','relative']\n\
                    identity_file='~/identity'\ntodo='~/bin/todo'";
        let config = Config::parse(text, Path::new("/config/taskmail.toml"), None).unwrap();
        assert_eq!(config.task_dirs[0], dirs::home_dir().unwrap().join("tasks"));
        assert_eq!(config.task_dirs[1], Path::new("/config/relative"));
        assert_eq!(config.todo, dirs::home_dir().unwrap().join("bin/todo"));
    }

    #[test]
    fn resolves_optional_paths_but_preserves_bare_executable_names() {
        let text = concat!(
            "[profiles.default]\n",
            "cache='cache.sqlite3'\n",
            "state='state.sqlite3'\n",
            "notmuch_config='notmuch.ini'\n",
            "todo_config='todo.py'\n",
            "identity_file='identities.muttrc'\n",
            "notmuch='notmuch'\n",
            "mutt='bin/mutt'\n",
            "notify_send='notify-send'\n",
        );
        let config = Config::parse(text, Path::new("/config/taskmail.toml"), None).unwrap();
        assert_eq!(config.cache, Path::new("/config/cache.sqlite3"));
        assert_eq!(config.state, Path::new("/config/state.sqlite3"));
        assert_eq!(
            config.notmuch_config.as_deref(),
            Some(Path::new("/config/notmuch.ini"))
        );
        assert_eq!(
            config.todo_config.as_deref(),
            Some(Path::new("/config/todo.py"))
        );
        assert_eq!(
            config.identity_file.as_deref(),
            Some(Path::new("/config/identities.muttrc"))
        );
        assert_eq!(config.mutt, Path::new("/config/bin/mutt"));
        assert_eq!(config.notmuch, Path::new("notmuch"));
        assert_eq!(config.notify_send, Path::new("notify-send"));
    }

    #[test]
    fn reports_unknown_profiles_and_missing_files() {
        assert_eq!(
            Config::parse(
                "[profiles.default]",
                Path::new("/config/test"),
                Some("other")
            )
            .unwrap_err()
            .to_string(),
            "unknown profile: other"
        );
        let dir = crate::test_dir();
        let path = dir.path().join("missing.toml");
        let error = Config::load(Some(&path), None).unwrap_err();
        assert_eq!(error.to_string(), format!("reading {}", path.display()));
        let Some(source) = error.root_cause().downcast_ref::<std::io::Error>() else {
            panic!("unexpected error: {error:?}");
        };
        assert_eq!(source.kind(), std::io::ErrorKind::NotFound);
    }

    #[test]
    fn vdirsyncer_bindings_are_optional_and_expand_paths() {
        let text = "[profiles.work]\n\
                    [[profiles.work.vdirsyncer_locks]]\n\
                    task_dir='~/tasks'\nstatus_database='status/pair/tasks.items'\n";
        let config = Config::parse(text, Path::new("/config/taskmail.toml"), Some("work")).unwrap();
        let [binding] = config.vdirsyncer_locks.as_slice() else {
            panic!("unexpected bindings: {:?}", config.vdirsyncer_locks);
        };
        assert_eq!(binding.task_dir, dirs::home_dir().unwrap().join("tasks"));
        assert_eq!(
            binding.status_database,
            Path::new("/config/status/pair/tasks.items")
        );
        assert!(Config::default().vdirsyncer_locks.is_empty());
    }
}
