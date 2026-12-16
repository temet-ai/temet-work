//! One shared bare copy of each repository, per code host, for reading a
//! change, a file or a search without a checkout. The first read clones it;
//! later reads fetch the head they read, or nothing for a commit it holds.

use std::collections::BTreeMap;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How long a clone may take before it is stopped.
const CLONE_WITHIN: Duration = Duration::from_secs(600);

/// How long a fetch may take before it is stopped.
const FETCH_WITHIN: Duration = Duration::from_secs(120);

/// How long any other git command may take before it is stopped.
const READ_WITHIN: Duration = Duration::from_secs(60);

/// Where a read looks in a repository.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Point {
    /// The head of the default branch.
    Default,
    /// The head of a pull request: its number and the ref its code host keeps it
    /// under.
    Pull {
        /// Its number.
        number: String,
        /// Its ref, such as `refs/pull/57/head`.
        head: String,
    },
    /// A commit, by its id or the start of it.
    Commit(String),
}

/// The repositories' copies, shared by every read. Reads of one repository take
/// turns; reads of different ones run side by side.
#[derive(Debug)]
pub struct Copies {
    root: PathBuf,
    indexes: Mutex<crate::functions::Cache>,
    locks: Mutex<BTreeMap<PathBuf, Arc<Mutex<()>>>>,
    /// The arguments of every git command run, in order, so a test can count
    /// the clones and fetches.
    pub ran: Arc<Mutex<Vec<Vec<String>>>>,
}

/// One repository's copy, for one read ([`Copies::with`]).
pub struct Copy<'a> {
    copies: &'a Copies,
    dir: PathBuf,
    url: String,
    deadline: Option<std::time::Instant>,
}

/// How a git command ended: its exit code (none when a signal stopped it) and
/// what it printed.
pub struct Exit {
    /// Its exit code; 0 when it succeeded.
    pub code: Option<i32>,
    /// What it printed on standard output.
    pub out: Vec<u8>,
    /// What it printed on standard error.
    pub err: String,
}

/// What a git command printed, and whether it succeeded.
struct Ran {
    ok: bool,
    code: Option<i32>,
    out: Vec<u8>,
    err: String,
}

/// Whether `url` is a folder on this machine, which a test's repository is.
fn local(url: &str) -> bool {
    url.starts_with('/') || url.starts_with("file://")
}

