//! The analyst and the changes it offers: when an analysis starts, what an offering may
//! name, the gates every offering goes through by one function ([`offering::offering_events`]),
//! and what an analyst may not read (`docs/commands.md`, `docs/objects.md`).

use std::collections::BTreeMap;

use crate::cases::Side;
use crate::corpus::Rule;
use crate::event::Event;
use crate::experiment::Better;
use crate::ids::{AgentId, ExperimentId, GroupId, IssueId, OfferingId, ProjectId};
use crate::model::Role;
use crate::trend::{DAY_MS, TrendsRead};
use crate::variants::{Piece, Place};

/// How many times a working-set replay runs before a loss to restarts is a
/// loss at the gate.
pub const WORKING_TRIES: u32 = 2;

/// How long an analyst may run with no cost reported before its analysis is
/// stopped: the usage read can come before the runtime first reports a cost.
pub const NO_COST_MS: u64 = 10 * 60_000;

/// How long after asking for a trend read the host asks again when none came.
pub const TRENDS_RETRY_MS: u64 = 3_600_000;

/// The paths of the scorers: the code that scores steps and issues, splits and
/// judges eval cases, judges experiments and offerings. The analyst can read
/// none of them, and no offering may name one.
pub const SCORER_PATHS: &[&str] = &[
    "crates/core/src/scores.rs",
    "crates/core/src/trend.rs",
    "crates/core/src/cases.rs",
    "crates/core/src/experiment.rs",
    "crates/core/src/offering.rs",
    "crates/core/src/replay.rs",
    "crates/model/src/scores.rs",
    "crates/model/src/trend.rs",
    "crates/model/src/cases.rs",
    "crates/model/src/experiment.rs",
    "crates/model/src/offering.rs",
    "crates/model/src/replay.rs",
    "crates/world/src/scores.rs",
    "crates/world/src/trend.rs",
    "crates/world/src/cases.rs",
    "crates/world/src/experiment.rs",
    "crates/world/src/offering.rs",
    "crates/world/src/replay.rs",
    "crates/command/src/scores.rs",
    "crates/command/src/trend.rs",
    "crates/command/src/cases.rs",
    "crates/command/src/experiment.rs",
    "crates/command/src/offering.rs",
    "crates/command/src/replay.rs",
    "crates/view/src/scores.rs",
    "crates/view/src/trend.rs",
    "crates/view/src/cases.rs",
    "crates/view/src/experiment.rs",
    "crates/view/src/offering.rs",
    "crates/view/src/replay.rs",
    "crates/scores/src/scores.rs",
    "crates/scores/src/trend.rs",
    "crates/scores/src/cases.rs",
    "crates/scores/src/experiment.rs",
    "crates/scores/src/offering.rs",
    "crates/scores/src/replay.rs",
    "src/replay/",
    "src/offering_replay.rs",
    "crates/parts/runner/src/case.rs",
    "scripts/case-test",
];

/// The kinds of lesson the session store takes.
pub const LESSON_KINDS: &[&str] = &["correction", "convention", "warning", "preference"];

/// The frontmatter keys an agent file may hold.
const AGENT_KEYS: &[&str] = &[
    "name",
    "description",
    "tools",
    "disallowedTools",
    "model",
    "effort",
    "maxTurns",
    "color",
];

/// The frontmatter keys a skill or a command may hold.
const SKILL_KEYS: &[&str] = &[
    "name",
    "description",
    "argument-hint",
    "model",
    "effort",
    "disallowed-tools",
    "paths",
];

/// The frontmatter keys an instruction or rule file may hold.
const MEMORY_KEYS: &[&str] = &["paths"];

/// Which of a runtime's paths it loads as instructions, by place: what the
/// harness part gives the core at start, never stored.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InstructionRules {
    /// The config folder's.
    pub config: Vec<Rule>,
    /// The work folder's.
    pub work: Vec<Rule>,
}

/// What started an analysis.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Trigger {
    /// `analyse_every` days passed.
    Weekly,
    /// A score group fell below its interval.
    Fell {
        /// The score group.
        score_group: String,
    },
}

/// How an analysis ended.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum AnalysisEnd {
    /// Its analyst said it is done, offering nothing.
    Done,
    /// Its analyst said it is done after an offering.
    Offered,
    /// Its analyst's session ended.
    Ended,
    /// It reached `analyst_budget`, or its cost never arrived.
    Budget {
        /// What it had cost, in cents.
        cents: u64,
        /// Why it was stopped.
        why: String,
    },
}

