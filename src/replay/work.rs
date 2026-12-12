//! A replay's run folder: a clone whose history ends at the commit its session starts
//! from, and the scoring of an implement run in it once the session has stopped.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use temet_work_core::cases::{CaseWhole, TESTS_VAR};
use temet_work_core::replay::Measure;

use super::{Opts, Spawner};

/// One session's folders, under the replay's `run` folder.
pub struct Folder {
    /// The `run` folder, removed with everything in it.
    pub root: PathBuf,
    /// The work folder the session runs in.
    pub work: PathBuf,
    /// The empty folder that is the session's `XDG_CONFIG_HOME`.
    pub config: PathBuf,
    /// The file the session writes its result to, outside its work folder.
    pub result: PathBuf,
    /// The commit it started from.
    pub start: String,
    spawner: std::sync::Arc<dyn Spawner>,
}

/// Makes a session's run folder and scores an implement run in it.
pub trait Workshop: Send + Sync {
    /// The run folder for a session that starts from `commit`; an earlier run's is gone.
    fn folder(&self, opts: &Opts, commit: &str) -> Result<Folder, String>;
    /// Scores an implement run in `folder` once its session has stopped; `renew` is
    /// called while a scoring command runs.
    fn score(
        &self,
        opts: &Opts,
        folder: &Folder,
        whole: &CaseWhole,
        renew: &mut dyn FnMut(),
    ) -> Scored;
    /// The change `folder`'s session committed on top of `base`, as the text a review
    /// of it is given.
    fn change(&self, _folder: &Folder, base: &str) -> Result<String, String> {
        Ok(format!("The change from {base}."))
    }
}

/// The [`Workshop`] of `temet-work replay`: a git clone of the checkout at the commit,
/// and the case's hidden tests rebuilt from its diff and run.
pub struct Git;

impl Workshop for Git {
    fn folder(&self, opts: &Opts, commit: &str) -> Result<Folder, String> {
        Folder::make(opts, commit)
    }

    fn score(
        &self,
        opts: &Opts,
        folder: &Folder,
        whole: &CaseWhole,
        renew: &mut dyn FnMut(),
    ) -> Scored {
        folder.score_implement(opts, whole, renew)
    }

    fn change(&self, folder: &Folder, base: &str) -> Result<String, String> {
        let diff = folder.git(&folder.work, &["diff", base, "HEAD"])?;
        if diff.is_empty() {
            return Err("the session committed no change".into());
        }
        Ok(format!("The change from {base}:\n\n{diff}"))
    }
}

/// What scoring a run gave.
pub enum Scored {
    /// Its scores, and the measures it is left out of with why.
    Scores(BTreeMap<Measure, f64>, Vec<(Measure, String)>),
    /// A signal cut it short: the run is not scored.
    Stopped,
}

impl Folder {
    /// The run folder with its work and config folders made and empty; an earlier run's
    /// folder is removed first.
    pub fn plain(opts: &Opts, commit: &str) -> Result<Self, String> {
        let root = opts.state.join("replays").join("run");
        let _ = std::fs::remove_dir_all(&root);
        let folder = Self {
            work: root.join("work"),
            config: root.join("xdg"),
            result: root.join("result.md"),
            start: commit.to_string(),
            root,
            spawner: opts.spawner.clone(),
        };
        for dir in [&folder.work, &folder.config] {
            std::fs::create_dir_all(dir).map_err(|e| format!("making {}: {e}", dir.display()))?;
        }
        Ok(folder)
    }

    /// The run folder for a session that starts from `commit`: a repository holding that
    /// commit and its history from the checkout, with no remote, on the branch `work`.
    pub fn make(opts: &Opts, commit: &str) -> Result<Self, String> {
        let folder = Self::plain(opts, commit)?;
        let checkout = opts.checkout.to_string_lossy().into_owned();
        let spec = format!("{commit}:refs/heads/work");
        folder.git(&folder.work, &["init", "-q"])?;
        folder.git(
            &folder.work,
            &["fetch", "-q", "--no-tags", &checkout, &spec],
        )?;
        folder.git(&folder.work, &["checkout", "-q", "work"])?;
        Ok(folder)
    }

