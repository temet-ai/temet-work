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

/// The notice that systemd stopped the daemon on `host`, with what its records say.
pub fn stopped_text(host: &str, restarts: Option<&Restarts>) -> String {
    match restarts {
        Some(r) => format!(
            "temet-workd on {host} has stopped and systemd will not start it again: {}",
            r.text()
        ),
        None => format!(
            "temet-workd on {host} has stopped and systemd will not start it again; it left no \
             start records"
        ),
    }
}

/// Posts `text` once to each distinct `notify` address the machine file `config` names,
/// giving how many took it; an error when it names none or a post failed.
#[cfg(feature = "notify-webhook")]
pub fn tell(config: &str, text: &str) -> Result<usize, String> {
    let parsed = crate::config::Config::parse(config)?;
    let addresses: std::collections::BTreeSet<String> = parsed
        .projects
        .iter()
        .filter_map(|p| p.notify.clone())
        .collect();
    if addresses.is_empty() {
        return Err("the machine file gives no project a notify address".into());
    }
    let poster = webhook::notify::Webhook::default();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("cannot start a runtime: {e}"))?;
    let mut failed = Vec::new();
    for address in &addresses {
        if let Err(e) = rt.block_on(notify::Poster::post(&poster, address, text)) {
            failed.push(format!("{address}: {e}"));
        }
    }
    if failed.is_empty() {
        Ok(addresses.len())
    } else {
        Err(failed.join("; "))
    }
}
