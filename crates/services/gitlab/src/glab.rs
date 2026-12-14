//! Running `glab`, for the code host and the tracker alike: running it, naming a
//! project in an API path, reading the host and reading its errors. In the sandbox
//! the real transport runs nothing.

/// Runs `glab` with arguments and returns what it printed.
pub trait Transport: Send {
    /// Runs `glab args…`; the error is what `glab` printed to stderr.
    fn glab(&mut self, args: &[&str]) -> Result<String, String>;

    /// Runs `glab args…` and stops it once `limit` has passed.
    fn glab_within(
        &mut self,
        args: &[&str],
        _limit: std::time::Duration,
    ) -> Result<String, String> {
        self.glab(args)
    }
}

/// The real `glab`.
pub struct Cli;

impl Transport for Cli {
    fn glab_within(&mut self, args: &[&str], limit: std::time::Duration) -> Result<String, String> {
        use std::io::Read;
        use std::process::{Command, Stdio};
        if std::env::var_os("TEMET_WORK_SANDBOX").is_some_and(|v| !v.is_empty()) {
            return Err("glab disabled".into());
        }
        let mut child = Command::new("glab")
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        fn read(
            pipe: impl Read + Send + 'static,
        ) -> std::thread::JoinHandle<std::io::Result<String>> {
            std::thread::spawn(move || {
                let mut out = String::new();
                pipe.take(8 * 1024 * 1024).read_to_string(&mut out)?;
                Ok(out)
            })
        }
        let out = read(child.stdout.take().expect("piped"));
        let err = read(child.stderr.take().expect("piped"));
        let end = std::time::Instant::now() + limit;
        let status = loop {
            match child.try_wait().map_err(|e| e.to_string())? {
                Some(status) => break status,
                None if std::time::Instant::now() < end => {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                None => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("glab timed out".into());
                }
            }
        };
        let take = |pipe: std::thread::JoinHandle<std::io::Result<String>>| {
            pipe.join()
                .ok()
                .and_then(Result::ok)
                .ok_or_else(|| "cannot read glab output".to_string())
        };
        if status.success() {
            take(out)
        } else {
            Err(take(err)?)
        }
    }

    fn glab(&mut self, args: &[&str]) -> Result<String, String> {
        if std::env::var_os("TEMET_WORK_SANDBOX").is_some_and(|v| !v.is_empty()) {
            return Err("TEMET_WORK_SANDBOX is set: glab is not run".into());
        }
        let out = std::process::Command::new("glab")
            .args(args)
            .output()
            .map_err(|e| format!("cannot run glab: {e}"))?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        } else {
            let err = String::from_utf8_lossy(&out.stderr);
            let err = if err.trim().is_empty() {
                String::from_utf8_lossy(&out.stdout)
            } else {
                err
            };
            Err(err.trim().to_string())
        }
    }
}

/// A project's full path as one API path segment: `group/sub/project`
/// becomes `group%2Fsub%2Fproject`.
pub fn encode(path: &str) -> String {
    let mut out = String::new();
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The host a name or an address gives, with its scheme and a trailing slash
/// dropped; none for an empty one.
pub fn host_name(host: &str) -> Option<String> {
    let host = host
        .trim()
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .trim_end_matches('/');
    (!host.is_empty()).then(|| host.to_string())
}

/// What a failed `glab` run says went wrong.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// No such project, issue or merge request.
    NotFound(String),
    /// Signed out, or not allowed.
    Denied(String),
    /// Anything else, as `glab` printed it.
    Other(String),
}

/// Reads what `glab` printed when it failed: a `404` standing alone or "not
/// found" is not found; a `401` or `403` standing alone, "permission" or
/// "unauthorized" is denied; anything else is other.
pub fn classify(e: String) -> Failure {
    let lower = e.to_lowercase();
    let status = |code: &str| {
        lower
            .split_whitespace()
            .any(|w| w.trim_matches(|c: char| !c.is_ascii_alphanumeric()) == code)
    };
    if status("404") || lower.contains("not found") {
        Failure::NotFound(e)
    } else if status("401")
        || status("403")
        || lower.contains("permission")
        || lower.contains("unauthorized")
    {
        Failure::Denied(e)
    } else {
        Failure::Other(e)
    }
}
