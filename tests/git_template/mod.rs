//! Git repositories a test copies instead of making. Each git program a
//! fixture runs costs a few milliseconds, and many more on a machine busy with
//! other tests, so a fixture is made once for each build of the test program,
//! under the target folder, and every test copies the files.

#![allow(dead_code)]

use std::path::{Path, PathBuf};

/// The folder `name` holds for this build of the test program, made by `make`
/// the first time any test asks for it. `make` is given an empty folder of its
/// own; the folder is put in place only once whole, so a test never reads one
/// half made, and when two tests make it at once the second's is dropped.
pub fn template(name: &str, make: impl FnOnce(&Path)) -> PathBuf {
    let built = std::env::current_exe()
        .and_then(|exe| exe.metadata())
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("git-templates");
    let done = root.join(format!("{name}-{built}"));
    if done.is_dir() {
        return done;
    }
    let making = root.join(format!("{name}-{built}.{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&making);
    std::fs::create_dir_all(&making).expect("a template folder");
    make(&making);
    if std::fs::rename(&making, &done).is_err() {
        let _ = std::fs::remove_dir_all(&making);
    }
    assert!(done.is_dir(), "the template {}", done.display());
    done
}

/// Copies the folder `from` to `to`, with every file in it.
pub fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("a folder");
    for entry in std::fs::read_dir(from).expect("a template").flatten() {
        let (src, dst) = (entry.path(), to.join(entry.file_name()));
        if entry.file_type().expect("a file type").is_dir() {
            copy(&src, &dst);
        } else {
            std::fs::copy(&src, &dst).expect("a copy");
        }
    }
}