impl AnalysisEnd {
    /// The end in words.
    pub fn line(&self) -> String {
        match self {
            Self::Done => "done, offering nothing".into(),
            Self::Offered => "done, with an offering".into(),
            Self::Ended => "its analyst's session ended".into(),
            Self::Budget { why, .. } => format!("stopped: {why}"),
        }
    }
}

/// One analysis of a group: an analyst reads one score group's scores, steps
/// and corpus, and offers at most one change.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Analysis {
    /// The group that runs it.
    pub group: GroupId,
    /// Its running analyst.
    pub agent: AgentId,
    /// Every analyst agent it started, for the budget.
    #[serde(default)]
    pub agents: Vec<AgentId>,
    /// What started it.
    pub trigger: Trigger,
    /// The score group it reads.
    pub score_group: String,
    /// When it started, in milliseconds since 1970.
    pub started_ms: u64,
    /// When it ended; none while it runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_ms: Option<u64>,
    /// How it ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<AnalysisEnd>,
    /// Whether its analyst said it is done.
    #[serde(default)]
    pub done: bool,
    /// Its offering, once made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offering: Option<OfferingId>,
}

impl Analysis {
    /// Whether it is still running.
    pub fn running(&self) -> bool {
        self.ended_ms.is_none()
    }
}

/// A score group that fell below its interval, until a trend read finds it
/// back inside: one fall starts one analysis.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Fall {
    /// The score group.
    pub score_group: String,
    /// When the read that found it was taken.
    pub since_ms: u64,
    /// Whether an analysis started on it.
    #[serde(default)]
    pub acted: bool,
}

/// What an offering changes.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Change {
    /// Instruction pieces: add, replace or withhold; a merge is a replace and
    /// withholds.
    Pieces {
        /// The pieces.
        pieces: Vec<Piece>,
    },
    /// The runtime, model and effort the role runs; at least one.
    Agent {
        /// The runtime.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        runtime: Option<String>,
        /// The model.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        /// The effort.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        effort: Option<String>,
    },
    /// A change to code, filed as an ordinary issue.
    Code {
        /// The issue's title.
        title: String,
        /// Its text, in the issue format.
        text: String,
    },
    /// A lesson for the session store, whose lesson arms test it.
    Lesson {
        /// One of [`LESSON_KINDS`].
        lesson_kind: String,
        /// The lesson.
        text: String,
    },
}

impl Change {
    /// Whether it is replayed and tried live: pieces and agents are; code and
    /// lessons are not.
    pub fn replayed(&self) -> bool {
        matches!(self, Self::Pieces { .. } | Self::Agent { .. })
    }

    /// What a replay of it runs, as offering `id`'s: none for code or a lesson.
    pub fn replay_change(&self, id: OfferingId) -> Option<ReplayChange> {
        match self {
            Self::Pieces { pieces } => Some(ReplayChange::Corpus(crate::variants::Variant {
                id: format!("offering-{}", id.0),
                pieces: pieces.clone(),
            })),
            Self::Agent {
                runtime,
                model,
                effort,
            } => Some(ReplayChange::Agent {
                runtime: runtime.clone(),
                model: model.clone(),
                effort: effort.clone(),
            }),
            _ => None,
        }
    }

    /// The change in a line.
    pub fn line(&self) -> String {
        match self {
            Self::Pieces { pieces } => {
                let each: Vec<String> = pieces
                    .iter()
                    .map(|p| format!("{} {} {}", p.action.word(), p.place.word(), p.path))
                    .collect();
                format!("pieces: {}", each.join("; "))
            }
            Self::Agent {
                runtime,
                model,
                effort,
            } => {
                let parts: Vec<String> =
                    [("runtime", runtime), ("model", model), ("effort", effort)]
                        .into_iter()
                        .filter_map(|(k, v)| v.as_ref().map(|v| format!("{k} {v}")))
                        .collect();
                format!("agent: {}", parts.join(", "))
            }
            Self::Code { title, .. } => format!("code, filed as \"{title}\""),
            Self::Lesson { lesson_kind, .. } => {
                format!("a {lesson_kind} lesson for the session store")
            }
        }
    }
}

/// A gate an offering passes or loses at.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum Gate {
    /// The offer itself.
    Offer,
    /// The check of the change against the workflow's stages.
    Checks,
    /// The replay on the working set.
    Working,
    /// The one replay on the holdout.
    Holdout,
    /// The live experiment.
    Live,
    /// What came of a filed issue or a lesson.
    Outcome,
}

