//! Word that a file was saved, pushed by the kernel (inotify), so the daemon
//! reads its configuration again when it changes and never on a timer.
//!
//! The file's folder is watched, not the file: an editor that saves by writing
//! a new file and renaming it over the old one replaces the file, and a watch
//! on the file itself would end with it. A file that is a link is followed to
//! where it points, and that folder is watched too. The watch says once that
//! it is in place, so a save made before then is read too.

use std::path::{Path, PathBuf};

/// Calls `heard` from a thread of its own: with `Ok` once the watch is in place,
/// so a save made before it is not missed, and again each time `file` is
/// written and closed, a file is renamed into its place, or the kernel dropped
/// events it could not queue; with `Err` once, saying why, when the watch
/// stops, after which it is not called again. It stops too when `heard`
/// returns false. An editor's save may call it more than once; the caller reads
/// the file and keeps what it already had when the text is the same.
#[cfg(target_os = "linux")]
pub fn watch(
    file: &Path,
    mut heard: impl FnMut(Result<(), String>) -> bool + Send + 'static,
) -> std::io::Result<()> {
    use rustix::fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags};
    use std::mem::MaybeUninit;

    let mut places = vec![place(file)];
    if let Ok(real) = std::fs::canonicalize(file)
        && place(&real) != places[0]
    {
        places.push(place(&real));
    }
    let fd = inotify::init(CreateFlags::CLOEXEC)?;
    let mut watched: Vec<(i32, std::ffi::OsString)> = Vec::new();
    for (dir, name) in places {
        let wd = inotify::add_watch(&fd, &dir, WatchFlags::CLOSE_WRITE | WatchFlags::MOVED_TO)?;
        watched.push((wd, name));
    }
    std::thread::Builder::new()
        .name("config-watch".into())
        .spawn(move || {
            if !heard(Ok(())) {
                return;
            }
            let mut buf = [MaybeUninit::<u8>::uninit(); 4096];
            let mut reader = inotify::Reader::new(&fd, &mut buf);
            loop {
                let hit = match reader.next() {
                    // Events were lost: one of them may have been a save.
                    Ok(event) if event.events().contains(ReadFlags::QUEUE_OVERFLOW) => true,
                    // The folder went, and its watch with it.
                    Ok(event) if event.events().contains(ReadFlags::IGNORED) => {
                        watched.retain(|(wd, _)| *wd != event.wd());
                        if watched.is_empty() {
                            heard(Err("its folder was removed or moved".into()));
                            return;
                        }
                        false
                    }
                    Ok(event) => {
                        use std::os::unix::ffi::OsStrExt;
                        watched.iter().any(|(wd, name)| {
                            *wd == event.wd()
                                && event
                                    .file_name()
                                    .is_some_and(|n| n.to_bytes() == name.as_bytes())
                        })
                    }
                    Err(rustix::io::Errno::INTR) => false,
                    Err(e) => {
                        heard(Err(format!("reading its inotify events failed: {e}")));
                        return;
                    }
                };
                if hit && !heard(Ok(())) {
                    return;
                }
            }
        })?;
    Ok(())
}

/// Not watched on a system without inotify: the file is read at start only.
#[cfg(not(target_os = "linux"))]
pub fn watch(
    _file: &Path,
    _heard: impl FnMut(Result<(), String>) -> bool + Send + 'static,
) -> std::io::Result<()> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "this system has no inotify",
    ))
}

/// The folder `file` is in, and its name there.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn place(file: &Path) -> (PathBuf, std::ffi::OsString) {
    let dir = match file.parent() {
        Some(d) if !d.as_os_str().is_empty() => d.to_path_buf(),
        _ => PathBuf::from("."),
    };
    (dir, file.file_name().unwrap_or_default().to_os_string())
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    /// A folder of its own for one test.
    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "temet-work-config-watch-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("test folder");
        dir
    }

    /// What the watch on `file` hears, after its first call, which says the
    /// watch is in place.
    fn watching(file: &Path) -> mpsc::Receiver<Result<(), String>> {
        let (tx, rx) = mpsc::channel();
        watch(file, move |heard| tx.send(heard).is_ok()).expect("watch");
        assert_eq!(rx.recv_timeout(WAIT), Ok(Ok(())), "in place");
        rx
    }

    /// How long a test waits for the watch to hear something: long enough for
    /// its thread to be scheduled on a machine busy with other builds, and
    /// only ever waited out when the watch heard nothing.
    const WAIT: Duration = Duration::from_secs(5);

    #[test]
    fn a_write_of_the_file_is_heard() {
        let dir = folder("write");
        let file = dir.join("config.toml");
        std::fs::write(&file, "a").expect("write");
        let saves = watching(&file);
        std::fs::write(&file, "b").expect("write");
        assert_eq!(saves.recv_timeout(WAIT), Ok(Ok(())), "heard the write");
    }

    #[test]
    fn a_file_renamed_over_it_is_heard_and_another_file_is_not() {
        let dir = folder("rename");
        let file = dir.join("config.toml");
        std::fs::write(&file, "a").expect("write");
        let saves = watching(&file);
        std::fs::write(dir.join("other.toml"), "x").expect("write");
        let new = dir.join(".config.toml.swp");
        std::fs::write(&new, "b").expect("write");
        // The two writes above name other files.
        assert!(saves.recv_timeout(Duration::from_millis(50)).is_err());
        std::fs::rename(&new, &file).expect("rename");
        assert_eq!(saves.recv_timeout(WAIT), Ok(Ok(())), "heard the rename");
    }

    #[test]
    fn a_link_is_followed_to_the_file_it_points_at() {
        let dir = folder("link");
        std::fs::create_dir_all(dir.join("dotfiles")).expect("folder");
        let real = dir.join("dotfiles").join("config.toml");
        std::fs::write(&real, "a").expect("write");
        let link = dir.join("config.toml");
        std::os::unix::fs::symlink(&real, &link).expect("link");
        let saves = watching(&link);
        std::fs::write(&real, "b").expect("write");
        assert_eq!(
            saves.recv_timeout(WAIT),
            Ok(Ok(())),
            "heard the write through the link"
        );
    }

    #[test]
    fn a_folder_removed_ends_the_watch_and_says_so() {
        let dir = folder("removed");
        let file = dir.join("config.toml");
        std::fs::write(&file, "a").expect("write");
        let saves = watching(&file);
        std::fs::remove_dir_all(&dir).expect("remove");
        let why = loop {
            match saves.recv_timeout(WAIT).expect("heard") {
                Ok(()) => {}
                Err(why) => break why,
            }
        };
        assert!(why.contains("removed"), "{why}");
    }
}
