//! Running `glab`, for the code host and the tracker alike: running it, naming a
//! project in an API path, reading the host and reading its errors. In the sandbox
//! the real transport runs nothing.

/// Runs `glab` with arguments and returns what it printed.
pub trait Transport: Send {
    /// Runs `glab args…`; the error is what `glab` printed to stderr.
    fn glab(&mut self, args: &[&str]) -> Result<String, String>;

    /// Runs `glab args…` with `input` on its standard input, for a request body
    /// `--input -` reads.
    fn glab_input(&mut self, args: &[&str], input: &str) -> Result<String, String> {
        let _ = (args, input);
        Err("this glab transport sends no request body".into())
    }
}

/// What a finished `glab` run printed, or its error: stderr, else stdout.
fn printed(out: &std::process::Output) -> Result<String, String> {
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

/// Whether the sandbox forbids running `glab`.
fn sandboxed() -> bool {
    std::env::var_os("TEMET_WORK_SANDBOX").is_some_and(|v| !v.is_empty())
}

/// The real `glab`.
pub struct Cli;

impl Transport for Cli {
    fn glab(&mut self, args: &[&str]) -> Result<String, String> {
        if sandboxed() {
            return Err("TEMET_WORK_SANDBOX is set: glab is not run".into());
        }
        let out = std::process::Command::new("glab")
            .args(args)
            .output()
            .map_err(|e| format!("cannot run glab: {e}"))?;
        printed(&out)
    }

    fn glab_input(&mut self, args: &[&str], input: &str) -> Result<String, String> {
        use std::io::Write as _;
        if sandboxed() {
            return Err("TEMET_WORK_SANDBOX is set: glab is not run".into());
        }
        let mut child = std::process::Command::new("glab")
            .args(args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|e| format!("cannot run glab: {e}"))?;
        let written = child
            .stdin
            .take()
            .map(|mut stdin| stdin.write_all(input.as_bytes()));
        let out = child
            .wait_with_output()
            .map_err(|e| format!("cannot run glab: {e}"))?;
        if let Some(Err(e)) = written {
            return Err(format!("cannot send glab its request body: {e}"));
        }
        printed(&out)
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
