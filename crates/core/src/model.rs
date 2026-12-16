//! The objects the work loop keeps. `docs/objects.md` describes each one.

use crate::ids::{
    AgentId, DecisionId, FolderId, GroupId, IssueId, MachineId, MilestoneId, ProjectId, RuleId,
};

/// Where an issue is in the loop.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Stage {
    /// Synced from the tracker, not taken by a group yet.
    New,
    /// A group took it; a refiner is writing its plan.
    Refining,
    /// It has a plan and waits for a work folder and for the issues it depends on.
    Ready,
    /// An author works on it in a work folder.
    Working,
    /// Its pull request is in review round `round` (from 1).
    InReview {
        /// The review round.
        round: u8,
    },
    /// The author is fixing what round `round` asked for, or a failed check.
    Fixing {
        /// The review round the fix answers.
        round: u8,
    },
    /// The rounds ran out with the reviewer still blocking; an arbiter rules.
    Arbitration {
        /// The last review round.
        round: u8,
    },
    /// Review and checks passed; it is being merged.
    Merging,
    /// Merged and closed, or closed in the tracker. Older logs hold the stages
    /// deploying and verifying, from when temet-work deployed what merged: each
    /// reads as done.
    #[serde(alias = "Deploying", alias = "Verifying")]
    Done,
}

/// One "Done when" line and what proves it.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct Check {
    /// The line from the issue.
    pub done_when: String,
    /// The test or command that proves it.
    pub proven_by: String,
    /// Where it stands, as the loop last learned it: waiting from the plan,
    /// running from the author's ready, passed or failed from the reviewer's
    /// verdict.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<CheckState>,
}

impl Check {
    /// A check with no state yet.
    pub fn new(done_when: impl Into<String>, proven_by: impl Into<String>) -> Self {
        Self {
            done_when: done_when.into(),
            proven_by: proven_by.into(),
            state: None,
        }
    }
}

/// Where one of a plan's checks stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CheckState {
    /// The reviewer found that it holds on the current change.
    Passed,
    /// CI and the reviewer are checking the current change.
    Running,
    /// No change is being checked: none was made yet, or the last one went back
    /// to its author, or had its review waived, before the reviewer judged it.
    Waiting,
    /// The reviewer found that it does not hold on the current change.
    Failed,
    /// A word this build lacks, from a newer one.
    #[serde(other)]
    Unknown,
}

/// Whether the next review round counts a review point as dealt with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PointState {
    /// Not judged yet, or the next round kept it open.
    Open,
    /// The next round counts it as dealt with.
    Resolved,
    /// A word this build lacks, from a newer one.
    #[serde(other)]
    Unknown,
}

fn plan_dependencies<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Vec<IssueId>, D::Error> {
    use serde::Deserialize;
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Key {
        Id(IssueId),
        Number(u64),
        Name(String),
    }
    Vec::<Key>::deserialize(input)?
        .into_iter()
        .map(|key| {
            Ok(match key {
                Key::Id(id) => id,
                Key::Number(n) => IssueId::new("", n.to_string()),
                Key::Name(s) if s.contains('#') => IssueId::parse(&s)
                    .ok_or_else(|| serde::de::Error::custom("expected project#key"))?,
                Key::Name(s) => IssueId::new("", s),
            })
        })
        .collect()
}

/// The refiner's plan for an issue.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Plan {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub functions: Vec<String>,
    #[serde(
        default,
        deserialize_with = "plan_dependencies",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub depends_on: Vec<IssueId>,
    /// The checks the work must pass.
    pub checks: Vec<Check>,
    /// The repositories the change touches, in the order they merge. Empty means
    /// the issue's own project.
    #[serde(default)]
    pub repos: Vec<ProjectId>,
    /// Settings the refiner gives this issue, such as a stronger model for a
    /// hard one: task-level, recorded as set by the refiner.
    #[serde(default)]
    pub settings: std::collections::BTreeMap<String, crate::settings::Value>,
    /// The shell command that runs only the test that shows the bug a fix
    /// fixes, in the first repository's work folder: run at the merge base and
    /// at the head before each review round ([`crate::World::bug_test_due`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bug_test: Option<String>,
    /// That the issue needs no change, with [`Self::finding`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change: Option<crate::finding::Change>,
    /// Why nothing changes, in Markdown: the comment the issue closes with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finding: Option<String>,
}

/// A check of a repository that fails on the default branch's head as well as
/// on a pull request, which holds the pull request's issue.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MainRed {
    /// The repository's project.
    pub repo: ProjectId,
    /// The check's name.
    pub check: String,
    /// The issue filed for it, or the open one that covers it; none while the
    /// filing is pending or failed.
    #[serde(default)]
    pub filed: Option<IssueId>,
}

/// The title of the issue filed for a check that fails on `repo`'s default branch.
pub fn main_red_title(check: &str) -> String {
    format!("Main is red: {check}")
}

/// A review's session baseline and whether its prompt was scheduled.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ReviewMeter {
    /// The seat, unchanged when its reviewer is replaced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seat: Option<String>,
    /// The review stage.
    pub stage: String,
    /// Its round.
    pub round: u8,
    /// The reviewer of this step.
    pub agent: AgentId,
    /// The step that supplied the reading.
    pub step: u32,
    /// Requests made before this round in this session.
    pub baseline: u64,
    /// Whether a prompt was scheduled, even if delivery was interrupted.
    pub requested: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BranchHold {
    pub branch: String,
    pub holder: String,
}

/// An issue as the loop sees it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Issue {
    #[serde(default, skip_serializing_if = "crate::tidy::Book::is_empty")]
    pub tidy: crate::tidy::Book,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub labels: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<crate::history::Paths>,
    /// Its project and tracker key.
    pub id: IssueId,
    /// Its title.
    pub title: String,
    /// Its milestone, if any.
    pub milestone: Option<MilestoneId>,
    /// Issues that must be done first.
    pub depends_on: Vec<IssueId>,
    #[serde(default, skip_serializing_if = "crate::plans::Publication::is_empty")]
    pub publication: crate::plans::Publication,
    /// Issues that implement this issue in independently merged pieces.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pieces: Vec<IssueId>,
    /// The tracker's order (oldest first), used after milestone order.
    pub order: u64,
    /// Whether the tracker marks the issue's author as an outsider.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub from_outside: bool,
    /// Where it is in the loop.
    pub stage: Stage,
    /// The machine it is worked from, when more than one machine has its
    /// repositories ([`crate::event::Event::IssueHomed`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home: Option<MachineId>,
    /// The group that took it.
    pub group: Option<GroupId>,
    /// The work folder it holds while an author works on it: the one of the
    /// first repository its plan names.
    pub folder: Option<FolderId>,
    /// The folders it holds in the plan's other repositories, in the plan's order.
    pub other_folders: Vec<FolderId>,
    /// The refiner's plan.
    pub plan: Option<Plan>,
    /// Whether the reviewer approved the current change.
    pub review_ok: bool,
    /// Whether CI and the checks passed on the current change.
    pub checks_ok: Option<bool>,
    /// The checks that fail on the default branch's head too, which hold the
    /// issue in review until they pass there.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub main_red: Vec<MainRed>,
    /// Its pull requests' numbers on the code host, by repository, once the
    /// author names them.
    pub pulls: std::collections::BTreeMap<ProjectId, String>,
    /// The repositories whose pull request has merged.
    pub merged: std::collections::BTreeSet<ProjectId>,
    /// The branch of its pull request in each repository, as the code host
    /// reported it; none for one whose branch was never read, and in older logs.
    #[serde(default)]
    pub branches: std::collections::BTreeMap<ProjectId, String>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub fork_pulls: std::collections::BTreeSet<ProjectId>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub branches_checked: std::collections::BTreeSet<ProjectId>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub open_pull_branches: std::collections::BTreeMap<ProjectId, Vec<String>>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub linked_branches: std::collections::BTreeMap<ProjectId, Vec<String>>,
    /// The commit at the head of its pull request in each repository when the
    /// code host last reported one; none for one never read.
    #[serde(default)]
    pub heads: std::collections::BTreeMap<ProjectId, String>,
    /// The pull request a person closed without merging, in each repository
    /// where no ready has named another since. Empty in older logs.
    #[serde(default)]
    pub closed: std::collections::BTreeMap<ProjectId, ClosedPull>,
    /// What its author is to fix, while it is being fixed.
    pub fix: Vec<String>,
    /// Whether the agent its stage needs ([`Self::to_tell`]) has heard what to
    /// do: the author what to fix, the reviewer that a new round is up or that
    /// a commit pushed during the review passed its checks.
    pub told: bool,
    /// Whether it is being fixed for CI or a merge, not for a review: the next
    /// review keeps its round.
    pub fix_keeps_round: bool,
    /// The latest request budget for each stage and reviewer seat.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub review_meters: Vec<ReviewMeter>,
    /// Its latest review round; 0 before its first review.
    pub round: u8,
    /// Whether the loop closed it, after its last pull request merged. One the
    /// tracker closed and later reopened is worked again; one the loop closed
    /// stays closed.
    pub closed_by_loop: bool,
    /// Repositories whose commands must pass before this issue closes.
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub after_merge: std::collections::BTreeSet<ProjectId>,
    /// Whether the loop has known it open. One it first heard of closed was
    /// never open here, and the status page does not list it as done.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub was_open: bool,
    /// Whether one of its pull requests has merged. Reopening a done issue in
    /// the tracker clears it.
    #[serde(default)]
    pub has_merged: bool,
    /// Whether a person's overturn of a ruling approved it: the review is not
    /// asked again, and it merges once the checks pass, until a ready names a
    /// pull request not on record.
    #[serde(default)]
    pub review_waived: bool,
    /// Work to do at the submitted commit before a reviewer can start.
    #[serde(
        default,
        skip_serializing_if = "crate::stage_check::Preparation::empty"
    )]
    pub preparation: crate::stage_check::Preparation,
    /// Its review rounds, in the order they finished.
    #[serde(default)]
    pub reviews: Vec<Review>,
    /// The checks a person gave it with `temet-work refine`, each a done_when
    /// and a proven_by with no state. They are kept apart from the plan: a plan
    /// the refiner writes later does not change them. Empty in older logs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub person_checks: Vec<Check>,
    /// A person's last move of it to another stage (`temet-work move`), or send
    /// of it to a refiner, kept as a move to refining. Every agent of the issue
    /// started before it has its step over for good.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moved: Option<Moved>,
    /// How many times it went back to its author because the change failed: a
    /// block, a failed CI run, an arbiter's ruling or an overturned approval. A
    /// conflict, a closed pull request and a refused merge send it back uncounted.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub send_backs: u8,
    /// The steps up its author took because it kept going back to be fixed,
    /// in order; the last one is what the author runs now
    /// ([`crate::World::chosen`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub escalations: Vec<Escalation>,
    /// When a review round last went to a fresh author because the running one
    /// held too much context ([`crate::Event::AuthorRenewed`]): how many events
    /// the loop had applied by then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renewed_at: Option<u64>,
    /// The group its first agent was started for, and when. Set once from the
    /// logged start, never from the configuration. None before any agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_by: Option<Start>,
    /// Its numbers as they stood when it merged everywhere, which a rule's
    /// trial compares; none until then, and again after a reopen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measured: Option<Measured>,
    /// How many of its verdicts and rulings came to each outcome, by role and
    /// the `[[agent]]` the agent ran as, sorted by those and without zero
    /// counts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outcomes: Vec<OutcomeCount>,
    /// The messages its agents sent each other (`temet-work tell`), oldest
    /// first ([`crate::Event::MessageSent`]). A message moves no stage.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub messages: Vec<Message>,
    /// Peer question numbers and the messages they refer to.
    #[serde(default, skip_serializing_if = "PeerQuestions::is_empty")]
    pub peers: PeerQuestions,
    /// What the change of its latest review round does to its tests: those it
    /// removes or skips, and the plan's bug test run at the merge base and the
    /// head. None before a ready or a pushed head gives one, and in older logs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tests: Option<crate::tests_changed::TestReport>,
    /// The head its reviewer last heard of, in each repository where a commit
    /// was pushed to the pull request during the review since. The reviewer is
    /// told to judge what changed since it.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub revised_from: std::collections::BTreeMap<ProjectId, String>,
    /// When a head last changed in review, or a check last failed: how many
    /// events the loop had applied by then. 0 before any.
    #[serde(default, skip_serializing_if = "is_none_yet")]
    pub tells_from: u64,
    /// The questions its agents put to the arbiter (`temet-work arbitrate`),
    /// oldest first ([`crate::Event::QuestionAsked`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub questions: Vec<Question>,
    /// Active flow-stage execution state, reviewer seats and final-ruling waivers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow: Option<FlowState>,
    #[serde(default, skip_serializing_if = "crate::selection::Selection::is_empty")]
    pub selection: crate::selection::Selection,
}

