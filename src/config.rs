use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Directories containing locally synchronized VTODO .ics files.
    pub task_dirs: Vec<PathBuf>,
    pub cache: PathBuf,
    pub state: PathBuf,
    pub notmuch: PathBuf,
    pub notmuch_config: Option<PathBuf>,
    pub mutt: PathBuf,
    pub todo: PathBuf,
    pub todo_config: Option<PathBuf>,
    pub notify_send: PathBuf,
    pub sent_query: String,
    pub identity_file: Option<PathBuf>,
}

fn xdg(variable: &str, fallback: &str) -> PathBuf {
    std::env::var_os(variable)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(fallback)
        })
}

impl Default for Config {
    fn default() -> Self {
        Self {
            task_dirs: Vec::new(),
            cache: xdg("XDG_CACHE_HOME", ".cache").join("taskmail/cache.sqlite3"),
            state: xdg("XDG_STATE_HOME", ".local/state").join("taskmail/state.sqlite3"),
            notmuch: "notmuch".into(),
            notmuch_config: None,
            mutt: "mutt".into(),
            todo: "todo".into(),
            todo_config: None,
            notify_send: "notify-send".into(),
            sent_query: "tag:sent".into(),
            identity_file: None,
        }
    }
}

impl Config {
    pub fn load(path: Option<&Path>) -> Result<Self> {
        let configured = path
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("TASKMAIL_CONFIG").map(PathBuf::from));
        let path = configured
            .clone()
            .unwrap_or_else(|| xdg("XDG_CONFIG_HOME", ".config").join("taskmail/config.toml"));
        let config: Self = match std::fs::read_to_string(&path) {
            Ok(text) => {
                toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound && configured.is_none() => {
                Self::default()
            }
            Err(error) => return Err(error).with_context(|| format!("reading {}", path.display())),
        };
        if !config.cache.is_absolute()
            || !config.state.is_absolute()
            || config.task_dirs.iter().any(|path| !path.is_absolute())
        {
            bail!("cache, state, and task_dirs must use absolute paths (no ~ expansion)");
        }
        Ok(config)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_unknown_settings() {
        let error = toml::from_str::<Config>("task_dir = []").unwrap_err();
        assert!(error.to_string().contains("unknown field `task_dir`"));
    }

    #[test]
    fn explicit_missing_config_is_an_error() {
        let dir = crate::test_dir();
        let path = dir.path().join("missing.toml");
        let error = Config::load(Some(&path)).unwrap_err();
        assert_eq!(error.to_string(), format!("reading {}", path.display()));
        let source = error.root_cause().downcast_ref::<std::io::Error>().unwrap();
        assert_eq!(source.kind(), std::io::ErrorKind::NotFound);
    }
}
