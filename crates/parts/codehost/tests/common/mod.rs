//! A test's own folder, git with a fixed author, a bare origin the test writes commits
//! into with `git fast-import`, and a runner that takes named cases and names each
//! one that fails.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::Command as Git;

/// A test's own folder, removed when the test ends. Its git repositories live
/// on tmpfs (`/dev/shm`) where the machine has it.
pub struct Scratch(pub PathBuf);

impl std::ops::Deref for Scratch {
    type Target = PathBuf;
    fn deref(&self) -> &PathBuf {
        &self.0
    }
}

impl AsRef<Path> for Scratch {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A folder of its own for test `name`, empty.
pub fn scratch(name: &str) -> Scratch {
    let shm = Path::new("/dev/shm");
    let dir = if shm.is_dir() {
        shm.join(format!("temet-work-codehost-{}-{name}", std::process::id()))
    } else {
        PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("codehost-{}-{name}", std::process::id()))
    };
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch folder");
    Scratch(dir)
}

/// Runs git in `dir` with a fixed author and none of the person's hooks or
/// signing, and gives what it printed.
pub fn git(dir: &Path, args: &[&str]) -> String {
    let out = Git::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=Sam Vimes",
            "-c",
            "user.email=vimes@example.com",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(args)
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// A commit to make: on top of what (none for a first commit), its files as
/// (path, text), its message, and the ref to point at it. A file whose text is
/// [`REMOVED`] is removed.
pub type ToCommit<'a> = (Option<&'a str>, &'a [(&'a str, &'a str)], &'a str, &'a str);

/// One file of a commit to make: its path, its git mode and its bytes.
pub type Blob<'a> = (&'a str, &'a str, &'a [u8]);

/// [`ToCommit`] with each file as a [`Blob`].
pub type ToCommitBlobs<'a> = (Option<&'a str>, &'a [Blob<'a>], &'a str, &'a str);

/// The text of a file a commit to make removes.
pub const REMOVED: &str = "\0removed";

/// A code host's repository: a bare origin the test writes commits into
/// straight, as pushes would land, with `git fast-import`: one git command per
/// import.
pub struct Origin {
    pub bare: PathBuf,
    made: std::cell::Cell<u32>,
    times: std::cell::RefCell<BTreeMap<String, u64>>,
}

impl Origin {
    pub fn new(dir: &Path, name: &str) -> Self {
        let bare = dir.join(format!("{name}.git"));
        std::fs::create_dir_all(&bare).expect("bare");
        git(&bare, &["init", "--bare", "--quiet", "-b", "main"]);
        Self {
            bare,
            made: std::cell::Cell::new(0),
            times: std::cell::RefCell::default(),
        }
    }

    /// The committer time of `commit`, one this origin made, in seconds.
    pub fn time_of(&self, commit: &str) -> u64 {
        *self
            .times
            .borrow()
            .get(commit)
            .unwrap_or_else(|| panic!("{commit} is not a commit this origin made"))
    }

    /// Commits `files` with `message` on top of `from` (none for a first
    /// commit), points the ref `to` at it, and gives its id.
    pub fn commit(
        &self,
        from: Option<&str>,
        files: &[(&str, &str)],
        message: &str,
        to: &str,
    ) -> String {
        self.import(&[(from, files, message, to)]).remove(0)
    }