/// Active execution state of an issue moving through its project's flow stages.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FlowState {
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub skipped: std::collections::BTreeMap<String, Vec<u8>>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub displaced: std::collections::BTreeMap<AgentId, u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_move: Option<(u64, String, u8)>,
    /// The current command, including the exact definition to resume after a restart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<crate::stage_run::Pending>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub passed_commands: std::collections::BTreeMap<String, String>,
    /// Current flow stage name.
    pub stage: String,
    /// Monotonic execution counter on this issue across stage entries and rewinds.
    pub generation: u32,
    /// Execution round of each stage (from 1), incremented on rewind or new downstream visit.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub stage_rounds: std::collections::BTreeMap<String, u8>,
    /// Rewind and move targets by the last client step preceding the change.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub step_rewinds: std::collections::BTreeMap<u32, std::collections::BTreeSet<String>>,
    /// Review rounds already spent in each review stage for the current revision cycle.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub review_budgets: std::collections::BTreeMap<String, u8>,
    /// Index of each stage's latest completed round in the issue's review history.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub last_review: std::collections::BTreeMap<String, usize>,
    /// Latest producing-stage result note reference, keyed by stage name.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub stage_results: std::collections::BTreeMap<String, StageResult>,
    /// Active review stage state when in review or arbitration for a named review stage.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<ReviewState>,
    /// Other active reviews in dependency order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub siblings: Vec<ReviewState>,
    /// Stages completed since their most recent ancestor visit.
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub completed: std::collections::BTreeSet<String>,
    /// Review stages waived by a final FIX ruling until their target completes once.
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub waived_reviews: std::collections::BTreeSet<String>,
    /// The review stage name whose FIX or REVISE sent this issue back to its current stage.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revised_by: Option<String>,
}

/// Provenance of a stage's producing result note.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StageResult {
    /// The result note id.
    pub note_id: String,
    /// The producing stage's execution generation when it was bound.
    pub generation: u32,
    /// The producing stage's round when it was bound.
    pub round: u8,
}

/// Per-seat state of an active review stage execution.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ReviewState {
    /// Review stage name.
    pub stage: String,
    /// Execution generation of this review run.
    pub generation: u32,
    /// Review round number within the review stage's cap (from 1).
    pub round: u8,
    /// Whether this review runs before the first worktree stage (no PR, CI or build slot).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pre_worktree: bool,
    /// The bound producing-stage result note id that reviewers judge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_note: Option<String>,
    /// Configured reviewer seat names in flow order.
    pub seats: Vec<String>,
    /// Per-seat heard and verdict state, keyed by seat name.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub seat_state: std::collections::BTreeMap<String, SeatState>,
    /// A reviewer asked the arbiter to settle a disagreement.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub disputed: bool,
    /// Whether this review execution is in arbitration.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub arbitrating: bool,
    /// Aggregated blocking points in deterministic seat order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub block_points: Vec<String>,
}

/// Heard and verdict state of one reviewer seat in a review execution.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SeatState {
    /// Whether this seat's agent has heard the current review round.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub told: bool,
    /// Verdict recorded by this seat for this execution, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verdict: Option<SeatVerdict>,
}

/// One reviewer seat's recorded verdict within a review execution.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SeatVerdict {
    /// The reviewer agent that submitted it; none for a person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentId>,
    /// True for approval, false for revise/block.
    pub approve: bool,
    /// Blocking points raised by this seat.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<String>,
    /// Failed plan check numbers (1-based).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failed: Vec<usize>,
    /// Prior round point numbers kept open.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub open: Vec<usize>,
    /// Whether this verdict explicitly disputed for arbitration.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dispute: bool,
}

impl FlowState {
    pub(crate) fn skipped_current(&self, stage: &str) -> bool {
        self.completed.contains(stage)
            && self
                .skipped
                .get(stage)
                .and_then(|r| r.last())
                .is_some_and(|r| self.stage_rounds.get(stage) == Some(r))
    }

    pub fn reviews(&self) -> impl Iterator<Item = &ReviewState> {
        self.review.iter().chain(&self.siblings)
    }

    pub(crate) fn reviews_mut(&mut self) -> impl Iterator<Item = &mut ReviewState> {
        self.review.iter_mut().chain(&mut self.siblings)
    }

    pub fn review_for(&self, stage: &str) -> Option<&ReviewState> {
        self.reviews().find(|r| r.stage == stage)
    }

    pub(crate) fn review_mut(&mut self, stage: &str) -> Option<&mut ReviewState> {
        self.reviews_mut().find(|r| r.stage == stage)
    }

    pub(crate) fn execution(&self, stage: &str) -> Option<u32> {
        self.review_for(stage)
            .map(|r| r.generation)
            .or_else(|| (self.stage == stage).then_some(self.generation))
    }

    pub(crate) fn retain_reviews(&mut self, keep: impl Fn(&ReviewState) -> bool) {
        self.siblings.retain(&keep);
        if self.review.as_ref().is_some_and(|r| !keep(r)) {
            self.review = (!self.siblings.is_empty()).then(|| self.siblings.remove(0));
        }
    }

    pub(crate) fn enter(&mut self, name: &str) {
        self.stage = name.to_owned();
        self.generation = self.generation.saturating_add(1);
        let round = self.stage_rounds.entry(self.stage.clone()).or_default();
        *round = round.saturating_add(1);
    }

    pub(crate) fn enter_review(
        &mut self,
        stage: &crate::flow::Stage,
        pre_worktree: bool,
        source_note: Option<String>,
        round: u8,
        new_round: bool,
    ) {
        self.generation = self.generation.saturating_add(1);
        let visits = self.stage_rounds.entry(stage.name.clone()).or_default();
        if new_round || *visits == 0 {
            *visits = visits.saturating_add(1);
        }
        let review = ReviewState {
            stage: stage.name.clone(),
            generation: self.generation,
            round,
            pre_worktree,
            source_note,
            seats: stage.reviewers.clone(),
            ..Default::default()
        };
        self.push_review(review);
    }

    pub(crate) fn push_review(&mut self, review: ReviewState) {
        if self.review.is_none() {
            self.review = Some(review);
        } else {
            self.siblings.push(review);
        }
    }

    /// The current stage's round number, defaulting to 1.
    pub fn current_round(&self) -> u8 {
        self.stage_rounds.get(&self.stage).copied().unwrap_or(1)
    }

    /// Whether the active review execution runs before the first worktree stage.
    pub fn in_pre_worktree_review(&self) -> bool {
        self.review.is_some() && self.reviews().all(|r| r.pre_worktree)
    }
}

impl ReviewState {
    /// Whether every configured reviewer seat has submitted a verdict.
    pub fn all_verdicts_in(&self) -> bool {
        !self.seats.is_empty()
            && self.seats.iter().all(|s| {
                self.seat_state
                    .get(s)
                    .is_some_and(|st| st.verdict.is_some())
            })
    }

    /// Whether `seat` has already submitted a verdict in this execution.
    pub fn seat_done(&self, seat: &str) -> bool {
        self.seat_state
            .get(seat)
            .is_some_and(|st| st.verdict.is_some())
    }

    /// Whether `seat` has heard this round.
    pub fn seat_told(&self, seat: &str) -> bool {
        self.seat_state.get(seat).is_some_and(|st| st.told)
    }

    /// Blocking points aggregated across seats in configured order.
    pub fn aggregated_points(&self) -> Vec<String> {
        self.seats
            .iter()
            .filter_map(|s| self.seat_state.get(s)?.verdict.as_ref())
            .filter(|v| !v.approve)
            .flat_map(|v| v.points.iter().cloned())
            .collect()
    }
}

fn is_none_yet(n: &u64) -> bool {
    *n == 0
}

/// A question an agent put to the arbiter because it cannot go on without a
/// decision it may not make, or that the runner raised for an agent that stalled.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Question {
    /// Its number on its issue, from 1.
    pub n: u32,
    /// The agent that asked.
    pub from: AgentId,
    /// The asker's role, which the ruling is sent to.
    pub from_role: Role,
    /// The question.
    pub text: String,
    /// The options the asker weighed; none when it offered none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
    /// Whether the runner raised it from the last reply of an agent that stopped
    /// moving, not the agent itself.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stall: bool,
    /// For a stalled agent's question, the issue's movement when it was raised
    /// ([`crate::World::movement`]).
    #[serde(default, skip_serializing_if = "is_none_yet")]
    pub moved: u64,
    /// The decision that ruled it, once ruled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ruled: Option<DecisionId>,
}

impl Issue {
    /// The review round the author's next ready leads to.
    pub fn next_round(&self) -> u8 {
        match self.stage {
            Stage::Fixing { round } if self.fix_keeps_round => round,
            Stage::Fixing { round } => round.saturating_add(1),
            _ => 1,
        }
    }

    /// The first question no ruling has answered.
    pub fn open_question(&self) -> Option<&Question> {
        self.questions.iter().find(|q| q.ruled.is_none())
    }

    /// Its review rounds: the distinct rounds its reviews finished in, so a
    /// review again in the same round, as after a failed check, counts once.
    pub fn rounds(&self) -> u64 {
        let rounds: std::collections::BTreeSet<u8> = self.reviews.iter().map(|r| r.round).collect();
        rounds.len() as u64
    }
}

fn is_zero(n: &u8) -> bool {
    *n == 0
}

/// One step up the escalation ladder for an issue's author, taken when the
/// issue went back to be fixed again: a higher effort on the same agent, or
/// the agent its agent escalates to. It holds what the author runs from then on.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct Escalation {
    /// The round the send-back that took it answered.
    pub round: u8,
    /// When: how many events the loop had applied once it took it, so an
    /// author with a smaller [`Agent::started`] runs what it replaced.
    pub at: u64,
    /// What sent the issue back, in a few words: `review block`, `CI failed`.
    pub reason: String,
    /// The effort the author runs from now on; none for a runtime that takes
    /// none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// The agent the author is started as from now on, once a step switched
    /// it; none while every step was an effort on the group's agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentSpec>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StageMove {
    pub target: String,
    pub phase: Stage,
    pub round: u8,
    pub skipped: std::collections::BTreeMap<String, u8>,
    pub reset: std::collections::BTreeSet<String>,
    pub displaced: std::collections::BTreeMap<AgentId, Option<u32>>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MergeAttempt {
    pub execution: u32,
    pub serial: u64,
    pub repo: ProjectId,
    pub number: String,
    pub head: String,
}

/// A person's move of an issue to another stage.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct Moved {
    /// When: how many events the loop had applied once it applied the move, so
    /// an agent with a smaller [`Agent::started`] started before it.
    pub at: u64,
    /// The stage it was moved to.
    pub to: Stage,
}

/// A pull request a person closed without merging: a read in review or the
/// merge found it so.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct ClosedPull {
    /// Its number.
    pub number: String,
    /// Its branch, when the code host had reported one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
}

