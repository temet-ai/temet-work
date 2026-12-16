//! A save of the machine file while the daemon runs: a file in the old shape, and one
//! naming a value that is not true of this machine, are each refused and listed as a
//! problem, and the last good file's values stay.

use crate::each;
use crate::with_database;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Command as Run;
use std::time::{Duration, Instant};

use temet_work::daemon::{Daemon, now_ms};
use temet_work::socket::{self, Reply};
use temet_work_core::{Command, Host, Request, View, World};

/// A test's own folder, removed when the test ends: on tmpfs (`/dev/shm`)
/// where the machine has it, as git waits on a busy disk, else in a [`short_dir::ShortDir`].
struct Dir(PathBuf, Option<short_dir::ShortDir>);

use crate::short_dir;

impl std::ops::Deref for Dir {
    type Target = PathBuf;
    fn deref(&self) -> &PathBuf {
        &self.0
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
        self.1.take();
    }
}

fn dir(name: &str) -> Dir {
    let shm = Path::new("/dev/shm");
    if !shm.is_dir() {
        let short = short_dir::ShortDir::new();
        let dir = short.path().join(name);
        std::fs::create_dir(&dir).expect("test folder");
        return Dir(dir, Some(short));
    }
    let dir = shm.join(format!("temet-work-saves-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("test folder");
    Dir(dir, None)
}

/// A checkout of `ankh-morpork/watch` at `at`: a git folder whose origin is the
/// code host's address.
fn checkout(at: &Path) {
    for args in [
        vec!["init", "--quiet", at.to_str().unwrap()],
        vec![
            "-C",
            at.to_str().unwrap(),
            "remote",
            "add",
            "origin",
            "https://github.com/ankh-morpork/watch.git",
        ],
    ] {
        assert!(Run::new("git").args(&args).status().expect("git").success());
    }
}

/// The machine file with the project `watch` at `path`.
fn file(path: &Path) -> String {
    format!(
        "[[project]]\nid = \"watch\"\nrepo = \"github:ankh-morpork/watch\"\npath = \"{}\"\n",
        path.display()
    )
}

/// Save the complete replacement, as an editor that renames its temporary file
/// does. The watch's initial read must not see the empty file between truncate
/// and write: that is a valid configuration which removes every project.
fn save(path: &Path, text: &str) {
    let pending = path.with_extension("pending");
    std::fs::write(&pending, text).expect("write replacement");
    std::fs::rename(pending, path).expect("save replacement");
}

/// The daemon on `config`, held to this machine, answering at `at`.
fn start(at: &Path, config: &Path, text: &str) {
    let mut host = Host::new(
        World {
            worktrees: Some(config.with_file_name("worktrees")),
            ..World::default()
        },
        Vec::new(),
    );
    temet_work::config::prepare(host.world(), config, text)
        .expect("the good file")
        .apply(&mut host, config, now_ms())
        .expect("applied");
    let mut daemon = Daemon::new(host, temet_work::Keep::nothing(), now_ms);
    daemon.view_every(0);
    daemon.check_here(true);
    daemon
        .watch_config(config.to_path_buf(), text.to_string())
        .expect("watched");
    let listener = socket::bind(at).expect("bind");
    daemon.take_requests(socket::listen_on_with(
        listener,
        daemon.views(),
        std::path::Path::new("/nonexistent/temet-work/person-token"),
    ));
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_time()
            .build()
            .expect("runtime");
        let _ = runtime.block_on(daemon.run());
    });
}

/// The views the daemon at `at` sends, from now on.
fn follow(at: &Path) -> BufReader<UnixStream> {
    let stream = UnixStream::connect(at).expect("connect");
    let mut writer = stream.try_clone().expect("clone");
    let line = serde_json::to_string(&Request::new(None, Command::Watch)).expect("json");
    writeln!(writer, "{line}").expect("send");
    BufReader::new(stream)
}

/// The first view within 5 s whose problems hold `said`.
fn view_saying(follower: &mut BufReader<UnixStream>, said: &str) -> View {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let wait = deadline.saturating_duration_since(Instant::now());
        assert!(!wait.is_zero(), "no view said {said}");
        follower
            .get_ref()
            .set_read_timeout(Some(wait))
            .expect("timeout");
        let mut line = String::new();
        if follower.read_line(&mut line).unwrap_or(0) == 0 {
            continue;
        }
        if let Ok(Reply::View { view }) = serde_json::from_str::<Reply>(&line)
            && (view.problems.values().any(|p| p.contains(said))
                || view
                    .machines
                    .iter()
                    .any(|m| format!("{} sessions {:?}", m.name, m.slots) == said))
        {
            return view;
        }
    }
}

