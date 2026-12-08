//! Runs one command to its end: tmux, or a program run without a terminal.
//! [`Local`] runs it on this machine; [`Recording`] does the same and writes
//! each call down; [`Recorded`] replays such a file and runs nothing.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde_json::{Value, json};

/// One command: its arguments, the program first, with what is added to its
/// environment and what goes to its standard input.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Call {
    /// The program and its arguments, run with no shell.
    pub argv: Vec<String>,
    /// Variables added to its environment.
    pub env: Vec<(String, String)>,
    /// Its standard input; none for an empty one.
    pub stdin: Option<String>,
    /// Whether its environment is cleared first, but for [`KEPT`]: true for
    /// tmux, so the server's own environment never holds the daemon's tokens.
    pub clear_env: bool,
}

/// How a command ended.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ran {
    /// Its exit code; none when a signal ended it.
    pub code: Option<i32>,
    /// What it wrote to standard output.
    pub stdout: String,
    /// What it wrote to standard error.
    pub stderr: String,
}

impl Ran {
    /// Whether it exited 0.
    pub fn ok(&self) -> bool {
        self.code == Some(0)
    }

    /// The first line it wrote to standard error that is not empty.
    pub fn first_error(&self) -> &str {
        self.stderr
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or_default()
    }
}

/// Why a command did not run to its end.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShellError {
    /// The program could not be started: it is not on the `PATH`.
    NotFound(String),
    /// It ran longer than its limit and was ended.
    TimedOut,
    /// Anything else, in a line.
    Other(String),
}

impl std::fmt::Display for ShellError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound(p) => write!(f, "{p} is not on PATH"),
            Self::TimedOut => f.write_str("it did not finish in time"),
            Self::Other(e) => f.write_str(e),
        }
    }
}

/// Runs one command to its end. Calls come from several threads at once.
pub trait Shell: Send + Sync {
    /// Runs `call`, giving it up to `limit`.
    fn run(&self, call: &Call, limit: Duration) -> Result<Ran, ShellError>;
}

/// The variables a command whose environment is cleared keeps.
pub const KEPT: [&str; 11] = [
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "SHELL",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "TERM",
    "TMPDIR",
    "XDG_RUNTIME_DIR",
];

/// Runs commands on this machine.
#[derive(Clone, Copy, Debug, Default)]
pub struct Local;

impl Shell for Local {
    fn run(&self, call: &Call, limit: Duration) -> Result<Ran, ShellError> {
        let program = call
            .argv
            .first()
            .ok_or_else(|| ShellError::Other("no program".into()))?;
        let path = call
            .env
            .iter()
            .rev()
            .find(|(k, _)| k == "PATH")
            .map(|(_, v)| std::ffi::OsString::from(v))
            .or_else(|| std::env::var_os("PATH"))
            .unwrap_or_default();
        let mut cmd = Command::new(located(program, &path));
        cmd.args(&call.argv[1..])
            .stdin(if call.stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if call.clear_env {
            cmd.env_clear();
            for k in KEPT {
                if let Some(v) = std::env::var_os(k) {
                    cmd.env(k, v);
                }
            }
            if std::env::var_os("TERM").is_none() {
                cmd.env("TERM", "xterm-256color");
            }
        }
        cmd.envs(call.env.iter().map(|(k, v)| (k, v)));
        let mut child = cmd.spawn().map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => ShellError::NotFound(program.clone()),
            _ => ShellError::Other(format!("cannot start {program}: {e}")),
        })?;
        if let (Some(text), Some(mut stdin)) = (call.stdin.clone(), child.stdin.take()) {
            std::thread::spawn(move || {
                let _ = stdin.write_all(text.as_bytes());
            });
        }
        let out = drain(child.stdout.take());
        let err = drain(child.stderr.take());
        let pid = i32::try_from(child.id())
            .ok()
            .and_then(rustix::process::Pid::from_raw);
        let (ended, waited) = std::sync::mpsc::channel();
        if let Some(pid) = pid {
            std::thread::spawn(move || {
                let options =
                    rustix::process::WaitIdOptions::EXITED | rustix::process::WaitIdOptions::NOWAIT;
                let gone =
                    rustix::process::waitid(rustix::process::WaitId::Pid(pid), options).is_ok();
                let _ = ended.send(gone);
            });
        }
        if waited.recv_timeout(limit).is_err() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(ShellError::TimedOut);
        }
        let status = child
            .wait()
            .map_err(|e| ShellError::Other(format!("cannot wait for {program}: {e}")))?;
        Ok(Ran {
            code: status.code(),
            stdout: out.join().unwrap_or_default(),
            stderr: err.join().unwrap_or_default(),
        })
    }
}