/// One finished review round of an issue.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Review {
    /// Each repository's change size; none when unread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<Vec<crate::tests_changed::ChangeSize>>,
    /// Files opened by the reviewer; none when unread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opened: Option<Vec<String>>,
    /// Milliseconds from the reviewer's round start to its verdict.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub took_ms: Option<u64>,
    /// The round, from 1.
    pub round: u8,
    /// The reviewer working on the issue when the round finished; none when no
    /// reviewer was running, as when a person reviewed it.
    pub reviewer: Option<AgentId>,
    /// Whether it approved the change.
    pub approve: bool,
    /// What a block asked to change; empty for an approval.
    pub points: Vec<String>,
    /// The author's replies to its points, in their order, sent with the first
    /// ready after it (`temet-work ready --reply`); empty until then, and in
    /// older logs.
    #[serde(default)]
    pub replies: Vec<String>,
    /// Each point's state, in their order: open until the next round judges it,
    /// then open or resolved. Empty for a round from an older log.
    #[serde(default)]
    pub states: Vec<PointState>,
    /// What came of the verdict once its issue settled it; none until then, and
    /// for a round from an older build.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<Outcome>,
    /// The `[[agent]]` its reviewer ran as; none for a person's review, for an
    /// agent a person's or plan's setting made run something else, and for a
    /// round from an older build.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ran_as: Option<String>,
    /// What the round's change did to its tests, as the reviewer was told:
    /// a copy of the issue's report for this round. None when there was none,
    /// and for a round from an older build.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tests: Option<crate::tests_changed::TestReport>,
    /// The pull request and head commit of each repository when the verdict was
    /// taken; empty for a round from an older build.
    #[serde(default, skip_serializing_if = "crate::prompt::Heads::is_empty")]
    pub heads: crate::prompt::Heads,
}

/// What came of a review verdict or an arbiter's ruling once its issue settled
/// it.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// An approval: the issue merged, or closed with its finding, with no later send-back.
    Merged,
    /// An approval: the change went back to its author afterwards, by CI, an
    /// arbiter or a person.
    SentBack,
    /// A block: a later round approved after the author's fix.
    BorneOut,
    /// A block: the issue merged without one, by an arbiter's ruling or a
    /// person.
    Overruled,
    /// A ruling: it stood to the issue's merge.
    Kept,
    /// A ruling: a person overturned it.
    Overturned,
    /// A word this build lacks, from a newer one.
    #[serde(other)]
    Unknown,
}

impl Outcome {
    /// The outcome in its one snake-case word, as the JSON writes it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Merged => "merged",
            Self::SentBack => "sent_back",
            Self::BorneOut => "borne_out",
            Self::Overruled => "overruled",
            Self::Kept => "kept",
            Self::Overturned => "overturned",
            Self::Unknown => "unknown",
        }
    }
}

/// How many of one issue's verdicts or rulings by one role, run as one
/// `[[agent]]`, came to one outcome.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub struct OutcomeCount {
    /// Reviewer for a verdict, arbiter for a ruling.
    pub role: Role,
    /// The `[[agent]]` id the agent ran as; none as for [`Review::ran_as`].
    pub ran_as: Option<String>,
    /// What came of them.
    pub outcome: Outcome,
    /// How many.
    pub count: u64,
}

/// An arbiter's ruling on one disputed point, by its number in the block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PointRuling {
    /// The point's number, from 1.
    pub point: usize,
    /// Whether the ruling upholds the point.
    pub upheld: bool,
    /// The ruling's line on it.
    pub why: String,
}

/// The rulings on points a ruling's reason gives, one line each in the form
/// `N upheld: why` or `N rejected: why`; empty when it gives none.
pub fn point_rulings(reason: &str) -> Vec<PointRuling> {
    reason
        .lines()
        .filter_map(|line| {
            let (head, why) = line.split_once(':')?;
            let mut words = head.split_whitespace();
            let point = words.next()?.parse().ok()?;
            let upheld = match words.next()? {
                "upheld" => true,
                "rejected" => false,
                _ => return None,
            };
            words.next().is_none().then(|| PointRuling {
                point,
                upheld,
                why: why.trim().to_string(),
            })
        })
        .collect()
}

impl Review {
    /// Whether it is a block with points to answer.
    pub fn blocks(&self) -> bool {
        !self.approve && !self.points.is_empty()
    }
}

impl Issue {
    /// The review round whose points the author's next ready answers: the
    /// latest one, while the issue is being fixed, when it is a block the
    /// author has not replied to.
    pub fn block_to_answer(&self) -> Option<&Review> {
        if !matches!(self.stage, Stage::Fixing { .. }) {
            return None;
        }
        self.reviews
            .get(self.block_to_answer_index()?)
            .filter(|r| r.blocks() && r.replies.is_empty())
    }

    pub(crate) fn block_to_answer_index(&self) -> Option<usize> {
        self.flow
            .as_ref()
            .and_then(|f| f.last_review.get(f.revised_by.as_ref()?).copied())
            .or_else(|| self.reviews.len().checked_sub(1))
    }

    /// Whether CI failed on a commit pushed to its pull request during its
    /// review: it stays in review, its author fixes it now, and its reviewer
    /// waits for the next commit.
    pub fn fixing_in_review(&self) -> bool {
        matches!(self.stage, Stage::InReview { .. }) && self.checks_ok == Some(false)
    }

    /// Whether its change may be read by a code reviewer: it is in review or
    /// arbitration, CI has not failed on it, and nothing is prepared or pushed
    /// for it by the daemon. CI may still be running.
    pub fn code_review_open(&self) -> bool {
        matches!(
            self.stage,
            Stage::InReview { .. } | Stage::Arbitration { .. }
        ) && self.checks_ok != Some(false)
            && self.preparing().is_none()
            && !self.preparation.awaiting_push()
    }

    /// Whether it is in progress, before its merge, with no state for its flow's stages.
    pub(crate) fn lacks_flow_state(&self) -> bool {
        self.flow.is_none() && (self.in_session() || self.accepts_reviews())
    }

    pub(crate) fn in_session(&self) -> bool {
        matches!(
            self.stage,
            Stage::Refining | Stage::Ready | Stage::Working | Stage::Fixing { .. }
        )
    }

    pub(crate) fn accepts_reviews(&self) -> bool {
        matches!(
            self.stage,
            Stage::InReview { .. } | Stage::Arbitration { .. }
        ) || self.in_session() && self.active_review().is_some()
    }

    /// Whether the issue is currently in a pre-worktree review or its arbitration.
    pub fn in_pre_worktree_review(&self) -> bool {
        !self.in_session()
            && self.pulls.is_empty()
            && self
                .flow
                .as_ref()
                .is_some_and(FlowState::in_pre_worktree_review)
    }

    /// The active review state, when the issue is in a tracked flow review stage.
    pub fn active_review(&self) -> Option<&ReviewState> {
        self.flow.as_ref()?.review.as_ref()
    }

    pub fn active_reviews(&self) -> impl Iterator<Item = &ReviewState> {
        self.flow.iter().flat_map(FlowState::reviews)
    }

    pub fn review_for(&self, stage: Option<&str>) -> Option<&ReviewState> {
        match stage {
            Some(name) => self.flow.as_ref()?.review_for(name),
            None => self.active_review(),
        }
    }

    /// The issue as seen by one review seat or arbiter.
    pub fn for_review(&self, stage: Option<&str>) -> std::borrow::Cow<'_, Self> {
        let Some(review) = self.review_for(stage) else {
            return std::borrow::Cow::Borrowed(self);
        };
        if !self.in_session() && self.flow.as_ref().is_none_or(|f| f.siblings.is_empty()) {
            return std::borrow::Cow::Borrowed(self);
        }
        let mut issue = self.clone();
        issue
            .flow
            .as_mut()
            .unwrap()
            .retain_reviews(|r| r.stage == review.stage);
        if issue.in_session() {
            issue.fix.clear();
        }
        issue.focus_review();
        std::borrow::Cow::Owned(issue)
    }

    pub(crate) fn sync_review(&mut self) {
        if !self.in_session() {
            self.focus_review();
        }
    }

    pub(crate) fn focus_review(&mut self) {
        let Some(flow) = &mut self.flow else { return };
        let Some(review) = flow.review.as_ref() else {
            return;
        };
        flow.stage.clone_from(&review.stage);
        let round = review.round;
        self.round = round;
        self.stage = if let Some(r) = flow.reviews().find(|r| r.arbitrating) {
            Stage::Arbitration { round: r.round }
        } else {
            Stage::InReview { round }
        };
        self.told = flow
            .reviews()
            .all(|r| r.seats.iter().all(|s| r.seat_done(s) || r.seat_told(s)));
        self.review_ok = false;
    }

    /// The role whose agent its stage needs to hear what to do: the author
    /// while it is being fixed or fixes in review ([`Self::fixing_in_review`]),
    /// the refiner while revising a plan, otherwise in review the reviewer.
    pub fn to_tell(&self) -> Option<Role> {
        match self.stage {
            Stage::Refining if !self.fix.is_empty() => Some(Role::Refiner),
            Stage::Fixing { .. } => Some(Role::Author),
            Stage::InReview { .. } if self.fixing_in_review() => Some(Role::Author),
            Stage::InReview { .. } => Some(Role::Reviewer),
            _ => None,
        }
    }

    /// The previous verdict of the stage now reviewing this issue.
    pub fn round_before(&self, round: u8) -> Option<&Review> {
        self.reviews.get(self.previous_review_index(round)?)
    }

    pub(crate) fn previous_review_index(&self, round: u8) -> Option<usize> {
        self.previous_review_for(None, round)
    }

    pub(crate) fn previous_review_for(&self, stage: Option<&str>, round: u8) -> Option<usize> {
        if round <= 1 {
            return None;
        }
        match &self.flow {
            Some(flow) => flow.last_review.get(stage.unwrap_or(&flow.stage)).copied(),
            None => self.reviews.len().checked_sub(1),
        }
    }

    /// The latest review of `stage`, or of the issue when it has no flow state.
    pub(crate) fn latest_review(&self, stage: Option<&str>) -> Option<&Review> {
        match &self.flow {
            Some(flow) => self
                .reviews
                .get(*flow.last_review.get(stage.unwrap_or(&flow.stage))?),
            None => self.reviews.last(),
        }
    }

    /// The pull requests and head commits the latest review of `stage` approved,
    /// without a pull request replaced since; empty when that review blocked.
    pub fn approved_at(&self, stage: Option<&str>) -> crate::prompt::Heads {
        let mut heads = self
            .latest_review(stage)
            .filter(|r| r.approve)
            .map_or_else(Default::default, |r| r.heads.clone());
        heads.retain(|repo, at| self.pulls.get(repo) == Some(&at.pull));
        heads
    }

    /// Each pull request of the issue with the head commit known for it.
    pub(crate) fn pull_heads(&self) -> crate::prompt::Heads {
        self.pulls
            .iter()
            .filter_map(|(repo, pull)| {
                let revision = crate::prompt::Revision {
                    pull: pull.clone(),
                    head: self.heads.get(repo)?.clone(),
                };
                Some((repo.clone(), revision))
            })
            .collect()
    }

    /// Forgets what CI reported on the pull requests, and with it any hold by
    /// a check failing on the default branch.
    pub fn forget_checks(&mut self) {
        self.checks_ok = None;
        self.main_red.clear();
    }

    /// Sets each of the plan's checks that has a state to `to`. A check from an
    /// older log keeps no state.
    pub fn set_checks(&mut self, to: CheckState) {
        for c in self.plan.iter_mut().flat_map(|p| p.checks.iter_mut()) {
            if c.state.is_some() {
                c.state = Some(to);
            }
        }
    }

    /// Puts each check still running back to waiting: the change went back to
    /// its author, or a person's overturn waived its review, before anyone
    /// judged it.
    pub fn checks_wait(&mut self) {
        for c in self.plan.iter_mut().flat_map(|p| p.checks.iter_mut()) {
            if c.state == Some(CheckState::Running) {
                c.state = Some(CheckState::Waiting);
            }
        }
    }

    /// Whether a person closed it, as far as the loop can tell: done, not closed
    /// by the loop after its merge, and with no pull request of its merged. A
    /// closed dependency the loop never saw open does not count.
    pub fn closed_by_a_person(&self) -> bool {
        self.stage == Stage::Done
            && !self.closed_by_loop
            && !self.has_merged
            && !self.title.is_empty()
    }

    /// Whether it is merging a change, or one of its pull requests has merged and the
    /// rest have not. A close in the tracker does not finish such an issue.
    pub fn finishing(&self) -> bool {
        (self.stage == Stage::Merging && self.finding().is_none()) || !self.merged.is_empty()
    }

    /// Takes every work folder the issue holds, the first one first.
    pub fn take_folders(&mut self) -> Vec<FolderId> {
        self.branches_checked.clear();
        self.open_pull_branches.clear();
        self.linked_branches.clear();
        self.folder
            .take()
            .into_iter()
            .chain(std::mem::take(&mut self.other_folders))
            .collect()
    }
}