    /// Makes each commit as [`Origin::commit`] does, all in one `fast-import`,
    /// and gives their ids in order. A `from` of `:N` is the Nth commit of this
    /// list, counted from 1.
    pub fn import(&self, commits: &[ToCommit<'_>]) -> Vec<String> {
        let blobs: Vec<Vec<Blob<'_>>> = commits
            .iter()
            .map(|(_, files, _, _)| {
                files
                    .iter()
                    .map(|(path, text)| (*path, "100644", text.as_bytes()))
                    .collect()
            })
            .collect();
        let as_blobs: Vec<ToCommitBlobs<'_>> = commits
            .iter()
            .zip(&blobs)
            .map(|((from, _, message, to), files)| (*from, files.as_slice(), *message, *to))
            .collect();
        self.import_blobs(&as_blobs)
    }

    /// [`Origin::import`] with each file's mode and bytes given.
    pub fn import_blobs(&self, commits: &[ToCommitBlobs<'_>]) -> Vec<String> {
        let mut stream = Vec::new();
        let mut whens = Vec::new();
        for (i, (from, files, message, to)) in commits.iter().enumerate() {
            let when = self.next_time();
            whens.push(when);
            stream.extend_from_slice(
                format!(
                    "commit {to}\nmark :{}\nauthor Sam Vimes <vimes@example.com> {when} +0000\n\
                     committer Sam Vimes <vimes@example.com> {when} +0000\ndata {}\n{message}\n",
                    i + 1,
                    message.len()
                )
                .as_bytes(),
            );
            if let Some(parent) = from {
                stream.extend_from_slice(format!("from {parent}\n").as_bytes());
            }
            for (path, mode, bytes) in *files {
                if *bytes == REMOVED.as_bytes() {
                    stream.extend_from_slice(format!("D {path}\n").as_bytes());
                    continue;
                }
                stream.extend_from_slice(
                    format!("M {mode} inline {path}\ndata {}\n", bytes.len()).as_bytes(),
                );
                stream.extend_from_slice(bytes);
                stream.push(b'\n');
            }
            stream.push(b'\n');
        }
        let ids = self.fast_import(&stream);
        self.times
            .borrow_mut()
            .extend(ids.iter().cloned().zip(whens));
        ids
    }

    /// A merge of `second` into `first`, keeping `first`'s files, with
    /// `message`, pointed at by the ref `to`; gives its id.
    pub fn merge(&self, first: &str, second: &str, message: &str, to: &str) -> String {
        let when = self.next_time();
        let id = self
            .fast_import(
                format!(
                    "commit {to}\nmark :1\nauthor Sam Vimes <vimes@example.com> {when} +0000\n\
                     committer Sam Vimes <vimes@example.com> {when} +0000\ndata {}\n{message}\n\
                     from {first}\nmerge {second}\n\n",
                    message.len()
                )
                .as_bytes(),
            )
            .remove(0);
        self.times.borrow_mut().insert(id.clone(), when);
        id
    }

    /// A minute after the last commit made, from a fixed start.
    fn next_time(&self) -> u64 {
        let n = self.made.get() + 1;
        self.made.set(n);
        1_700_000_000 + u64::from(n) * 60
    }

    /// Runs `git fast-import` on `stream` and gives the ids of its marks in
    /// order.
    fn fast_import(&self, stream: &[u8]) -> Vec<String> {
        let marks = self.bare.join(format!("marks-{}", self.made.get()));
        let mut child = Git::new("git")
            .arg("-C")
            .arg(&self.bare)
            .args(["fast-import", "--quiet", "--force"])
            .arg(format!("--export-marks={}", marks.display()))
            .stdin(std::process::Stdio::piped())
            .spawn()
            .expect("fast-import");
        {
            use std::io::Write;
            child
                .stdin
                .take()
                .expect("stdin")
                .write_all(stream)
                .expect("stream");
        }
        assert!(child.wait().expect("waits").success(), "fast-import");
        let marked = std::fs::read_to_string(&marks).expect("marks");
        let _ = std::fs::remove_file(&marks);
        let mut ids: Vec<(usize, String)> = marked
            .lines()
            .filter_map(|l| {
                let (mark, id) = l.split_once(' ')?;
                Some((mark.trim_start_matches(':').parse().ok()?, id.to_string()))
            })
            .collect();
        ids.sort();
        ids.into_iter().map(|(_, id)| id).collect()
    }
}

/// Runs each named case in order, printing its name as it starts, and fails naming
/// every case that panicked.
pub fn cases<C>(cases: &[(&'static str, C)], mut run: impl FnMut(&C)) {
    let failed: Vec<&str> = cases
        .iter()
        .filter(|(name, case)| {
            eprintln!("case: {name}");
            catch_unwind(AssertUnwindSafe(|| run(case))).is_err()
        })
        .map(|(name, _)| *name)
        .collect();
    assert!(
        failed.is_empty(),
        "{} of {} cases failed, each as printed above: {failed:?}",
        failed.len(),
        cases.len()
    );
}