/// `program` as a path: itself when it names a folder, else the first executable
/// file of that name in `path`'s folders, else itself, which the start then fails to find.
fn located(program: &str, path: &std::ffi::OsStr) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    if program.contains('/') {
        return PathBuf::from(program);
    }
    std::env::split_paths(path)
        .map(|dir| dir.join(program))
        .find(|file| {
            std::fs::metadata(file)
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
        .unwrap_or_else(|| PathBuf::from(program))
}

fn drain<R: Read + Send + 'static>(from: Option<R>) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut r) = from {
            let _ = r.read_to_end(&mut bytes);
        }
        String::from_utf8_lossy(&bytes).into_owned()
    })
}

/// Text in a recording that differs between machines and runs, written as a
/// placeholder: the scripts folder as `{scripts}` and the contract's folder
/// as `{folder}`.
pub type Placeholders = Vec<(String, PathBuf)>;

fn hide(text: &str, places: &Placeholders) -> String {
    places.iter().fold(text.to_string(), |t, (name, path)| {
        t.replace(&path.to_string_lossy().into_owned(), &format!("{{{name}}}"))
    })
}

fn entry(call: &Call, result: &Result<Ran, ShellError>, places: &Placeholders) -> Value {
    let argv: Vec<String> = call.argv.iter().map(|a| hide(a, places)).collect();
    let mut v = json!({"argv": argv, "stdin": call.stdin.as_deref().map(|s| hide(s, places))});
    match result {
        Ok(ran) => {
            v["code"] = json!(ran.code);
            v["stdout"] = json!(hide(&ran.stdout, places));
            v["stderr"] = json!(hide(&ran.stderr, places));
        }
        Err(ShellError::NotFound(p)) => v["not_found"] = json!(p),
        Err(ShellError::TimedOut) => v["timed_out"] = json!(true),
        Err(ShellError::Other(e)) => v["error"] = json!(e),
    }
    v
}

/// [`Local`], writing each call and how it ended to a file, one JSON line
/// each, with the variables of the call's environment left out.
pub struct Recording {
    file: Mutex<std::fs::File>,
    places: Placeholders,
}

impl Recording {
    /// Records into `path`, replacing what was there.
    pub fn to(path: &Path, places: Placeholders) -> std::io::Result<Self> {
        Ok(Self {
            file: Mutex::new(std::fs::File::create(path)?),
            places,
        })
    }
}

impl Shell for Recording {
    fn run(&self, call: &Call, limit: Duration) -> Result<Ran, ShellError> {
        let result = Local.run(call, limit);
        let line = entry(call, &result, &self.places).to_string();
        let mut file = self.file.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = writeln!(file, "{line}");
        result
    }
}

/// Replays a file [`Recording`] wrote, in order: a call must match the next
/// one recorded, by its arguments and standard input, and is answered as that
/// one was. A call that does not match fails, naming both.
pub struct Recorded {
    calls: Mutex<std::collections::VecDeque<Value>>,
    places: Placeholders,
    misses: Arc<Mutex<Vec<String>>>,
}

impl Recorded {
    /// The calls in `text`, one JSON line each.
    pub fn from_text(text: &str, places: Placeholders) -> Self {
        Self {
            calls: Mutex::new(
                text.lines()
                    .filter(|l| !l.trim().is_empty())
                    .filter_map(|l| serde_json::from_str(l).ok())
                    .collect(),
            ),
            places,
            misses: Arc::default(),
        }
    }

    /// The calls that did not match, in words, so a test can say why.
    pub fn misses(&self) -> Arc<Mutex<Vec<String>>> {
        Arc::clone(&self.misses)
    }