/// What an agent does.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    serde::Serialize,
    serde::Deserialize,
    schemars::JsonSchema,
)]
pub enum Role {
    /// Writes an issue's plan.
    Refiner,
    /// Changes the code.
    Author,
    /// Reviews a pull request.
    Reviewer,
    /// Rules when review rounds run out or author and reviewer disagree.
    Arbiter,
    /// Answers questions for the others.
    Investigator,
    /// Reads the scores and offers one change to try.
    Analyst,
}

impl Role {
    /// Reads a role from its lower-case word.
    pub fn parse(s: &str) -> Result<Self, String> {
        [
            Self::Refiner,
            Self::Author,
            Self::Reviewer,
            Self::Arbiter,
            Self::Investigator,
            Self::Analyst,
        ]
        .into_iter()
        .find(|r| r.name() == s)
        .ok_or_else(|| {
            format!(
                "no role {s}; the roles are refiner, author, reviewer, arbiter, investigator, \
                 analyst"
            )
        })
    }

    /// The role in one lower-case word, as agent ids and labels use it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Refiner => "refiner",
            Self::Author => "author",
            Self::Reviewer => "reviewer",
            Self::Arbiter => "arbiter",
            Self::Investigator => "investigator",
            Self::Analyst => "analyst",
        }
    }
}

/// What an agent is doing, as its runner reports it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum AgentState {
    /// In a turn, with a line on what it is doing.
    Working {
        /// What it is doing, in its own words.
        doing: String,
    },
    /// Between turns.
    Idle,
    /// Stopped at a prompt it cannot answer itself, such as a permission.
    Blocked {
        /// What it is asking for.
        reason: String,
    },
    /// Its turn ended in an error, such as a usage limit. Typing starts a new
    /// turn, so this is not a prompt.
    Errored {
        /// The line its turn ended on; empty when no line named the error.
        line: String,
        /// Whether the line names a usage limit, so the daemon sends `continue`
        /// later ([`Agent::continue_ms`]); an older log's reset time reads as true.
        #[serde(
            default,
            alias = "resets_ms",
            deserialize_with = "limit_flag",
            skip_serializing_if = "std::ops::Not::not"
        )]
        limit: bool,
    },
    /// The session has ended.
    Ended,
    /// Its runner cannot tell whether an agent last seen working is in a turn
    /// or between turns. Nothing is typed into it and it is neither reminded
    /// nor stopped.
    Unknown,
}

/// One agent session.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Agent {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<crate::transcript::Location>,
    #[serde(default)]
    pub refusals: u32,
    /// Its id.
    pub id: AgentId,
    /// The group it belongs to.
    pub group: GroupId,
    /// What it does.
    pub role: Role,
    /// The issue it works on, if any.
    pub issue: Option<IssueId>,
    /// The machine it runs on.
    pub machine: MachineId,
    /// The work folder it runs in, if any.
    pub folder: Option<FolderId>,
    /// The work folders it held when it started: an author's are its issue's,
    /// one in each repository the issue changes, the first first. No author is
    /// given one of them while this agent runs.
    #[serde(default)]
    pub held: Vec<FolderId>,
    /// What it is doing.
    pub state: AgentState,
    /// When it started: how many events the loop had applied by then. A later
    /// agent has a larger number.
    pub started: u64,
    /// The SHA-256 digest of the secret it was started with; none for an agent
    /// started before agents had secrets, which is taken by its id.
    pub secret_digest: Option<crate::sender::Digest>,
    /// How many of its turns in a row ended on a usage limit; a turn that goes
    /// through sets it back to 0.
    #[serde(default)]
    pub limits_in_row: u32,
    /// When its last turn ended on a usage limit, in milliseconds since 1970;
    /// none when that event was applied without a time.
    #[serde(default)]
    pub limited_ms: Option<u64>,
    /// Whether its session ended while its issue still waited on it
    /// ([`crate::world::World::waiting_on`]) and its program was not lost. Only
    /// such agents count toward the `starts` limit.
    #[serde(default)]
    pub ended_waited_on: bool,
    /// Whether its session ended while its issue still waited on it and its
    /// program was lost. Such ends have a limit of their own, three times
    /// `starts` ([`crate::world::LOST_PER_START`]).
    #[serde(default)]
    pub lost_waited_on: bool,
    /// The runtime it was started with; none for an agent from an older log.
    #[serde(default)]
    pub runtime: Option<String>,
    /// The model its brief named when it started; none when its settings named
    /// none, or for an agent from an older log. A person may change the model
    /// setting while it runs; this stays what it runs.
    #[serde(default)]
    pub model: Option<String>,
    /// The issue a person last moved it from onto `issue` (`temet-work
    /// assign`); none for an agent the loop put on its issue. Its terminal keeps
    /// the labels it started with; this record says which issue it works on.
    #[serde(default)]
    pub moved_from: Option<IssueId>,
    /// When a person last moved it onto `issue`, counted as [`Self::started`]
    /// is; none for an agent never moved. A person's move of the issue before
    /// this does not make it one started before that move.
    #[serde(default)]
    pub assigned_at: Option<u64>,
    /// Whether the brief for the issue a person moved it to has reached it.
    /// Until it has, a moved reviewer's verdict is refused and the loop asks
    /// after each batch for the brief to be sent. False for an agent never moved.
    #[serde(default)]
    pub briefed: bool,
    /// Whether a person took it off `issue` (`temet-work unassign`, or an assign of another
    /// agent). Its step commands are refused, nothing waits on it, and until it has ended its
    /// stop is asked for and no fresh agent of its role starts on the issue.
    #[serde(default)]
    pub unassigned: bool,
    /// The id its runtime knows its session by, when the runtime was given one
    /// at its start, so its session's own file is found again after a restart;
    /// none for a runtime that takes none, and in older logs.
    #[serde(default)]
    pub session_id: Option<String>,
    /// The agent whose program was lost and whose session this one carries on
    /// ([`crate::Event::SessionResumed`]); none for an agent started fresh.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resumed_from: Option<AgentId>,
    /// The warm session it started as a fork of ([`crate::Event::SessionForked`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forked_from: Option<String>,
    /// Whether its terminal never ran ([`crate::Event::AgentNotStarted`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub not_started: bool,
    /// When the last next-round or fix message reached it ([`crate::event::Event::Told`]),
    /// counted as [`Self::started`] is; 0 before any, and in older logs. A
    /// message tells it the notes written on its issue since then.
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub heard: u64,
    /// The account it was started under, with that account's folder as it was
    /// then ([`crate::Event::AgentStarted`]); none for an agent started with
    /// the daemon's own sign-in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<AgentAccount>,
    /// The effort its brief named; none when it named none, and in older logs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// The key of the launch text it started with, kept whole in `texts`; none
    /// for an agent on no issue, and in older logs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brief: Option<String>,
    /// The commit its work started from: its folder's, or the pull request's
    /// head ([`crate::World::base_of`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    /// The key of its issue's text at the start, kept whole in `texts`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issue_text: Option<String>,
    /// The instruction files its runtime loaded ([`crate::corpus`]); none
    /// until a read gives them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corpus: Option<crate::corpus::Corpus>,
    /// The corpus variant it was started under ([`crate::Event::AgentVariant`]),
    /// as digests and never text; none for an agent started with its corpus
    /// as it is, and in older logs. A resume carries on only under the same one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant: Option<crate::variants::VariantUsed>,
    /// What it used, from its last reading when it ended
    /// ([`crate::Event::AgentUsed`]); none while it runs, for an agent that
    /// ended with no reading, and in older logs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used: Option<Used>,
    /// Whether it resumed the last agent's session to hear a message
    /// (`temet-work tell`) while its issue's stage needed no agent of its role
    /// ([`crate::World::call_over`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub called: bool,
    /// Whether a person resumed it and controls when it stops.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub by_person: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discussion: Option<u64>,
    /// Whether it has been seen working since the last message reached it
    /// ([`crate::Event::MessageHeard`]), or since its start: its turn on that
    /// message has begun, so the next idle is that turn's end.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub worked_since_heard: bool,
    /// Whether the runner part stopped it after its last reminder
    /// ([`crate::Event::StoppedAfterReminders`]): the next agent of its role
    /// starts fresh rather than resuming its session.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stopped_idle: bool,
    /// The head of each of its issue's pull requests when it started: what an
    /// author that takes its place is told was pushed since.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub heads: std::collections::BTreeMap<ProjectId, String>,
    /// The flow stage name this agent was started for, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    /// The stage execution generation this agent was started for, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution: Option<u32>,
    /// The configured reviewer seat name within a review stage, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seat: Option<String>,
}

/// What an ended agent used: its last reading, and what that adds to its
/// predecessor's when it carried on a lost agent's session
/// ([`Agent::resumed_from`]).
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub struct Used {
    /// The tokens its last reading gave, counted from the start of its session:
    /// those of the session it carried on included.
    pub tokens: u64,
    /// The cost its last reading gave, in cents; none when its runtime reports
    /// none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_cents: Option<u64>,
    /// The tokens it added: `tokens` less its predecessor's, when it carried on
    /// a session, and `tokens` otherwise.
    pub added_tokens: u64,
    /// The cost it added, in cents: `cost_cents` less its predecessor's when
    /// both are known, and `cost_cents` otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added_cents: Option<u64>,
    /// The session's request counts at the last observation, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requests: Option<SessionRequests>,
}

#[derive(
    Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub struct ResultChange {
    pub reader: AgentId,
    pub step: u32,
    pub session: Option<String>,
    pub edit: String,
}

/// A message one agent of an issue sent the agent of another role on the same
/// issue (`temet-work tell`). The runner part types it into the recipient's
/// terminal once its turn ends.
#[derive(
    Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub struct Message {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change: Option<ResultChange>,
    /// Its number on its issue, from 1.
    pub n: u32,
    /// The issue.
    pub issue: IssueId,
    /// The agent that sent it.
    pub from: AgentId,
    /// The sender's role.
    pub from_role: Role,
    /// The role it is for.
    pub to: Role,
    /// What it says.
    pub text: String,
    /// When it was sent: how many events the loop had applied by then, as
    /// [`Agent::started`] counts.
    #[serde(default)]
    pub at: u64,
    /// The agent it reached, once it has ([`crate::Event::MessageHeard`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heard_by: Option<AgentId>,
    /// Why it cannot reach its role: its resume or delivery failed
    /// ([`crate::Event::MessageNotHeard`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_heard: Option<String>,
    /// The peer question this message opens or answers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer: Option<PeerMessage>,
}

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub enum PeerMessage {
    Question(u32),
    Answer(u32),
}

/// Message positions on one issue, indexed by peer question number from one.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PeerQuestions {
    pub(crate) entries: Vec<Exchange>,
    pub(crate) waiting: std::collections::BTreeMap<Role, usize>,
    pub(crate) open: std::collections::BTreeMap<Role, std::collections::BTreeSet<usize>>,
    pub(crate) pending: std::collections::BTreeSet<usize>,
    pub(crate) plain: Vec<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Exchange {
    pub question: usize,
    pub answer: Option<usize>,
    pub closed: Option<String>,
}

