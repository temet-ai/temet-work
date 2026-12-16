//! What `temet-work change`, `show`, `search`, `code` and `ci` print, a project's own
//! file at its default branch's head, and the files a pull request changes
//! under a folder, read from the shared copy ([`crate::copy`]) except for `ci`.

use std::collections::BTreeMap;
use std::sync::Arc;

use temet_work_world::corpus::{self, CorpusFile, Rule};
use temet_work_world::files::{File, parse_project};
use temet_work_world::ids::ProjectId;
use temet_work_world::records::TEXT_BYTES;

use crate::copy::{Copies, Copy, Point};
use crate::{CheckRun, RunState};

mod function_reads;
use function_reads::comparison;
pub use function_reads::{FunctionChange, FunctionHead, TouchedFunctions, code, touched_functions};

/// The most lines a search prints; a line after them counts the rest.
pub const MOST_LINES: usize = 1000;

/// A repository a read looks in.
#[derive(Clone, Debug)]
pub struct Repo {
    /// The project.
    pub project: ProjectId,
    /// The code host's name for the repository.
    pub name: String,
    /// The code host's id, which the copy is kept under.
    pub host: String,
    /// Where git clones it from.
    pub url: String,
}

impl Repo {
    /// The project and the repository, as a refusal names them.
    fn what(&self) -> String {
        format!("{} ({})", self.project, self.name)
    }