impl Gate {
    /// The gate in one word.
    pub fn word(self) -> &'static str {
        match self {
            Self::Offer => "offer",
            Self::Checks => "checks",
            Self::Working => "working",
            Self::Holdout => "holdout",
            Self::Live => "live",
            Self::Outcome => "outcome",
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
            Self::Outcome,
        ]
        .into_iter()
        .find(|g| g.word() == s)
        .ok_or_else(|| {
            format!("no gate {s}; the gates are offer, checks, working, holdout, live, outcome")
        })
    }
}

/// Where an offering stands.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "state", rename_all = "lowercase")]
pub enum OfferingState {
    /// Offered; its checks and first replay come next.
    Checking,
    /// Replaying on the working set.
    Working,
    /// Won the working set; replaying once on the holdout.
    Holdout,
    /// Won the holdout; its live experiment starts next, or cannot.
    Won,
    /// Tried live in an experiment.
    Live,
    /// Its experiment kept it, or its filed issue merged.
    Kept,
    /// Its experiment reverted it.
    Reverted,
    /// Lost at a gate.
    Lost {
        /// The gate.
        at: Gate,
    },
    /// A code change, filed as an issue.
    Filed,
    /// A lesson, being sent to the session store.
    Sending,
    /// A lesson the session store took.
    Sent,
    /// A person withdrew it.
    Withdrawn,
}

impl OfferingState {
    /// The state in words.
    pub fn line(&self) -> String {
        match self {
            Self::Lost { at } => format!("lost at {}", at.word()),
            Self::Checking => "checking".into(),
            Self::Working => "replaying on the working set".into(),
            Self::Holdout => "replaying on the holdout".into(),
            Self::Won => "won the holdout".into(),
            Self::Live => "live".into(),
            Self::Kept => "kept".into(),
            Self::Reverted => "reverted".into(),
            Self::Filed => "filed".into(),
            Self::Sending => "sending to the session store".into(),
            Self::Sent => "sent to the session store".into(),
            Self::Withdrawn => "withdrawn".into(),
        }
    }
}

/// What a replay reports for its stage's first measure: the difference, offering less
/// control, with its 95% interval, both arms' costs and whether a canary passed.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ReplayReport {
    /// The measure, by name.
    #[serde(default)]
    pub measure: String,
    /// Whether a lower value of it is better.
    #[serde(default)]
    pub lower_better: bool,
    /// The difference, in thousandths.
    pub diff_milli: i64,
    /// The interval's low end, in thousandths.
    pub low_milli: i64,
    /// Its high end, in thousandths.
    pub high_milli: i64,
    /// The control's cost, in cents, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control_cents: Option<u64>,
    /// The offering's cost, in cents, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offering_cents: Option<u64>,
    /// Whether a canary passed in the offering's arm.
    #[serde(default)]
    pub canary_passed: bool,
}

/// One working-set case's result in a replay.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CaseResult {
    /// The case's key.
    pub case: String,
    /// The control's mean score on the report's measure, in thousandths.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub control: Option<i64>,
    /// The offering's mean score on it, in thousandths.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offering: Option<i64>,
}

/// One replay an offering asked for.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ReplayRun {
    /// The set it runs on.
    pub set: Side,
    /// The run of the daemon that started it ([`crate::Host`]'s first clock).
    pub run_ms: u64,
    /// Which try it is, from 1.
    pub tries: u32,
    /// Why it was lost, when it was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lost: Option<String>,
}

/// The check of an offering's change against the stages of its project's workflow.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CheckRun {
    /// The run of the daemon that started it.
    pub run_ms: u64,
    /// Which try it is, from 1.
    pub tries: u32,
    /// Whether it reported.
    #[serde(default)]
    pub done: bool,
}

/// How many times a check is started: once, and once more when a restart lost it.
pub const CHECK_TRIES: u32 = 2;

/// A person's overturn of an offering's step.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Overturned {
    /// Why.
    pub reason: String,
    /// Who.
    pub by: String,
    /// When, in milliseconds since 1970.
    pub at_ms: u64,
}

/// One step of an offering through a gate.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct OfferingStep {
    /// The gate.
    pub gate: Gate,
    /// Whether it went on.
    pub went_on: bool,
    /// Why.
    pub why: String,
    /// When, in milliseconds since 1970.
    pub at_ms: u64,
    /// A person's overturn of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overturned: Option<Overturned>,
}