/// The account an agent was started under: the account's name and its config
/// folder on the agent's machine, as they were at the start.
#[derive(
    Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub struct AgentAccount {
    /// The account's name, as the machine file's `[[account]]` gives it.
    pub name: String,
    /// The folder the runtime keeps that account's sign-in and user files in.
    pub folder: String,
}

/// An account the machine file declares (`[[account]]`): a sign-in of one
/// runtime, kept in its own config folder on one machine. temet-work reads,
/// copies and stores no token, and names the folder in the runtime's own variable.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AccountFolder {
    /// The runtime it is a sign-in of, by its id in this build.
    pub runtime: String,
    /// The machine its folder is on: `local` for the daemon's own.
    pub machine: MachineId,
    /// The folder, a whole path on that machine.
    pub folder: String,
}

fn is_zero_u64(n: &u64) -> bool {
    *n == 0
}

/// The latest reading of the free space on the disk that holds a machine's work
/// folders: the smallest free figure over its folders' disks, and when it was
/// read ([`crate::World::disk_free`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DiskReading {
    /// The bytes free.
    pub free_bytes: u64,
    /// When it was read, in milliseconds since 1970.
    pub read_ms: u64,
}

/// Where a runtime's sign-in lives: one runtime on one machine, and the name of an
/// account the machine file declares ([`AccountFolder`]), none for the daemon's own
/// sign-in.
#[derive(
    Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub struct Account {
    /// The runtime, by its id in this build.
    pub runtime: String,
    /// The machine: `local` for the daemon's own.
    pub machine: MachineId,
    /// The declared account's name; none for the daemon's own sign-in, and in
    /// older logs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl Account {
    /// The daemon's own sign-in of `runtime` on `machine`, with no name.
    pub fn of(runtime: impl Into<String>, machine: MachineId) -> Self {
        Self {
            runtime: runtime.into(),
            machine,
            name: None,
        }
    }
}

impl std::fmt::Display for Account {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.name {
            Some(name) => write!(f, "{name} ({} on {})", self.runtime, self.machine),
            None => write!(f, "{} on {}", self.runtime, self.machine),
        }
    }
}

/// The daemon's clock and its offset from UTC, put in the world by the host at
/// each batch ([`crate::Host::advance`]) for what `status` shows. It is not
/// built from events.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Clock {
    /// The time of the latest batch, in milliseconds since 1970.
    pub now_ms: u64,
    /// The daemon's time zone at that time, in seconds east of UTC.
    pub offset_s: i32,
}

/// The model requests observed in one session at the time of a usage read.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub struct SessionRequests {
    /// Requests since the session started, including those before a resume.
    pub total: u64,
    /// Requests in the preceding hour when each request has a known time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hour: Option<u64>,
    /// Requests since the supplied step start when every request has a known time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<u64>,
    /// The time of this reading in milliseconds since the epoch.
    pub at_ms: u64,
}

impl SessionRequests {
    /// A new count for a read taken at the given time.
    pub fn new(at_ms: u64) -> Self {
        Self {
            total: 0,
            hour: Some(0),
            step: None,
            at_ms,
        }
    }
    /// Adds a distinct request, keeping its time only as part of the count.
    pub fn observe(&mut self, time: Option<u64>) {
        self.observe_since(time, None);
    }

    /// Counts a request in the session and, when supplied, the current step.
    pub fn observe_since(&mut self, time: Option<u64>, started_ms: Option<u64>) {
        self.step = match (started_ms, time) {
            (Some(start), Some(t)) if self.total == 0 || self.step.is_some() => {
                let count = self.step.unwrap_or(0);
                Some(count.saturating_add(u64::from(t >= start && t <= self.at_ms)))
            }
            _ => None,
        };
        self.total = self.total.saturating_add(1);
        match time {
            Some(t) if t <= self.at_ms && self.at_ms - t < 3_600_000 => {
                self.hour = self.hour.map(|n| n.saturating_add(1));
            }
            None => self.hour = None,
            _ => {}
        }
    }
}

/// The latest reading of an agent's session from its runtime's file on the agent's
/// machine: how full its context is and what it has used, kept in [`crate::World::readings`].
/// A live agent's is not logged; an ended agent's last is, as [`crate::Event::AgentUsed`].
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub struct Reading {
    /// The tokens in its context now: what its last model call took in and
    /// gave out.
    pub context_tokens: u64,
    /// The context window of the model it runs; none when its runtime's file
    /// does not say and the runtime's table does not know the model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u64>,
    /// The tokens it has used in all, cached input included.
    pub total_tokens: u64,
    /// What it has cost, in cents of a US dollar; only where its runtime
    /// reports a cost while the session runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_cents: Option<u64>,
    /// The session's request counts at the last observation, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requests: Option<SessionRequests>,
}

/// Reads an errored state's `limit`: a flag, or an older log's reset time,
/// which named a usage limit.
fn limit_flag<'de, D: serde::Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    #[derive(serde::Deserialize)]
    #[serde(untagged)]
    enum Flag {
        Named(bool),
        Reset(Option<u64>),
    }
    Ok(match <Flag as serde::Deserialize>::deserialize(d)? {
        Flag::Named(limit) => limit,
        Flag::Reset(reset) => reset.is_some(),
    })
}

impl AgentState {
    /// Whether its turn ended on a usage limit.
    pub fn on_limit(&self) -> bool {
        matches!(self, Self::Errored { limit: true, .. })
    }
}

impl Agent {
    /// When the daemon sends `continue` to this agent, whose turn ended on a
    /// usage limit: [`crate::limit::wait_ms`] after that turn ended, or at once
    /// when its time is not known. `None` for an agent in any other state.
    pub fn continue_ms(&self) -> Option<u64> {
        self.state.on_limit().then(|| {
            self.limited_ms.map_or(0, |at| {
                at.saturating_add(crate::limit::wait_ms(self.limits_in_row))
            })
        })
    }

    /// Whether it works on `issue`: it is on it, has not ended, and no person
    /// has taken it off.
    pub fn works_on(&self, issue: &IssueId) -> bool {
        self.issue.as_ref() == Some(issue) && self.state != AgentState::Ended && !self.unassigned
    }

    /// Whether a person put it on its issue (`temet-work assign`).
    pub fn assigned(&self) -> bool {
        self.moved_from.is_some()
    }

    /// Whether a person moved it and the brief for its new issue has not
    /// reached it yet.
    pub fn awaits_brief(&self) -> bool {
        self.assigned() && !self.briefed && !self.unassigned && self.state != AgentState::Ended
    }
}

/// A group of sessions working on a goal.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Group {
    /// Its id.
    pub id: GroupId,
    /// A name a person gave it.
    pub name: String,
    /// The projects it takes issues from.
    pub projects: Vec<ProjectId>,
    /// The areas it takes issues from: the area's own and every project's in it.
    pub areas: Vec<ProjectId>,
    /// The milestones it works on, most important first. Empty means every issue.
    pub milestones: Vec<MilestoneId>,
    /// How many issues it refines at once.
    pub refining_at_once: usize,
    /// Below how many issues in its work queue it starts an investigator; none
    /// for the default, twice the work folders of its projects
    /// ([`crate::World::queue_low`]). 0 starts none.
    #[serde(default)]
    pub queue_low: Option<usize>,
    /// Minutes from the end of its last investigation before another may start.
    #[serde(default = "investigate_every")]
    pub investigate_every: u64,
    /// Whether the configuration no longer lists it, and its issues in the loop
    /// are finishing ([`crate::event::Event::GroupRemoved`]).
    #[serde(default)]
    pub leaving: bool,
    /// The stages it does, in [`Step::ALL`]'s order; every one for a group from
    /// an older log, made before groups named theirs.
    #[serde(default = "every_step")]
    pub does: Vec<Step>,
    /// The agent each role it runs is started as, from the machine file's
    /// `[[agent]]`s; empty for a group from an older log, whose agents run what
    /// the settings and the build's default say.
    #[serde(default)]
    pub agents: std::collections::BTreeMap<Role, AgentSpec>,
}

impl Group {
    /// Whether it does `step`.
    pub fn does(&self, step: Step) -> bool {
        self.does.contains(&step)
    }
}

/// Every step, for a group from an older log or one that names none, but
/// `analyse`: a group analyses only when its `does` names it.
pub fn every_step() -> Vec<Step> {
    Step::ALL
        .into_iter()
        .filter(|s| *s != Step::Analyse)
        .collect()
}

/// A stage of the work a group may do. A group does only the ones it names:
/// it takes an issue for that stage and starts the agent of its role.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    /// Takes new issues and writes their plans: a refiner.
    Refine,
    /// Changes the code of a ready issue and opens its pull requests: an author.
    Author,
    /// Reviews the pull requests: a reviewer.
    Review,
    /// Rules when review rounds run out: an arbiter.
    Arbitrate,
    /// Reads the projects and files issues when the queue runs short: an
    /// investigator.
    Investigate,
    /// Reads the scores and offers one change to try: an analyst.
    Analyse,
}

impl Step {
    /// Every step, in the order an issue meets them.
    pub const ALL: [Step; 6] = [
        Self::Refine,
        Self::Author,
        Self::Review,
        Self::Arbitrate,
        Self::Investigate,
        Self::Analyse,
    ];

    /// Reads a step from its word.
    pub fn parse(s: &str) -> Result<Self, String> {
        Self::ALL
            .into_iter()
            .find(|t| t.name() == s)
            .ok_or_else(|| {
                format!(
                    "no stage {s}; the stages are refine, author, review, arbitrate, investigate, \
                     analyse"
                )
            })
    }

    /// The step in one word, as `does` names it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Refine => "refine",
            Self::Author => "author",
            Self::Review => "review",
            Self::Arbitrate => "arbitrate",
            Self::Investigate => "investigate",
            Self::Analyse => "analyse",
        }
    }

    /// The step as a verb after a group, as in "no group authors rota's issues".
    pub fn verb(self) -> &'static str {
        match self {
            Self::Refine => "refines",
            Self::Author => "authors",
            Self::Review => "reviews",
            Self::Arbitrate => "arbitrates",
            Self::Investigate => "investigates",
            Self::Analyse => "analyses",
        }
    }

    /// The role of the agent it starts.
    pub fn role(self) -> Role {
        match self {
            Self::Refine => Role::Refiner,
            Self::Author => Role::Author,
            Self::Review => Role::Reviewer,
            Self::Arbitrate => Role::Arbiter,
            Self::Investigate => Role::Investigator,
            Self::Analyse => Role::Analyst,
        }
    }

    /// The step an agent of `role` does.
    pub fn of(role: Role) -> Self {
        match role {
            Role::Refiner => Self::Refine,
            Role::Author => Self::Author,
            Role::Reviewer => Self::Review,
            Role::Arbiter => Self::Arbitrate,
            Role::Investigator => Self::Investigate,
            Role::Analyst => Self::Analyse,
        }
    }
}

/// An agent a group's role is started as: a runtime, its model and the effort
/// it thinks with, as one `[[agent]]` of the machine file names them.
#[derive(
    Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub struct AgentSpec {
    /// Its id in the machine file (`deep`).
    pub id: String,
    /// The runtime that runs it, by its id in the build.
    pub runtime: String,
    /// The model, as the runtime names it.
    pub model: String,
    /// How hard it thinks, as the runtime names it; none for a runtime that
    /// takes no effort.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// The agent an issue's author steps up to once this one, at its highest
    /// effort, has sent the issue back again (`[[agent]] escalate_to`); none
    /// where the ladder ends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub escalate_to: Option<Box<AgentSpec>>,
}

/// How many minutes a group waits after an investigation ends before it starts
/// another, when its configuration names none.
pub const INVESTIGATE_EVERY: u64 = 120;

fn investigate_every() -> u64 {
    INVESTIGATE_EVERY
}