    fn with<T>(
        &self,
        copies: &Copies,
        read: impl FnOnce(&Copy<'_>) -> Result<T, String>,
    ) -> Result<T, String> {
        copies.with(&self.host, &self.name, &self.url, read)
    }
}

/// One open pull request a change is read from.
#[derive(Clone, Debug)]
pub struct Pull {
    /// Its repository.
    pub repo: Repo,
    /// Its number.
    pub number: String,
    /// The ref of its head.
    pub head: String,
}

/// The first 12 characters of a commit id.
pub(crate) fn short(id: &str) -> &str {
    id.get(..12).unwrap_or(id)
}

/// An exclude pathspec for each path in `hide`; a folder's leaves out every file under it.
fn excluded(hide: &[String]) -> Vec<String> {
    hide.iter()
        .map(|p| format!(":(exclude){}", p.trim_end_matches('/')))
        .collect()
}

/// Text from git's output, whatever its bytes.
fn text(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

/// Each pull request whole, as the diff from where its branch left the default branch to
/// its head, or, `by_commit`, each commit with its id and message, under a line naming it.
/// The paths in `hide`, and every file under a folder in it, are left out.
pub fn change(
    copies: Arc<Copies>,
    pulls: Vec<Pull>,
    by_commit: bool,
    hide: Vec<String>,
) -> Result<String, String> {
    let excluded = excluded(&hide);
    let mut out = String::new();
    for (i, pull) in pulls.iter().enumerate() {
        let what = pull.repo.what();
        let part = pull.repo.with(&copies, |copy| {
            let (base, head) = comparison(
                copy,
                &what,
                &FunctionHead::Pull {
                    number: pull.number.clone(),
                    head: pull.head.clone(),
                },
            )?;
            let range = format!("{base}..{head}");
            let commits = text(copy.read(&["rev-list", "--count", &range])?)
                .trim()
                .parse::<u64>()
                .unwrap_or(0);
            let mut args = if by_commit {
                vec![
                    "log",
                    "--reverse",
                    "--no-color",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--format=commit %H%n%n%B",
                    "-p",
                    &range,
                ]
            } else {
                vec![
                    "diff",
                    "--no-color",
                    "--no-ext-diff",
                    "--no-textconv",
                    &base,
                    &head,
                ]
            };
            if !excluded.is_empty() {
                args.push("--");
                args.extend(excluded.iter().map(String::as_str));
            }
            let diff = copy.read(&args)?;
            let diff = text(diff);
            let commits = match commits {
                1 => "1 commit".to_string(),
                n => format!("{n} commits"),
            };
            let shown = if by_commit {
                "each commit"
            } else {
                "the whole change"
            };
            let mut part = format!(
                "{what}: pull request {}, {commits} from {} on the default branch to {}; \
                 {shown}:\n",
                pull.number,
                short(&base),
                short(&head),
            );
            if diff.trim().is_empty() {
                part.push_str("(no change)\n");
            } else {
                part.push_str(&diff);
                if !diff.ends_with('\n') {
                    part.push('\n');
                }
            }
            Ok(part)
        })?;
        if i > 0 {
            out.push('\n');
        }
        out.push_str(&part);
    }
    Ok(out)
}

/// Changed paths and line counts, with the same exclusions as the text diff.
pub fn files(copies: Arc<Copies>, pulls: Vec<Pull>, hide: Vec<String>) -> Result<String, String> {
    use temet_work_world::pane::{ChangedFile, FilesRead, PullFiles};
    let excluded = excluded(&hide);
    let mut out = FilesRead::default();
    for pull in pulls {
        let files = pull.repo.with(&copies, |copy| {
            let what = pull.repo.what();
            let head = copy.resolve(
                &Point::Pull {
                    number: pull.number.clone(),
                    head: pull.head.clone(),
                },
                &what,
            )?;
            let main = copy.resolve(&Point::Default, &what)?;
            let base = text(copy.read(&["merge-base", &main, &head])?)
                .trim()
                .to_string();
            let mut args = vec![
                "diff",
                "--numstat",
                "-z",
                "--no-renames",
                "--no-ext-diff",
                "--no-textconv",
                &base,
                &head,
                "--",
            ];
            args.extend(excluded.iter().map(String::as_str));
            let bytes = copy.read(&args)?;
            bytes
                .split(|b| *b == 0)
                .filter(|row| !row.is_empty())
                .map(|row| {
                    let row = String::from_utf8_lossy(row);
                    let mut fields = row.splitn(3, '\t');
                    let added = fields.next().and_then(|v| v.parse().ok());
                    let removed = fields.next().and_then(|v| v.parse().ok());
                    let path = fields
                        .next()
                        .ok_or("git numstat returned a row without a path")?
                        .to_string();
                    Ok(ChangedFile {
                        path,
                        added,
                        removed,
                    })
                })
                .collect::<Result<Vec<_>, String>>()
        })?;
        out.pulls.push(PullFiles {
            project: pull.repo.project,
            number: pull.number,
            files,
        });
    }
    serde_json::to_string(&out).map_err(|e| e.to_string())
}

/// What a pull request's branch got since a commit, as [`pushed_since`] reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pushed {
    /// The commit at its head.
    pub now: String,
    /// Whether the commit asked for is no longer on the branch.
    pub rewritten: bool,
    /// The commits since, oldest first, at most the most asked for.
    pub commits: Vec<temet_work_world::handover::HandoverCommit>,
    /// How many more commits there are than `commits` lists.
    pub more: u64,
}

/// The commits pull request `pull` got since `then`, else since its branch left the
/// default branch, when `then` is not given or no longer on the branch, at most `most` of them.
pub fn pushed_since(
    copies: &Copies,
    pull: &Pull,
    then: Option<&str>,
    most: usize,
) -> Result<Pushed, String> {
    let what = pull.repo.what();
    pull.repo.with(copies, |copy| {
        let now = copy.resolve(
            &Point::Pull {
                number: pull.number.clone(),
                head: pull.head.clone(),
            },
            &what,
        )?;
        let kept = match then.filter(|t| t.len() >= 4 && t.chars().all(|c| c.is_ascii_hexdigit())) {
            Some(t) => {
                let ran = copy.read_with_code(&["merge-base", "--is-ancestor", t, &now])?;
                ran.code == Some(0)
            }
            None => false,
        };
        let from = match then {
            Some(t) if kept => t.to_string(),
            _ => {
                let main = copy.resolve(&Point::Default, &what)?;
                text(copy.read(&["merge-base", &main, &now]).map_err(|e| {
                    format!(
                        "pull request {} of {what} shares no history with its default branch: {e}",
                        pull.number
                    )
                })?)
                .trim()
                .to_string()
            }
        };
        let range = format!("{from}..{now}");
        let total = text(copy.read(&["rev-list", "--count", &range])?)
            .trim()
            .parse::<u64>()
            .unwrap_or(0);
        let max = format!("--max-count={most}");
        let listed = text(copy.read(&[
            "log",
            "--reverse",
            "--no-color",
            "--format=%H%x1f%s",
            &max,
            &range,
        ])?);
        let commits: Vec<temet_work_world::handover::HandoverCommit> = listed
            .lines()
            .filter_map(|l| l.split_once('\x1f'))
            .map(
                |(sha, subject)| temet_work_world::handover::HandoverCommit {
                    sha: sha.to_string(),
                    subject: subject.to_string(),
                },
            )
            .collect();
        Ok(Pushed {
            now,
            rewritten: then.is_some() && !kept,
            more: total.saturating_sub(commits.len() as u64),
            commits,
        })
    })
}

/// The text of the file at `path` at `commit`; none when the commit has no
/// file there, as when the path is missing or names a folder.
fn file_at(copy: &Copy<'_>, commit: &str, path: &str) -> Result<Option<String>, String> {
    let object = format!("{commit}:{}", tidy(path));
    let kind = copy.read_with_code(&["cat-file", "-t", &object])?;
    if kind.code != Some(0) || text(kind.out).trim() != "blob" {
        return Ok(None);
    }
    copy.read(&["cat-file", "blob", &object])
        .map(|b| Some(text(b)))
}

/// What a commit holds at a project's stage file's path.
enum FlowFile {
    /// No such path.
    Absent,
    /// The file's text.
    Text(String),
    /// Something is there and could not be read, with why, without what git printed.
    Unread(&'static str),
}

/// Reads the stage file at `commit`, in as many git calls as [`file_at`]. The error is a
/// failure to look the path up, which says nothing of the file.
fn flow_at(copy: &Copy<'_>, commit: &str) -> Result<FlowFile, String> {
    let path = temet_work_world::flow::FILE;
    let listed = text(copy.read(&["ls-tree", "-z", "--full-tree", commit, "--", path])?);
    let mut entry = listed.split(['\t', '\0']).next().unwrap_or("").split(' ');
    let (_, kind, object) = (entry.next(), entry.next(), entry.next());
    let (Some(kind), Some(object)) = (kind, object) else {
        return Ok(FlowFile::Absent);
    };
    if kind != "blob" {
        return Ok(FlowFile::Unread("it is not a file"));
    }
    let Ok(bytes) = copy.read(&["cat-file", "blob", object]) else {
        return Ok(FlowFile::Unread("git could not read it"));
    };
    Ok(String::from_utf8(bytes).map_or(FlowFile::Unread("it is not UTF-8 text"), FlowFile::Text))
}

/// A project's own file and the brief files it names, as read at one commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectFile {
    /// The file's text; none when the commit has no such file.
    pub text: Option<String>,
    /// The text of each brief file it names that is at the commit, by its
    /// path as the file writes it.
    pub briefs: BTreeMap<String, String>,
    /// Why the stage file could not be read, though the commit has one.
    pub flow_unread: Option<String>,
}

/// What a read of a project's own file at its default branch's head found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectFileAt {
    pub push: Option<crate::feed::Push>,
    /// The commit at the head of the default branch.
    pub commit: String,
    /// The files, when that commit is not the one read before; none when it is.
    pub file: Option<ProjectFile>,
    /// What landed on the default branch since the commit [`Since`] names, up
    /// to the head; none when the read was to list nothing, or nothing landed
    /// since; why, when git could not list it.
    pub landed: Option<Result<Range, String>>,
}

/// Where a read starts listing what landed on the default branch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Since {
    /// It lists nothing: this daemon does not report the project's commits,
    /// or a report of them is being made.
    Off,
    /// Nothing was reported before: the count starts at the head.
    Start,
    /// After this commit, the last one reported.
    After(String),
}

