//! What the analyst works with: scores gathered into a trend per score group, the
//! variants it offers, and the analyses that offer them (`docs/objects.md`,
//! `docs/commands.md`).
//!
//! Scores, the sets of cases, the corpus record and the replay reports belong to
//! other parts of the evals work. This module holds only what the analyst needs
//! of them, each as an event the world folds ([`crate::Event::ScoreRecorded`],
//! [`crate::Event::CaseSet`], [`crate::Event::CorpusRead`]), so a part that
//! produces them logs the same events.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::ids::{AgentId, CaseId, GroupId, IssueId, VariantId};
use crate::model::{AgentSpec, Step};

/// Milliseconds in a day.
pub const DAY_MS: u64 = 86_400_000;
/// The days a [`Trend`] keeps: the week and the 30 days before it.
pub const TREND_DAYS: u64 = 37;
/// The last days whose mean is judged against the 30 days before them.
pub const WEEK_DAYS: u64 = 7;
/// The fewest scores the 30 days before need for their interval to mean anything.
pub const BASELINE_LEAST: u64 = 8;
/// The fewest scores the last 7 days need to count as a fall.
pub const WEEK_LEAST: u64 = 3;

/// Which of a stage's cases a replay runs on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaseSet {
    /// The cases the analyst may read and a variant may name.
    Working,
    /// The cases only a replay reads: no agent reads one, and no event names one.
    Holdout,
}

impl CaseSet {
    /// The set in one word.
    pub fn name(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::Holdout => "holdout",
        }
    }
}

/// A finished issue turned into a case, with the set it is in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvalCase {
    /// Its id.
    pub id: CaseId,
    /// The finished issue it was made from.
    pub issue: IssueId,
    /// The set it is in.
    pub set: CaseSet,
}

/// The files the steps of a score group loaded, as the corpus record names them:
/// the instruction files a variant may rewrite, merge or remove.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Corpus {
    /// The score group.
    pub score_group: String,
    /// The paths, from the top of the folder each was read in.
    pub paths: BTreeSet<String>,
}

/// One day's scores of a score group.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DayBucket {
    /// The day, as days since the Unix epoch.
    pub day: u64,
    /// How many scores.
    pub count: u64,
    /// Their sum, in thousandths.
    pub sum_milli: i64,
    /// The sum of their squares, in millionths.
    pub sum_sq: i64,
}

/// A score group's recent scores, kept as one bucket per day so that whether the
/// last 7 days fell below the 30 before them is known without reading a score.
/// It is stored, so a restarted daemon, or one taking the global claim over,
/// starts with the buckets as they were.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trend {
    /// The score group's key.
    pub score_group: String,
    /// The stage its steps are of.
    pub stage: Step,
    /// Whether a higher score is the worse one, as review rounds to approval is.
    pub higher_is_worse: bool,
    /// The last [`TREND_DAYS`] days, oldest first.
    pub days: Vec<DayBucket>,
    /// Whether the last 7 days' mean lies outside the 95% interval of the 30 days
    /// before, on the worse side, as of the last score.
    pub fallen: bool,
    /// The interval's lower end, in thousandths, when it was last worked out.
    pub low_milli: i64,
    /// The interval's upper end, in thousandths.
    pub high_milli: i64,
    /// The last 7 days' mean, in thousandths.
    pub week_milli: i64,
}

impl Trend {
    /// An empty trend.
    pub fn new(score_group: &str, stage: Step, higher_is_worse: bool) -> Self {
        Self {
            score_group: score_group.to_string(),
            stage,
            higher_is_worse,
            days: Vec::new(),
            fallen: false,
            low_milli: 0,
            high_milli: 0,
            week_milli: 0,
        }
    }

    /// Adds one score, in thousandths, at `at_ms`, drops the days that are out
    /// of range and works out whether the group has fallen.
    pub fn add(&mut self, at_ms: u64, milli: i64) {
        let day = at_ms / DAY_MS;
        match self.days.iter_mut().find(|b| b.day == day) {
            Some(b) => {
                b.count += 1;
                b.sum_milli += milli;
                b.sum_sq += milli * milli;
            }
            None => {
                self.days.push(DayBucket {
                    day,
                    count: 1,
                    sum_milli: milli,
                    sum_sq: milli * milli,
                });
                self.days.sort_by_key(|b| b.day);
            }
        }
        let newest = self.days.last().map_or(day, |b| b.day);
        self.days
            .retain(|b| b.day + TREND_DAYS > newest);
        self.judge(newest);
    }

