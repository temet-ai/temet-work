//! Plumbing for the installed app: its build id, the launcher entry that starts it, the build of
//! the binary installed where it was started from, and opening that one. It draws nothing.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use futures_channel::{mpsc, oneshot};
use gpui::{App, FutureExt, Task};
use notify::{EventKind, RecursiveMode, Watcher};

use crate::daemon::{NewerApp, OPEN_DEADLINE};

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

/// How long an installed app may take to print its build.
const BUILD_ANSWER: Duration = Duration::from_secs(5);

/// The build of the binary at `exe` now, as its `--build` prints it; `None` when it can't be
/// run or prints nothing.
pub fn installed_build(exe: &Path) -> Option<String> {
    let mut command = Command::new(exe);
    command.arg("--build");
    let build = answer_of(command, BUILD_ANSWER).ok()?.trim().to_string();
    (!build.is_empty()).then_some(build)
}

/// Runs `command` to its end, at most for `within`, and gives what it printed, or why it failed.
/// A program that takes longer is stopped.
pub(crate) fn answer_of(mut command: Command, within: Duration) -> Result<String, String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let (said, heard) = std::sync::mpsc::channel();
    let outputs: [Option<Box<dyn Read + Send>>; 2] = [
        child.stdout.take().map(|o| Box::new(o) as _),
        child.stderr.take().map(|o| Box::new(o) as _),
    ];
    for (n, output) in outputs.into_iter().enumerate() {
        let said = said.clone();
        std::thread::spawn(move || {
            let mut text = String::new();
            if let Some(mut output) = output {
                let _ = output.read_to_string(&mut text);
            }
            let _ = said.send((n, text));
        });
    }
    let end = std::time::Instant::now() + within;
    let mut texts = [String::new(), String::new()];
    for _ in 0..2 {
        match heard.recv_timeout(end.saturating_duration_since(std::time::Instant::now())) {
            Ok((n, text)) => texts[n] = text,
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("no answer within {} s", within.as_secs()));
            }
        }
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    let [out, err] = texts;
    match (status.success(), err.trim()) {
        (true, _) => Ok(out),
        (false, "") => Err(status.to_string()),
        (false, why) => Err(why.to_string()),
    }
}

/// The app installed where this one was started from, or where `scripts/install-app` puts it,
/// when it is the daemon's build `daemon` and not this one.
pub fn app_of_build(daemon: &str) -> Option<NewerApp> {
    let usual = std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(|h| PathBuf::from(h).join(".local/bin/temet-work-app"));
    let paths = started_from().into_iter().chain(usual);
    app_among(paths, daemon, BUILD, installed_build)
}

fn app_among(
    mut paths: impl Iterator<Item = PathBuf>,
    daemon: &str,
    running: &str,
    build: impl Fn(&Path) -> Option<String>,
) -> Option<NewerApp> {
    if daemon == running {
        return None;
    }
    paths
        .find(|p| build(p).as_deref() == Some(daemon))
        .map(|path| NewerApp {
            path,
            build: daemon.to_string(),
        })
}

/// Set for an app another one opened: it prints [`BOARD_SHOWN`] once it shows a board.
pub const OPENED_VAR: &str = "TEMET_WORK_APP_OPENED";

/// The line an app prints for the one that opened it.
pub const BOARD_SHOWN: &str = "board shown";

/// Says on the standard output that a board is shown, when another app opened this one.
pub fn say_board_shown() {
    if std::env::var_os(OPENED_VAR).is_some() {
        let _ = writeln!(std::io::stdout(), "{BOARD_SHOWN}");
    }
}

/// How the app this one opened stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opened {
    /// It shows a board.
    Board,
    /// It runs and has not said so.
    NoWord,
}

/// Opens the app at `exe` with this one's arguments, and waits at most [`OPEN_DEADLINE`] for it
/// to show a board. The error says why it closed.
pub fn open(exe: PathBuf, cx: &mut App) -> Task<Result<Opened, String>> {
    let mut command = Command::new(&exe);
    command.args(std::env::args_os().skip(1));
    opened(command, cx)
}