/// What landed on the default branch from where [`Since`] says up to `upto`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Range {
    /// The last commit on the default branch it covers: the head, or the last
    /// one the cap let in.
    pub upto: String,
    /// The commits, parents before children.
    pub commits: Vec<NewCommit>,
    /// Whether commits after `upto` were left for a later read.
    pub cut: bool,
}

impl Range {
    /// A range with no commit, which moves the count to `upto`.
    fn at(upto: &str) -> Self {
        Self {
            upto: upto.to_string(),
            commits: Vec::new(),
            cut: false,
        }
    }
}

/// One commit of a [`Range`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewCommit {
    pub files: Option<Vec<String>>,
    /// Its id.
    pub commit: String,
    /// Its committer time, in milliseconds since 1970.
    pub at_ms: u64,
    /// Whether it is on the default branch's first-parent line; false for a
    /// commit of a merged branch, kept only because it reverts one.
    pub landed: bool,
    /// The commits its message says it reverts.
    pub reverts: Vec<String>,
}

/// Reads `repo`'s own file (`.temet-work/config.toml`) and the brief files it
/// names at the head of its default branch, unless that head is still `last` and it is
/// not asked `again`, and lists the commits since `since` under the same fetch.
pub fn project_file(
    copies: Arc<Copies>,
    repo: Repo,
    last: Option<String>,
    again: bool,
    since: Since,
    cap: usize,
) -> Result<ProjectFileAt, String> {
    let what = repo.what();
    repo.with(&copies, |copy| {
        let commit = copy.resolve(&Point::Default, &what)?;
        let mut ids = Vec::new();
        let landed = landed_since(copy, &commit, &since, cap, &mut ids);
        if !again && last.as_deref() == Some(commit.as_str()) {
            return Ok(ProjectFileAt {
                push: None,
                commit,
                file: None,
                landed,
            });
        }
        let text = file_at(copy, &commit, File::Project.path())?;
        let mut briefs = BTreeMap::new();
        if let Some(Ok(parsed)) = text.as_deref().map(parse_project) {
            for path in parsed.briefs.values() {
                if briefs.contains_key(path) {
                    continue;
                }
                if let Some(brief) = file_at(copy, &commit, path)? {
                    briefs.insert(path.clone(), brief);
                }
            }
        }
        let mut flow_unread = None;
        let flow = match flow_at(copy, &commit)? {
            FlowFile::Absent => None,
            FlowFile::Text(flow) => Some(flow),
            FlowFile::Unread(why) => {
                flow_unread = Some(why.to_string());
                None
            }
        };
        if let Some(flow) = flow {
            let named = temet_work_world::flow::parse(&flow)
                .map(|f| f.agent_paths())
                .unwrap_or_default();
            briefs.insert(temet_work_world::flow::FILE.to_string(), flow);
            for path in named {
                if let Some(agent) = file_at(copy, &commit, &path)? {
                    briefs.insert(path, agent);
                }
            }
        }
        let push = last
            .filter(|id| crate::feed::commit(id) && *id != commit)
            .and_then(|before| {
                let branch = self::text(copy.read(&["symbolic-ref", "--quiet", "HEAD"]).ok()?);
                let branch = branch.trim().strip_prefix("refs/heads/")?.to_string();
                let exact = matches!(&since,Since::After(id) if id==&before);
                if !exact {
                    ids.clear();
                }
                let complete = !ids.is_empty()
                    && ids.len() <= crate::feed::COMMITS
                    && matches!(&landed,Some(Ok(range)) if !range.cut && range.upto==commit);
                ids.truncate(crate::feed::COMMITS);
                Some(crate::feed::Push {
                    branch,
                    before,
                    after: commit.clone(),
                    commits: ids,
                    complete,
                })
            });
        Ok(ProjectFileAt {
            push,
            commit,
            file: Some(ProjectFile {
                text,
                briefs,
                flow_unread,
            }),
            landed,
        })
    })
}

/// The default branch's commits since `since`: none for [`Since::Off`] or `since` at `head`; an
/// empty range at `head` for [`Since::Start`] or a commit the copy lacks; else the first `cap`
/// first-parent commits after it, with each merged commit that reverts one.
fn landed_since(
    copy: &Copy<'_>,
    head: &str,
    since: &Since,
    cap: usize,
    ids: &mut Vec<String>,
) -> Option<Result<Range, String>> {
    match since {
        Since::Off => None,
        Since::Start => Some(Ok(Range::at(head))),
        Since::After(from) if from == head => None,
        Since::After(from) => Some(list_landed(copy, from, head, cap, ids).map_err(|e| {
            format!(
                "git could not list the commits after {} on the default branch: {e}",
                short(from)
            )
        })),
    }
}