impl Copies {
    /// Copies kept under `root`, made when the first read needs it.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            indexes: Mutex::default(),
            locks: Mutex::new(BTreeMap::new()),
            ran: Arc::default(),
        }
    }

    /// Where the copies are kept.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Runs `read` on the copy of `repo` on code host `host`, cloned from
    /// `url` first when there is none yet. No other read of that repository runs
    /// meanwhile.
    pub fn with<T>(
        &self,
        host: &str,
        repo: &str,
        url: &str,
        read: impl FnOnce(&Copy<'_>) -> Result<T, String>,
    ) -> Result<T, String> {
        self.with_deadline(host, repo, url, None, read)
    }

    pub(crate) fn with_deadline<T>(
        &self,
        host: &str,
        repo: &str,
        url: &str,
        deadline: Option<std::time::Instant>,
        read: impl FnOnce(&Copy<'_>) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut dir = self.root.join(host);
        for part in repo.split('/') {
            if part.is_empty() || part == "." || part == ".." {
                return Err(format!(
                    "{repo} is not a repository name a copy can be kept under"
                ));
            }
            dir.push(part);
        }
        dir.set_extension("git");
        let lock = self
            .locks
            .lock()
            .map_err(|_| "the copies' lock is poisoned")?
            .entry(dir.clone())
            .or_default()
            .clone();
        let _turn = lock
            .lock()
            .map_err(|_| format!("the lock of {} is poisoned", dir.display()))?;
        let copy = Copy {
            copies: self,
            dir,
            url: url.to_string(),
            deadline,
        };
        copy.remaining(CLONE_WITHIN)?;
        if !copy.dir.join("HEAD").is_file() {
            copy.clone_it()?;
        }
        read(&copy)
    }

    /// Runs git with `args`, in `dir` when given, stopped after `within`.
    fn git(&self, dir: Option<&Path>, args: &[&str], within: Duration) -> Result<Ran, String> {
        self.run_git(dir, args, within, None, usize::MAX)
    }

    fn run_git(
        &self,
        dir: Option<&Path>,
        args: &[&str],
        within: Duration,
        input: Option<Vec<u8>>,
        limit: usize,
    ) -> Result<Ran, String> {
        if let Ok(mut ran) = self.ran.lock() {
            ran.push(args.iter().map(ToString::to_string).collect());
        }
        let mut cmd = Command::new("git");
        if let Some(dir) = dir {
            cmd.arg("-C").arg(dir);
        }
        for setting in [
            "core.quotePath=off",
            "color.ui=false",
            "diff.mnemonicPrefix=false",
            "diff.noprefix=false",
            "log.showSignature=false",
        ] {
            cmd.args(["-c", setting]);
        }
        cmd.args(args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("LC_ALL", "C")
            .stdin(if input.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = cmd.spawn().map_err(|e| format!("cannot run git: {e}"))?;
        let writer = child
            .stdin
            .take()
            .zip(input)
            .map(|(mut pipe, bytes)| std::thread::spawn(move || pipe.write_all(&bytes)));
        let drain = |pipe: Option<Box<dyn std::io::Read + Send>>, cap: usize| {
            std::thread::spawn(move || {
                let mut bytes = Vec::new();
                if let Some(p) = pipe {
                    let mut p = p;
                    p.by_ref()
                        .take(cap.saturating_add(1) as u64)
                        .read_to_end(&mut bytes)
                        .map_err(|e| format!("git output: {e}"))?;
                    if bytes.len() > cap {
                        std::io::copy(&mut p, &mut std::io::sink())
                            .map_err(|e| format!("git output: {e}"))?;
                    }
                }
                if bytes.len() > cap {
                    return Err(format!("git output exceeds the limit of {cap} bytes"));
                }
                Ok(bytes)
            })
        };
        let out = drain(child.stdout.take().map(|p| Box::new(p) as _), limit);
        let err = drain(
            child.stderr.take().map(|p| Box::new(p) as _),
            limit.min(64 * 1024),
        );
        if !exited_within(&child, within) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!(
                "git {} took longer than {} s and was stopped",
                args.first().copied().unwrap_or_default(),
                within.as_secs()
            ));
        }
        let status = child.wait().map_err(|e| format!("git: {e}"))?;
        let out = out.join().map_err(|_| "git output thread stopped")??;
        if let Some(writer) = writer {
            writer
                .join()
                .map_err(|_| "git input thread stopped")?
                .map_err(|e| format!("git input: {e}"))?;
        }
        let err = String::from_utf8_lossy(&err.join().map_err(|_| "git error thread stopped")??)
            .trim()
            .to_string();
        Ok(Ran {
            ok: status.success(),
            code: status.code(),
            out,
            err,
        })
    }
}

pub(crate) fn delete_head(
    url: &str,
    branch: &str,
    head: &str,
    permit: &crate::tidy::Permit,
) -> Result<(), String> {
    if std::env::var_os("TEMET_WORK_SANDBOX").is_some_and(|v| !v.is_empty()) && !local(url) {
        return Err("network writes disabled in the sandbox".into());
    }
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("tidy-{}-{id}.git", std::process::id()));
    std::fs::DirBuilder::new()
        .create(&dir)
        .map_err(|e| e.to_string())?;
    let git = Copies::new(&dir);
    let result = (|| {
        let init = git.git(
            Some(&dir),
            &["init", "--quiet", "--bare", "--template=", "."],
            READ_WITHIN,
        )?;
        if !init.ok {
            return Err("cannot prepare conditional deletion".into());
        }
        let reference = format!("refs/heads/{branch}");
        let lease = format!("--force-with-lease={reference}:{head}");
        let delete = format!(":{reference}");
        if !permit.valid() {
            return Err("ownership changed".into());
        }
        let ran = git.git(
            Some(&dir),
            &[
                "push",
                "--porcelain",
                "--no-verify",
                &lease,
                "--",
                url,
                &delete,
            ],
            READ_WITHIN,
        )?;
        let changed = String::from_utf8_lossy(&ran.out)
            .lines()
            .any(|line| line.starts_with(&format!("-\t{delete}\t")));
        if ran.ok && changed {
            Ok(())
        } else {
            Err("conditional deletion refused".into())
        }
    })();
    let _ = std::fs::remove_dir_all(dir);
    result
}