fn opened(mut command: Command, cx: &mut App) -> Task<Result<Opened, String>> {
    use std::os::unix::process::CommandExt;
    let executor = cx.background_executor().clone();
    let (tell, told) = oneshot::channel();
    let started = command
        .env(OPENED_VAR, "1")
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())
        .and_then(|mut child| {
            std::thread::Builder::new()
                .name("temet-work-opened".into())
                .spawn(move || {
                    let shown = child.stdout.take().is_some_and(|out| {
                        BufReader::new(out)
                            .lines()
                            .map_while(Result::ok)
                            .any(|line| line == BOARD_SHOWN)
                    });
                    let _ = tell.send(if shown {
                        Ok(Opened::Board)
                    } else {
                        Err(match child.wait() {
                            Ok(status) => format!("It closed before it showed a board ({status})."),
                            Err(e) => e.to_string(),
                        })
                    });
                    let _ = child.wait();
                })
                .map_err(|e| e.to_string())
        });
    cx.background_executor().spawn(async move {
        started?;
        match told.with_timeout(OPEN_DEADLINE, &executor).await {
            Ok(Ok(answer)) => answer,
            Ok(Err(_)) | Err(_) => Ok(Opened::NoWord),
        }
    })
}

/// A watch on a file: `changes` gets one message each time it is created, replaced, removed or
/// written, and not when it is read or run. The watch is on the file's folder, so a new file
/// renamed over it is seen; dropping the watch ends it.
pub struct FileWatch {
    _watcher: notify::RecommendedWatcher,
    /// One message per change of the file.
    pub changes: mpsc::UnboundedReceiver<()>,
}

/// Starts watching the file at `path`; the error says why its folder can't be watched.
pub fn watch_file(path: &Path) -> notify::Result<FileWatch> {
    let folder: PathBuf = path.parent().unwrap_or(Path::new(".")).to_path_buf();
    let name = path.file_name().map(|n| n.to_os_string());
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
    Ok(FileWatch {
        _watcher: watcher,
        changes,
    })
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
    fn change(watch: &mut FileWatch) -> bool {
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
    fn quiet(watch: &mut FileWatch) -> bool {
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
        let mut watch = watch_file(&exe).expect("a watch");
        assert!(quiet(&mut watch), "nothing changed yet");

        let _ = std::fs::read(&exe).expect("read");
        assert!(quiet(&mut watch), "a read is not a change");

        std::fs::write(folder.path().join("other"), "x").expect("write");
        assert!(quiet(&mut watch), "another file is not a change");

        let new = folder.path().join("temet-work-app.new");
        std::fs::write(&new, "second").expect("write");
        std::fs::rename(&new, &exe).expect("rename");
        assert!(change(&mut watch), "the replaced file is a change");
    }

    /// The shell running `script`, as a program that prints it or fails.
    fn program(script: &str) -> Command {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script]);
        command
    }

    #[test]
    fn only_an_app_of_the_daemons_build_is_offered_and_never_this_one() {
        let among = |daemon, running| {
            let paths = ["/gone", "/patrol", "/parade"].map(PathBuf::from);
            app_among(paths.into_iter(), daemon, running, |path| {
                let name = path.file_name()?.to_str()?;
                (name != "gone").then(|| name.to_string())
            })
            .map(|app| (app.path, app.build))
        };
        let parade = Some((PathBuf::from("/parade"), "parade".to_string()));
        assert_eq!(among("parade", "patrol"), parade);
        assert_eq!(among("muster", "patrol"), None, "no app of that build");
        assert_eq!(among("parade", "parade"), None, "this app is of that build");

        for (name, script, within, want) in [
            ("answers", "echo parade", BUILD_ANSWER, Ok("parade\n")),
            ("fails", "echo no >&2; exit 3", BUILD_ANSWER, Err("no")),
            (
                "opens a window",
                "exec sleep 5",
                Duration::from_millis(50),
                Err("no answer within 0 s"),
            ),
        ] {
            assert_eq!(
                answer_of(program(script), within),
                want.map(String::from).map_err(String::from),
                "{name}"
            );
        }
    }

    #[gpui::test]
    async fn an_opened_app_counts_once_it_says_a_board_is_shown(cx: &mut gpui::TestAppContext) {
        cx.executor().allow_parking();
        for (name, script, want) in [
            ("shows", "echo other; echo board shown", Ok(Opened::Board)),
            ("closes", "exit 3", Err(())),
        ] {
            let got = cx.update(|cx| opened(program(script), cx)).await;
            assert_eq!(got.map_err(|_| ()), want, "{name}");
        }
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