    /// The session's environment: no person token, no code host token, a config home of
    /// its own, and the replay's daemon as the one it reaches.
    pub fn env(&self, socket: Option<&Path>) -> Vec<(String, String)> {
        let mut env = vec![
            (
                temet_work_core::launch::PERSON_VAR.to_string(),
                String::new(),
            ),
            ("GITHUB_TOKEN".into(), String::new()),
            ("GH_TOKEN".into(), String::new()),
            ("TEMET_WORK_DAEMON".into(), String::new()),
            (
                "XDG_CONFIG_HOME".into(),
                self.config.to_string_lossy().into_owned(),
            ),
        ];
        if let Some(s) = socket {
            env.push(("TEMET_WORK_SOCKET".into(), s.to_string_lossy().into_owned()));
        }
        env
    }

    /// Runs git in `dir` with `args`, giving its output or why it failed.
    pub fn git(&self, dir: &Path, args: &[&str]) -> Result<String, String> {
        git_in(self.spawner.as_ref(), dir, args, None)
    }

    /// Scores an implement run: puts back what the session left uncommitted, rebuilds
    /// the case's hidden tests from its diff, then runs its command and the checks.
    pub fn score_implement(
        &self,
        opts: &Opts,
        whole: &CaseWhole,
        renew: &mut dyn FnMut(),
    ) -> Scored {
        let mut scores = BTreeMap::new();
        let mut left = Vec::new();
        if let Err(why) = self
            .git(&self.work, &["reset", "-q", "--hard", "HEAD"])
            .and_then(|_| self.git(&self.work, &["clean", "-q", "-fd"]))
        {
            left.push((
                Measure::HiddenTests,
                format!("its folder could not be reset: {why}"),
            ));
            return Scored::Scores(scores, left);
        }
        match self.rebuild(whole) {
            Err(why) => left.push((
                Measure::HiddenTests,
                format!("its hidden tests would not apply: {why}"),
            )),
            Ok(()) => {
                let command = whole
                    .case
                    .command
                    .clone()
                    .unwrap_or_else(|| "exit 1".into());
                let tests = whole.case.tests.join("\n");
                match run_limited(
                    opts,
                    &self.work,
                    &command,
                    &[(TESTS_VAR, tests.as_str())],
                    opts.case_limit,
                    renew,
                ) {
                    Ran::Stopped => return Scored::Stopped,
                    Ran::Passed => {
                        scores.insert(Measure::HiddenTests, 1.0);
                    }
                    Ran::Failed => {
                        scores.insert(Measure::HiddenTests, 0.0);
                    }
                }
            }
        }
        match &opts.check {
            None => left.push((
                Measure::Checks,
                "no --check names the project's checks".into(),
            )),
            Some(check) => match run_limited(opts, &self.work, check, &[], opts.check_limit, renew)
            {
                Ran::Stopped => return Scored::Stopped,
                Ran::Passed => {
                    scores.insert(Measure::Checks, 1.0);
                }
                Ran::Failed => {
                    scores.insert(Measure::Checks, 0.0);
                }
            },
        }
        Scored::Scores(scores, left)
    }

