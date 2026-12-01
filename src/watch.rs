//! Word that a file was saved, pushed by the kernel (inotify), so the daemon
//! reads its configuration again when it changes and never on a timer.
//!
//! The file's folder is watched, not the file: an editor that saves by writing
//! a new file and renaming it over the old one replaces the file, and a watch
//! on the file itself would end with it. A file that is a link is followed to
//! where it points, and that folder is watched too.

use std::path::{Path, PathBuf};

/// Calls `saved` from a thread of its own each time `file` is written and
/// closed, or a file is renamed into its place, until `saved` returns false.
/// An editor's save may call it more than once; the caller reads the file and
/// keeps what it already had when the text is the same.
#[cfg(target_os = "linux")]
pub fn watch(file: &Path, mut saved: impl FnMut() -> bool + Send + 'static) -> std::io::Result<()> {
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
            let mut buf = [MaybeUninit::<u8>::uninit(); 4096];
            let mut reader = inotify::Reader::new(&fd, &mut buf);
            loop {
                let hit = match reader.next() {
                    Ok(event) => {
                        use std::os::unix::ffi::OsStrExt;
                        !event.events().contains(ReadFlags::IGNORED)
                            && watched.iter().any(|(wd, name)| {
                                *wd == event.wd()
                                    && event
                                        .file_name()
                                        .is_some_and(|n| n.to_bytes() == name.as_bytes())
                            })
                    }
                    Err(rustix::io::Errno::INTR) => false,
                    Err(_) => return,
                };
                if hit && !saved() {
                    return;
                }
            }
        })?;
    Ok(())
}

/// Not watched on a system without inotify: the file is read at start only.
#[cfg(not(target_os = "linux"))]
pub fn watch(_file: &Path, _saved: impl FnMut() -> bool + Send + 'static) -> std::io::Result<()> {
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

    fn watching(file: &Path) -> mpsc::Receiver<()> {
        let (tx, rx) = mpsc::channel();
        watch(file, move || tx.send(()).is_ok()).expect("watch");
        rx
    }

    const WAIT: Duration = Duration::from_millis(500);

    #[test]
    fn a_write_of_the_file_is_heard() {
        let dir = folder("write");
        let file = dir.join("config.toml");
        std::fs::write(&file, "a").expect("write");
        let saves = watching(&file);
        std::fs::write(&file, "b").expect("write");
        saves.recv_timeout(WAIT).expect("heard the write");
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
        saves.recv_timeout(WAIT).expect("heard the rename");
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
        saves
            .recv_timeout(WAIT)
            .expect("heard the write through the link");
    }
}
