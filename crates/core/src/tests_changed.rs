//! What a change does to its tests, as the reviewer is told: the tests and
//! assertions a pull request removes or skips, and the plan's bug test run at the
//! merge base and the head (`World::waits_for_bug_test`).

use crate::effect::Effect;
use crate::ids::ProjectId;
use crate::model::{Issue, Role, Stage};
use crate::world::World;

/// How many of the last lines of a bug test's output are kept per run.
pub const TAIL_LINES: usize = 30;

/// The most bytes of a bug test's output kept per run.
pub const TAIL_BYTES: usize = 4096;

pub const RUN_TAIL_LINES: usize = 40;
pub const RUN_TAIL_BYTES: usize = 16 * 1024;

/// The most characters of a test's name or a line kept in a [`TestChange`].
pub const TEXT_CHARS: usize = 200;

/// What a change does to one test.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TestChangeKind {
    /// It removes a test function.
    TestRemoved,
    /// It removes an assertion from a test.
    AssertionRemoved,
    /// It adds a skip to a test, such as `#[ignore]` or `@pytest.mark.skip`.
    TestSkipped,
    /// A word this build lacks, from a newer one.
    #[serde(other)]
    Unknown,
}

/// One test a change removes or skips, or one assertion it removes.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TestChange {
    /// The repository of the pull request whose change it is.
    pub repo: ProjectId,
    /// What the change does.
    pub kind: TestChangeKind,
    /// The file, from the repository's top.
    pub path: String,
    /// The test's name, or the line trimmed, at most [`TEXT_CHARS`] characters.
    pub text: String,
}

/// How one run of a bug test ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunOutcome {
    /// It exited 0.
    Passed,
    /// It exited with another code.
    Failed,
    /// It did not run; the run's tail says why.
    NotRun,
    /// A word this build lacks, from a newer one.
    #[serde(other)]
    Unknown,
}

/// One run of a bug test.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TestRun {
    /// How it ended.
    pub outcome: RunOutcome,
    /// The last [`TAIL_LINES`] lines of its output, at most [`TAIL_BYTES`]
    /// bytes ([`tail`]); for a run that did not happen, why.
    pub tail: String,
}

impl TestRun {
    /// A run that did not happen, for `why`.
    pub fn not_run(why: impl Into<String>) -> Self {
        Self {
            outcome: RunOutcome::NotRun,
            tail: why.into(),
        }
    }
}

/// The plan's bug test, run at the merge base and at the head of a review
/// round's change.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BugRun {
    /// The command run, as the plan gives it.
    pub command: String,
    /// The merge base it ran at; empty when unknown.
    pub base: String,
    /// The head it ran at; empty when unknown.
    pub head: String,
    /// The run at the merge base.
    pub at_base: TestRun,
    /// The run at the head.
    pub at_head: TestRun,
}

impl BugRun {
    /// A bug run that ran at neither commit, for `why`.
    pub fn not_run(command: &str, base: &str, head: &str, why: &str) -> Self {
        Self {
            command: command.to_string(),
            base: base.to_string(),
            head: head.to_string(),
            at_base: TestRun::not_run(why),
            at_head: TestRun::not_run(why),
        }
    }

    /// Whether the test shows the bug: it fails at the merge base and passes
    /// at the head.
    pub fn shows_bug(&self) -> bool {
        self.at_base.outcome == RunOutcome::Failed && self.at_head.outcome == RunOutcome::Passed
    }
}

/// The lines and files changed in one repository.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ChangeSize {
    /// The repository.
    pub repo: ProjectId,
    /// Lines added, excluding binary contents.
    pub added: u64,
    /// Lines removed, excluding binary contents.
    pub removed: u64,
    /// Files changed, including binary files.
    pub files: u64,
}

/// What the ready check read of a change's tests, carried on the
/// [`crate::Event::PullRequestReady`] it gives.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ReadyTests {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<crate::history::Paths>,
    /// What the author submitted for checking, in execution order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub preparation: Vec<crate::stage_check::Job>,
    /// Each repository's change size, when read.
    #[serde(default)]
    pub size: Vec<ChangeSize>,
    /// The tests every open pull request of the issue removes or skips, and
    /// the assertions they remove.
    pub changes: Vec<TestChange>,
    /// The merge base of the first repository's pull request.
    pub base: String,
    /// The commit at the head of the first repository's pull request.
    pub head: String,
}

