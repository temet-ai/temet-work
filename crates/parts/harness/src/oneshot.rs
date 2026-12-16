//! A bounded, non-interactive runtime invocation.

use std::cell::RefCell;
use std::ffi::OsString;
use std::io::{Read, Write};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use temet_work_world::summary::{Failed, Request, START_WINDOW_MS};
use temet_work_world::transcript::first_line;

use crate::{Failure, Harness};

/// How much of a program's standard error is kept.
const ERRORS: usize = 8 * 1024;
/// The longest wait for standard error to end once its program has.
const ERRORS_WAIT: Duration = Duration::from_millis(500);

pub(crate) struct Answer(pub Box<Request>, pub Result<String, Failed>);

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub struct CommandLine<'a> {
    pub program: &'a str,
    pub args: &'a [&'a str],
    pub keys: &'a [&'a str],
    pub files: &'a [(&'a str, &'a str)],
    pub env: &'a [(&'a str, &'a str)],
    pub auth: Option<(&'a str, &'a str)>,
    /// A variable set to a new empty folder inside the call's private folder.
    pub fresh: Option<&'a str>,
    /// A variable to set and the daemon's variable it is set from, empty when the
    /// daemon has none.
    pub login: Option<(&'a str, &'a str)>,
}

impl<'a> CommandLine<'a> {
    pub fn new(program: &'a str, args: &'a [&'a str]) -> Self {
        Self {
            program,
            args,
            keys: &[],
            files: &[],
            env: &[],
            auth: None,
            fresh: None,
            login: None,
        }
    }
}

pub trait Execute {
    fn execute(&self, call: CommandLine<'_>, prompt: &str) -> Result<String, Failure>;
}

pub fn json(line: &str) -> Result<serde_json::Value, Failure> {
    serde_json::from_str(line).map_err(|_| Failure::Invalid)
}

pub struct Process;

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Execute for Process {
    fn execute(&self, call: CommandLine<'_>, prompt: &str) -> Result<String, Failure> {
        execute(call, prompt).map_err(|broken| broken.why)
    }
}

/// How far the program of a call that gave no answer got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum End {
    NotStarted,
    ExitedWithFailure,
    Other,
}

/// A call that gave no answer, with the first lines its program wrote.
#[derive(Clone, Debug)]
pub(crate) struct Broken {
    why: Failure,
    said: String,
    end: End,
}

impl Broken {
    fn not_started(program: &str, why: impl std::fmt::Display) -> Self {
        Self {
            why: Failure::Exit,
            said: format!("cannot start {program}: {why}"),
            end: End::NotStarted,
        }
    }
}

/// Runs a call's program, unless this is a sandbox, where nothing is run.
pub(crate) fn execute(call: CommandLine<'_>, prompt: &str) -> Result<String, Broken> {
    if std::env::var_os("TEMET_WORK_SANDBOX").is_some_and(|s| !s.is_empty()) {
        return Err(Broken {
            why: Failure::NotOffered,
            said: String::new(),
            end: End::Other,
        });
    }
    start(call, prompt)
}

fn start(call: CommandLine<'_>, prompt: &str) -> Result<String, Broken> {
    let dir = std::env::temp_dir().join(format!("summary-{}-{}", std::process::id(), now_ms()));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&dir)
        .map_err(|e| Broken::not_started(call.program, e))?;
    let scratch = Scratch(dir);
    let cmd = command(&call, &scratch.0, |key| std::env::var_os(key))
        .map_err(|_| Broken::not_started(call.program, "its files could not be prepared"))?;
    run(cmd, call.program, prompt)
}

/// The sign-in file `call` copies into its private folder, whether or not it is there.
fn sign_in_file(
    (var, path): (&str, &str),
    get: impl Fn(&str) -> Option<OsString>,
) -> Option<PathBuf> {
    get(var)
        .map(PathBuf::from)
        .or_else(|| get("HOME").map(|p| PathBuf::from(p).join(path)))
        .map(|home| home.join("auth.json"))
}

/// Whether the daemon hands `call` a key or a sign-in file, which a runtime's sign-in
/// check may not count.
fn hands_a_sign_in(call: &CommandLine<'_>, get: impl Fn(&str) -> Option<OsString>) -> bool {
    call.keys
        .iter()
        .filter(|key| !matches!(**key, "HOME" | "USER"))
        .any(|key| get(key).is_some_and(|v| !v.is_empty()))
        || call
            .auth
            .and_then(|auth| sign_in_file(auth, &get))
            .is_some_and(|file| file.is_file())
}