/// One change the analyst offered, with everything that came of it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Offering {
    /// Its id.
    pub id: OfferingId,
    /// The analyst's group.
    pub group: GroupId,
    /// The analyst.
    pub analyst: AgentId,
    /// The project it is for.
    pub project: ProjectId,
    /// The role the change applies to.
    pub role: Role,
    /// The score group's stage.
    pub stage: String,
    /// The score group it came from.
    pub score_group: String,
    /// The measure it is judged by (`eval_main_score` when offered).
    pub measure: String,
    /// The pattern the analyst named.
    pub pattern: String,
    /// The change.
    pub change: Change,
    /// The working-set cases it expects to fix.
    #[serde(default)]
    pub expects_fix: Vec<String>,
    /// The working-set cases it expects to break.
    #[serde(default)]
    pub expects_break: Vec<String>,
    /// When it was offered, in milliseconds since 1970.
    pub offered_ms: u64,
    /// Where it stands.
    pub state: OfferingState,
    /// The replays it asked for.
    #[serde(default)]
    pub replays: Vec<ReplayRun>,
    /// The working set's report.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub working: Option<ReplayReport>,
    /// The working set's case results.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub working_cases: Vec<CaseResult>,
    /// The holdout's report, with no case in it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub holdout: Option<ReplayReport>,
    /// Its steps through the gates.
    #[serde(default)]
    pub steps: Vec<OfferingStep>,
    /// Its live experiment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub experiment: Option<ExperimentId>,
    /// The issue a code change was filed as.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filed: Option<IssueId>,
    /// The session store's id for a lesson it took.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lesson: Option<String>,
    /// Why it stopped where it stands, when it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

impl Offering {
    /// The change as a corpus variant, for a change of pieces.
    pub fn as_variant(&self) -> Option<crate::variants::Variant> {
        match &self.change {
            Change::Pieces { pieces } => Some(crate::variants::Variant {
                id: format!("offering-{}", self.id.0),
                pieces: pieces.clone(),
            }),
            _ => None,
        }
    }

    /// What a replay of it runs.
    pub fn replay_change(&self) -> Option<ReplayChange> {
        self.change.replay_change(self.id)
    }

    /// Whether a change of this stage is still in flight: offered and not yet
    /// kept, reverted, lost or withdrawn.
    pub fn in_flight(&self) -> bool {
        self.change.replayed()
            && matches!(
                self.state,
                OfferingState::Checking
                    | OfferingState::Working
                    | OfferingState::Holdout
                    | OfferingState::Won
                    | OfferingState::Live
            )
    }

    /// The last replay of `set`.
    pub fn last_replay(&self, set: Side) -> Option<&ReplayRun> {
        self.replays.iter().rev().find(|r| r.set == set)
    }

    /// The last step at `gate`.
    pub fn last_step(&self, gate: Gate) -> Option<&OfferingStep> {
        self.steps.iter().rev().find(|s| s.gate == gate)
    }
}

/// What a replay runs in place of the control.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum ReplayChange {
    /// A corpus variant, by value.
    Corpus(crate::variants::Variant),
    /// The runtime, model and effort.
    Agent {
        /// The runtime.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        runtime: Option<String>,
        /// The model.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        /// The effort.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        effort: Option<String>,
    },
}

impl ReplayChange {
    /// Whether it changes passages of the brief, so its replay's control is an
    /// agent's recorded launch text ([`offering::agent_control`]).
    pub fn changes_brief(&self) -> bool {
        match self {
            Self::Corpus(v) => v.pieces.iter().any(|p| p.place == Place::Brief),
            Self::Agent { .. } => false,
        }
    }

    /// The variant file `temet-work replay --variant` reads for it, or why it cannot
    /// be written.
    pub fn variant_file(&self) -> Result<String, String> {
        let mut file = toml::Table::new();
        match self {
            Self::Corpus(v) => {
                let mut pieces = Vec::new();
                for p in &v.pieces {
                    let mut piece = toml::Table::new();
                    piece.insert("in".into(), p.place.word().into());
                    piece.insert("path".into(), p.path.clone().into());
                    piece.insert("do".into(), p.action.word().into());
                    if let Some(text) = &p.text {
                        piece.insert("text".into(), text.clone().into());
                    }
                    pieces.push(toml::Value::Table(piece));
                }
                file.insert("piece".into(), toml::Value::Array(pieces));
            }
            Self::Agent {
                runtime,
                model,
                effort,
            } => {
                if let Some(r) = runtime {
                    file.insert("runtime".into(), r.clone().into());
                }
                if let Some(m) = model {
                    file.insert("model".into(), m.clone().into());
                }
                if let Some(e) = effort {
                    file.insert("effort".into(), e.clone().into());
                }
            }
        }
        toml::to_string(&file).map_err(|e| format!("the variant file: {e}"))
    }
}