    fn judge(&mut self, newest: u64) {
        let (mut wn, mut ws) = (0u64, 0i64);
        let (mut bn, mut bs, mut bq) = (0u64, 0i64, 0i64);
        for b in &self.days {
            if b.day + WEEK_DAYS > newest {
                wn += b.count;
                ws += b.sum_milli;
            } else {
                bn += b.count;
                bs += b.sum_milli;
                bq += b.sum_sq;
            }
        }
        self.fallen = false;
        if wn < WEEK_LEAST || bn < BASELINE_LEAST {
            return;
        }
        let mean = bs as f64 / bn as f64;
        let var = (bq as f64 / bn as f64 - mean * mean).max(0.0);
        let half = 1.96 * var.sqrt();
        let week = ws as f64 / wn as f64;
        self.low_milli = (mean - half).round() as i64;
        self.high_milli = (mean + half).round() as i64;
        self.week_milli = week.round() as i64;
        self.fallen = if self.higher_is_worse {
            week > mean + half
        } else {
            week < mean - half
        };
    }

    /// How many scores the trend holds.
    pub fn count(&self) -> u64 {
        self.days.iter().map(|b| b.count).sum()
    }

    /// The mean of the last 30 days up to `now_ms`, in thousandths, and how many
    /// scores it is of; none when there are none.
    pub fn mean_milli(&self, now_ms: u64) -> Option<(i64, u64)> {
        let today = now_ms / DAY_MS;
        let (mut n, mut s) = (0u64, 0i64);
        for b in self.days.iter().filter(|b| b.day + 30 > today && b.day <= today) {
            n += b.count;
            s += b.sum_milli;
        }
        (n > 0).then(|| (s / n as i64, n))
    }

    /// Whether a mean of `a` is worse than one of `b` for this score.
    pub fn worse(&self, a: i64, b: i64) -> bool {
        if self.higher_is_worse { a > b } else { a < b }
    }
}

/// A fall of a score group an analysis was started for. It stays until the group
/// has recovered, so one fall starts one analysis.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fall {
    /// The score group.
    pub score_group: String,
    /// When the analysis for it started.
    pub since_ms: u64,
}

/// What started an analysis.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Trigger {
    /// The weekly run, on the score group with the worst main score.
    Weekly,
    /// A score group fell below its interval.
    Fell,
}

/// Why an analysis ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EndReason {
    /// Its analyst said it is done.
    Done,
    /// It offered its variant.
    Offered,
    /// Its session ended.
    Ended,
    /// It reached `analyst_budget`.
    Budget,
}

impl EndReason {
    /// The reason in one word.
    pub fn name(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Offered => "offered",
            Self::Ended => "ended",
            Self::Budget => "budget",
        }
    }
}

/// An analyst's run: it reads one score group's steps and offers at most one
/// variant. A group has at most one running at a time.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Analysis {
    /// The group whose analyst it is.
    pub group: GroupId,
    /// The analyst.
    pub agent: AgentId,
    /// What started it.
    pub trigger: Trigger,
    /// The score group it reads.
    pub score_group: String,
    /// When it started, in milliseconds since the Unix epoch.
    pub started_ms: u64,
    /// When it ended; none while it runs.
    pub ended_ms: Option<u64>,
    /// Why it ended.
    pub reason: Option<EndReason>,
    /// Whether its analyst said it is done.
    pub done: bool,
    /// What it has cost so far, in cents, as the parts report it.
    pub cost_cents: u64,
    /// The variant it offered.
    pub variant: Option<VariantId>,
}

impl Analysis {
    /// Whether it is still running.
    pub fn running(&self) -> bool {
        self.ended_ms.is_none()
    }
}

/// One change to a piece of the instructions a stage runs under.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PieceChange {
    /// A new piece at `path`.
    Add {
        /// Where.
        path: String,
        /// Its text.
        text: String,
    },
    /// New text for a piece the corpus record names.
    Rewrite {
        /// Which.
        path: String,
        /// Its new text.
        text: String,
    },
    /// Pieces merged into one: `into` takes `text` and each of `from` goes.
    Merge {
        /// The pieces that go.
        from: Vec<String>,
        /// The piece that stays.
        into: String,
        /// Its text.
        text: String,
    },
    /// A piece that goes.
    Remove {
        /// Which.
        path: String,
    },
}