/// See [`landed_since`].
fn list_landed(
    copy: &Copy<'_>,
    from: &str,
    head: &str,
    cap: usize,
    ids: &mut Vec<String>,
) -> Result<Range, String> {
    if copy.commit(from)?.is_none() {
        return Ok(Range::at(head));
    }
    let firsts = text(copy.read(&[
        "rev-list",
        "--first-parent",
        "--reverse",
        "--end-of-options",
        &format!("{from}..{head}"),
        "--",
    ])?);
    let firsts: Vec<&str> = firsts.split_whitespace().collect();
    let taken = &firsts[..firsts.len().min(cap.max(1))];
    let Some(upto) = taken.last() else {
        return Ok(Range::at(head));
    };
    let log = copy.bounded_read(
        &[
            "log",
            "-z",
            "--diff-merges=first-parent",
            "--name-only",
            "--no-renames",
            "--no-ext-diff",
            "--no-textconv",
            "--topo-order",
            "--reverse",
            "--format=%x00%H%n%ct%n%B",
            "--end-of-options",
            &format!("{from}..{upto}"),
            "--",
        ],
        None,
        64 * 1024 * 1024,
    )?;
    let log = String::from_utf8_lossy(&log);
    let mut commits = Vec::new();
    for entry in log.split("\0\0") {
        let mut fields = entry.trim_start_matches('\0').split('\0');
        let mut lines = fields.next().unwrap_or_default().splitn(3, '\n');
        let (Some(id), Some(at)) = (lines.next(), lines.next()) else {
            continue;
        };
        let id = id.trim();
        if id.is_empty() {
            continue;
        }
        if ids.len() <= crate::feed::COMMITS {
            ids.push(id.to_owned());
        }
        let reverts = reverts_in(lines.next().unwrap_or_default());
        let landed = taken.contains(&id);
        if !landed && reverts.is_empty() {
            continue;
        }
        let files = (entry.len() <= TEXT_BYTES && !entry.contains('\u{fffd}')).then(|| {
            temet_work_world::history::names(fields.enumerate().filter_map(|(n, path)| {
                let path = if n == 0 {
                    path.strip_prefix('\n').unwrap_or(path)
                } else {
                    path
                };
                (!path.is_empty()).then(|| path.to_owned())
            }))
        });
        commits.push(NewCommit {
            files,
            commit: id.to_string(),
            at_ms: at.trim().parse::<u64>().unwrap_or(0).saturating_mul(1000),
            landed,
            reverts,
        });
    }
    Ok(Range {
        upto: (*upto).to_string(),
        commits,
        cut: firsts.len() > taken.len(),
    })
}

/// The commits a message says it reverts: each 40-hex id on a line that
/// starts `This reverts commit `, as git's revert writes it, with or without a `.` or `,` after
/// the id, each once.
fn reverts_in(message: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for line in message.lines() {
        let Some(rest) = line.trim().strip_prefix("This reverts commit ") else {
            continue;
        };
        let id: String = rest.chars().take_while(char::is_ascii_hexdigit).collect();
        let after = rest[id.len()..].chars().next();
        if id.len() != 40 || !matches!(after, None | Some('.' | ',' | ' ')) {
            continue;
        }
        let id = id.to_ascii_lowercase();
        if !found.contains(&id) {
            found.push(id);
        }
    }
    found
}

/// What a change does to one file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Touch {
    /// It adds the file.
    Adds,
    /// It edits it, or changes its kind or mode.
    Edits,
    /// It removes it.
    Removes,
}

impl Touch {
    /// The verb, as a refusal names it.
    pub fn word(self) -> &'static str {
        match self {
            Self::Adds => "adds",
            Self::Edits => "edits",
            Self::Removes => "removes",
        }
    }
}

/// Whether `path`, from the repository's top, is `folder` or under it.
fn under(path: &str, folder: &str) -> bool {
    path == folder
        || path
            .strip_prefix(folder)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// What a pull request's change does under a folder, as read at one commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TouchedAt {
    pub paths: Option<Vec<String>>,
    /// The default branch head used to find the merge base.
    pub main: String,
    /// The commit at the pull request's head when it was read.
    pub head: String,
    /// Where its branch left the default branch: the merge base of the two.
    pub base: String,
    /// Each file under the folder that the change adds, edits or removes.
    pub files: Vec<(String, Touch)>,
}

/// Each file under `folder`, a folder at the repository's top, that the pull
/// request's change adds, edits or removes, as `change` reads it, with the
/// commit at its head. A move out of or into the folder counts as a removal or an add.
pub fn touched(copies: Arc<Copies>, pull: Pull, folder: &str) -> Result<TouchedAt, String> {
    let what = pull.repo.what();
    pull.repo.with(&copies, |copy| {
        let head = copy.resolve(
            &Point::Pull {
                number: pull.number.clone(),
                head: pull.head.clone(),
            },
            &what,
        )?;
        let main = copy.resolve(&Point::Default, &what)?;
        let base = text(copy.read(&["merge-base", &main, &head]).map_err(|e| {
            format!(
                "pull request {} of {what} shares no history with its default branch: {e}",
                pull.number
            )
        })?)
        .trim()
        .to_string();
        let listed = copy.bounded_read(
            &[
                "diff",
                "--name-status",
                "--no-renames",
                "--no-ext-diff",
                "-z",
                &base,
                &head,
                "--",
            ],
            None,
            64 * 1024 * 1024,
        )?;
        let listed = String::from_utf8_lossy(&listed);
        let mut paths = (listed.len() <= TEXT_BYTES
            && matches!(listed, std::borrow::Cow::Borrowed(_)))
        .then(Vec::new);
        let mut fields = listed.split('\0');
        let mut found = Vec::new();
        while let (Some(status), Some(path)) = (fields.next(), fields.next()) {
            if let Some(paths) = &mut paths {
                paths.push(path.to_owned());
            }
            if !under(path, folder) {
                continue;
            }
            let touch = match status.chars().next() {
                Some('A') => Touch::Adds,
                Some('D') => Touch::Removes,
                _ => Touch::Edits,
            };
            found.push((path.to_string(), touch));
        }
        Ok(TouchedAt {
            paths: paths.map(|p| temet_work_world::history::names(p.into_iter())),
            main,
            head,
            base,
            files: found,
        })
    })
}

/// The diff of the Rust and Python files of `repo`'s copy from `base` to
/// `head`, with renames found, as [`crate::tests_diff::test_changes`] reads it.
/// Both commits are in the copy: [`touched`] read them just before.
pub fn test_diff(
    copies: Arc<Copies>,
    repo: &Repo,
    base: &str,
    head: &str,
) -> Result<String, String> {
    repo.with(&copies, |copy| {
        Ok(text(copy.read(&[
            "diff",
            "-M",
            "--no-ext-diff",
            "--no-color",
            base,
            head,
            "--",
            "*.rs",
            "*.py",
        ])?))
    })
}