/// The event a finished replay of offering `id` on `set` becomes: lost when it started
/// no agent or stopped with no result, else its report on the stage's first measure,
/// with each case of `named` for the working set.
pub fn replay_event(
    id: OfferingId,
    set: Side,
    named: &[String],
    report: &crate::replay::Report,
) -> Event {
    let lost = |why: String| Event::OfferingReplayLost { id, set, why };
    if let Some(why) = &report.refused {
        return lost(format!("the replay started no agent: {why}"));
    }
    let first = report.measures.first();
    if report.dropped.is_none()
        && first.is_none_or(|m| m.difference.is_none())
        && let Some(why) = &report.stopped
    {
        return lost(format!("the replay stopped with no result: {why}"));
    }
    let milli = |v: f64| (v * 1000.0).round() as i64;
    let measure = report.stage.measures().first().copied();
    let (low, high) = first
        .and_then(|m| m.interval)
        .map_or((0, 0), |(l, h)| (milli(l), milli(h)));
    let replayed = ReplayReport {
        measure: measure.map(|m| m.name().to_string()).unwrap_or_default(),
        lower_better: measure.is_some_and(crate::replay::Measure::lower_is_better),
        diff_milli: first.and_then(|m| m.difference).map_or(0, milli),
        low_milli: low,
        high_milli: high,
        control_cents: Some(report.control.cost_cents),
        offering_cents: Some(report.variant.cost_cents),
        canary_passed: report.dropped.is_some(),
    };
    match set {
        Side::Holdout => Event::OfferingHoldoutReplayed {
            id,
            report: replayed,
        },
        Side::Working | Side::Unknown => Event::OfferingReplayed {
            id,
            report: replayed,
            cases: report
                .cases
                .iter()
                .filter(|c| named.contains(&c.case))
                .map(|c| CaseResult {
                    case: c.case.clone(),
                    control: c.control.map(milli),
                    offering: c.variant.map(milli),
                })
                .collect(),
        },
    }
}

/// A lesson for the session store.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct NewLesson {
    /// The project's checkout path on the daemon's machine.
    pub project_path: String,
    /// One of [`LESSON_KINDS`].
    pub kind: String,
    /// The lesson.
    pub text: String,
    /// The analyst's session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
}

/// What the analyst sends with `temet-work offer`.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Offer {
    /// The project it is for.
    pub project: ProjectId,
    /// The role the change applies to.
    pub role: Role,
    /// The pattern it names.
    pub pattern: String,
    /// The change.
    pub change: Change,
    /// The working-set cases it expects to fix.
    #[serde(default)]
    pub expects_fix: Vec<String>,
    /// The working-set cases it expects to break.
    #[serde(default)]
    pub expects_break: Vec<String>,
}

/// The issue score an experiment on an offering is judged by, for the step
/// measure the offering was judged by.
pub fn issue_score(measure: &str) -> (&'static str, Better) {
    match measure {
        "ci_failures" => ("ci_failures", Better::Lower),
        "corrections" => ("corrections", Better::Lower),
        "corpus_tokens" => ("tokens", Better::Lower),
        _ => ("rounds", Better::Lower),
    }
}

/// Whether `report` wins: the interval of the difference wholly on the better side of
/// zero, the offering's cost at most `ratio_milli` thousandths of the control's, and no
/// canary passed. With why, in words.
pub fn judge(report: &ReplayReport, ratio_milli: u64) -> (bool, String) {
    let measure = &report.measure;
    if report.canary_passed {
        return (
            false,
            "a canary passed in the offering's arm: a canary cannot pass".into(),
        );
    }
    let better = if report.lower_better {
        report.high_milli < 0
    } else {
        report.low_milli > 0
    };
    let interval = format!(
        "{measure} difference {} (interval {} to {})",
        report.diff_milli, report.low_milli, report.high_milli
    );
    if !better {
        return (
            false,
            format!("{interval}: the interval is not wholly on the better side of zero"),
        );
    }
    if let (Some(control), Some(cost)) = (report.control_cents, report.offering_cents)
        && cost.saturating_mul(1000) > control.saturating_mul(ratio_milli)
    {
        return (
            false,
            format!(
                "{interval}, but it cost {cost} cents against the control's {control}, over \
                 eval_cost_ratio {}.{:03}",
                ratio_milli / 1000,
                ratio_milli % 1000
            ),
        );
    }
    (
        true,
        format!("{interval}: better, at no more than its cost"),
    )
}

