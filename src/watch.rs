//! Word that a file was saved, pushed by the kernel (inotify on Linux, kqueue on
//! macOS). The file's folder is watched, and on macOS the file too; a file that is a
//! link is followed to where it points, and that folder is watched as well.

use std::path::{Path, PathBuf};

/// Calls `heard` from a thread: `Ok` once the watch is in place and each time `file`
/// is written and closed, renamed into place, or events were dropped; `Err` once, with
/// why, when the watch stops, or when `heard` returns false. One save may call it more than once.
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
                    Ok(event) if event.events().contains(ReadFlags::QUEUE_OVERFLOW) => true,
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

/// [`watch`] on macOS, through kqueue: it holds the file's folder and the file itself,
/// and tells of a save once its writes have stopped for `QUIET`. A rename over the
/// file is a save, and the new file is held from then on.
#[cfg(target_os = "macos")]
pub fn watch(
    file: &Path,
    mut heard: impl FnMut(Result<(), String>) -> bool + Send + 'static,
) -> std::io::Result<()> {
    use nix::sys::event::{EvFlags, EventFilter, FilterFlag, KEvent, Kqueue};
    use std::os::fd::{AsRawFd, OwnedFd};

    /// Opens `path` only to be told of its changes (`O_EVTONLY`), so the watch
    /// keeps no volume from being unmounted.
    fn open(path: &Path) -> std::io::Result<OwnedFd> {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(nix::libc::O_EVTONLY)
            .open(path)
            .map(OwnedFd::from)
    }

    /// Asks `queue` to tell of `changes` to the file open as `fd`.
    fn hold(queue: &Kqueue, fd: &OwnedFd, changes: FilterFlag) -> std::io::Result<()> {
        let event = KEvent::new(
            usize::try_from(fd.as_raw_fd()).unwrap_or_default(),
            EventFilter::EVFILT_VNODE,
            EvFlags::EV_ADD | EvFlags::EV_CLEAR,
            changes,
            0,
            0,
        );
        queue.kevent(&[event], &mut [], None)?;
        Ok(())
    }

    /// The file at `path`, held, and which file it is, so that another one put
    /// in its place is known; `None` when there is none.
    fn held(queue: &Kqueue, path: &Path) -> Option<(OwnedFd, (u64, u64))> {
        use std::os::unix::fs::MetadataExt;
        let fd = open(path).ok()?;
        let meta = std::fs::File::from(fd.try_clone().ok()?).metadata().ok()?;
        hold(queue, &fd, FilterFlag::NOTE_WRITE | FilterFlag::NOTE_EXTEND).ok()?;
        Some((fd, (meta.dev(), meta.ino())))
    }

    /// Which file is at `path` now.
    fn at(path: &Path) -> Option<(u64, u64)> {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(path).ok().map(|m| (m.dev(), m.ino()))
    }

    let mut dirs = vec![place(file).0];
    if let Ok(real) = std::fs::canonicalize(file)
        && place(&real).0 != dirs[0]
    {
        dirs.push(place(&real).0);
    }
    let queue = Kqueue::new()?;
    let mut folders = Vec::new();
    for dir in dirs {
        let fd = open(&dir)?;
        hold(
            &queue,
            &fd,
            FilterFlag::NOTE_WRITE | FilterFlag::NOTE_DELETE | FilterFlag::NOTE_REVOKE,
        )?;
        folders.push(fd);
    }
    let file = file.to_path_buf();
    let mut current = held(&queue, &file);
    std::thread::Builder::new()
        .name("config-watch".into())
        .spawn(move || {
            if !heard(Ok(())) {
                return;
            }
            let none = KEvent::new(
                0,
                EventFilter::EVFILT_VNODE,
                EvFlags::empty(),
                FilterFlag::empty(),
                0,
                0,
            );
            let mut events = [none; 16];
            let mut saved = false;
            loop {
                let wait = saved.then(|| nix::libc::timespec {
                    tv_sec: 0,
                    tv_nsec: QUIET.subsec_nanos().into(),
                });
                let n = match queue.kevent(&[], &mut events, wait) {
                    Ok(n) => n,
                    Err(nix::errno::Errno::EINTR) => continue,
                    Err(e) => {
                        heard(Err(format!("reading its kqueue events failed: {e}")));
                        return;
                    }
                };
                if n == 0 {
                    saved = false;
                    if !heard(Ok(())) {
                        return;
                    }
                    continue;
                }
                for event in &events[..n] {
                    let fd = i32::try_from(event.ident()).unwrap_or(-1);
                    if let Some(i) = folders.iter().position(|f| f.as_raw_fd() == fd) {
                        if event
                            .fflags()
                            .intersects(FilterFlag::NOTE_DELETE | FilterFlag::NOTE_REVOKE)
                        {
                            folders.remove(i);
                        }
                    } else if current.as_ref().is_some_and(|(f, _)| f.as_raw_fd() == fd) {
                        saved = true;
                    }
                }
                if folders.is_empty() {
                    heard(Err("its folder was removed or moved".into()));
                    return;
                }
                let now = at(&file);
                if now != current.as_ref().map(|(_, id)| *id) {
                    current = held(&queue, &file);
                    saved |= now.is_some();
                }
            }
        })?;
    Ok(())
}

/// How long a file's writes must have stopped before a save is told, on macOS.
#[cfg(target_os = "macos")]
const QUIET: std::time::Duration = std::time::Duration::from_millis(100);

/// Not watched on a system without inotify or kqueue: the file is read at start
/// only.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn watch(
    _file: &Path,
    _heard: impl FnMut(Result<(), String>) -> bool + Send + 'static,
) -> std::io::Result<()> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "this system has neither inotify nor kqueue",
    ))
}

/// The folder `file` is in, and its name there.
#[cfg_attr(not(any(target_os = "linux", target_os = "macos")), allow(dead_code))]
fn place(file: &Path) -> (PathBuf, std::ffi::OsString) {
    let dir = match file.parent() {
        Some(d) if !d.as_os_str().is_empty() => d.to_path_buf(),
        _ => PathBuf::from("."),
    };
    (dir, file.file_name().unwrap_or_default().to_os_string())
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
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
    fn the_watch_hears_its_file_written_renamed_over_or_linked_and_ends_with_its_folder() {
        cases![
            a_write_of_the_file_is_heard,
            a_file_renamed_over_it_is_heard_and_another_file_is_not,
            a_link_is_followed_to_the_file_it_points_at,
            a_folder_removed_ends_the_watch_and_says_so,
        ];
    }

    fn a_write_of_the_file_is_heard() {
        let dir = folder("write");
        let file = dir.join("config.toml");
        std::fs::write(&file, "a").expect("write");
        let saves = watching(&file);
        std::fs::write(&file, "b").expect("write");
        assert_eq!(saves.recv_timeout(WAIT), Ok(Ok(())), "heard the write");
    }

    fn a_file_renamed_over_it_is_heard_and_another_file_is_not() {
        let dir = folder("rename");
        let file = dir.join("config.toml");
        std::fs::write(&file, "a").expect("write");
        let saves = watching(&file);
        std::fs::write(dir.join("other.toml"), "x").expect("write");
        let new = dir.join(".config.toml.swp");
        std::fs::write(&new, "b").expect("write");
        assert!(saves.recv_timeout(Duration::from_millis(50)).is_err());
        std::fs::rename(&new, &file).expect("rename");
        assert_eq!(saves.recv_timeout(WAIT), Ok(Ok(())), "heard the rename");
    }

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