/// Runs calls with `start` and keeps how the last one failed, and whether it was handed
/// a sign-in.
struct Recorded<F> {
    start: F,
    last: RefCell<Option<(Broken, bool)>>,
}

impl<F: Fn(CommandLine<'_>, &str) -> Result<String, Broken>> Execute for Recorded<F> {
    fn execute(&self, call: CommandLine<'_>, prompt: &str) -> Result<String, Failure> {
        let handed = hands_a_sign_in(&call, |key| std::env::var_os(key));
        let result = (self.start)(call, prompt);
        self.last
            .replace(result.as_ref().err().map(|broken| (broken.clone(), handed)));
        result.map_err(|broken| broken.why)
    }
}

/// Asks `runtime` for a summary at `now`, its programs run by `start`. A failure says
/// what its program wrote and whether the call is known not to have reached the model.
pub(crate) fn ask(
    runtime: &dyn Harness,
    call: &Request,
    now: u64,
    start: impl Fn(CommandLine<'_>, &str) -> Result<String, Broken>,
) -> Result<String, Failed> {
    if now > call.reservation.started_ms.saturating_add(START_WINDOW_MS) {
        return Err(Failed {
            unsent: true,
            ..Failure::Lost.into()
        });
    }
    let run = Recorded {
        start,
        last: RefCell::default(),
    };
    let result = runtime.one_shot(&call.model, &call.prompt, &run);
    result.map_err(|why| match run.last.into_inner() {
        None => why.into(),
        Some((broken, handed)) => Failed {
            why,
            said: Some(broken.said),
            unsent: match broken.end {
                End::NotStarted => true,
                End::ExitedWithFailure => {
                    runtime.signed_in().is_ok_and(|s| !s.signed_in) && !handed
                }
                End::Other => false,
            },
        },
    })
}

/// The daemon's proxy variables every call is given.
const PROXY: [&str; 3] = ["HTTPS_PROXY", "NO_PROXY", "NODE_EXTRA_CA_CERTS"];

/// The program `call` starts in its private folder `dir`, with no variable of the
/// daemon's environment, which `get` reads, beyond those named here and in `call`.
pub fn command(
    call: &CommandLine<'_>,
    dir: &Path,
    get: impl Fn(&str) -> Option<OsString>,
) -> Result<Command, Failure> {
    let mut cmd = Command::new(call.program);
    cmd.current_dir(dir)
        .env_clear()
        .env("HOME", dir)
        .env("TMPDIR", dir)
        .args(call.args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    for key in PROXY {
        if let Some(value) = get(key).filter(|v| !v.is_empty()) {
            cmd.env(key, value);
        }
    }
    for key in std::iter::once(&"PATH").chain(call.keys) {
        if let Some(value) = get(key) {
            cmd.env(key, value);
        }
    }
    for (key, value) in call.env {
        cmd.env(key, value);
    }
    for (name, contents) in call.files {
        let file = dir.join(name);
        std::fs::create_dir_all(file.parent().ok_or(Failure::Exit)?).map_err(|_| Failure::Exit)?;
        std::fs::write(file, contents).map_err(|_| Failure::Exit)?;
    }
    if let Some((var, path)) = call.auth {
        let file = sign_in_file((var, path), &get).ok_or(Failure::Exit)?;
        let fresh = dir.join(path);
        std::fs::create_dir_all(&fresh).map_err(|_| Failure::Exit)?;
        cmd.env(var, &fresh);
        if file.is_file() {
            std::fs::copy(file, fresh.join("auth.json")).map_err(|_| Failure::Exit)?;
        }
    }
    if let Some(var) = call.fresh {
        let fresh = dir.join("fresh");
        std::fs::create_dir(&fresh).map_err(|_| Failure::Exit)?;
        cmd.env(var, fresh);
    }
    if let Some((var, from)) = call.login {
        cmd.env(var, get(from).unwrap_or_default());
    }
    Ok(cmd)
}

/// `bytes` as text. A stray byte from 0x80 to 0x9F is the control character it is on an
/// 8-bit terminal, and any other malformed part is U+FFFD.
fn decoded(bytes: &[u8]) -> String {
    let mut text = String::new();
    for chunk in bytes.utf8_chunks() {
        text.push_str(chunk.valid());
        match chunk.invalid() {
            [] => {}
            [byte @ 0x80..=0x9f] => text.push(char::from(*byte)),
            _ => text.push(char::REPLACEMENT_CHARACTER),
        }
    }
    text
}

/// Keeps the first [`ERRORS`] bytes written to it and takes the rest.
#[derive(Clone, Default)]
struct Kept(Arc<Mutex<Vec<u8>>>);

impl Kept {
    fn first_line(&self) -> String {
        let bytes = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        first_line(&decoded(&bytes))
    }
}

impl Write for Kept {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let room = ERRORS.saturating_sub(kept.len()).min(bytes.len());
        kept.extend_from_slice(&bytes[..room]);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn run(mut cmd: Command, program: &str, prompt: &str) -> Result<String, Broken> {
    let mut child = cmd.spawn().map_err(|e| Broken::not_started(program, e))?;
    let mut stdin = child.stdin.take().expect("piped input");
    let stdout = child.stdout.take().expect("piped output");
    let mut stderr = child.stderr.take().expect("piped errors");
    let errors = Kept::default();
    let (errors_open, errors_ended) = std::sync::mpsc::channel::<()>();
    let mut kept = errors.clone();
    std::thread::spawn(move || {
        let _ = std::io::copy(&mut stderr, &mut kept);
        drop(errors_open);
    });
    let prompt = prompt.to_owned();
    let start = Instant::now();
    let timeout = Duration::from_secs(30);
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = stdin.write_all(prompt.as_bytes());
    });
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let result = stdout
            .take(65537)
            .read_to_end(&mut bytes)
            .map_err(|_| Failure::Exit)
            .and_then(|n| {
                if n > 65536 {
                    Err(Failure::Invalid)
                } else {
                    String::from_utf8(bytes).map_err(|_| Failure::Invalid)
                }
            });
        let _ = tx.send(result);
    });
    let mut output = String::new();
    let result = rx
        .recv_timeout(timeout)
        .map_err(|_| Failure::Timeout)
        .and_then(|v| v)
        .and_then(|text| {
            output = text;
            wait_for_exit(
                || {
                    child
                        .try_wait()
                        .map(|s| s.map(|status| status.success()))
                        .map_err(|_| Failure::Exit)
                },
                || start.elapsed() >= timeout,
                || std::thread::sleep(Duration::from_millis(10)),
            )
        });
    let Err(why) = result else {
        return Ok(output);
    };
    let status = child.try_wait().ok().flatten();
    if status.is_none() {
        let _ = Command::new("/bin/kill")
            .args(["-KILL", "--", &format!("-{}", child.id())])
            .status();
        let _ = child.kill();
        let _ = child.wait();
    }
    let exited = why == Failure::Exit && status.is_some_and(|s| !s.success());
    if exited {
        let _ = errors_ended.recv_timeout(ERRORS_WAIT);
    }
    let mut lines = vec![errors.first_line()];
    if exited {
        lines.push(first_line(&output));
    }
    lines.retain(|line| !line.is_empty());
    Err(Broken {
        why,
        said: lines.join("; "),
        end: if exited {
            End::ExitedWithFailure
        } else {
            End::Other
        },
    })
}

