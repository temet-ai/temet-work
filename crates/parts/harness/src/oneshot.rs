//! A bounded, non-interactive runtime invocation.

use std::ffi::OsString;
use std::io::{Read, Write};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::Failure;

pub(crate) struct Answer(
    pub Box<temet_work_core::summary::Request>,
    pub Result<String, Failure>,
);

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
        if std::env::var_os("TEMET_WORK_SANDBOX").is_some_and(|s| !s.is_empty()) {
            return Err(Failure::NotOffered);
        }
        let dir = std::env::temp_dir().join(format!("summary-{}-{}", std::process::id(), now_ms()));
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .map_err(|_| Failure::Exit)?;
        let scratch = Scratch(dir);
        let cmd = command(&call, &scratch.0, |key| std::env::var_os(key))?;
        run(cmd, prompt)
    }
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
        .stderr(Stdio::null())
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
        let home = get(var)
            .map(PathBuf::from)
            .or_else(|| get("HOME").map(|p| PathBuf::from(p).join(path)))
            .ok_or(Failure::Exit)?;
        let fresh = dir.join(path);
        std::fs::create_dir_all(&fresh).map_err(|_| Failure::Exit)?;
        cmd.env(var, &fresh);
        if home.join("auth.json").is_file() {
            std::fs::copy(home.join("auth.json"), fresh.join("auth.json"))
                .map_err(|_| Failure::Exit)?;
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

fn run(mut cmd: Command, prompt: &str) -> Result<String, Failure> {
    let mut child = cmd.spawn().map_err(|_| Failure::Exit)?;
    let mut stdin = child.stdin.take().expect("piped input");
    let stdout = child.stdout.take().expect("piped output");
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
    let result = rx
        .recv_timeout(timeout)
        .map_err(|_| Failure::Timeout)
        .and_then(|v| v)
        .and_then(|text| {
            wait_for_exit(
                || {
                    child
                        .try_wait()
                        .map(|s| s.map(|status| status.success()))
                        .map_err(|_| Failure::Exit)
                },
                || start.elapsed() >= timeout,
                || std::thread::sleep(Duration::from_millis(10)),
            )?;
            Ok(text)
        });
    if result.is_err() && !matches!(child.try_wait(), Ok(Some(_))) {
        let _ = Command::new("/bin/kill")
            .args(["-KILL", "--", &format!("-{}", child.id())])
            .status();
        let _ = child.kill();
        let _ = child.wait();
    }
    result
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