/// The added and removed lines and changed files between two commits.
pub fn size(
    copies: Arc<Copies>,
    repo: &Repo,
    project: &temet_work_world::ids::ProjectId,
    base: &str,
    head: &str,
) -> Result<temet_work_world::tests_changed::ChangeSize, String> {
    repo.with(&copies, |copy| {
        let stats = text(copy.read(&[
            "diff",
            "--numstat",
            "-z",
            "-M",
            "--no-ext-diff",
            "--no-textconv",
            base,
            head,
            "--",
        ])?);
        let mut size = temet_work_world::tests_changed::ChangeSize {
            repo: project.clone(),
            added: 0,
            removed: 0,
            files: 0,
        };
        let mut entries = stats.split('\0').filter(|s| !s.is_empty());
        while let Some(entry) = entries.next() {
            let mut fields = entry.splitn(3, '\t');
            let (Some(added), Some(removed), Some(path)) =
                (fields.next(), fields.next(), fields.next())
            else {
                return Err("git returned an unreadable change size".into());
            };
            size.added += if added == "-" {
                0
            } else {
                added.parse::<u64>().map_err(|e| e.to_string())?
            };
            size.removed += if removed == "-" {
                0
            } else {
                removed.parse::<u64>().map_err(|e| e.to_string())?
            };
            size.files += 1;
            if path.is_empty() {
                entries.next();
                entries.next();
            }
        }
        Ok(size)
    })
}

/// A merged pull request's change as a case keeps it ([`merged_change`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MergedChange {
    /// The commit at its head.
    pub head: String,
    /// Where the head last left the default branch: the merge base of the
    /// head and the default branch just before the merge.
    pub base: String,
    /// The diff from `base` to `head`, as [`change`] makes it.
    pub diff: String,
    /// The test files the diff adds or changes.
    pub tests: Vec<String>,
}

/// The change of merged pull request `pull`, read from the copy: the diff from the merge
/// base of `head` (else the fetched head) and `merge`'s first parent, to the head. Over
/// `most` bytes is [`Refusal::TooLarge`]; a git that fails is [`Refusal::Unreadable`].
pub fn merged_change(
    copies: &Copies,
    pull: &Pull,
    head: &str,
    merge: &str,
    most: usize,
) -> Result<MergedChange, temet_work_world::cases::Refusal> {
    use temet_work_world::cases::Refusal;
    let what = pull.repo.what();
    let read = pull.repo.with(copies, |copy| {
        let fetched = copy.resolve(
            &Point::Pull {
                number: pull.number.clone(),
                head: pull.head.clone(),
            },
            &what,
        )?;
        let head = if head.is_empty() {
            fetched
        } else {
            copy.resolve(&Point::Commit(head.to_string()), &what)?
        };
        let merge = copy.resolve(&Point::Commit(merge.to_string()), &what)?;
        let before = format!("{merge}^1");
        let base = text(copy.read(&["merge-base", &head, &before]).map_err(|e| {
            format!(
                "pull request {} of {what} shares no history with the default branch before \
                 its merge {}: {e}",
                pull.number,
                short(&merge)
            )
        })?)
        .trim()
        .to_string();
        let diff = copy.read(&[
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            &base,
            &head,
        ])?;
        if diff.len() > most {
            return Ok(None);
        }
        let names = text(copy.read(&[
            "diff",
            "--name-only",
            "--no-renames",
            "--diff-filter=AM",
            "--no-ext-diff",
            "-z",
            &base,
            &head,
        ])?);
        let tests = names
            .split('\0')
            .filter(|p| !p.is_empty() && temet_work_world::tests_changed::is_test_path(p))
            .map(str::to_string)
            .collect();
        Ok(Some(MergedChange {
            head,
            base,
            diff: text(diff),
            tests,
        }))
    });
    match read {
        Ok(Some(change)) => Ok(change),
        Ok(None) => Err(Refusal::TooLarge),
        Err(why) => Err(Refusal::Unreadable { why }),
    }
}

/// One instruction file of a commit, as a corpus read found it: its facts, and
/// its text when that is to be kept. It prints no text.
pub struct Instruction {
    /// Its path, hash, size and whether its text is kept.
    pub file: CorpusFile,
    /// Its text, when `file.kept`.
    pub text: Option<String>,
}

impl std::fmt::Debug for Instruction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Instruction")
            .field("file", &self.file)
            .field(
                "text",
                &self.text.as_ref().map(|t| format!("{} bytes", t.len())),
            )
            .finish()
    }
}

/// The regular files `rules` take in the tree of `commit`, by path, each with
/// the hash of its bytes, its size, and its text when that is UTF-8 and at
/// most [`TEXT_BYTES`].
pub fn instructions(
    copies: Arc<Copies>,
    repo: Repo,
    commit: String,
    rules: &[Rule],
) -> Result<Vec<Instruction>, String> {
    let what = repo.what();
    repo.with(&copies, |copy| {
        let commit = copy.resolve(&Point::Commit(commit), &what)?;
        let listed = copy.read(&["ls-tree", "-r", "-z", &commit])?;
        let mut read: BTreeMap<String, (String, u64, Option<String>)> = BTreeMap::new();
        let mut found = Vec::new();
        for entry in listed.split(|b| *b == 0).filter(|e| !e.is_empty()) {
            let Some(at) = entry.iter().position(|b| *b == b'\t') else {
                continue;
            };
            let (meta, path) = (&entry[..at], &entry[at + 1..]);
            let Ok(meta) = std::str::from_utf8(meta) else {
                continue;
            };
            let Ok(path) = std::str::from_utf8(path) else {
                continue;
            };
            let mut meta = meta.split(' ');
            let (Some(mode), Some("blob"), Some(object)) = (meta.next(), meta.next(), meta.next())
            else {
                continue;
            };
            if !matches!(mode, "100644" | "100755") || !corpus::matches(rules, path) {
                continue;
            }
            if !read.contains_key(object) {
                let bytes = copy.read(&["cat-file", "blob", object])?;
                let sha256 = corpus::hash_of(&bytes);
                let size = bytes.len() as u64;
                let kept = if bytes.len() <= TEXT_BYTES {
                    String::from_utf8(bytes).ok()
                } else {
                    None
                };
                read.insert(object.to_string(), (sha256, size, kept));
            }
            let (sha256, size, text) = &read[object];
            found.push(Instruction {
                file: CorpusFile {
                    path: path.to_string(),
                    sha256: sha256.clone(),
                    size: *size,
                    kept: text.is_some(),
                },
                text: text.clone(),
            });
        }
        found.sort_by(|a, b| a.file.path.cmp(&b.file.path));
        Ok(found)
    })
}