/// A group's investigation: an investigator reads the group's projects for
/// planned work that is not built, and files an issue for each. A group has at
/// most one running at a time.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Investigation {
    /// The group.
    pub group: GroupId,
    /// Its investigator.
    pub agent: AgentId,
    /// When it started, in milliseconds since the Unix epoch.
    pub started_ms: u64,
    /// When it ended; none while it runs.
    pub ended_ms: Option<u64>,
    /// The issues its investigator filed, in order.
    pub filed: Vec<IssueId>,
    /// Whether its investigator said it is done.
    pub done: bool,
}

impl Investigation {
    /// Whether it is still running.
    pub fn running(&self) -> bool {
        self.ended_ms.is_none()
    }
}

/// A work folder: a checkout on one machine, held by one issue at a time.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Folder {
    /// Its id.
    pub id: FolderId,
    /// The project it is a checkout of.
    pub project: ProjectId,
    /// The machine it is on.
    pub machine: MachineId,
    /// Where it is on that machine.
    pub path: String,
    /// The issue that holds it, if any.
    pub holder: Option<IssueId>,
    /// Whether the configuration no longer lists it, and it goes once no issue
    /// or agent holds it ([`crate::event::Event::FolderRemoved`]).
    #[serde(default)]
    pub leaving: bool,
    /// What kind of checkout it is, which says whether temet-work prepares it
    /// before an author starts there.
    #[serde(default)]
    pub kind: FolderKind,
    /// The issue it was last prepared for ([`crate::event::Event::FolderPrepared`]);
    /// none once it is let go. An author starts in a worktree or a main folder
    /// only once it is prepared for the author's issue.
    #[serde(default)]
    pub prepared: Option<IssueId>,
    /// The worktree removal asked for once it left the configuration and
    /// nothing held it, until its part reports it done
    /// ([`crate::event::Event::WorktreeRemoved`]). Meanwhile no author is given it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removing: Option<Removal>,
    /// The issue whose merge or close owes this main folder its switch back to
    /// the default branch, until its part reports it ran
    /// ([`crate::event::Event::SwitchBackFinished`]). Meanwhile no author is given it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub switch_back: Option<IssueId>,
    /// Whether its checkout (a worktree's `checkout`, or a main folder itself)
    /// is cloned from the code host when it is not there yet, as the machine
    /// file's `folders_in` asks ([`crate::event::Event::FolderClones`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub clones: bool,
    /// The machine whose file lists it, when that is not the machine it is on
    /// ([`crate::event::Event::FolderKept`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keeper: Option<MachineId>,
    /// The commit the folder's HEAD was at when it was prepared for
    /// [`Self::prepared`] ([`crate::event::Event::FolderPrepared`]); none when
    /// the part did not report it, and once the folder is let go.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prepared_commit: Option<String>,
    /// Where its holder's own worktree is, once prepared for that issue, until its
    /// removal is reported; [`Self::path`] stays the slot's idle place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work: Option<String>,
}

impl Folder {
    /// Where an author works in it: its holder's worktree when it has one,
    /// else [`Self::path`].
    pub fn work_path(&self) -> &str {
        self.work.as_deref().unwrap_or(&self.path)
    }

    /// Whether an author of `issue` may start in it: a hand-made clone always
    /// may, a worktree or main folder once it is prepared for that issue.
    pub fn ready_for(&self, issue: &IssueId) -> bool {
        self.kind == FolderKind::Clone || self.prepared.as_ref() == Some(issue)
    }
}

/// A worktree being removed, as it was when its removal was asked for: a
/// configuration that lists its folder again elsewhere changes the folder, not
/// what is removed.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Removal {
    /// The machine it is on.
    pub machine: MachineId,
    /// The person's checkout it is a worktree of.
    pub checkout: String,
    /// Where it is.
    pub path: String,
}

/// What kind of checkout a work folder is.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FolderKind {
    /// A clone a person made and listed by path, from an older configuration:
    /// an author is given it as it is.
    #[default]
    Clone,
    /// A git worktree of the person's checkout at `checkout`, on the folder's
    /// machine, which temet-work makes, puts at the default branch's head with
    /// nothing uncommitted and sets up before each issue's author, and removes.
    Worktree {
        /// The person's checkout it is a worktree of.
        checkout: String,
    },
    /// The person's own checkout, worked in by one author while it is clean on
    /// its default branch; temet-work switches it back after a merge, and adds
    /// and fetches its readers' worktree.
    Main,
}

impl FolderKind {
    /// Whether it is the default, so an event leaves it out.
    pub fn is_clone(&self) -> bool {
        *self == Self::Clone
    }
}

/// An open milestone as its tracker last listed it.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(from = "KeptMilestone", into = "KeptMilestone")]
pub struct OpenMilestone {
    /// Its due date as `YYYY-MM-DD`, when the tracker gives one.
    pub due: Option<String>,
    /// The tracker's number for it, when it has one.
    pub number: Option<u64>,
}

/// How an open milestone is stored: its due date alone while it has no number.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
enum KeptMilestone {
    Numbered {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        due: Option<String>,
        number: u64,
    },
    Due(Option<String>),
}

impl From<KeptMilestone> for OpenMilestone {
    fn from(kept: KeptMilestone) -> Self {
        match kept {
            KeptMilestone::Numbered { due, number } => Self {
                due,
                number: Some(number),
            },
            KeptMilestone::Due(due) => Self { due, number: None },
        }
    }
}

impl From<OpenMilestone> for KeptMilestone {
    fn from(m: OpenMilestone) -> Self {
        match m.number {
            Some(number) => Self::Numbered { due: m.due, number },
            None => Self::Due(m.due),
        }
    }
}

/// An area: repositories that work together, and the tracker its own issues come
/// from when one tracker project serves them all. `docs/areas.md` has why.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Area {
    /// Its id; projects and areas share one set of ids.
    pub id: ProjectId,
    /// Its name as shown.
    pub name: String,
    /// The repositories in it.
    pub projects: Vec<ProjectId>,
    /// The id of the tracker service that holds its issues; empty when its projects
    /// keep their own.
    pub tracker: String,
    /// The tracker's own name for its project.
    pub tracker_name: String,
}

/// A project: one repository and the tracker its issues come from.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Project {
    /// Its id.
    pub id: ProjectId,
    /// The id of the tracker service that holds its issues; empty when its area's
    /// tracker holds them.
    pub tracker: String,
    /// The tracker's own name for it (`owner/repo`, a project key).
    pub name: String,
    /// The id of the code-host service that holds its pull requests.
    pub code_host: String,
    /// The code host's name for the repository.
    pub repo: String,
    /// Whether the configuration no longer lists it, and its issues an agent
    /// works on are finishing ([`crate::event::Event::ProjectRemoved`]).
    #[serde(default)]
    pub leaving: bool,
    /// The tracker and the tracker's name for it as the machine file lists the
    /// project, which its own file's `[project] tracker` replaces while it
    /// names one.
    #[serde(default)]
    pub listed: (String, String),
    /// The issue checking its change or waiting to merge it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_check: Option<crate::merge_check::MergeCheck>,
    /// The running, waiting and failed commands after merges.
    #[serde(
        default,
        skip_serializing_if = "crate::after_merge::Queue::is_unwritten"
    )]
    pub after_merge: crate::after_merge::Queue,
}

/// The state of a project's channel: where its tracker or code host pushes
/// word that something changed, so the project is read when it has, and not
/// on a timer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    /// Connected: deliveries come in, and the project is read only when one
    /// says something changed.
    Connected,
    /// Followed but not connected, as while it reconnects: the project is read
    /// on its timer.
    Lost,
    /// Not followed: no channel is set, or no service in the build reads one.
    Off,
}

/// What a decision settles.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum DecisionKind {
    /// An arbiter's ruling on a review: approve the change, or send it back.
    Ruling {
        /// True to approve, false to send the change back to its author.
        approve: bool,
    },
    /// Any other choice an agent made, recorded with `choose`.
    Choice,
    /// The arbiter's ruling on question `n` of the issue ([`Question`]); final.
    Question {
        /// The question's number on its issue.
        n: u32,
    },
    /// The outcome of an experiment, which the daemon records itself when the
    /// experiment ends ([`crate::experiment`]): option 0 keeps its variant,
    /// option 1 reverts to the control. It is kept in the global stream.
    Experiment {
        /// The experiment.
        experiment: crate::experiment::ExperimentRef,
    },
}

/// A choice an agent made. Work goes on at once; a person can overturn it later.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Decision {
    /// Its number.
    pub id: DecisionId,
    /// The issue it is about.
    pub issue: IssueId,
    /// The agent that made it.
    pub by: AgentId,
    /// What was decided.
    pub kind: DecisionKind,
    /// The question, in a line.
    pub question: String,
    /// The options weighed.
    pub options: Vec<String>,
    /// The option taken, as an index into `options`.
    pub chosen: usize,
    /// Why.
    pub reason: String,
    /// The option a person chose instead, once overturned.
    pub overturned_to: Option<usize>,
    /// Why the person overturned it.
    #[serde(default)]
    pub overturn_reason: String,
    /// What overturning it costs, as the agent gave it for a choice and as
    /// [`Decision::ruling_cost`] sets it for a ruling; none only for a ruling
    /// from an older log.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost: Option<Cost>,
    /// The point after which overturning it costs more: the issue's merge, for
    /// a choice and a ruling alike; none only for a ruling from an older log.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub point: Option<Point>,
    /// What came of a ruling once its issue settled it; none for a choice, until
    /// then, and for a ruling from an older build.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<Outcome>,
    /// The `[[agent]]` the arbiter that ruled ran as; none for a choice, for a
    /// person's ruling, and as [`Review::ran_as`] says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ran_as: Option<String>,
}

/// What overturning a decision costs: how much work it throws away.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Cost {
    /// Nothing done is thrown away.
    Low,
    /// Some work is done again.
    Medium,
    /// What it led to cannot be taken back by the loop.
    High,
    /// A word this build lacks, from a newer one.
    #[serde(other)]
    Unknown,
}

/// The point after which overturning a decision costs more.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Point {
    /// Its issue's merge. Once the issue is done, the loop no longer acts on an
    /// overturn.
    Merge,
    /// A word this build lacks, from a newer one.
    #[serde(other)]
    Unknown,
}

impl Cost {
    /// The cost in one lower-case word, as `choose` takes it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Unknown => "unknown",
        }
    }
}

impl Point {
    /// The point in one lower-case word.
    pub fn name(self) -> &'static str {
        match self {
            Self::Merge => "merge",
            Self::Unknown => "unknown",
        }
    }

    /// Whether `issue` is past this point. This build cannot place a point it
    /// does not know, so no issue is past one.
    pub fn passed(self, issue: &Issue) -> bool {
        match self {
            Self::Merge => issue.stage == Stage::Done,
            Self::Unknown => false,
        }
    }
}

impl Decision {
    /// What a ruling records when it is made: an approval costs high to undo,
    /// and sending the change back costs low. Both stop being cheap at the
    /// issue's merge.
    pub fn ruling_cost(approve: bool) -> (Cost, Point) {
        let cost = if approve { Cost::High } else { Cost::Low };
        (cost, Point::Merge)
    }
}

/// A project's or area's web addresses, as the part that holds each gives them.
/// They follow from the configuration and the daemon's environment, so the log
/// holds none of them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Addresses {
    /// Where its issues are, from its tracker.
    pub issues: Option<String>,
    /// Where its code is, from its code host.
    pub code: Option<String>,
    /// Where one of its issues is, from its tracker: `{}` stands for the
    /// issue's key ([`Addresses::issue`]).
    pub issue: Option<String>,
    /// Where one of its pull requests is, from its code host: `{}` stands for
    /// the pull request's number ([`Addresses::pull`]).
    pub pull: Option<String>,
}

impl Addresses {
    /// Where the issue `key` is, when its tracker gives a template.
    pub fn issue(&self, key: &str) -> Option<String> {
        self.issue.as_deref().map(|t| t.replace("{}", key))
    }