    fn rebuild(&self, whole: &CaseWhole) -> Result<(), String> {
        let base = whole.case.base.as_deref().ok_or("the case has no base")?;
        let diff = whole.diff.as_deref().ok_or("the case has no diff")?;
        if whole.case.tests.is_empty() {
            return Err("the case names no test file".into());
        }
        let mut listing = vec!["ls-tree", "--name-only", "-r", base, "--"];
        listing.extend(whole.case.tests.iter().map(String::as_str));
        let at_base = self.git(&self.work, &listing)?;
        let at_base: Vec<&str> = at_base.lines().collect();
        for path in whole
            .case
            .tests
            .iter()
            .filter(|p| !at_base.contains(&p.as_str()))
        {
            let _ = std::fs::remove_file(self.work.join(path));
        }
        if !at_base.is_empty() {
            let mut back = vec!["checkout", "-q", base, "--"];
            back.extend(at_base.iter().copied());
            self.git(&self.work, &back)?;
        }
        let includes: Vec<String> = whole
            .case
            .tests
            .iter()
            .map(|p| format!("--include={p}"))
            .collect();
        let mut args = vec!["apply"];
        args.extend(includes.iter().map(String::as_str));
        args.push("-");
        git_in(self.spawner.as_ref(), &self.work, &args, Some(diff)).map(|_| ())
    }

    /// Removes the run folder and everything in it.
    pub fn remove(&self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// Runs git in `dir` with `args`, `input` on its standard input.
pub fn git_in(
    spawner: &dyn Spawner,
    dir: &Path,
    args: &[&str],
    input: Option<&str>,
) -> Result<String, String> {
    let mut command = std::process::Command::new("git");
    command
        .args(args)
        .current_dir(dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = spawner
        .spawn(&mut command)
        .map_err(|e| format!("git {}: {e}", args.join(" ")))?;
    if let (Some(text), Some(mut stdin)) = (input, child.stdin.take()) {
        let _ = stdin.write_all(text.as_bytes());
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("git {}: {e}", args.join(" ")))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(format!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

/// How a scoring command ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ran {
    /// It exited 0.
    Passed,
    /// It exited otherwise, or ran past its limit.
    Failed,
    /// A signal asked the replay to stop while it ran.
    Stopped,
}

/// Runs `command` with `sh -c` in `dir` in a process group of its own, stopping the
/// whole group on `limit` or the stop flag: SIGTERM, then SIGKILL after 5 s. `renew` is
/// called while it runs.
pub fn run_limited(
    opts: &Opts,
    dir: &Path,
    command: &str,
    env: &[(&str, &str)],
    limit: Duration,
    renew: &mut dyn FnMut(),
) -> Ran {
    use std::os::unix::process::CommandExt as _;
    let mut cmd = std::process::Command::new("sh");
    cmd.args(["-c", command])
        .current_dir(dir)
        .envs(env.iter().copied())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
    let Ok(mut child) = opts.spawner.spawn(&mut cmd) else {
        return Ran::Failed;
    };
    let began = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if let Some(pid) = rustix::process::Pid::from_raw(child.id() as i32) {
                    let _ = rustix::process::kill_process_group(pid, rustix::process::Signal::KILL);
                }
                return if status.success() {
                    Ran::Passed
                } else {
                    Ran::Failed
                };
            }
            Ok(None) => {}
            Err(_) => return Ran::Failed,
        }
        let stop = opts.stop.load(Ordering::SeqCst);
        if stop || began.elapsed() >= limit {
            stop_group(&mut child);
            return if stop { Ran::Stopped } else { Ran::Failed };
        }
        renew();
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Stops `child`'s process group: SIGTERM, then SIGKILL when it has not gone in 5 s.
pub fn stop_group(child: &mut std::process::Child) {
    stop_group_with_grace(child, Duration::from_secs(5));
}

pub(super) fn stop_group_with_grace(child: &mut std::process::Child, grace: Duration) {
    use rustix::process::{Pid, Signal, kill_process_group};
    let Some(pid) = Pid::from_raw(child.id() as i32) else {
        return;
    };
    let _ = kill_process_group(pid, Signal::TERM);
    let began = Instant::now();
    while began.elapsed() < grace {
        if matches!(child.try_wait(), Ok(Some(_))) {
            let _ = kill_process_group(pid, Signal::KILL);
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let _ = kill_process_group(pid, Signal::KILL);
    let _ = child.wait();
}
