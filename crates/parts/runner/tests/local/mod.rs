//! A runner that runs each program to its end on this machine, wherever it was
//! sent, as herdr-core runs one there: what the tests of the runner part's
//! git programs run them with, on real repositories in a temporary folder.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use runner::{Feed, Program, Runner, RunnerError, Start, TerminalId, Update};

/// The environment every git command here runs with: no configuration but the
/// repository's own, and a home of the test's own. `XDG_CONFIG_HOME` is that
/// home too, so the person's own `git/ignore` there hides nothing.
pub fn hermetic(command: &mut Command, home: &Path) {
    command
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home)
        .env("GIT_AUTHOR_NAME", "Sam Vimes")
        .env("GIT_AUTHOR_EMAIL", "vimes@example.com")
        .env("GIT_COMMITTER_NAME", "Sam Vimes")
        .env("GIT_COMMITTER_EMAIL", "vimes@example.com")
        .stdin(Stdio::null());
}

/// A runner that runs each program to its end on this machine, wherever it
/// was sent, as herdr-core runs one there, and records where it was sent.
#[derive(Clone)]
pub struct Local {
    home: PathBuf,
    /// The machine each program was sent to, in order.
    sent: Arc<Mutex<Vec<Option<String>>>>,
}

impl Local {
    pub fn new(home: &Path) -> Self {
        Self {
            home: home.to_path_buf(),
            sent: Arc::default(),
        }
    }

    /// How many programs it has run.
    #[allow(dead_code, reason = "not every test file counts its programs")]
    pub fn runs(&self) -> usize {
        self.sent.lock().expect("lock").len()
    }

    /// The machines its programs were sent to.
    #[allow(dead_code, reason = "not every test file sends to another machine")]
    pub fn machines(&self) -> Vec<Option<String>> {
        self.sent.lock().expect("lock").clone()
    }
}

/// A feed with nothing in it: these tests start no terminal.
struct Quiet;

impl Feed for Quiet {
    fn updates(&self) -> Vec<Update> {
        Vec::new()
    }
}

impl Runner for Local {
    fn id(&self) -> &'static str {
        "local"
    }

    fn is_default(&self) -> bool {
        true
    }

    fn start(&self, _start: &Start) -> Result<TerminalId, RunnerError> {
        Err(RunnerError::NotBuilt("terminals".into()))
    }

    /// As herdr-core's `machine.exec`: what it wrote to standard output on an
    /// exit of 0, else the exit and the first line it wrote to standard error.
    fn exec(&self, machine: Option<&str>, program: &Program) -> Result<String, RunnerError> {
        self.sent
            .lock()
            .expect("lock")
            .push(machine.map(String::from));
        let mut command = Command::new(&program.argv[0]);
        command
            .args(&program.argv[1..])
            .envs(program.env.iter().cloned());
        hermetic(&mut command, &self.home);
        let out = command
            .output()
            .map_err(|e| RunnerError::Other(e.to_string()))?;
        if out.status.success() {
            return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
        }
        let stderr = String::from_utf8_lossy(&out.stderr);
        Err(RunnerError::Other(format!(
            "{} exited {:?}: {}",
            program.argv[0],
            out.status.code(),
            stderr.lines().next().unwrap_or_default()
        )))
    }

    fn send(&self, _: &TerminalId, _: &str, _: bool) -> Result<runner::Delivery, RunnerError> {
        Err(RunnerError::NotBuilt("terminals".into()))
    }

    fn screen(&self, _: &TerminalId) -> Result<String, RunnerError> {
        Err(RunnerError::NotBuilt("terminals".into()))
    }

    fn stop(&self, _: &TerminalId) -> Result<(), RunnerError> {
        Err(RunnerError::NotBuilt("terminals".into()))
    }

    fn feed(&self) -> Arc<dyn Feed> {
        Arc::new(Quiet)
    }
}
