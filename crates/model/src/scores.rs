//! Scores of issues and of the steps that worked on them, read from what people
//! decided: merges, overturns, moves, re-runs, corrections and reverts. They are
//! a fold over the timed log ([`Scorer::apply`]) through a private [`World`].

use crate::ids::{AgentId, IssueId, ProjectId};
use crate::model::Outcome;
use std::collections::BTreeMap;

/// What a step is, as its scores read it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// Work: a plan, a change, a fix; a loop refiner or author.
    Work,
    /// A review: a step whose note opens with a verdict, or a loop reviewer.
    Review,
    /// An arbiter: a step whose note opens with a ruling, or a loop arbiter.
    Arbiter,
    /// A command step, counted per stage only.
    Command,
}

impl Kind {
    /// The kind in one word.
    pub fn name(self) -> &'static str {
        match self {
            Self::Work => "work",
            Self::Review => "review",
            Self::Arbiter => "arbiter",
            Self::Command => "command",
        }
    }
}

/// Which step: a client's step by its number, or a loop agent.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum StepKey {
    /// A step of the issue's workflow.
    Step(u32),
    /// A loop agent that worked on the issue.
    Agent(AgentId),
}

/// A verdict or ruling and what came of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Judged {
    /// Whether it passed the change: a PASS, an approval, a ruling to approve.
    pub pass: bool,
    /// What came of it ([`crate::model::Outcome`]); none while its issue settled nothing.
    pub outcome: Option<Outcome>,
    /// Whether it passed a change that merged and whose merge was reverted
    /// within [`REVERT_WINDOW_MS`]; none when its issue's
    /// [`IssueScore::reverted`] is.
    pub reverted: Option<bool>,
}

/// One issue's scores.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IssueScore {
    /// The issue.
    pub issue: IssueId,
    /// Its project.
    pub project: ProjectId,
    /// The stages its steps ran, in first-run order, joined with ` -> `;
    /// `loop` for an issue no step ran on.
    pub workflow: String,
    /// When its first event was logged, in milliseconds since 1970.
    pub first_ms: u64,
    /// Whether it is done.
    pub done: bool,
    /// Whether it merged: the loop merged it, or a commit that landed has a
    /// pull request that is its own or closes it. None when the loop did not
    /// merge it and it was done before its project's first [`Event::Landed`].
    pub merged: Option<bool>,
    /// Whether a revert of a commit that merged it landed within
    /// [`REVERT_WINDOW_MS`] of that commit, by committer times. None when
    /// its merge commit cannot be known.
    pub reverted: Option<bool>,
    /// The steps started, by stage; a loop agent's stage is its role.
    pub steps: BTreeMap<String, u32>,
    /// The steps that ended lost, stopped or failed.
    pub lost: u32,
    /// Review rounds, by review stage; the loop's are under `review`.
    pub rounds: BTreeMap<String, u32>,
    /// Failed CI runs, and re-runs of work steps nothing else explains.
    pub ci_failures: u32,
    /// The steps up its author took ([`crate::model::Issue::escalations`]).
    pub escalations: u32,
    /// A person's overturns: of decisions, and of step rulings by a re-run.
    pub overturns: u32,
    /// A person's moves of it to another stage.
    pub moves: u32,
    /// Steps a person asked to run again.
    pub again: u32,
    /// The corrections a person made in its steps' sessions; none when no
    /// step's session was found.
    pub corrections: Option<u32>,
    /// From its first event to the event that made it done; none while open.
    pub wall_ms: Option<u64>,
    /// The tokens its loop agents used, where their ends recorded them, and
    /// its steps' sessions used, where their reads gave them.
    pub tokens: Option<u64>,
    /// What its loop agents cost, in cents, where recorded.
    pub cost_cents: Option<u64>,
    /// The corpus size in tokens at each step's start, in start order, for
    /// each step whose manifest was read.
    pub corpus_tokens: Vec<u64>,
    /// The review points its steps repeated from an earlier round.
    pub repeated_points: u32,
    /// The review points its steps made on what the approved plan settled.
    pub settled_points: u32,
    /// The rulings its steps gave on work unchanged since the ruling before.
    pub unchanged_rulings: u32,
    /// The most times one step's session wrote to one file; none when no step's
    /// read gave it.
    pub rewrites: Option<u32>,
    /// The time its steps' sessions waited, in milliseconds; none when no
    /// step's read gave it.
    pub waited_ms: Option<u64>,
}

