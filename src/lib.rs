//! Cross-link `CalDAV` tasks and email, with optional command-line deployment adapters.
pub mod cache;
pub mod config;
pub mod display;
pub mod email;
pub mod identity;
pub mod interaction;
pub mod navigation;
pub mod notifications;
pub mod notmuch;
pub mod state;
pub mod storage;
pub mod text;
pub mod todoman;
pub mod vdirsyncer;
pub mod vtodo;

#[cfg(test)]
use tests::test_dir;

#[cfg(test)]
#[expect(
    clippy::unwrap_used,
    reason = "Fixture directories must be created successfully"
)]
mod tests {
    pub fn test_dir() -> tempfile::TempDir {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tmp");
        std::fs::create_dir_all(&root).unwrap();
        tempfile::tempdir_in(root).unwrap()
    }
}