fn wait_for_exit(
    mut status: impl FnMut() -> Result<Option<bool>, Failure>,
    expired: impl Fn() -> bool,
    mut sleep: impl FnMut(),
) -> Result<(), Failure> {
    loop {
        match status()? {
            Some(true) => return Ok(()),
            Some(false) => return Err(Failure::Exit),
            None if expired() => return Err(Failure::Timeout),
            None => sleep(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn waits_only_until_exit_or_deadline() {
        for (end, expected) in [
            (Some(true), Ok(())),
            (Some(false), Err(Failure::Exit)),
            (None, Err(Failure::Timeout)),
        ] {
            let calls = std::cell::Cell::new(0);
            let mut sleeps = 0;
            let result = wait_for_exit(
                || {
                    calls.set(calls.get() + 1);
                    Ok(if calls.get() == 2 { end } else { None })
                },
                || calls.get() == 2,
                || sleeps += 1,
            );
            assert_eq!((result, calls.get(), sleeps), (expected, 2, 1), "{end:?}");
        }
    }

    /// A runtime whose one-shot call runs `program` with a script.
    struct Scripted<'a> {
        program: &'a str,
        script: &'a str,
        keys: &'a [&'a str],
        signed_in: Result<bool, ()>,
        checks: std::sync::atomic::AtomicUsize,
    }

    impl Harness for Scripted<'_> {
        fn id(&self) -> &'static str {
            "scripted"
        }
        fn program(&self, brief: &crate::Brief) -> crate::Program {
            crate::FakeHarness.program(brief)
        }
        fn one_shot(&self, _: &str, prompt: &str, run: &dyn Execute) -> Result<String, Failure> {
            let args = ["-c", self.script];
            let call = CommandLine {
                keys: self.keys,
                ..CommandLine::new(self.program, &args)
            };
            run.execute(call, prompt)
        }
        fn signed_in(&self) -> Result<crate::SignIn, String> {
            self.checks
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            match self.signed_in {
                Ok(true) => Ok(crate::SignIn::yes()),
                Ok(false) => Ok(crate::SignIn::no("no badge")),
                Err(()) => Err("cannot ask".into()),
            }
        }
    }

    #[test]
    fn a_failed_call_says_why() {
        let call = Request {
            reservation: temet_work_core::summary::Reservation {
                issue: crate::IssueId::new("ankh", "1"),
                fingerprint: "clock".into(),
                started_ms: 1,
                retry: false,
            },
            runtime: "scripted".into(),
            model: "imp".into(),
            prompt: "Who winds the clock?".into(),
            stages: vec![],
        };
        let ended = |why, unsent, said: Option<&str>| {
            Err(Failed {
                why,
                said: said.map(str::to_owned),
                unsent,
            })
        };
        let exited = |unsent, said| ended(Failure::Exit, unsent, Some(said));
        let flood =
            "echo 'No key' >&2; head -c 200000 /dev/zero | tr '\\0' x >&2; echo Late; exit 1";
        for (case, script, signed_in, expected, checks) in [
            (
                "answered",
                "echo hm >&2; cat",
                Ok(false),
                Ok(call.prompt.clone()),
                0,
            ),
            (
                "errors",
                "echo; echo 'No key' >&2; echo more >&2; exit 1",
                Ok(false),
                exited(true, "No key"),
                1,
            ),
            (
                "output",
                "echo ' Not logged in'; echo more; exit 1",
                Ok(false),
                exited(true, "Not logged in"),
                1,
            ),
            (
                "both",
                "echo Who; echo 'No key' >&2; exit 2",
                Ok(true),
                exited(false, "No key; Who"),
                1,
            ),
            ("neither", "exit 1", Err(()), exited(false, ""), 1),
            (
                "more than a pipe holds",
                flood,
                Ok(true),
                exited(false, "No key; Late"),
                1,
            ),
            (
                "errors left open",
                "echo 'No key' >&2; sleep 2 >/dev/null & exit 1",
                Ok(true),
                exited(false, "No key"),
                1,
            ),
        ] {
            let runtime = Scripted {
                program: "/bin/sh",
                script,
                keys: &["HOME", "USER", "WATCH_KEY_NOT_SET"],
                signed_in,
                checks: Default::default(),
            };
            let began = Instant::now();
            assert_eq!(ask(&runtime, &call, 1, start), expected, "{case}");
            assert!(began.elapsed() < Duration::from_secs(2), "{case}");
            assert_eq!(runtime.checks.into_inner(), checks, "{case}");
        }
        let token = format!("ghp_{}", "b".repeat(36));
        let masked = "[redacted:github]";
        for (bytes, expected) in [
            ([b"key\x9b1;31m", token.as_bytes()], format!("key{masked}")),
            ([b"key\x1bc", token.as_bytes()], format!("keyc{masked}")),
            (
                [b"key\xff", token.as_bytes()],
                format!("key\u{fffd}{token}"),
            ),
            (
                ["caf\u{e9} \u{15b} \u{203a} ".as_bytes(), b"\xe2\x9bmore"],
                "caf\u{e9} \u{15b} \u{203a} \u{fffd}more".into(),
            ),
        ] {
            let mut kept = Kept::default();
            kept.write_all(&bytes.concat()).unwrap();
            assert_eq!(kept.first_line(), expected, "{bytes:?}");
        }
        let keyed = Scripted {
            program: "/bin/sh",
            script: "echo overloaded; exit 1",
            keys: &["PATH"],
            signed_in: Ok(false),
            checks: Default::default(),
        };
        assert_eq!(
            ask(&keyed, &call, 1, start),
            exited(false, "overloaded"),
            "a key the sign-in check does not see"
        );
        assert_eq!(keyed.checks.into_inner(), 1);
        let absent = Scripted {
            program: "/watch/none",
            script: "",
            keys: &[],
            signed_in: Ok(false),
            checks: Default::default(),
        };
        let unstarted = ask(&absent, &call, 1, start).unwrap_err();
        assert!(unstarted.unsent);
        let said = unstarted.said.unwrap();
        assert!(
            said.starts_with("cannot start /watch/none: No such file"),
            "{said}"
        );
        let slow = |_: CommandLine<'_>, _: &str| {
            Err(Broken {
                why: Failure::Timeout,
                said: "Winding".into(),
                end: End::Other,
            })
        };
        assert_eq!(
            ask(&absent, &call, START_WINDOW_MS + 1, slow),
            ended(Failure::Timeout, false, Some("Winding"))
        );
        assert_eq!(
            ask(&absent, &call, START_WINDOW_MS + 2, |_, _| unreachable!()),
            ended(Failure::Lost, true, None)
        );
        assert_eq!(absent.checks.into_inner(), 0);
    }

    #[test]
    fn every_call_keeps_the_proxy_and_a_fresh_home() {
        let root = std::env::current_exe()
            .unwrap()
            .with_file_name(format!("one-shot-{}", std::process::id()));
        let scratch = Scratch(root);
        let home = scratch.0.join("vimes");
        std::fs::create_dir_all(home.join(".codex")).unwrap();
        std::fs::write(home.join(".codex/auth.json"), "badge").unwrap();
        let home = home.to_str().unwrap();
        let proxied = [
            ("HTTPS_PROXY", "http://proxy.example.com"),
            ("NO_PROXY", "watch.example.com"),
            ("NODE_EXTRA_CA_CERTS", "/watch/ca.pem"),
        ];
        let rest = [
            ("PATH", "/watch/bin"),
            ("HOME", home),
            ("USER", "vimes"),
            ("GITHUB_TOKEN", "t"),
            ("GH_TOKEN", "t"),
            ("CLAUDE_CONFIG_DIR", "/watch/claude"),
            ("WATCH_KEY", "k"),
        ];
        let line = CommandLine::new("watch", &["run"]);
        let cases = [
            (
                "codex",
                CommandLine {
                    keys: &["WATCH_KEY", "ABSENT_KEY"],
                    auth: Some(("CODEX_HOME", ".codex")),
                    ..line
                },
                vec![("WATCH_KEY", "k"), ("CODEX_HOME", "DIR/.codex")],
                Some((".codex/auth.json", "badge")),
            ),
            (
                "gemini",
                CommandLine {
                    keys: &["WATCH_KEY"],
                    files: &[(".gemini/settings.json", "{}")],
                    ..line
                },
                vec![("WATCH_KEY", "k")],
                Some((".gemini/settings.json", "{}")),
            ),
            (
                "opencode",
                CommandLine {
                    keys: &["WATCH_KEY"],
                    env: &[("WATCH_CONFIG", "deny")],
                    ..line
                },
                vec![("WATCH_KEY", "k"), ("WATCH_CONFIG", "deny")],
                None,
            ),
        ];
        let file = Some(("WATCH_HOME", ".codex"));
        for (keys, auth, value, handed) in [
            (&["HOME", "USER"][..], None, "k", false),
            (&["HOME", "WATCH_KEY"], None, "k", true),
            (&["WATCH_KEY"], None, "", false),
            (&["WATCH_KEY"], file, "", true),
            (&[], Some(("HOME", ".codex")), "", false),
        ] {
            let call = CommandLine { keys, auth, ..line };
            let get = |key: &str| match key {
                "HOME" => Some(home.into()),
                "WATCH_KEY" => Some(value.into()),
                _ => None,
            };
            assert_eq!(hands_a_sign_in(&call, get), handed, "{keys:?}, {auth:?}");
        }
        for (name, call, own, file) in cases {
            for (proxy, kept) in [("set", &proxied[..]), ("empty", &[]), ("unset", &[])] {
                let dir = scratch.0.join(format!("{name}-{proxy}"));
                std::fs::create_dir(&dir).unwrap();
                let cmd = command(&call, &dir, |key| {
                    let given = proxied.iter().find(|(k, _)| *k == key);
                    match (given, proxy) {
                        (Some((_, v)), "set") => Some(v.into()),
                        (Some(_), "empty") => Some("".into()),
                        _ => rest.iter().find(|(k, _)| *k == key).map(|(_, v)| v.into()),
                    }
                })
                .unwrap();
                let at = dir.to_str().unwrap();
                let expected: std::collections::BTreeMap<_, _> =
                    [("HOME", "DIR"), ("TMPDIR", "DIR"), ("PATH", "/watch/bin")]
                        .iter()
                        .chain(kept)
                        .chain(&own)
                        .map(|(k, v)| (OsString::from(k), OsString::from(v.replace("DIR", at))))
                        .collect();
                let built = cmd
                    .get_envs()
                    .map(|(k, v)| (k.to_owned(), v.unwrap().to_owned()))
                    .collect();
                assert_eq!(expected, built, "{name}, proxy {proxy}");
                if let Some((path, text)) = file {
                    assert_eq!(std::fs::read_to_string(dir.join(path)).unwrap(), text);
                }
            }
        }
    }
}