    /// Where pull request `number` is, when its code host gives a template.
    pub fn pull(&self, number: &str) -> Option<String> {
        self.pull.as_deref().map(|t| t.replace("{}", number))
    }
}

/// Where a rule is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum RuleState {
    /// Made from an overturn; a person has not answered yet. Not in any brief.
    Proposed,
    /// A person kept it, or its trial ended with the measure no worse: every
    /// brief written from now on holds it.
    Kept,
    /// A person dropped it.
    Dropped,
    /// A person put it on trial ([`Trial`]): it ends every brief of the issues
    /// its group starts while the trial takes them.
    OnTrial,
    /// Its trial ended with the measure worse than before it. Not in any brief.
    Reverted,
}

impl RuleState {
    /// The state in lower-case words.
    pub fn name(self) -> &'static str {
        match self {
            Self::Proposed => "proposed",
            Self::Kept => "kept",
            Self::Dropped => "dropped",
            Self::OnTrial => "on trial",
            Self::Reverted => "reverted",
        }
    }
}

/// What a rule's trial is measured by.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Measure {
    /// Decisions overturned and review rounds per issue: what a rule made from
    /// an overturn is meant to reduce.
    OverturnsAndRounds,
    /// A measure this build does not know, from a later build's log.
    #[serde(other)]
    Unknown,
}

impl Measure {
    /// The measure in words.
    pub fn name(self) -> &'static str {
        match self {
            Self::OverturnsAndRounds => "decisions overturned and review rounds per issue",
            Self::Unknown => "a measure this build does not know",
        }
    }
}

/// The issues a measure was taken over, and what they came to together.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Tally {
    /// How many issues.
    pub issues: u64,
    /// The decisions on them that were overturned before each merged.
    pub overturned: u64,
    /// Their review rounds.
    pub rounds: u64,
}

impl Tally {
    /// Whether neither count per issue is higher here than in `before`.
    pub fn not_worse(&self, before: &Tally) -> bool {
        let per = |mine: u64, theirs: u64| {
            u128::from(mine) * u128::from(before.issues)
                <= u128::from(theirs) * u128::from(self.issues)
        };
        per(self.overturned, before.overturned) && per(self.rounds, before.rounds)
    }
}

/// How a rule's trial came out.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TrialResult {
    /// The issues it was measured against.
    pub before: Tally,
    /// The issues of the trial.
    pub during: Tally,
    /// Whether the rule was kept: the measure did not get worse.
    pub kept: bool,
}

/// A rule's trial: the next issues its group starts get it in their briefs,
/// and are measured against as many issues the group merged before it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Trial {
    /// The group whose issues it takes: the one that started the rule's issue.
    pub group: GroupId,
    /// How many merged issues it measures (`trial_issues`).
    pub size: u64,
    /// When it started: how many events the loop had applied by then.
    pub at: u64,
    /// What it is measured by.
    pub measure: Measure,
    /// The issues it is measured against, latest merge first.
    pub before: Vec<IssueId>,
    /// The issues that joined it, in the order they joined. One closed without
    /// a merge gives up its place to the next.
    pub issues: Vec<IssueId>,
    /// How it came out, once it ended.
    pub result: Option<TrialResult>,
    /// Whether a person kept or dropped the rule after it began: the person's
    /// answer stands, and an end that comes later changes nothing.
    pub answered: bool,
}

/// Which group started an issue, and when: its first agent's start
/// ([`crate::Event::AgentStarted`]).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Start {
    /// The group the first agent was started for.
    pub group: GroupId,
    /// How many events the loop had applied by then.
    pub at: u64,
    /// When, in milliseconds since 1970: the time the start was applied at,
    /// the same on every daemon. 0 for a start from before it was kept.
    #[serde(default, skip_serializing_if = "is_zero_ms")]
    pub at_ms: u64,
}

fn is_zero_ms(n: &u64) -> bool {
    *n == 0
}

/// An issue's numbers, taken once when it merged everywhere.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Measured {
    /// Its decisions a person had overturned by then.
    pub overturned: u64,
    /// Its review rounds: the rounds its reviews were in, each counted once.
    pub rounds: u64,
    /// When: how many events the loop had applied by then.
    pub at: u64,
}

/// What a note records.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum NoteKind {
    /// What a stage came to, when its work ends.
    Result,
    /// Something its writer found on the way.
    Finding,
    /// An approach its writer dropped, and why.
    Tried,
    /// Where the work stands, for whoever takes it up next.
    Handoff,
}

impl NoteKind {
    /// Every kind, in the order a person meets them.
    pub const ALL: [NoteKind; 4] = [Self::Result, Self::Finding, Self::Tried, Self::Handoff];

    /// The kind in one lower-case word.
    pub fn name(self) -> &'static str {
        match self {
            Self::Result => "result",
            Self::Finding => "finding",
            Self::Tried => "tried",
            Self::Handoff => "handoff",
        }
    }

    /// Reads a kind from its word.
    pub fn parse(s: &str) -> Result<Self, String> {
        Self::ALL
            .into_iter()
            .find(|k| k.name() == s)
            .ok_or_else(|| {
                format!("no note kind {s}; the kinds are result, finding, tried and handoff")
            })
    }
}

/// What an agent, a person or an outside client learned on an issue, kept on
/// the issue and never edited: a later note can name one it replaces.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Note {
    /// Its id, a UUID its writer made before sending it, so a note sent again
    /// after a lost answer is kept once.
    pub id: String,
    /// The issue it is on.
    pub issue: IssueId,
    /// What it records.
    pub kind: NoteKind,
    /// The agent that wrote it; none for a person or an outside client.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<AgentId>,
    /// The stage that wrote it: a loop agent's step (`refine`, `author`,
    /// `review`, `arbitrate`); none for a person or a client.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    /// The issue's latest review round when it was written; none before the
    /// first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub round: Option<u8>,
    /// The daemon's number of the step of its issue that wrote it
    /// ([`IssueStep::step`]), as its writer named it; none when it named none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<u32>,
    /// The id the writer's runtime knows its session by, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// The commit at the head of each of the issue's pull requests when it was
    /// written, so a reader can read the code it was written against.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub heads: std::collections::BTreeMap<ProjectId, String>,
    /// The note it replaces, by id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaces: Option<String>,
    /// When it was written: how many events the loop had applied by then, so
    /// an agent that started later has a larger [`Agent::started`]. The loop
    /// sets it as it applies the note.
    #[serde(default)]
    pub at: u64,
    /// When it was written, in milliseconds since 1970: the time its event was
    /// applied at; 0 in a world replayed without times. The loop sets it.
    #[serde(default)]
    pub at_ms: u64,
    /// Its text.
    pub text: String,
}

/// The most bytes a note's text holds: what the database's search index of a
/// note takes. A brief or a message cuts a long note short and names the
/// command that prints it whole.
pub const NOTE_BYTES: usize = 1_000_000;

impl Note {
    /// The note's role, when a loop agent's step wrote it.
    pub fn role(&self) -> Option<Role> {
        self.stage
            .as_deref()
            .and_then(|s| Step::parse(s).ok())
            .map(Step::role)
    }
}

/// Validated issue stages or the original value from a historical record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorkflowStages {
    Checked(Vec<crate::flow::Stage>),
    Legacy(serde_json::Value),
}

impl WorkflowStages {
    pub fn checked(&self) -> Option<&[crate::flow::Stage]> {
        match self {
            Self::Checked(stages) => Some(stages),
            Self::Legacy(_) => None,
        }
    }

    pub fn legacy(&self) -> Option<&serde_json::Value> {
        match self {
            Self::Legacy(raw) => Some(raw),
            Self::Checked(_) => None,
        }
    }

    pub fn is_empty(&self) -> bool {
        match self {
            Self::Checked(stages) => stages.is_empty(),
            Self::Legacy(raw) => raw.as_array().is_none_or(Vec::is_empty),
        }
    }

    pub fn to_values(&self) -> Vec<serde_json::Value> {
        match self {
            Self::Checked(stages) => stages.iter().map(crate::flow::Stage::to_value).collect(),
            Self::Legacy(raw) => raw.as_array().cloned().unwrap_or_default(),
        }
    }

    pub fn from_values(values: Vec<serde_json::Value>) -> Self {
        use crate::flow::workflow::{check_workflow, decode_workflow_input};
        if let Ok(inputs) = decode_workflow_input(&values, false) {
            let mut stages: Vec<_> = inputs.into_iter().map(|i| i.stage).collect();
            if check_workflow(&mut stages).is_ok() {
                return Self::Checked(stages);
            }
        }
        Self::Legacy(serde_json::Value::Array(values))
    }
}

impl serde::Serialize for WorkflowStages {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Checked(stages) => {
                serializer.collect_seq(stages.iter().map(crate::flow::Stage::to_value))
            }
            Self::Legacy(raw) => raw.serialize(serializer),
        }
    }
}

impl<'de> serde::Deserialize<'de> for WorkflowStages {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match serde_json::Value::deserialize(deserializer)? {
            serde_json::Value::Array(values) => Self::from_values(values),
            raw => Self::Legacy(raw),
        })
    }
}

/// An issue's stages, run settings and version.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct IssueWorkflow {
    /// Role files read for this workflow outside the project set.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub agents: std::collections::BTreeMap<String, String>,
    /// The repository commit those files came from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agents_commit: Option<String>,
    /// The issue.
    pub issue: IssueId,
    /// The issue's own stages, if set.
    pub stages: Option<WorkflowStages>,
    /// Whether the planner wrote them.
    #[serde(default)]
    pub planned: bool,
    /// Whether the workflow runs by itself; false while it waits for a person
    /// to start each stage.
    #[serde(default = "crate::workflow::automatic")]
    pub runs: bool,
    /// The name of the last stage that runs by itself; none runs the workflow
    /// to its end. It is kept whether `runs` is true or false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
    /// When the client made the change, in milliseconds since 1970: a set
    /// older than the one kept changes nothing.
    pub at_ms: u64,
}

/// The most bytes an issue's workflow stages take, as JSON.
pub const WORKFLOW_BYTES: usize = 64 * 1024;

/// The most characters the name of the stage a workflow stops after
/// ([`IssueWorkflow::until`]) takes; it takes at least one.
pub const WORKFLOW_UNTIL_CHARS: usize = 64;

/// What the loop recorded for an agent or merge step.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LoopStep {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stale: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prompts: Vec<crate::prompt::Receipt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks: Option<Vec<usize>>,
    pub agent: Option<AgentId>,
    pub role: Option<Role>,
    pub phase: Stage,
    pub round: u8,
    pub verdict: Option<crate::runs::RunVerdict>,
    pub start: StepStart,
    /// The result note's id, even if the agent later failed.
    pub note: Option<String>,
    /// Whether a failure was reported before the terminal started.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub not_started: bool,
}

/// How the loop started a step.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepStart {
    Fresh(crate::launch::Fresh),
    Resumed { from: AgentId, session: String },
    NotResumed { from: AgentId, why: String },
    Continued,
    Merge,
    Unknown,
}