impl Copy<'_> {
    /// Where the copy is.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Refuses an address on the network while tests run, so no test reaches a
    /// code host.
    fn may_reach(&self) -> Result<(), String> {
        if !local(&self.url)
            && std::env::var_os("TEMET_WORK_SANDBOX").is_some_and(|v| !v.is_empty())
        {
            return Err(format!(
                "TEMET_WORK_SANDBOX is set: {} is not fetched",
                self.url
            ));
        }
        Ok(())
    }

    fn remaining(&self, limit: Duration) -> Result<Duration, String> {
        match self.deadline {
            None => Ok(limit),
            Some(end) => end
                .checked_duration_since(std::time::Instant::now())
                .map(|left| left.min(limit))
                .ok_or_else(|| "document snapshot timed out".into()),
        }
    }

    fn clone_it(&self) -> Result<(), String> {
        self.may_reach()?;
        let parent = self.dir.parent().unwrap_or(&self.dir);
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        let part = self.dir.with_extension("git.part");
        let _ = std::fs::remove_dir_all(&part);
        let ran = self.copies.git(
            None,
            &[
                "clone",
                "--bare",
                "--quiet",
                "--no-tags",
                "--",
                &self.url,
                &part.to_string_lossy(),
            ],
            self.remaining(CLONE_WITHIN)?,
        )?;
        if !ran.ok {
            let _ = std::fs::remove_dir_all(&part);
            return Err(format!("cannot clone {}: {}", self.url, ran.err));
        }
        std::fs::rename(&part, &self.dir).map_err(|e| format!("{}: {e}", self.dir.display()))
    }

    /// Runs git in the copy.
    fn git(&self, args: &[&str], within: Duration) -> Result<Ran, String> {
        self.copies
            .git(Some(&self.dir), args, self.remaining(within)?)
    }

    fn fetch(&self, refspec: &str) -> Result<(), String> {
        self.may_reach()?;
        let ran = self.git(
            &["fetch", "--quiet", "--no-tags", "--", &self.url, refspec],
            FETCH_WITHIN,
        )?;
        if ran.ok {
            Ok(())
        } else {
            Err(format!("cannot fetch from {}: {}", self.url, ran.err))
        }
    }

    /// The commit `name` names in the copy, or none.
    pub(crate) fn commit(&self, name: &str) -> Result<Option<String>, String> {
        let spec = format!("{name}^{{commit}}");
        let ran = self.git(
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                "--end-of-options",
                &spec,
            ],
            READ_WITHIN,
        )?;
        Ok(ran
            .ok
            .then(|| String::from_utf8_lossy(&ran.out).trim().to_string())
            .filter(|s| !s.is_empty()))
    }

    /// The commit at `point`, fetched first for a head. `what` names the
    /// repository in a refusal.
    pub fn resolve(&self, point: &Point, what: &str) -> Result<String, String> {
        match point {
            Point::Default => {
                self.fetch("+HEAD:refs/temet-work/default")?;
                self.commit("refs/temet-work/default")?
                    .ok_or_else(|| format!("{what} has no default branch"))
            }
            Point::Pull { number, head } => {
                let to = format!("refs/temet-work/pull/{number}");
                self.fetch(&format!("+{head}:{to}"))
                    .map_err(|e| format!("{what} has no pull request {number} to read ({e})"))?;
                self.commit(&to)?
                    .ok_or_else(|| format!("{what} has no pull request {number} to read"))
            }
            Point::Commit(id) => {
                if !temet_work_world::At::commit_id(id) {
                    return Err(format!(
                        "{id} is not a commit id: give its hexadecimal id or at least its first 4 \
                         characters, an issue as project#key for its pull request's head, or \
                         leave --at out for the default branch's head"
                    ));
                }
                if let Some(found) = self.commit(id)? {
                    return Ok(found);
                }
                self.fetch("+refs/heads/*:refs/heads/*")?;
                self.commit(id)?
                    .ok_or_else(|| format!("{what} has no commit {id}"))
            }
        }
    }

    pub(crate) fn function_index(
        &self,
        commit: &str,
    ) -> Result<Arc<crate::functions::Index>, String> {
        crate::functions::cached(&self.copies.indexes, &self.dir, commit, |limit| {
            crate::functions::build(self, commit, limit)
        })
    }

    pub(crate) fn branch(&self, name: &str) -> Result<String, String> {
        let from = format!("refs/heads/{name}");
        if name.starts_with('-') || self.read(&["check-ref-format", &from]).is_err() {
            return Err(format!("{name} is not a branch name"));
        }
        let to = "refs/temet-work/branch-read";
        self.fetch(&format!("+{from}:{to}"))?;
        self.commit(to)?
            .ok_or_else(|| format!("no branch {name} to read"))
    }

    pub(crate) fn bounded_read(
        &self,
        args: &[&str],
        input: Option<Vec<u8>>,
        limit: usize,
    ) -> Result<Vec<u8>, String> {
        let ran = self.copies.run_git(
            Some(&self.dir),
            args,
            self.remaining(READ_WITHIN)?,
            input,
            limit,
        )?;
        if ran.ok { Ok(ran.out) } else { Err(ran.err) }
    }

    /// Runs git in the copy for a read, and gives what it printed; an error with
    /// git's reason when it fails.
    pub fn read(&self, args: &[&str]) -> Result<Vec<u8>, String> {
        let ran = self.git(args, READ_WITHIN)?;
        if ran.ok { Ok(ran.out) } else { Err(ran.err) }
    }

    /// Like [`Copy::read`], but a git that ran and failed is no error: what it
    /// printed comes back with its exit code, for a command whose code says
    /// something, such as `grep` finding nothing.
    pub fn read_with_code(&self, args: &[&str]) -> Result<Exit, String> {
        let ran = self.git(args, READ_WITHIN)?;
        Ok(Exit {
            code: if ran.ok { Some(0) } else { ran.code },
            out: ran.out,
            err: ran.err,
        })
    }
}

/// Whether `child` exited within `limit`, waited for on a thread with `waitid`
/// and `WNOWAIT`, which leaves it for the caller to reap.
pub fn exited_within(child: &std::process::Child, limit: std::time::Duration) -> bool {
    use rustix::process::{Pid, WaitId, WaitIdOptions, waitid};
    let Some(pid) = i32::try_from(child.id()).ok().and_then(Pid::from_raw) else {
        return false;
    };
    let (ended, end) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let waited = waitid(
            WaitId::Pid(pid),
            WaitIdOptions::EXITED | WaitIdOptions::NOWAIT,
        );
        let _ = ended.send(waited.is_ok());
    });
    matches!(end.recv_timeout(limit), Ok(true))
}