/// The path as a tree path: no slash at either end, and `.` for the top.
fn tidy(path: &str) -> String {
    let path = path.trim().trim_matches('/');
    if path == "." {
        String::new()
    } else {
        path.to_string()
    }
}

/// Resolve the default head once and inspect the flow and its agent folder at that commit.
pub fn offers(
    copies: Arc<Copies>,
    repo: Repo,
    runtimes: Vec<temet_work_world::role_choice::Offer>,
    hide: Vec<String>,
) -> Result<String, String> {
    use temet_work_world::flow;
    use temet_work_world::offering::is_hidden;
    let what = repo.what();
    repo.with(&copies, |copy| {
        let commit = copy.resolve(&Point::Default, &what)?;
        let (mut referenced, mut present) = (Vec::new(), Vec::new());
        if !is_hidden(&hide, flow::FILE) {
            let files = copy
                .read(&[
                    "--literal-pathspecs",
                    "ls-tree",
                    "-z",
                    &commit,
                    "--",
                    flow::FILE,
                ])
                .map_err(|why| format!("{what} cannot look up {}: {why}", flow::FILE))?;
            let facts = if files.is_empty() {
                flow::default_facts()
            } else {
                if !regular(&files) {
                    return Err(format!("{what}: {} must be a regular file", flow::FILE));
                }
                let bytes = copy
                    .read(&["cat-file", "blob", &format!("{commit}:{}", flow::FILE)])
                    .map_err(|why| format!("{what} cannot read {}: {why}", flow::FILE))?;
                let body = std::str::from_utf8(&bytes)
                    .map_err(|_| format!("{what}: {} is not UTF-8", flow::FILE))?;
                let parsed = flow::parse(body)
                    .map_err(|_| format!("{what}: invalid {} at {commit}", flow::FILE))?;
                for path in parsed.agent_files().into_values() {
                    let path = agent_path(&path, &what)?;
                    if !is_hidden(&hide, &path) {
                        referenced.push(path);
                    }
                }
                parsed.facts.or_defaults()
            };
            let folder = agent_path(facts.agents.as_deref().unwrap_or_default(), &what)?;
            let mut args = vec!["--literal-pathspecs", "ls-tree", "-z", &commit];
            let prefix = if folder.is_empty() {
                String::new()
            } else {
                format!("{folder}/")
            };
            if !prefix.is_empty() {
                args.extend(["--", &prefix]);
            }
            let tree = copy
                .read(&args)
                .map_err(|why| format!("{what} cannot list the agents folder: {why}"))?;
            for entry in tree.split(|&b| b == 0).filter(|row| regular(row)) {
                let Some(tab) = entry.iter().position(|&b| b == b'\t') else {
                    continue;
                };
                let Ok(path) = std::str::from_utf8(&entry[tab + 1..]) else {
                    continue;
                };
                let Some(name) = path.strip_prefix(&prefix) else {
                    continue;
                };
                if name.ends_with(".md") && !name.contains('/') && !is_hidden(&hide, path) {
                    present.push(path.to_owned());
                }
            }
        }
        for paths in [&mut referenced, &mut present] {
            paths.sort();
            paths.dedup();
        }
        Ok(serde_json::json!({
            "project":repo.project,"commit":commit,"runtimes":runtimes,
            "referenced_agent_files":referenced,"agent_files":present
        })
        .to_string())
    })
}

fn regular(entry: &[u8]) -> bool {
    entry.starts_with(b"100644 blob ") || entry.starts_with(b"100755 blob ")
}

/// The same repository-relative spelling for Git and for the analyst's hidden paths.
fn agent_path(raw: &str, what: &str) -> Result<String, String> {
    if raw.starts_with('/') || raw.contains(['\0', '\\']) || raw.split('/').any(|name| name == "..")
    {
        return Err(format!(
            "{what}: an agent path in .temet/flow.toml must stay inside the repository"
        ));
    }
    Ok(raw
        .split('/')
        .filter(|s| !s.is_empty() && *s != ".")
        .collect::<Vec<_>>()
        .join("/"))
}

/// The file at `path` at `point`, or, for a directory, its entries, one per
/// line with a slash after each directory. `at` names the point in words.
pub fn show(
    copies: Arc<Copies>,
    repo: Repo,
    path: String,
    point: Point,
    at: String,
) -> Result<String, String> {
    let what = repo.what();
    let path = tidy(&path);
    repo.with(&copies, |copy| {
        let commit = copy.resolve(&point, &what)?;
        let object = format!("{commit}:{path}");
        let named = if path.is_empty() {
            "its top folder".to_string()
        } else {
            path.clone()
        };
        let kind = copy
            .read(&["cat-file", "-t", &object])
            .map(text)
            .map_err(|_| format!("{what} has no {named} at {at}"))?;
        match kind.trim() {
            "blob" => {
                let bytes = copy.read(&["cat-file", "blob", &object])?;
                if bytes.iter().take(8000).any(|b| *b == 0) {
                    return Ok(format!(
                        "{named} is a binary file of {} bytes at {at}\n",
                        bytes.len()
                    ));
                }
                Ok(text(bytes))
            }
            "tree" => {
                let listed = text(copy.read(&["ls-tree", "-z", &object])?);
                let mut lines = String::new();
                for entry in listed.split('\0').filter(|e| !e.is_empty()) {
                    let Some((meta, name)) = entry.split_once('\t') else {
                        continue;
                    };
                    match meta.split(' ').nth(1) {
                        Some("tree") => lines.push_str(&format!("{name}/\n")),
                        Some("commit") => lines.push_str(&format!("{name} (a submodule)\n")),
                        _ => lines.push_str(&format!("{name}\n")),
                    }
                }
                if lines.is_empty() {
                    lines = format!("{named} is empty at {at}\n");
                }
                Ok(lines)
            }
            "commit" => Ok(format!("{named} is a submodule at {at}\n")),
            other => Err(format!(
                "{named} at {at} is a git {other}, not a file or a folder"
            )),
        }
    })
}

