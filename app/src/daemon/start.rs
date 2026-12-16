//! Starts the daemon's installed systemd user units, and reads why a start failed from the
//! daemon's start records.

use std::io;
use std::os::unix::fs::FileTypeExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use gpui::{App, Task};
use temet_work_view::starts::Mark;

use crate::install;
use crate::setup::{self, UNITS};

/// Why the service was not started.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum NotStarted {
    /// Its units are not on this machine.
    NotInstalled,
    Because(String),
}

/// Starts the units when both are installed and the socket unit listens at `socket`.
pub(super) fn service(socket: &Path) -> Result<(), NotStarted> {
    check_socket(socket).map_err(NotStarted::Because)?;
    service_with(socket, setup::systemctl)
}

fn service_with(
    socket: &Path,
    run: impl Fn(&[&str]) -> Result<String, String>,
) -> Result<(), NotStarted> {
    let run = |args: &[&str]| run(args).map_err(NotStarted::Because);
    let units = run(&["show", "--property=LoadState,Listen", UNITS[0], UNITS[1]])?;
    let states: Vec<&str> = units
        .lines()
        .filter_map(|l| l.strip_prefix("LoadState="))
        .collect();
    if states.iter().all(|s| *s == "not-found") {
        return Err(NotStarted::NotInstalled);
    }
    if states != ["loaded", "loaded"] {
        return Err(NotStarted::Because(format!(
            "The daemon’s service can’t be started: its units are {}.",
            states.join(" and ")
        )));
    }
    let listens = format!("Listen={} (Stream)", socket.display());
    if !units.lines().any(|line| line == listens) {
        return Err(NotStarted::Because(
            "The installed service listens at another socket.".into(),
        ));
    }
    run(&["start", UNITS[0], UNITS[1]]).map(drop)
}

fn check_socket(socket: &Path) -> Result<(), String> {
    match socket.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
        Ok(m) if m.file_type().is_socket() => Ok(()),
        Ok(_) => Err(format!("{} is not a socket.", socket.display())),
    }
}

/// Waits for the start records to name a failure since `since`; for good when they can't be
/// watched, so the caller bounds the wait.
pub(super) fn failure_since(since: SystemTime, cx: &mut App) -> Task<String> {
    let executor = cx.background_executor().clone();
    cx.background_executor().spawn(async move {
        let watched =
            setup::records().and_then(|file| Some((install::watch_file(&file).ok()?, file)));
        let Some((mut watch, file)) = watched else {
            return std::future::pending().await;
        };
        on_change(&mut watch.changes, || {
            let file: PathBuf = file.clone();
            executor.spawn(async move { failure(&file, since) })
        })
        .await
    })
}

/// Reads now and after each change, until a read gives a reason.
async fn on_change<F: Future<Output = Option<String>>>(
    changes: &mut (impl futures_core::Stream<Item = ()> + Unpin),
    read: impl Fn() -> F,
) -> String {
    loop {
        if let Some(why) = read().await {
            return why;
        }
        let next = std::future::poll_fn(|cx| std::pin::Pin::new(&mut *changes).poll_next(cx));
        if next.await.is_none() {
            return std::future::pending().await;
        }
    }
}

/// The reason in the last line of the records at `path`, when it is a failure since `since`.
fn failure(path: &Path, since: SystemTime) -> Option<String> {
    let since = since
        .duration_since(SystemTime::UNIX_EPOCH)
        .ok()?
        .as_millis();
    match setup::last_mark(path)? {
        Mark::Failed { at_ms, why } if u128::from(at_ms) >= since => Some(why),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::time::Duration;

    #[test]
    fn only_the_installed_pair_at_this_socket_is_started_and_once() {
        let socket = Path::new("/run/watch.sock");
        let here = "LoadState=loaded\nListen=/run/watch.sock (Stream)\n\nLoadState=loaded\n";
        for (name, units, start, want) in [
            ("installed", here, Ok(""), Ok(())),
            (
                "refused by systemd",
                here,
                Err("the unit is masked"),
                Err("the unit is masked"),
            ),
            (
                "not installed",
                "LoadState=not-found\n\nLoadState=not-found",
                Ok(""),
                Err(""),
            ),
            (
                "masked",
                "LoadState=masked\n\nLoadState=loaded",
                Ok(""),
                Err("The daemon’s service can’t be started: its units are masked and loaded."),
            ),
            (
                "elsewhere",
                "LoadState=loaded\nListen=/run/clacks.sock (Stream)\n\nLoadState=loaded",
                Ok(""),
                Err("The installed service listens at another socket."),
            ),
        ] {
            let calls = RefCell::new(Vec::new());
            let got = service_with(socket, |args| {
                calls.borrow_mut().push(args[0].to_string());
                match args[0] {
                    "show" => Ok(units.into()),
                    _ => start.map(String::from).map_err(String::from),
                }
            });
            let want = want.map_err(|why| match why {
                "" => NotStarted::NotInstalled,
                why => NotStarted::Because(why.into()),
            });
            assert_eq!(got, want, "{name}");
            let starts = calls.borrow().iter().filter(|c| *c == "start").count();
            assert_eq!(starts, usize::from(units == here), "{name}");
        }

        let dir = tempfile::tempdir().expect("a folder");
        let path = dir.path().join("watch.sock");
        assert_eq!(check_socket(&path), Ok(()));
        std::fs::write(&path, "watch").expect("write");
        assert!(check_socket(&path).is_err(), "a file in the socket's place");
    }

    #[gpui::test]
    async fn only_a_failure_since_the_click_is_the_reason() {
        let folder = tempfile::tempdir().expect("a folder");
        let records = folder.path().join("starts");
        let since = SystemTime::UNIX_EPOCH + Duration::from_millis(75);
        let mark = |at_ms| {
            Mark::Failed {
                at_ms,
                why: "no database for the watch".into(),
            }
            .line()
        };
        std::fs::write(&records, mark(60)).expect("write");
        let (events, mut changes) = futures_channel::mpsc::unbounded();
        let reads = Cell::new(0);
        let why = on_change(&mut changes, || {
            reads.set(reads.get() + 1);
            let answer = failure(&records, since);
            if reads.get() == 1 {
                std::fs::write(&records, mark(76)).expect("write");
                events.unbounded_send(()).expect("sent");
            }
            std::future::ready(answer)
        })
        .await;
        assert_eq!(why, "no database for the watch");
        assert_eq!(reads.get(), 2, "once, and once for the change");
    }
}
