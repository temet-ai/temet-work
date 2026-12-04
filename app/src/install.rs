//! Plumbing for the installed app: its build id, the launcher entry that starts it, and the
//! build of the binary installed at the path it was started from. It draws nothing.

use std::path::{Path, PathBuf};
use std::process::Command;

use futures_channel::mpsc;
use gpui::SharedString;
use notify::{EventKind, RecursiveMode, Watcher};

use crate::components::Intent;
use crate::pages::project::Notice;

/// The app's version.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The app's build id: the full hash of its checkout's commit, with `-dirty` when a file the
/// app is built from differed from it (see `build.rs`).
pub const BUILD: &str = env!("TEMET_WORK_APP_BUILD");

/// What `--version` prints.
pub fn version_line() -> String {
    format!("temet-work-app {VERSION} ({BUILD})")
}

/// The launcher entry for the app installed at `exe`, as `--desktop-entry` prints it. Its
/// class matches the window's app id, so the compositor and the launcher take them as one.
pub fn desktop_entry(exe: &Path) -> String {
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=temet-work\n\
         Comment=Issues, agents and decisions from the temet-work daemon\n\
         Exec={}\n\
         Terminal=false\n\
         StartupWMClass=temet-work\n\
         Categories=Development;\n",
        exe.display()
    )
}

/// The build of the binary at `exe` now, as its `--build` prints it; `None` when it can't be
/// run or prints nothing.
pub fn installed_build(exe: &Path) -> Option<String> {
    let out = Command::new(exe).arg("--build").output().ok()?;
    let build = String::from_utf8(out.stdout).ok()?.trim().to_string();
    (out.status.success() && !build.is_empty()).then_some(build)
}

/// A watch on the executable at `exe`: `changes` gets one message each time the file is
/// created, replaced, removed or written, and nothing while it stays as it is, so the build
/// is read only after a change. An install replaces the file by renaming a new one over it,
/// which a watch on the file itself would not see, so the watch is on its folder and keeps
/// the events that name the file. Reading or running the file does not count as a change.
/// Dropping the watch ends it.
pub struct InstalledWatch {
    _watcher: notify::RecommendedWatcher,
    /// One message per change of the file.
    pub changes: mpsc::UnboundedReceiver<()>,
}

/// Starts watching the executable at `exe`; the error says why the folder can't be watched.
pub fn watch_installed(exe: &Path) -> notify::Result<InstalledWatch> {
    let folder: PathBuf = exe.parent().unwrap_or(Path::new(".")).to_path_buf();
    let name = exe.file_name().map(|n| n.to_os_string());
    let (tx, changes) = mpsc::unbounded();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        let Ok(event) = event else { return };
        let changed = matches!(
            event.kind,
            EventKind::Create(_)
                | EventKind::Remove(_)
                | EventKind::Modify(
                    notify::event::ModifyKind::Data(_)
                        | notify::event::ModifyKind::Name(_)
                        | notify::event::ModifyKind::Any
                )
        );
        if changed && event.paths.iter().any(|p| p.file_name() == name.as_deref()) {
            let _ = tx.unbounded_send(());
        }
    })?;
    watcher.watch(&folder, RecursiveMode::NonRecursive)?;
    Ok(InstalledWatch {
        _watcher: watcher,
        changes,
    })
}

/// The notice the window shows once a build other than its own is installed where it was
/// started from.
pub fn newer_build_notice(installed: &str, running: &str) -> Notice {
    Notice {
        intent: Intent::Primary,
        title: SharedString::from("A newer build is installed"),
        lines: vec![SharedString::from(format!(
            "Installed: {installed}. Running: {running}. Restart temet-work to use it."
        ))],
    }
}

/// The binary this process was started from. Once an install replaces it, Linux names the
/// running one with " (deleted)" at the end; the path it came from is the one to read.
pub fn started_from() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let text = exe.to_string_lossy();
    Some(match text.strip_suffix(" (deleted)") {
        Some(path) => path.into(),
        None => exe,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// Waits up to five seconds, in real time, for the next change.
    fn change(watch: &mut InstalledWatch) -> bool {
        let end = Instant::now() + Duration::from_secs(5);
        while Instant::now() < end {
            if watch.changes.try_recv().is_ok() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    }

    /// A moment for an event that must not come to have come.
    fn quiet(watch: &mut InstalledWatch) -> bool {
        std::thread::sleep(Duration::from_millis(150));
        watch.changes.try_recv().is_err()
    }

    #[test]
    #[cfg_attr(
        target_os = "macos",
        ignore = "on macOS an event can arrive within 150 ms of the watch starting, with nothing changed"
    )]
    fn the_watch_speaks_when_an_install_replaces_the_file_and_is_silent_otherwise() {
        let folder = tempfile::tempdir().expect("a folder");
        let exe = folder.path().join("temet-work-app");
        std::fs::write(&exe, "first").expect("write");
        let mut watch = watch_installed(&exe).expect("a watch");
        assert!(quiet(&mut watch), "nothing changed yet");

        // Reading the file, as running it does, is not a change.
        let _ = std::fs::read(&exe).expect("read");
        assert!(quiet(&mut watch), "a read is not a change");

        // Another file in the folder is not the executable.
        std::fs::write(folder.path().join("other"), "x").expect("write");
        assert!(quiet(&mut watch), "another file is not a change");

        // An install: a new file renamed over the executable.
        let new = folder.path().join("temet-work-app.new");
        std::fs::write(&new, "second").expect("write");
        std::fs::rename(&new, &exe).expect("rename");
        assert!(change(&mut watch), "the replaced file is a change");
    }

    #[test]
    fn the_newer_build_notice_names_both_builds() {
        let n = newer_build_notice("b3d4b13", "aa86166");
        assert_eq!(n.title.as_ref(), "A newer build is installed");
        assert_eq!(
            n.lines[0].as_ref(),
            "Installed: b3d4b13. Running: aa86166. Restart temet-work to use it."
        );
    }

    #[test]
    fn the_desktop_entry_starts_the_installed_app_and_matches_the_window() {
        let entry = desktop_entry(Path::new("/home/vimes/.local/bin/temet-work-app"));
        assert!(entry.starts_with("[Desktop Entry]\n"), "{entry}");
        for line in [
            "Type=Application",
            "Name=temet-work",
            "Exec=/home/vimes/.local/bin/temet-work-app",
            "Terminal=false",
            "StartupWMClass=temet-work",
        ] {
            assert!(entry.lines().any(|l| l == line), "no {line:?} in {entry}");
        }
    }
}