impl PieceChange {
    /// The paths the change names.
    pub fn paths(&self) -> Vec<&str> {
        match self {
            Self::Add { path, .. } | Self::Rewrite { path, .. } | Self::Remove { path } => {
                vec![path]
            }
            Self::Merge { from, into, .. } => from
                .iter()
                .map(String::as_str)
                .chain(std::iter::once(into.as_str()))
                .collect(),
        }
    }

    /// The paths the change names that a step of the group must have loaded: all
    /// but an add's.
    pub fn loaded(&self) -> Vec<&str> {
        match self {
            Self::Add { .. } => Vec::new(),
            other => other.paths(),
        }
    }
}

/// What a variant offered by an analyst changes, as the analyst names it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OfferKind {
    /// Changes to pieces of the instructions.
    Pieces {
        /// The changes, applied together.
        changes: Vec<PieceChange>,
    },
    /// The agent, model and effort of the stage, by an `[[agent]]` id.
    Agent {
        /// The agent's id in the machine file.
        agent: String,
    },
    /// A change to code, filed as an issue.
    Code {
        /// The issue's title.
        title: String,
        /// Its text.
        text: String,
    },
    /// A lesson, sent to mike.
    Lesson {
        /// Its text.
        text: String,
    },
}

/// A variant as an analyst sends it with `temet-work variant offer`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offer {
    /// The stage it is for.
    pub stage: Step,
    /// The pattern it found, in a few lines.
    pub pattern: String,
    /// What it changes.
    pub kind: OfferKind,
    /// The cases of the working set it expects to fix.
    #[serde(default)]
    pub expects_fix: Vec<CaseId>,
    /// The cases of the working set it expects to break.
    #[serde(default)]
    pub expects_break: Vec<CaseId>,
}

/// What a variant changes, as the daemon keeps it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VariantKind {
    /// Changes to pieces: run as a changed corpus on replay and live.
    Pieces {
        /// The changes.
        changes: Vec<PieceChange>,
    },
    /// An agent, model and effort for the stage.
    Agent {
        /// What the machine file declares under the name.
        agent: AgentSpec,
    },
    /// A change to code, filed as an issue.
    Code {
        /// The issue's title.
        title: String,
        /// Its text.
        text: String,
    },
    /// A lesson, sent to mike.
    Lesson {
        /// Its text.
        text: String,
    },
}

impl VariantKind {
    /// Whether replay and a live experiment run it: a change of pieces or of the
    /// stage's agent. Code goes through an ordinary issue and a lesson through
    /// mike's own arms.
    pub fn replayed(&self) -> bool {
        matches!(self, Self::Pieces { .. } | Self::Agent { .. })
    }

    /// The kind in one word.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Pieces { .. } => "pieces",
            Self::Agent { .. } => "agent",
            Self::Code { .. } => "code",
            Self::Lesson { .. } => "lesson",
        }
    }
}

/// Where a variant is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VariantState {
    /// Replayed on the working set, or waiting for it.
    Working,
    /// Won the working set; replayed once on the holdout, or waiting for it.
    Holdout,
    /// Won the holdout; a live experiment runs it.
    Live,
    /// Its live experiment, or its code issue, kept it.
    Kept,
    /// Its live experiment reverted it.
    Reverted,
    /// Lost at a gate.
    Lost(VariantGate),
    /// A code variant, filed as an issue and not yet done.
    Filed,
    /// A lesson, sent to mike.
    Sent,
    /// A person withdrew it.
    Withdrawn,
}

impl VariantState {
    /// Whether the variant holds its stage: it is being tried, so no other
    /// replayed variant of the stage starts.
    pub fn in_flight(self) -> bool {
        matches!(self, Self::Working | Self::Holdout | Self::Live)
    }

    /// The state in a word or two.
    pub fn name(self) -> String {
        match self {
            Self::Working => "working".into(),
            Self::Holdout => "holdout".into(),
            Self::Live => "live".into(),
            Self::Kept => "kept".into(),
            Self::Reverted => "reverted".into(),
            Self::Lost(gate) => format!("lost at {}", gate.name()),
            Self::Filed => "filed".into(),
            Self::Sent => "sent".into(),
            Self::Withdrawn => "withdrawn".into(),
        }
    }
}

