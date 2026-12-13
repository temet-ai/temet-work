//! A bounded, non-interactive runtime invocation.

use std::io::{Read, Write};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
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
        let dir = &scratch.0;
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
        for key in std::iter::once(&"PATH").chain(call.keys) {
            if let Some(value) = std::env::var_os(key) {
                cmd.env(key, value);
            }
        }
        for (key, value) in call.env {
            cmd.env(key, value);
        }
        for (name, contents) in call.files {
            let file = dir.join(name);
            std::fs::create_dir_all(file.parent().ok_or(Failure::Exit)?)
                .map_err(|_| Failure::Exit)?;
            std::fs::write(file, contents).map_err(|_| Failure::Exit)?;
        }
        if let Some((var, path)) = call.auth {
            let home = std::env::var_os(var)
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(path)))
                .ok_or(Failure::Exit)?;
            let fresh = dir.join(path);
            std::fs::create_dir_all(&fresh).map_err(|_| Failure::Exit)?;
            cmd.env(var, &fresh);
            if home.join("auth.json").is_file() {
                std::fs::copy(home.join("auth.json"), fresh.join("auth.json"))
                    .map_err(|_| Failure::Exit)?;
            }
        }
        run(cmd, prompt)
    }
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
}
