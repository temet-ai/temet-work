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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appended_marks_are_read_back_and_counted() {
        let dir = std::env::temp_dir().join(format!("temet-work-starts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = beside(&dir.join("state/events.jsonl"));
        assert_eq!(read(&path, 1_000), None);
        append(
            &path,
            &Mark::Started {
                at_ms: 900,
                build: "abc".into(),
            },
        )
        .unwrap();
        append(
            &path,
            &Mark::Failed {
                at_ms: 950,
                why: "the clacks are down".into(),
            },
        )
        .unwrap();
        let restarts = read(&path, 1_000).unwrap();
        assert_eq!(restarts.starts, 1);
        assert_eq!(
            restarts.last_failure,
            Some((950, "the clacks are down".into()))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
