//! The daemon's start records on disk, `starts` beside its event log
//! ([`temet_work_core::starts`]): written as it starts and as it fails, read by
//! `temet-work health`.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use temet_work_core::starts::{Mark, Restarts, trimmed};

/// How many lines the file keeps once it is cut.
const KEEP: usize = 500;

/// The records of the daemon whose event log is `log`.
pub fn beside(log: &Path) -> PathBuf {
    log.with_file_name("starts")
}

/// The records of the daemon that runs with the default state folder.
pub fn default_path() -> PathBuf {
    crate::state_dir().join("starts")
}

/// Appends `mark` to the file at `path`, cutting it to its last lines when it has grown.
pub fn append(path: &Path, mark: &Mark) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    if let Ok(text) = std::fs::read_to_string(path)
        && let Some(cut) = trimmed(&text, KEEP)
    {
        std::fs::write(path, cut)?;
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?
        .write_all(mark.line().as_bytes())
}

/// What the file at `path` says about the last minutes; none when there is no file.
pub fn read(path: &Path, now_ms: u64) -> Option<Restarts> {
    std::fs::read_to_string(path)
        .ok()
        .map(|text| Restarts::of(&text, now_ms))
}