/// Each line of the repository's files at `point` that matches `pattern`, an
/// extended regular expression, as `path:line:text`; at most [`MOST_LINES`],
/// then a line counting the rest. Says so when nothing matches.
pub fn search(
    copies: Arc<Copies>,
    repo: Repo,
    pattern: String,
    point: Point,
    at: String,
    hide: Vec<String>,
) -> Result<String, String> {
    let what = repo.what();
    if pattern.is_empty() {
        return Err("search needs a pattern".into());
    }
    let excluded = excluded(&hide);
    repo.with(&copies, |copy| {
        let commit = copy.resolve(&point, &what)?;
        let mut args = vec![
            "grep",
            "-n",
            "-I",
            "--no-color",
            "-E",
            "-e",
            &pattern,
            &commit,
            "--",
        ];
        args.extend(excluded.iter().map(String::as_str));
        let found = copy.read_with_code(&args)?;
        let out = match found.code {
            Some(0) => text(found.out),
            Some(1) => return Ok(format!("no line matches {pattern} in {what} at {at}\n")),
            _ => return Err(format!("search for {pattern} in {what}: {}", found.err)),
        };
        let prefix = format!("{commit}:");
        let lines: Vec<&str> = out
            .lines()
            .map(|l| l.strip_prefix(&prefix).unwrap_or(l))
            .collect();
        let mut text: String = lines
            .iter()
            .take(MOST_LINES)
            .map(|l| format!("{l}\n"))
            .collect();
        if lines.len() > MOST_LINES {
            text.push_str(&format!(
                "and {} more matching lines not printed; give a narrower pattern\n",
                lines.len() - MOST_LINES
            ));
        }
        Ok(text)
    })
}

/// One pull request's checks as `temet-work ci` prints them: a line for the
/// pull request, a line for each check with its state, then each failing
/// check's failed steps' output, or its summary and web address when it has no log.
pub fn ci(what: &str, number: &str, merged: bool, runs: &[CheckRun]) -> String {
    let merged = if merged { " (merged)" } else { "" };
    let mut out = format!("{what}: pull request {number}{merged}\n");
    if runs.is_empty() {
        out.push_str("  no checks reported\n");
        return out;
    }
    for run in runs {
        out.push_str(&format!("  {}: {}\n", run.name, run.state.word()));
    }
    for run in runs.iter().filter(|r| r.state == RunState::Failed) {
        match &run.log {
            Some(log) => {
                out.push_str(&format!("\nThe output of {}'s failed steps:\n", run.name));
                out.push_str(log);
                if !log.ends_with('\n') {
                    out.push('\n');
                }
            }
            None => {
                let summary = if run.summary.trim().is_empty() {
                    "it gives no summary".to_string()
                } else {
                    run.summary.trim().to_string()
                };
                let address = run
                    .address
                    .as_ref()
                    .map_or_else(|| "and no web address".to_string(), |a| a.clone());
                out.push_str(&format!(
                    "\n{} keeps no log the code host gives: {summary}\n{address}\n",
                    run.name
                ));
            }
        }
    }
    out
}

pub(crate) fn workflow_agents(
    copies: Arc<Copies>,
    repo: Repo,
    read: &temet_work_world::workflow::RoleRead,
) -> Result<BTreeMap<String, String>, String> {
    use temet_work_world::workflow::{ROLE_BYTES, ROLES_BYTES};
    repo.with(&copies, |copy| {
        let commit = copy.resolve(&Point::Commit(read.commit.clone()), &repo.what())?;
        let mut remaining = ROLES_BYTES;
        let mut texts = BTreeMap::new();
        for (name, file) in &read.files {
            let label = format!("{}: agent {name} at {}", file.stage, file.path);
            let object = format!("{commit}:{}", file.path);
            let size = copy
                .read(&["cat-file", "-s", &object])
                .map_err(|e| format!("{label}: {e}"))?;
            let size = text(size)
                .trim()
                .parse::<usize>()
                .map_err(|e| format!("{label}: {e}"))?;
            if size > ROLE_BYTES || size > remaining {
                return Err(format!("{label} exceeds the workflow role file size limit"));
            }
            remaining -= size;
            let bytes = copy
                .read(&["cat-file", "blob", &object])
                .map_err(|e| format!("{label}: {e}"))?;
            texts.insert(
                name.clone(),
                String::from_utf8(bytes).map_err(|e| format!("{label}: {e}"))?,
            );
        }
        Ok(texts)
    })
}

const PROMPT_READ: usize = 512 * 1024;

fn pinned(copy: &Copy<'_>, what: &str, sha: &str) -> Result<String, String> {
    let found = copy.resolve(&Point::Commit(sha.into()), what)?;
    if found != sha {
        return Err(format!("expected commit {sha}, found {found}"));
    }
    Ok(found)
}