/// Why a piece's text is refused, if it is: a frontmatter key its kind of file may not
/// hold, a shell injection in a skill or a command, or an `@` import of a path outside
/// the instruction files `rules` match at the piece's place.
pub fn piece_text_refused(path: &str, text: &str, rules: &[Rule]) -> Option<String> {
    let name = path.rsplit('/').next().unwrap_or(path);
    let in_dir = |d: &str| path.starts_with(&format!("{d}/")) || path.contains(&format!("/{d}/"));
    let (kind, allowed, shell): (&str, &[&str], bool) = if in_dir("agents") {
        ("an agent file", AGENT_KEYS, false)
    } else if in_dir("skills") && name == "SKILL.md" {
        ("a skill", SKILL_KEYS, true)
    } else if in_dir("commands") {
        ("a command", SKILL_KEYS, true)
    } else {
        ("an instruction file", MEMORY_KEYS, false)
    };
    let mut lines = text.lines();
    let mut body_from = 0usize;
    if text.starts_with("---") {
        lines.next();
        let mut closed = false;
        for (n, line) in lines.by_ref().enumerate() {
            if line.trim_end() == "---" {
                closed = true;
                body_from = n + 2;
                break;
            }
            if line.starts_with(' ') || line.starts_with('\t') || line.trim().is_empty() {
                continue;
            }
            let Some((key, _)) = line.split_once(':') else {
                return Some(format!(
                    "{path}: its frontmatter line \"{line}\" is not a key and a value"
                ));
            };
            let key = key.trim();
            if !allowed.contains(&key) {
                return Some(format!(
                    "{path}: {kind} may not hold the frontmatter key {key}; it may hold only {}",
                    allowed.join(", ")
                ));
            }
        }
        if !closed {
            return Some(format!(
                "{path}: its frontmatter opens with --- and never closes"
            ));
        }
    }
    let mut fenced = false;
    for (n, line) in text.lines().enumerate().skip(body_from) {
        let t = line.trim_start();
        if t.starts_with("```") {
            if shell && !fenced && t.starts_with("```!") {
                return Some(format!(
                    "{path}, line {}: {kind} may not run a shell command",
                    n + 1
                ));
            }
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        if shell && (t.starts_with("!`") || line.contains(" !`")) {
            return Some(format!(
                "{path}, line {}: {kind} may not run a shell command",
                n + 1
            ));
        }
        for word in line.split_whitespace() {
            let Some(import) = word.strip_prefix('@') else {
                continue;
            };
            if word.starts_with("@`") || import.is_empty() || !import.contains('.') {
                continue;
            }
            let import = import.trim_end_matches(|c: char| ",;:)".contains(c));
            let ok = !import.starts_with('/')
                && !import.starts_with('~')
                && !import.split('/').any(|s| s == "..")
                && import.ends_with(".md")
                && crate::corpus::matches(rules, import);
            if !ok {
                return Some(format!(
                    "{path}, line {}: it imports @{import}, which is not a relative instruction \
                     file the runtime loads",
                    n + 1
                ));
            }
        }
    }
    None
}

/// Whether `path`, or a folder above it, is on `hidden`.
pub fn is_hidden(hidden: &[String], path: &str) -> bool {
    let path = path.trim_start_matches("./");
    hidden.iter().any(|h| {
        let h = h.trim_end_matches('/');
        path == h || path.starts_with(&format!("{h}/")) || h.starts_with(&format!("{path}/"))
    })
}

impl TrendsRead {
    /// Whether the read is from a day or more before `now_ms`.
    pub fn stale(&self, now_ms: u64) -> bool {
        now_ms >= self.at_ms.saturating_add(DAY_MS)
    }
}

/// The analyses, offerings and falls keyed as the world keeps them.
pub type Analyses = BTreeMap<GroupId, Analysis>;

#[cfg(test)]
#[path = "offering_tests.rs"]
mod tests;
