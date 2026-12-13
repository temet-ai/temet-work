//! What the runner part's tests on real programs share: a runner that runs each
//! program on this machine, git run hermetically, and the test's repositories
//! in a temporary folder.
#![allow(dead_code, reason = "each test file uses a part of it")]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use runner::{Feed, Program, Runner, RunnerError, Runners, Start, TerminalId, Update};

/// Git uses the test's home and repository settings, with no templates or
/// automatic maintenance.
pub fn hermetic(command: &mut Command, home: &Path) {
    command
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TEMPLATE_DIR", "")
        .env("GIT_CONFIG_COUNT", "1")
        .env("GIT_CONFIG_KEY_0", "maintenance.auto")
        .env("GIT_CONFIG_VALUE_0", "false")
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home)
        .env("XDG_STATE_HOME", home.join("state"))
        .env("GIT_AUTHOR_NAME", "Sam Vimes")
        .env("GIT_AUTHOR_EMAIL", "vimes@example.com")
        .env("GIT_COMMITTER_NAME", "Sam Vimes")
        .env("GIT_COMMITTER_EMAIL", "vimes@example.com")
        .stdin(Stdio::null());
}

/// Runs git in `dir` and returns what it printed, trimmed; panics when it fails.
pub fn git(dir: &Path, args: &[&str]) -> String {
    let (ok, out, err) = git_status(dir, args);
    assert!(
        ok,
        "git {} in {} failed: {err}",
        args.join(" "),
        dir.display()
    );
    out
}