/// A gate a variant passes through, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VariantGate {
    /// Its offer: who sent it, and what it names.
    Offer,
    /// The checks that run before a replay (conflict and repetition).
    Checks,
    /// The replay on the working set.
    Working,
    /// The replay on the holdout.
    Holdout,
    /// The live experiment.
    Live,
}

impl VariantGate {
    /// The gate in one word.
    pub fn name(self) -> &'static str {
        match self {
            Self::Offer => "offer",
            Self::Checks => "checks",
            Self::Working => "working",
            Self::Holdout => "holdout",
            Self::Live => "live",
        }
    }

    /// Reads a gate from its word.
    pub fn parse(s: &str) -> Result<Self, String> {
        [
            Self::Offer,
            Self::Checks,
            Self::Working,
            Self::Holdout,
            Self::Live,
        ]
        .into_iter()
        .find(|g| g.name() == s)
        .ok_or_else(|| format!("no gate {s}; the gates are offer, checks, working, holdout, live"))
    }
}

/// What a replay of a variant found, against its control, on the main score.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Outcome {
    /// The difference of the main score (variant minus control), in thousandths.
    pub diff_milli: i64,
    /// The 95% interval of that difference: its lower end.
    pub low_milli: i64,
    /// Its upper end.
    pub high_milli: i64,
    /// What the control cost, in cents.
    pub control_cents: u64,
    /// What the variant cost, in cents.
    pub variant_cents: u64,
    /// Whether a canary passed in the variant's arm.
    pub canary_passed: bool,
}

/// How a case did in a replay of the working set.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaseResult {
    /// The case.
    pub case: CaseId,
    /// Its main score under the control, in thousandths.
    pub control_milli: i64,
    /// Its main score under the variant.
    pub variant_milli: i64,
}

/// A replay of a variant on one set of cases.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplayRun {
    /// The set.
    pub set: CaseSet,
    /// The daemon run that started it, in milliseconds: a report from another
    /// run's replay is not waited for.
    pub run_ms: u64,
    /// How many times it was started on this set.
    pub tries: u32,
    /// Why it was lost, if it was.
    pub lost: Option<String>,
    /// Whether a report settled it.
    pub reported: bool,
}

/// A person's overturn of a step of a variant.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VariantOverturn {
    /// Why.
    pub reason: String,
    /// Who.
    pub by: String,
}

/// One gate a variant went through.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VariantStep {
    /// The gate.
    pub gate: VariantGate,
    /// Whether the variant went on.
    pub went_on: bool,
    /// Why, in a line.
    pub why: String,
    /// When.
    pub at_ms: u64,
    /// A person's overturn of it.
    pub overturn: Option<VariantOverturn>,
}

/// One change an analyst offered, and where it went.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Variant {
    /// Its id.
    pub id: VariantId,
    /// The group whose analyst offered it.
    pub group: GroupId,
    /// The analyst.
    pub analyst: AgentId,
    /// The stage it is for.
    pub stage: Step,
    /// The score group the analyst read.
    pub score_group: String,
    /// The pattern it found.
    pub pattern: String,
    /// What it changes.
    pub kind: VariantKind,
    /// The cases it expects to fix.
    pub expects_fix: Vec<CaseId>,
    /// The cases it expects to break.
    pub expects_break: Vec<CaseId>,
    /// When it was offered.
    pub offered_ms: u64,
    /// Where it is.
    pub state: VariantState,
    /// Its replays.
    pub replays: Vec<ReplayRun>,
    /// What the working-set replay found.
    pub working: Option<Outcome>,
    /// How each working-set case did.
    pub working_cases: Vec<CaseResult>,
    /// What the holdout replay found; no case of it is kept.
    pub holdout: Option<Outcome>,
    /// The gates it went through.
    pub steps: Vec<VariantStep>,
    /// When its live experiment started.
    pub live_ms: Option<u64>,
    /// The issue a code variant was filed as.
    pub filed: Option<IssueId>,
    /// The lesson a lesson variant became in mike.
    pub lesson: Option<String>,
}

impl Variant {
    /// The replay of `set` that is started and not settled.
    pub fn open_replay(&self, set: CaseSet) -> Option<&ReplayRun> {
        self.replays
            .iter()
            .find(|r| r.set == set && !r.reported && r.lost.is_none())
    }

    /// How many replays of `set` were started.
    pub fn tries(&self, set: CaseSet) -> u32 {
        self.replays.iter().filter(|r| r.set == set).count() as u32
    }
}