fn a_saved_old_file_or_one_untrue_here_is_refused_and_the_last_good_one_stays() {
    let dir = dir("refused");
    let watch = dir.join("watch");
    checkout(&watch);
    let watch = watch.canonicalize().expect("canonical checkout path");
    let config = dir.join("config.toml");
    let good = file(&watch.canonicalize().expect("checkout path"));
    std::fs::write(&config, &good).expect("write");
    let at = dir.join("d.sock");
    start(&at, &config, &good);
    let mut follower = follow(&at);
    for (setting, n) in [("slots", 3), ("sessions", 4)] {
        save(
            &config,
            &format!(
                "{good}\n[[machine]]\nid='local'\n{setting}={n}\ncommands=1\naccept=['watch']\n"
            ),
        );
        let view = view_saying(&mut follower, &format!("local sessions Some({n})"));
        let m = view.machines.iter().find(|m| m.name.0 == "local").unwrap();
        assert_eq!(m.commands, Some(1));
        assert_eq!(m.accept, Some(vec!["watch".into()]));
    }
    save(
        &config,
        "[[project]]\nid = \"watch\"\ntracker = \"github\"\nname = \"ankh-morpork/watch\"\n",
    );
    let view = view_saying(&mut follower, "before temet-work#271");
    assert!(view.machines.iter().any(|m| m.slots == Some(4)));
    let said: Vec<&String> = view.problems.values().collect();
    assert!(
        said.iter()
            .any(|p| p.contains("the daemon keeps the file it last read")),
        "{said:?}"
    );
    assert!(
        view.projects.iter().any(|p| p.id.0 == "watch"),
        "the good file's project stays"
    );
    save(&config, &file(&dir.join("gone")));
    let view = view_saying(&mut follower, "not true of this machine");
    assert!(
        view.problems
            .values()
            .any(|p| p.contains("gone is not there")),
        "{:?}",
        view.problems
    );
    assert!(view.projects.iter().any(|p| p.id.0 == "watch"));
}

fn the_start_refuses_a_value_untrue_here_naming_each() {
    let dir = dir("start");
    let config = dir.join("config.toml");
    std::fs::write(
        &config,
        format!(
            "{}\n[[project]]\nid = \"klatch\"\nrepo = \"github:klatch/klatch\"\npath = \"{}\"\n",
            file(&dir.join("gone")),
            dir.join("also-gone").display()
        ),
    )
    .expect("write");
    let out = Run::new(env!("CARGO_BIN_EXE_temet-workd"))
        .args(["--once", "--config"])
        .arg(&config)
        .arg("--log")
        .arg(dir.join("events.jsonl"))
        .env("TEMET_WORK_SANDBOX", "1")
        .env(temet_work::check::CHECK_HERE, "1")
        .output()
        .expect("runs");
    assert!(!out.status.success(), "{out:?}");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("not true of this machine"), "{said}");
    assert!(
        said.contains("gone is not there") && said.contains("also-gone is not there"),
        "both named: {said}"
    );
    assert!(!dir.join("events.jsonl").exists(), "nothing is logged");
}

fn check_exits_1_naming_what_is_untrue_0_when_nothing_is_and_2_on_a_wrong_line() {
    use std::os::unix::fs::PermissionsExt;
    use with_database::{Database, with_store};

    let dir = short_dir::ShortDir::new();
    let config = dir.join("config.toml");
    let db = Database::new();
    let tmux = dir.join("tmux");
    std::fs::write(
        &tmux,
        "#!/bin/sh\n[ \"$5\" = -V ] || exit 1\necho 'tmux 3.5'\n",
    )
    .expect("stub");
    std::fs::set_permissions(&tmux, std::fs::Permissions::from_mode(0o700)).expect("executable");
    let check = |args: &[&str]| {
        db.on(&mut Run::new(env!("CARGO_BIN_EXE_temet-work")))
            .args(args)
            .env("PATH", dir.path())
            .env("TEMET_WORK_SANDBOX", "1")
            .output()
            .expect("runs")
    };
    let conf = config.to_str().unwrap();
    std::fs::write(&config, file(&dir.join("gone"))).expect("write");
    let out = check(&["check", "--config", conf]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stdout).contains("gone is not there"));
    std::fs::write(&config, with_store("[settings]\nrunner = \"tmux\"")).expect("write");
    let out = check(&["check", "--config", conf]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stdout).contains("Every value is true of this machine."));
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        said.contains("Runner tmux: ready") && said.contains("Database: ready"),
        "{said}"
    );
    db.forget_migrations();
    let out = check(&["check", "--config", conf]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        said.contains(&format!(
            "Database: missing {}. Run temet-workd migrate --config {conf}",
            postgres::store::migrate::MIGRATIONS[0].file
        )),
        "{said}"
    );
    assert!(!said.contains(db.url()));
    assert_eq!(check(&["check", "--settings"]).status.code(), Some(2));
    std::fs::remove_file(&config).expect("remove config");
    assert_eq!(check(&["check", "--config", conf]).status.code(), Some(2));
}

#[test]
fn a_value_untrue_here_is_refused_where_it_is_saved_started_or_checked() {
    each::cases!(
        a_saved_old_file_or_one_untrue_here_is_refused_and_the_last_good_one_stays,
        the_start_refuses_a_value_untrue_here_naming_each,
        check_exits_1_naming_what_is_untrue_0_when_nothing_is_and_2_on_a_wrong_line,
    );
}
