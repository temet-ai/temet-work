//! The lock that lets one replay run on a machine at a time: an exclusive `flock` on
//! `replays/lock` under the state folder, held for the whole replay, with its pid.

use std::io::{Read as _, Seek as _, Write as _};
use std::path::{Path, PathBuf};

/// A held lock; it is let go when dropped.
#[derive(Debug)]
pub struct Lock {
    _file: std::fs::File,
    /// The lock file.
    pub path: PathBuf,
}

/// The lock file under `state`.
pub fn path(state: &Path) -> PathBuf {
    state.join("replays").join("lock")
}

/// Takes the lock under `state`, or says which replay holds it.
pub fn take(state: &Path) -> Result<Lock, String> {
    use rustix::fs::{FlockOperation, flock};
    let path = path(state);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("making {}: {e}", dir.display()))?;
    }
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(|e| format!("opening {}: {e}", path.display()))?;
    if flock(&file, FlockOperation::NonBlockingLockExclusive).is_err() {
        let mut held = String::new();
        let _ = file.read_to_string(&mut held);
        return Err(format!(
            "another replay (pid {}) is running on this machine; one replay runs at a time, so \
             no run can read another's hidden tests and every run gets the same machine",
            held.trim()
        ));
    }
    file.set_len(0).map_err(|e| e.to_string())?;
    file.rewind().map_err(|e| e.to_string())?;
    write!(file, "{}", std::process::id()).map_err(|e| e.to_string())?;
    Ok(Lock { _file: file, path })
}