/// What one review round's change does to its tests: the issue keeps the
/// latest round's, and the round's record keeps a copy
/// ([`crate::model::Review::tests`]).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TestReport {
    /// Each repository's change size; none when unread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<Vec<ChangeSize>>,
    /// When the reviewer first received this round, in Unix milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_ms: Option<u64>,
    /// The review round it is for.
    pub round: u8,
    /// The tests removed or skipped and the assertions removed; none when the
    /// change was not read for this round, empty when it was and none were
    /// found.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changes: Option<Vec<TestChange>>,
    /// The merge base of the first repository's pull request, as the ready
    /// check read it; none when it did not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    /// The head of the first repository's pull request the round reviews.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    /// The plan's bug test, once it has run for this round.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bug: Option<BugRun>,
}

/// Whether `path`, from a repository's top, is a test file: under a `tests/`
/// folder, a Rust file ending `_tests.rs` or `_test.rs`, or a Python file
/// named `test_*.py`, `*_test.py` or `conftest.py`.
pub fn is_test_path(path: &str) -> bool {
    let mut parts: Vec<&str> = path.split('/').collect();
    let Some(name) = parts.pop() else {
        return false;
    };
    if parts.contains(&"tests") {
        return true;
    }
    if let Some(stem) = name.strip_suffix(".rs") {
        return stem.ends_with("_tests") || stem.ends_with("_test");
    }
    if let Some(stem) = name.strip_suffix(".py") {
        return stem.starts_with("test_") || stem.ends_with("_test") || stem == "conftest";
    }
    false
}

/// The last [`TAIL_LINES`] lines of `output`, at most its last [`TAIL_BYTES`]
/// bytes, never part of a character.
pub fn tail(output: &str) -> String {
    tail_lines(output, TAIL_LINES, TAIL_BYTES)
}

pub fn tail_lines(output: &str, lines: usize, bytes: usize) -> String {
    if lines == 0 {
        return String::new();
    }
    let output = output.trim_end();
    let start = output
        .rmatch_indices('\n')
        .nth(lines - 1)
        .map_or(0, |(i, _)| i + 1);
    let mut text = &output[start..];
    if text.len() > bytes {
        let mut cut = text.len() - bytes;
        while !text.is_char_boundary(cut) {
            cut += 1;
        }
        text = &text[cut..];
    }
    text.to_string()
}

/// `text` cut to at most [`TEXT_CHARS`] characters.
pub fn cut_text(text: &str) -> String {
    text.chars().take(TEXT_CHARS).collect()
}

impl World {
    /// The review round of `issue` that waits on the plan's bug test: the issue
    /// is in review, not approved or waived, its plan names a bug test, and the
    /// round's report has no run yet.
    pub fn bug_test_due(&self, issue: &Issue) -> Option<u8> {
        let Stage::InReview { round } = issue.stage else {
            return None;
        };
        if issue.preparing().is_some()
            || issue.review_ok
            || issue.review_waived
            || issue.in_pre_worktree_review()
        {
            return None;
        }
        issue.plan.as_ref()?.bug_test.as_ref()?;
        let tests = issue.tests.as_ref()?;
        (tests.round == round && tests.bug.is_none()).then_some(round)
    }

    /// Whether `effect` starts or tells the reviewer of a round that waits on
    /// the plan's bug test ([`World::bug_test_due`]). The loop drops it; the
    /// [`crate::Event::BugTestRan`] that ends the wait asks for the round.
    pub(crate) fn waits_for_bug_test(&self, effect: &Effect) -> bool {
        let due = |issue| self.issues.get(issue).and_then(|i| self.bug_test_due(i));
        match effect {
            Effect::StartReview { issue, .. }
            | Effect::StartAgent {
                issue,
                role: Role::Reviewer,
                ..
            } => due(issue).is_some(),
            _ => false,
        }
    }
}