/// One run of a stage of an issue's workflow: one session or one command,
/// numbered on per issue from 1 by the daemon (`start_step`). The body is the
/// client's: the core keeps it as it came and reads none of it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct IssueStep {
    /// The issue.
    pub issue: IssueId,
    /// Its number on the issue, from 1.
    pub step: u32,
    /// The loop's part of a step, absent on a client step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by_loop: Option<LoopStep>,
    /// The flow or client stage it runs.
    pub stage: String,
    /// The seat of the stage it runs in, such as `reviewer-2` for one of a
    /// stage's reviewers; none for a stage of one seat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seat: Option<String>,
    /// Whether it is a session or a command: a stage's check is a command
    /// step of that stage.
    pub kind: StepKind,
    /// The machine that runs it.
    pub machine: MachineId,
    /// When it started, in milliseconds since 1970.
    pub started_ms: u64,
    /// When it ended, in milliseconds since 1970; none while it runs.
    pub ended_ms: Option<u64>,
    /// When its lease lapses unless the machine renews it (`renew_steps`), in
    /// milliseconds since 1970; none for a step imported from before the
    /// daemon kept them. An ended step keeps its last lease.
    pub until_ms: Option<u64>,
    /// How it ended; none while it runs.
    pub result: Option<StepResult>,
    /// 1 at its start, and one more at each change, its end and its loss;
    /// a renewal leaves it. A client that must not overwrite what it has
    /// not read sends the one it read as `expect`.
    pub version: u64,
    /// Whether a person asked to run the stage again.
    #[serde(default)]
    pub again: bool,
    /// The machine and number it had before the one-time move
    /// (`import_steps`); none for a step started on the daemon.
    pub was: Option<WasStep>,
    /// The client's own fields, as it sent and changed them.
    pub body: serde_json::Map<String, serde_json::Value>,
    /// The key of the stage brief the step started with, kept whole in `texts`
    /// ([`crate::records::text_key`]); none when the client sent none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brief: Option<String>,
    /// The runtime the step ran under, as the client named it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<String>,
    /// The model it ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The effort it ran at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// The runtime's session id, which injected instruction blocks join on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// The commit its work folder started from, as the client gave it, else as
    /// the daemon knew it ([`crate::World::base_of`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    /// Whether the client gave `base`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub base_given: bool,
    /// The agent file its session started as, as the client named it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// The key of the issue's text at the start, the last sync's, kept whole
    /// in `texts`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issue_text: Option<String>,
    /// The instruction files its runtime loaded, by path, hash and size
    /// ([`crate::corpus`]); none until a read gives them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corpus: Option<crate::corpus::Corpus>,
    /// What the read of its session in the capture service found
    /// ([`crate::Event::StepFeedback`]); none until a read gives it, and for a
    /// step with no session. It changes no `version`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feedback: Option<SessionFeedback>,
    /// When its outcome went to the capture service, or why it did not
    /// ([`crate::Event::StepOutcomeSent`]); none until its issue is done. It
    /// changes no `version`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome_sent: Option<OutcomeSent>,
}

/// The most corrections, verdicts and lessons a [`SessionFeedback`] keeps of
/// each.
pub const FEEDBACK_MOST: usize = 20;

/// The most characters a text of a [`SessionFeedback`] keeps.
pub const FEEDBACK_TEXT_CHARS: usize = 1_000;

/// `text` cut to [`FEEDBACK_TEXT_CHARS`] characters.
pub fn feedback_text(text: &str) -> String {
    text.chars().take(FEEDBACK_TEXT_CHARS).collect()
}

/// What a read of a step's session found: a person's corrections, the judge's
/// verdicts and the lessons it was given, each list at most [`FEEDBACK_MOST`]
/// entries and each text at most [`FEEDBACK_TEXT_CHARS`] characters.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SessionFeedback {
    /// Whether the read found the session.
    pub read: SessionRead,
    /// Why the read failed, for `failed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// When it was read, in milliseconds since 1970.
    pub read_ms: u64,
    /// Whether the judge had given the session a verdict by then.
    #[serde(default)]
    pub judged: bool,
    /// The turns a person corrected, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub corrections: Vec<Correction>,
    /// The judge's verdicts on the session.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub verdicts: Vec<SessionVerdict>,
    /// The lessons the session was given.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lessons: Vec<GivenLesson>,
    /// The lesson arm the session was in, `mod` or `control`; none when
    /// the service does not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arm: Option<String>,
    /// The tokens the session used, all four counts the service gives; none
    /// when it gives none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens: Option<u64>,
    /// The most times the session wrote to one file; none when the service
    /// gives none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rewrites: Option<u32>,
    /// Milliseconds the session waited on tools and answers; none when the
    /// service gives none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waited_ms: Option<u64>,
}

/// What a read of a session found.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionRead {
    /// The service holds the session.
    #[default]
    Found,
    /// The service does not hold the session.
    Missing,
    /// The last try failed.
    Failed,
    /// A word a newer build wrote.
    #[serde(other)]
    Other,
}

/// A turn a person corrected.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Correction {
    /// The turn's id in the service.
    pub turn: String,
    /// The person's prompt that opened the turn.
    pub prompt: String,
    /// What showed the turn was corrected, when the service says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<String>,
}

/// A judge's verdict on a session.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SessionVerdict {
    /// The judge's model.
    pub judge: String,
    /// The rubric it judged by, when the service names one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rubric: Option<String>,
    /// The verdict, in the service's word.
    pub verdict: String,
    /// The quality score in hundredths, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub score_hundredths: Option<u32>,
    /// The judge's reason.
    #[serde(default)]
    pub reason: String,
}

/// A lesson a session was given.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GivenLesson {
    /// Its id in the service.
    pub id: String,
    /// Its text.
    pub text: String,
}

/// When a step's outcome went to the service that captures sessions.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct OutcomeSent {
    /// When, in milliseconds since 1970.
    pub at_ms: u64,
    /// Why the last try failed; none when it was sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<String>,
}

/// What came of a step, from what the world holds of its issue once the
/// issue is done ([`crate::World::step_outcome`]).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StepOutcome {
    /// The issue.
    pub issue: IssueId,
    /// The step's number.
    pub step: u32,
    /// Its stage.
    pub stage: String,
    /// Its seat, for a stage of more than one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seat: Option<String>,
    /// How it ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<StepResult>,
    /// Which run of its stage it was in, from 1. A run is an unbroken stretch
    /// of the stage's steps in start order, whatever their seats, so the
    /// reviewers and the arbiter of one round share a run.
    #[serde(default)]
    pub stage_round: u32,
    /// Whether its stage ran again after the run it was in.
    #[serde(default)]
    pub stage_ran_again: bool,
    /// How many steps each stage of the issue ran.
    #[serde(default)]
    pub stages: std::collections::BTreeMap<String, u32>,
    /// How many steps of the issue a person ran again.
    #[serde(default)]
    pub run_again: u32,
    /// How many steps of the issue ended lost, stopped or failed.
    #[serde(default)]
    pub unfinished: u32,
    /// The loop's own counts, when a loop agent worked the issue; none on
    /// an issue only a client's steps worked, whose counts the loop never
    /// kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loop_counts: Option<LoopCounts>,
}

/// The loop's own counts of an issue a loop agent worked.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LoopCounts {
    /// Whether one of its pull requests merged.
    pub merged: bool,
    /// Whether the loop closed it.
    pub closed_by_loop: bool,
    /// Its review rounds ([`Issue::rounds`]).
    pub review_rounds: u64,
    /// How many times it went back to its author.
    pub send_backs: u8,
    /// How many of its decisions a person overturned.
    pub overturned: u64,
}

impl IssueStep {
    /// Whether it still runs: it has no result.
    pub fn is_open(&self) -> bool {
        self.result.is_none()
    }

    /// Whether it holds its stage at `now_ms`: it has no result and its
    /// lease has not passed.
    pub fn holds(&self, now_ms: u64) -> bool {
        self.is_open() && self.until_ms.is_some_and(|until| until > now_ms)
    }
}

/// What a step runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StepKind {
    /// An agent's session.
    Session,
    /// A command.
    Command,
}

/// How a step ended.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StepResult {
    /// It finished without a result note.
    Done(()),
    /// Another agent took over its work.
    Replaced(AgentId),
    /// It finished, with the note that holds its result.
    Note(String),
    /// Its machine stopped renewing it, so its lease passed.
    Lost(()),
    /// It was stopped.
    Stopped(()),
    /// It failed, with why.
    Failed(String),
}

/// Where an imported step came from: its machine and its number there.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct WasStep {
    /// The machine that kept it.
    pub machine: MachineId,
    /// Its number in that machine's record.
    pub step: u32,
}

/// A commit that came onto a project's default branch, as the code host part
/// reports it in [`crate::Event::Landed`].
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LandedCommit {
    /// Its id.
    pub commit: String,
    /// Its committer time, in milliseconds since 1970.
    pub at_ms: u64,
    /// Whether it is on the default branch's first-parent line; false for a
    /// commit of a merged branch, kept only because it reverts one.
    pub landed: bool,
    /// The number of the merged pull request whose merge made it; none for a
    /// commit no pull request made, and for one not on the first-parent line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pull: Option<String>,
    /// The issue numbers that pull request's description closes, in its order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub closes: Vec<u64>,
    /// The commits it reverts, from git's `This reverts commit <id>.` lines.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reverts: Vec<String>,
}

/// A step, by its issue and number, as `renew_steps` names it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StepRef {
    /// The issue.
    pub issue: IssueId,
    /// The step's number on the issue.
    pub step: u32,
}

/// A step from before the daemon kept them, as `import_steps` sends it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ImportedStep {
    /// Its number in the machine's own record.
    pub step: u32,
    /// The workflow stage it ran.
    pub stage: String,
    /// The seat of the stage it ran in; none for a stage of one seat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seat: Option<String>,
    /// Whether it was a session or a command.
    pub kind: StepKind,
    /// When it started, in milliseconds since 1970.
    pub started_ms: u64,
    /// When it ended; none when it has no result.
    #[serde(default)]
    pub ended_ms: Option<u64>,
    /// How it ended; none when it has no result.
    #[serde(default)]
    pub result: Option<StepResult>,
    /// The client's own fields.
    #[serde(default)]
    pub body: serde_json::Map<String, serde_json::Value>,
}

/// The most bytes a step's body takes, as JSON: as many as a note's text
/// ([`NOTE_BYTES`]).
pub const STEP_BODY_BYTES: usize = NOTE_BYTES;

/// The most characters a step's seat takes ([`IssueStep::seat`]); a seat that
/// is given takes at least one.
pub const STEP_SEAT_CHARS: usize = 64;

/// How long a step's lease runs from its start or its last renewal.
pub const STEP_LEASE_MS: u64 = 3 * 60 * 1000;

/// How soon after a stage's last step started another start of it is
/// refused, unless a person asked to run it again.
pub const STEP_ONCE_MS: u64 = 60 * 1000;

/// A lease an outside client holds on a project, by the client's own name for
/// it (`kind`) and a key of its choosing. The record stays with no holder when
/// the lease is given or lapses.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ClientLease {
    /// The project.
    pub project: ProjectId,
    /// The client's name for the lease.
    pub kind: String,
    /// The client's key under that name; empty for none.
    pub key: String,
    /// Who holds it; none once it is given or lapses.
    pub holder: Option<LeaseHolder>,
    /// 1 for its first holder, and one more for each new holder after.
    pub epoch: u64,
    /// When it lapses unless its holder renews it, in milliseconds since
    /// 1970; for a lease with no holder, when it was given or lapsed.
    pub until_ms: u64,
}

/// The process that holds a lease: its machine and its process id there.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LeaseHolder {
    /// The machine it runs on.
    pub machine: MachineId,
    /// Its process id.
    pub pid: u32,
}

/// The longest a lease is taken or renewed for.
pub const LEASE_MOST_MS: u64 = 5 * 60 * 1000;

/// The most characters a lease's kind or key takes.
pub const LEASE_NAME_CHARS: usize = 100;

/// A line agents are to work by, proposed from a decision a person overturned.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Rule {
    /// Its number.
    pub id: RuleId,
    /// The rule, as an agent reads it.
    pub text: String,
    /// The decision it comes from.
    pub decision: DecisionId,
    /// The issue that decision was about.
    pub issue: IssueId,
    /// The agent that made the decision.
    pub decided_by: AgentId,
    /// Who overturned it.
    pub overturned_by: String,
    /// Where it is.
    pub state: RuleState,
    /// Its trial, once a person put it on one; none before, and in older logs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trial: Option<Trial>,
}

impl Rule {
    /// Whether a person may keep or drop it: it is proposed, or it went on
    /// trial and no person has answered since, whether the trial ended or not.
    pub fn open_to_person(&self) -> bool {
        self.state == RuleState::Proposed || self.trial.as_ref().is_some_and(|t| !t.answered)
    }
}