    /// How many recorded calls were not made.
    pub fn left(&self) -> usize {
        self.calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    fn show(&self, text: &str) -> String {
        self.places
            .iter()
            .fold(text.to_string(), |t, (name, path)| {
                t.replace(&format!("{{{name}}}"), &path.to_string_lossy())
            })
    }
}

impl Shell for Recorded {
    fn run(&self, call: &Call, _limit: Duration) -> Result<Ran, ShellError> {
        let asked = entry(call, &Ok(Ran::default()), &self.places);
        let next = self
            .calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop_front();
        let Some(next) =
            next.filter(|n| n["argv"] == asked["argv"] && n["stdin"] == asked["stdin"])
        else {
            let miss = format!("called {asked}, recorded next was another call");
            self.misses
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(miss.clone());
            return Err(ShellError::Other(miss));
        };
        let text = |k: &str| self.show(next[k].as_str().unwrap_or_default());
        if let Some(p) = next["not_found"].as_str() {
            return Err(ShellError::NotFound(p.to_string()));
        }
        if next["timed_out"].as_bool() == Some(true) {
            return Err(ShellError::TimedOut);
        }
        if let Some(e) = next["error"].as_str() {
            return Err(ShellError::Other(e.to_string()));
        }
        Ok(Ran {
            code: next["code"].as_i64().and_then(|c| i32::try_from(c).ok()),
            stdout: text("stdout"),
            stderr: text("stderr"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(argv: &[&str]) -> Call {
        Call {
            argv: argv.iter().map(|a| a.to_string()).collect(),
            ..Call::default()
        }
    }

    #[test]
    fn local_runs_a_program_with_its_input_and_says_how_it_ended() {
        let mut c = call(&["sh", "-c", "cat; echo oops >&2; exit 3"]);
        c.stdin = Some("Sam Vimes".into());
        let ran = Local.run(&c, Duration::from_secs(5)).expect("ran");
        assert_eq!(
            (ran.code, ran.stdout.as_str(), ran.first_error()),
            (Some(3), "Sam Vimes", "oops")
        );
    }

    #[test]
    fn local_clears_the_environment_but_for_the_kept_variables_and_its_own() {
        let mut c = call(&[
            "sh",
            "-c",
            "echo \"[$GITHUB_TOKEN][$WATCH][${HOME:+home}]\"",
        ]);
        c.clear_env = true;
        c.env = vec![("WATCH".into(), "night".into())];
        let ran = Local.run(&c, Duration::from_secs(5)).expect("ran");
        assert_eq!(ran.stdout.trim(), "[][night][home]");
    }

    #[test]
    fn a_program_on_the_path_is_started_by_its_full_path() {
        let path = std::env::var_os("PATH").expect("a path");
        let sh = located("sh", &path);
        assert!(sh.is_absolute() && sh.ends_with("sh"), "{}", sh.display());
        assert_eq!(located("./watch", &path), PathBuf::from("./watch"));
        assert_eq!(
            located("no-such-clacks-tower", &path),
            PathBuf::from("no-such-clacks-tower")
        );
    }

    #[test]
    fn local_ends_a_program_past_its_limit_and_names_one_not_on_the_path() {
        assert_eq!(
            Local.run(&call(&["sleep", "5"]), Duration::from_millis(50)),
            Err(ShellError::TimedOut)
        );
        assert_eq!(
            Local.run(&call(&["no-such-clacks-tower"]), Duration::from_secs(1)),
            Err(ShellError::NotFound("no-such-clacks-tower".into()))
        );
    }

    #[test]
    fn a_recording_replays_in_order_with_its_placeholders_and_refuses_another_call() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../target/tmp")
            .join(format!("tmux-shell-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let file = dir.join("rec.jsonl");
        let places = vec![("scripts".to_string(), dir.clone())];
        let rec = Recording::to(&file, places.clone()).expect("file");
        let echo = call(&["echo", &dir.join("a.sh").to_string_lossy()]);
        rec.run(&echo, Duration::from_secs(5)).expect("ran");
        drop(rec);
        let text = std::fs::read_to_string(&file).expect("read");
        assert!(text.contains("{scripts}/a.sh"), "{text}");
        let elsewhere = vec![("scripts".to_string(), PathBuf::from("/srv/elsewhere"))];
        let replay = Recorded::from_text(&text, elsewhere);
        let moved = call(&["echo", "/srv/elsewhere/a.sh"]);
        let ran = replay
            .run(&moved, Duration::from_secs(1))
            .expect("replayed");
        assert_eq!(ran.stdout.trim(), "/srv/elsewhere/a.sh");
        assert!(replay.run(&moved, Duration::from_secs(1)).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