/// Runs git in `dir`: whether it exited 0, its standard output trimmed, and
/// its standard error.
pub fn git_status(dir: &Path, args: &[&str]) -> (bool, String, String) {
    let mut command = Command::new("git");
    command.arg("-C").arg(dir).args(args);
    hermetic(&mut command, dir);
    let out = command.output().expect("git runs");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).trim().to_string(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// Writes `text` at `rel` under `dir`, making its folders.
pub fn put(dir: &Path, rel: &str, text: impl AsRef<[u8]>) {
    let path = dir.join(rel);
    std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    std::fs::write(path, text).expect("write");
}

/// What the file at `rel` under `dir` holds, if it is there.
pub fn read(dir: &Path, rel: &str) -> Option<String> {
    std::fs::read_to_string(dir.join(rel)).ok()
}

/// The runner part with `runner` as its one runner.
pub fn part(runner: impl Runner + 'static) -> Runners {
    let mut part = Runners::default();
    part.add(Box::new(runner));
    part
}

/// A folder of the test's own, empty at the start and removed when it is dropped.
pub struct Scratch(pub PathBuf);

impl Scratch {
    /// The folder for the test file `file` and its case `case`, in memory where
    /// the machine has `/dev/shm`.
    pub fn new(file: &str, case: &str) -> Self {
        let shm = Path::new("/dev/shm");
        let name = format!("temet-work-{file}-{}-{case}", std::process::id());
        let root = if shm.is_dir() {
            shm.join(name)
        } else {
            PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name)
        };
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("the test's folder");
        Self(root)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A test's repositories: `seed` with one commit on `main`, the bare
/// `origin.git` cloned from it and the person's clone `watch`.
pub struct Repos {
    /// The test's folder, which holds the rest.
    pub root: PathBuf,
    /// Where commits are made and pushed to `origin.git` from.
    pub seed: PathBuf,
    /// The bare repository every clone fetches from.
    pub origin: PathBuf,
    /// The person's own clone.
    pub watch: PathBuf,
    _scratch: Scratch,
}

impl Repos {
    /// The repositories of the test file `file` and its case `case`. The one
    /// commit holds a README, a `.gitignore` of `target/` and `src/watch.txt`
    /// saying broken.
    pub fn new(file: &str, case: &str) -> Self {
        Self::with_files(file, case, &[])
    }

    /// Adds or replaces files in the seed commit before either clone is made.
    pub fn with_files(file: &str, case: &str, files: &[(&str, &str)]) -> Self {
        let scratch = Scratch::new(file, case);
        let root = scratch.0.clone();
        let r = Repos {
            seed: root.join("seed"),
            origin: root.join("origin.git"),
            watch: root.join("watch"),
            root,
            _scratch: scratch,
        };
        git(&r.root, &["init", "--quiet", "-b", "main", "seed"]);
        put(&r.seed, "README", "The Night Watch\n");
        put(&r.seed, ".gitignore", "target/\n");
        put(&r.seed, "src/watch.txt", "broken\n");
        for (path, contents) in files {
            put(&r.seed, path, contents);
        }
        git(&r.seed, &["add", "."]);
        git(&r.seed, &["commit", "--quiet", "-m", "The watch house"]);
        git(
            &r.root,
            &["clone", "--quiet", "--bare", "seed", "origin.git"],
        );
        r.clone_watch();
        r
    }

    /// Clones `origin.git` as the person's `watch`, which is not there.
    pub fn clone_watch(&self) {
        git(&self.root, &["clone", "--quiet", "origin.git", "watch"]);
    }

    /// Commits `text` as the README in `seed` and pushes it to `origin.git`'s
    /// `main`, which is then at that commit.
    pub fn push_to_origin(&self, text: &str) -> String {
        put(&self.seed, "README", text);
        git(&self.seed, &["commit", "--quiet", "-am", text.trim()]);
        git(&self.seed, &["push", "--quiet", "../origin.git", "main"]);
        self.origin_main()
    }

    /// The commit `origin.git`'s `main` is at.
    pub fn origin_main(&self) -> String {
        git(&self.origin, &["rev-parse", "main"])
    }
}

/// A runner that runs each program to its end on this machine, wherever it
/// was sent, as herdr-core runs one there, and records where it was sent.
#[derive(Clone)]
pub struct Local {
    bin: Option<PathBuf>,
    home: PathBuf,
    terminals: Option<runner::fake::FakeRunner>,
    programs: Arc<Mutex<Vec<Program>>>,
    /// The machine each program was sent to, in order.
    sent: Arc<Mutex<Vec<Option<String>>>>,
}

impl Local {
    pub fn new(home: &Path) -> Self {
        Self {
            home: home.to_path_buf(),
            bin: None,
            terminals: None,
            programs: Arc::default(),
            sent: Arc::default(),
        }
    }

    pub fn with_bin(mut self, bin: PathBuf) -> Self {
        self.bin = Some(bin);
        self
    }

    pub fn with_terminals(mut self, fake: runner::fake::FakeRunner) -> Self {
        self.terminals = Some(fake);
        self
    }
    pub fn programs(&self) -> Vec<Program> {
        self.programs.lock().unwrap().clone()
    }

    /// How many programs it has run.
    pub fn runs(&self) -> usize {
        self.sent.lock().expect("lock").len()
    }

    /// The machines its programs were sent to.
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

    fn start(&self, start: &Start) -> Result<TerminalId, RunnerError> {
        if let Some(fake) = &self.terminals {
            return fake.start(start);
        }
        Err(RunnerError::NotBuilt("terminals".into()))
    }

    /// As herdr-core's `machine.exec`: what it wrote to standard output on an
    /// exit of 0, else the exit and the first line it wrote to standard error.
    fn exec(&self, machine: Option<&str>, program: &Program) -> Result<String, RunnerError> {
        self.sent
            .lock()
            .expect("lock")
            .push(machine.map(String::from));
        self.programs.lock().unwrap().push(program.clone());
        let mut command = Command::new(&program.argv[0]);
        command
            .args(&program.argv[1..])
            .envs(program.env.iter().cloned());
        hermetic(&mut command, &self.home);
        if let Some(bin) = &self.bin {
            let path = std::env::var_os("PATH").unwrap();
            command.env(
                "PATH",
                std::env::join_paths(
                    std::iter::once(bin.clone()).chain(std::env::split_paths(&path)),
                )
                .unwrap(),
            );
        }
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
        if let Some(fake) = &self.terminals {
            return fake.feed();
        }
        Arc::new(Quiet)
    }
}
