//! Running `glab`, for the code host and the tracker alike: one way to run it,
//! one way to name a project in an API path, one way to read the host, and one
//! way to read what `glab` said went wrong.
//!
//! While `TEMET_WORK_SANDBOX` is set to anything but empty, as it is in every
//! test run, the real transport runs nothing.

/// Runs `glab` with arguments and returns what it printed.
pub trait Transport: Send {
    /// Runs `glab args…`; the error is what `glab` printed to stderr.
    fn glab(&mut self, args: &[&str]) -> Result<String, String>;
}

/// The real `glab`.
pub struct Cli;

impl Transport for Cli {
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
    // A status stands alone: a number inside a URL is not one.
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