pub(crate) fn gather(
    copies: &Copies,
    pull: &Pull,
    request: &temet_work_world::prompt::Request,
) -> Result<temet_work_world::prompt::Change, String> {
    let project = &pull.repo.project;
    let what = pull.repo.what();
    pull.repo.with(copies, |copy| {
        let tip = || {
            copy.resolve(
                &Point::Pull {
                    number: pull.number.clone(),
                    head: pull.head.clone(),
                },
                &what,
            )
        };
        let head = match request.heads.get(project).filter(|h| !h.is_empty()) {
            Some(sha) => {
                if copy.commit(sha)?.as_ref() != Some(sha) {
                    tip()?;
                }
                pinned(copy, &what, sha)?
            }
            None => tip()?,
        };
        let read = |args: &[&str]| copy.bounded_read(args, None, PROMPT_READ).map(text);
        let diff = |from: &str| {
            read(&[
                "diff",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                from,
                &head,
                "--",
            ])
        };
        let delta = request.wants_delta(project).then(|| {
            let from = request
                .previous_head(project)
                .ok_or("no matching previous head")?;
            if from == head {
                return Ok(String::new());
            }
            pinned(copy, &what, from)?;
            diff(from)
        });
        let base = copy
            .resolve(&Point::Default, &what)
            .and_then(|main| read(&["merge-base", &main, &head]))
            .map(|s| s.trim().to_owned());
        let mut change = match base {
            Ok(base) => {
                let range = format!("{base}..{head}");
                let commits = read(&["log", "--reverse", "--format=%H %s", &range, "--"]);
                let patch = diff(&base);
                let mut files = None;
                let functions =
                    function_reads::changes_at(copy, base.clone(), head.clone(), &[], &mut files)
                        .and_then(|touched| excerpts(copy, &touched));
                temet_work_world::prompt::Change {
                    files,
                    project: project.clone(),
                    head: head.clone(),
                    base,
                    commits,
                    patch,
                    functions,
                    delta: None,
                }
            }
            Err(why) => request.failed(project, &why),
        };
        change.head = head;
        change.delta = delta;
        Ok(change)
    })
}

fn excerpts(copy: &Copy<'_>, touched: &TouchedFunctions) -> Result<String, String> {
    use std::fmt::Write;
    let before = copy.function_index(&touched.base)?;
    let after = copy.function_index(&touched.head)?;
    let mut selected = Vec::new();
    let mut blobs = BTreeMap::new();
    let mut size = 0;
    let mut out = String::new();
    for change in &touched.changes {
        let (index, range, kind) = match (&change.before, &change.after) {
            (None, Some(range)) => (&after, range, "added"),
            (Some(_), Some(range)) => (&after, range, "edited"),
            (Some(range), None) => (&before, range, "removed"),
            _ => continue,
        };
        let file = index
            .files
            .iter()
            .find(|f| *f.path == change.path)
            .ok_or("missing indexed file")?;
        let definition = file
            .functions
            .iter()
            .find(|f| *f.name == change.name && f.start == *range.start() && f.end == *range.end())
            .ok_or("missing indexed function")?;
        if !blobs.contains_key(&file.blob) {
            if size + file.size > 8 * 1024 * 1024 {
                break;
            }
            blobs.insert(&file.blob, (file.size, &[][..]));
            size += file.size;
        }
        selected.push((kind, file, definition));
        if selected.len() >= 1024 {
            break;
        }
    }
    if !blobs.is_empty() {
        let ids: String = blobs.keys().map(|id| format!("{id}\n")).collect();
        let batch = copy.bounded_read(
            &["cat-file", "--batch"],
            Some(ids.into_bytes()),
            size + blobs.len() * 96,
        )?;
        let mut bytes = batch.as_slice();
        for (id, (len, source)) in &mut blobs {
            let header = format!("{id} blob {len}\n");
            let rest = bytes
                .strip_prefix(header.as_bytes())
                .filter(|b| b.get(*len) == Some(&b'\n'))
                .ok_or("bad source batch")?;
            *source = &rest[..*len];
            bytes = &rest[*len + 1..];
        }
        let mut printed = 0;
        for (kind, file, f) in selected {
            let body = blobs[&file.blob]
                .1
                .get(f.span.clone())
                .ok_or("missing definition")?;
            if out.len() + body.len() + file.path.len() + f.name.len() + 64 > PROMPT_READ {
                break;
            }
            let _ = writeln!(
                out,
                "{kind} {}:{}-{} {}\n{}",
                file.path,
                f.start,
                f.end,
                f.name,
                String::from_utf8_lossy(body)
            );
            printed += 1;
        }
        if printed < touched.changes.len() {
            let _ = writeln!(
                out,
                "[{} changed functions omitted at the read limit]",
                touched.changes.len() - printed
            );
        }
    } else if !touched.changes.is_empty() {
        return Err("function sources exceed the read limit".into());
    }
    Ok(out)
}

pub(crate) fn docs(
    copies: Arc<Copies>,
    repo: Repo,
    deadline: std::time::Instant,
) -> Result<String, String> {
    use temet_work_world::project_reads::{Document, Documents};
    copies.with_deadline(&repo.host, &repo.name, &repo.url, Some(deadline), |copy| {
        let head = copy.resolve(&Point::Default, &repo.what())?;
        let tree = copy.bounded_read(&["ls-tree", "-r", "-z", &head], None, 32 * 1024 * 1024)?;
        let mut list = Documents {
            project: repo.project.clone(),
            documents: Vec::new(),
            errors: Vec::new(),
        };
        let mut bytes = 0;
        for entry in tree.split(|b| *b == 0).filter(|e| !e.is_empty()) {
            let Some((mode, path)) = std::str::from_utf8(entry)
                .ok()
                .and_then(|s| s.split_once('\t'))
            else {
                if list.errors.is_empty() {
                    list.errors
                        .push("repository: skipped unreadable paths".into());
                }
                continue;
            };
            if (mode.starts_with("100644 blob ") || mode.starts_with("100755 blob "))
                && (path.starts_with("docs/")
                    || (!path.contains('/')
                        && (path.eq_ignore_ascii_case("README")
                            || path.to_ascii_lowercase().ends_with(".md"))))
            {
                bytes += path.len() + 32;
                if bytes > 512 * 1024 {
                    list.errors
                        .push("repository: document list truncated".into());
                    break;
                }
                list.documents.push(Document {
                    path: path.into(),
                    machine: None,
                });
            }
        }
        list.encode()
    })
}