/// One step's scores.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepScore {
    pub refusals: u32,
    /// Its issue.
    pub issue: IssueId,
    /// Its issue's project.
    pub project: ProjectId,
    /// Which step.
    pub step: StepKey,
    /// Its stage: the workflow's stage name, or a loop agent's role.
    pub stage: String,
    /// What it is.
    pub kind: Kind,
    /// The key of its brief; none when none was recorded.
    pub brief: Option<String>,
    /// `runtime/model/effort` ([`agent_key`]).
    pub agent: String,
    /// The lesson arm its session was in; none when not recorded.
    pub lessons: Option<String>,
    /// The hash of its corpus manifest ([`corpus_key`]); none until read.
    pub corpus: Option<String>,
    /// Its corpus manifest's size in tokens at its start; none until read.
    pub corpus_tokens: Option<u64>,
    /// Its issue's workflow.
    pub workflow: String,
    /// When it started, in milliseconds since 1970.
    pub started_ms: u64,
    /// Work: whether the first round (or ruling) on it passed; none when none
    /// judged it, and for a loop refiner, which has no plan review.
    pub accepted_first: Option<bool>,
    /// Work: the review rounds its issue needed after it.
    pub rounds_after: Option<u32>,
    /// Work: the CI failures of its work.
    pub ci_failures: Option<u32>,
    /// Review: its verdicts, one for a step and one per round for a loop
    /// reviewer.
    pub verdicts: Vec<Judged>,
    /// Arbiter: its rulings.
    pub rulings: Vec<Judged>,
    /// The corrections a person made in its session; none when its session
    /// was not found, and for a loop agent.
    pub corrections: Option<u32>,
    /// The instruction files of its manifest, each `path@sha` (first 12 hex
    /// digits); empty until its manifest is read.
    pub pieces: Vec<String>,
    /// Review: the points it repeated from an earlier round, or kept open.
    pub repeated_points: Option<u32>,
    /// Review: the points it made on what the approved plan settled
    /// ([`SETTLED_BY_PLAN`]).
    pub settled_points: Option<u32>,
    /// Arbiter: the rulings it gave on work with the same head as the ruling
    /// before; none counted when no head was recorded.
    pub unchanged_rulings: Option<u32>,
    /// The tokens its session used, where recorded.
    pub tokens: Option<u64>,
    /// The most times its session wrote to one file, where recorded.
    pub rewrites: Option<u32>,
    /// The milliseconds its session waited, where recorded.
    pub waited_ms: Option<u64>,
}

/// What scores are grouped by.
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    serde::Serialize,
    serde::Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum By {
    /// The brief's key.
    Brief,
    /// `runtime/model/effort`.
    Agent,
    /// The stage, or a loop agent's role.
    #[default]
    Stage,
    /// The issue's workflow.
    Workflow,
    /// The project.
    Project,
    /// The lesson arm.
    Lessons,
    /// The corpus manifest's hash.
    Corpus,
    /// Each file of the corpus manifest, as `path@sha`: a step is in the group
    /// of every file it loaded.
    Piece,
}

impl By {
    /// Every grouping, in the order `--by` lists them.
    pub const ALL: [By; 8] = [
        Self::Brief,
        Self::Agent,
        Self::Stage,
        Self::Workflow,
        Self::Project,
        Self::Lessons,
        Self::Corpus,
        Self::Piece,
    ];

    /// Its word.
    pub fn name(self) -> &'static str {
        match self {
            Self::Brief => "brief",
            Self::Agent => "agent",
            Self::Stage => "stage",
            Self::Workflow => "workflow",
            Self::Project => "project",
            Self::Lessons => "lessons",
            Self::Corpus => "corpus",
            Self::Piece => "piece",
        }
    }

    /// Reads a grouping from its word.
    pub fn parse(s: &str) -> Result<Self, String> {
        Self::ALL
            .into_iter()
            .find(|b| b.name() == s)
            .ok_or_else(|| {
                format!(
                    "no grouping {s}; --by takes {}",
                    Self::ALL.map(By::name).join(", ")
                )
            })
    }

    pub fn of_step(self, s: &StepScore) -> Vec<String> {
        let or_none = |v: &Option<String>| vec![v.clone().unwrap_or_else(|| "none".into())];
        match self {
            Self::Brief => or_none(&s.brief),
            Self::Agent => vec![s.agent.clone()],
            Self::Stage => vec![s.stage.clone()],
            Self::Workflow => vec![s.workflow.clone()],
            Self::Project => vec![s.project.to_string()],
            Self::Lessons => or_none(&s.lessons),
            Self::Corpus => or_none(&s.corpus),
            Self::Piece if s.pieces.is_empty() => vec!["none".into()],
            Self::Piece => s.pieces.clone(),
        }
    }

    pub fn of_issue(self, i: &IssueScore) -> String {
        match self {
            Self::Workflow => i.workflow.clone(),
            Self::Project => i.project.to_string(),
            _ => "all".into(),
        }
    }
}
