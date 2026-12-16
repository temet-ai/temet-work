//! The analyst and the changes it offers: when an analysis starts, what an offering may
//! name, the gates every offering goes through by one function ([`World::offering_events`]),
//! and what an analyst may not read (`docs/commands.md`, `docs/objects.md`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use crate::cases::Side;
use crate::corpus::Rule;
use crate::effect::Effect;
use crate::event::Event;
use crate::experiment::{self, Better, Judge, Origin, ReplayMeasure, Start};
use crate::ids::{AgentId, ExperimentId, GroupId, IssueId, MachineId, OfferingId, ProjectId};
use crate::launch::Launch;
use crate::model::{AgentState, Group, Role, Stage, Step};
use crate::settings::Scope;
use crate::trend::{DAY_MS, TrendsRead, stage_of};
use crate::variants::{Do, Piece, Place};
use crate::world::World;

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
    /// agent's recorded launch text ([`World::agent_control`]).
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

impl World {
    /// `replay_budget` for an offering's replay, in cents: 0 starts none.
    pub fn offering_replay_budget(&self, o: &Offering) -> u64 {
        self.count_at(&self.agent_scope(&o.group, None), None, "replay_budget")
            .unwrap_or(0)
    }

    /// `analyst_budget` for `group`'s analyst, in cents: 0 starts none.
    pub fn analyst_budget(&self, group: &GroupId) -> u64 {
        self.count_at(&self.agent_scope(group, None), None, "analyst_budget")
            .unwrap_or(0)
    }

    fn analyse_every(&self, group: &GroupId) -> u64 {
        self.count_at(&self.agent_scope(group, None), None, "analyse_every")
            .unwrap_or(7)
    }

    /// `eval_main_score` at `scope`.
    pub fn main_score(&self, scope: &Scope) -> String {
        self.text_at(scope, None, "eval_main_score")
            .unwrap_or_else(|| "rounds_after".into())
    }

    /// `eval_cost_ratio` at `scope`, in thousandths.
    pub fn cost_ratio_milli(&self, scope: &Scope) -> u64 {
        self.text_at(scope, None, "eval_cost_ratio")
            .and_then(|t| crate::settings::ratio_milli(&t))
            .unwrap_or(1000)
    }

    /// The group's running analysis.
    pub fn analysing(&self, group: &GroupId) -> Option<&Analysis> {
        self.analyses.get(group).filter(|a| a.running())
    }

    /// Whether `agent` is the analyst of its group's running analysis.
    pub(crate) fn analyses_for(&self, agent: &crate::model::Agent) -> bool {
        agent.role == Role::Analyst
            && agent.issue.is_none()
            && self
                .analysing(&agent.group)
                .is_some_and(|a| a.agent == agent.id && !a.done)
    }

    /// Whether a change of `stage` is in flight: one change at a time per
    /// stage.
    pub fn stage_in_flight(&self, stage: &str) -> bool {
        self.offerings
            .values()
            .any(|o| o.stage == stage && o.in_flight())
    }

    /// Whether `role` is varied by an offering in flight or a running
    /// experiment.
    pub fn role_in_flight(&self, role: Role) -> bool {
        self.offerings
            .values()
            .any(|o| o.role == role && o.in_flight())
            || self.experiments.values().any(|e| {
                e.state == experiment::State::Running
                    && match &e.variant {
                        experiment::Variant::Brief { role: r, .. }
                        | experiment::Variant::Corpus { role: r, .. }
                        | experiment::Variant::Agent { role: r, .. } => *r == role,
                        experiment::Variant::Stages { .. } => false,
                    }
            })
    }

    /// The groups whose configuration has them analyse.
    fn analyst_groups(&self) -> impl Iterator<Item = &Group> {
        self.groups.values().filter(|g| {
            !g.leaving && !(g.projects.is_empty() && g.areas.is_empty()) && g.does(Step::Analyse)
        })
    }

    /// The runtime `group`'s analyst runs on.
    pub fn analyst_runtime(&self, group: &GroupId) -> Option<String> {
        self.chosen(group, Role::Analyst, None)
            .runtime
            .or_else(|| self.catalog.get("runtime").and_then(|c| c.default.clone()))
    }

    /// What an analysis has cost, in cents, summed over every analyst agent it
    /// started: an ended one's from its last reading, the running one's from
    /// its latest; and whether the running one has reported none.
    pub fn analysis_cost(&self, a: &Analysis) -> (u64, bool) {
        let mut sum = 0u64;
        let mut missing = false;
        for id in &a.agents {
            let Some(agent) = self.agents.get(id) else {
                continue;
            };
            let cost = if agent.state == AgentState::Ended {
                agent.used.and_then(|u| u.cost_cents)
            } else {
                let cost = self.readings.get(id).and_then(|r| r.cost_cents);
                if cost.is_none() && *id == a.agent {
                    missing = true;
                }
                cost
            };
            sum = sum.saturating_add(cost.unwrap_or(0));
        }
        (sum, missing)
    }

    /// Why a running analysis is over its budget, if it is: its cost reached
    /// `analyst_budget`, or its running analyst has reported no cost 10
    /// minutes after it started.
    fn over_budget(&self, a: &Analysis, now_ms: u64) -> Option<(u64, String)> {
        let budget = self.analyst_budget(&a.group);
        let (cents, missing) = self.analysis_cost(a);
        if cents >= budget {
            return Some((
                cents,
                format!("it cost {cents} cents, reaching analyst_budget {budget}"),
            ));
        }
        if !missing || !self.agents.contains_key(&a.agent) {
            return None;
        }
        let first = a.agents.first() == Some(&a.agent);
        let started = self
            .activity
            .started_ms(&a.agent)
            .or(first.then_some(a.started_ms))?;
        (now_ms >= started.saturating_add(NO_COST_MS)).then(|| {
            (
                cents,
                format!(
                    "no running cost reached temet-work from {}'s status line in 10 minutes",
                    a.agent
                ),
            )
        })
    }

    /// The analyses' ends due at `now_ms` (analyst done, session ended, budget reached)
    /// and, when `start`, each analysing group's start: on its worst fall not acted on,
    /// else after `analyse_every` days on its worst score group with no change in flight.
    pub fn analysis_events(&self, now_ms: u64, start: bool) -> Vec<Event> {
        let mut out = Vec::new();
        for a in self.analyses.values().filter(|a| a.running()) {
            let ended = self
                .agents
                .get(&a.agent)
                .is_some_and(|x| x.state == AgentState::Ended);
            let end = if a.done {
                Some(if a.offering.is_some() {
                    AnalysisEnd::Offered
                } else {
                    AnalysisEnd::Done
                })
            } else if ended {
                Some(AnalysisEnd::Ended)
            } else {
                self.over_budget(a, now_ms)
                    .map(|(cents, why)| AnalysisEnd::Budget { cents, why })
            };
            if let Some(end) = end {
                out.push(Event::AnalysisEnded {
                    group: a.group.clone(),
                    at_ms: now_ms,
                    end,
                });
            }
        }
        if !start || self.held {
            return out;
        }
        let Some(trends) = &self.trends else {
            return out;
        };
        let mut names: Vec<String> = Vec::new();
        let mut taken: BTreeSet<String> = BTreeSet::new();
        for g in self.analyst_groups() {
            if self.analyst_budget(&g.id) == 0
                || self.analysing(&g.id).is_some()
                || !self.own_list_has(&g.id)
            {
                continue;
            }
            if !self
                .analyst_runtime(&g.id)
                .is_some_and(|r| self.cost_runtimes.contains(&r))
            {
                continue;
            }
            if self.disk_short(&self.analyst_place(g).0).is_some() {
                continue;
            }
            let free = |key: &str| !taken.contains(key) && !self.stage_in_flight(stage_of(key));
            let fall = self
                .falls
                .values()
                .filter(|f| !f.acted && free(&f.score_group))
                .filter_map(|f| trends.group(&f.score_group))
                .map(|t| t.key.clone())
                .collect::<BTreeSet<_>>();
            let fell = trends.worst(|t| fall.contains(&t.key));
            let (trigger, score_group) = if let Some(t) = fell {
                (
                    Trigger::Fell {
                        score_group: t.key.clone(),
                    },
                    t.key.clone(),
                )
            } else {
                let every = self.analyse_every(&g.id).saturating_mul(DAY_MS);
                let due = self
                    .analyses
                    .get(&g.id)
                    .is_none_or(|a| now_ms >= a.started_ms.saturating_add(every));
                let worst = trends.worst(|t| free(&t.key));
                match (due, worst) {
                    (true, Some(t)) => (Trigger::Weekly, t.key.clone()),
                    _ => continue,
                }
            };
            taken.insert(score_group.clone());
            let agent = self.next_analyst(&names);
            names.push(agent.clone());
            out.push(Event::AnalysisStarted {
                group: g.id.clone(),
                agent: AgentId::new(agent),
                trigger,
                score_group,
                at_ms: now_ms,
            });
        }
        out
    }

    /// The id for a new analyst: the first after the number of analysts
    /// started that no agent, no analysis and no name in `taken` has.
    pub(crate) fn next_analyst(&self, taken: &[String]) -> String {
        let used: BTreeSet<&str> = self
            .agents
            .keys()
            .map(|a| a.0.as_str())
            .chain(
                self.analyses
                    .values()
                    .flat_map(|a| a.agents.iter().chain([&a.agent]))
                    .map(|a| a.0.as_str()),
            )
            .collect();
        let mut n = self
            .agents
            .values()
            .filter(|a| a.role == Role::Analyst)
            .count()
            + 1;
        loop {
            let name = format!("{}-{n}", Role::Analyst.name());
            n += 1;
            if !used.contains(name.as_str()) && !taken.contains(&name) {
                return name;
            }
        }
    }

    /// Whether a trend read is due: a group analyses with a budget above 0,
    /// the daemon is not held, and the latest read is a day old or there is
    /// none.
    pub fn trends_due(&self, now_ms: u64) -> bool {
        !self.held
            && self
                .analyst_groups()
                .any(|g| self.analyst_budget(&g.id) > 0)
            && self
                .trends
                .as_ref()
                .is_none_or(|t| now_ms >= t.at_ms.saturating_add(DAY_MS))
    }

    /// The measure a trend read reads: `eval_main_score` of the first group
    /// that analyses, else the built-in.
    pub fn trend_measure(&self) -> String {
        let scope = self
            .analyst_groups()
            .next()
            .map_or(Scope::Global, |g| self.agent_scope(&g.id, None));
        self.main_score(&scope)
    }

    /// When the next weekly analysis or trend read is due after `now_ms`, so
    /// the daemon is called then and not on a clock. `None` while held, and
    /// when no group analyses with a budget.
    pub fn analysis_due_ms(&self, now_ms: u64) -> Option<u64> {
        if self.held {
            return None;
        }
        let groups: Vec<&Group> = self
            .analyst_groups()
            .filter(|g| self.analyst_budget(&g.id) > 0)
            .collect();
        if groups.is_empty() {
            return None;
        }
        let read = self.trends.as_ref().map(|t| t.at_ms.saturating_add(DAY_MS));
        groups
            .iter()
            .filter_map(|g| {
                let last = self.analyses.get(&g.id)?;
                if last.running() {
                    return None;
                }
                Some(
                    last.started_ms
                        .saturating_add(self.analyse_every(&g.id).saturating_mul(DAY_MS)),
                )
            })
            .chain(read)
            .filter(|at| *at > now_ms)
            .min()
    }

    /// The analyses whose analyst has not started, such as one whose start
    /// failed or was lost to a restart: each needs its analyst, while the
    /// daemon is not held and its budget is above 0.
    pub(crate) fn missing_analysts(&self) -> Vec<Effect> {
        if self.held {
            return Vec::new();
        }
        self.analyses
            .values()
            .filter(|a| a.running() && !a.done && !self.agents.contains_key(&a.agent))
            .filter(|a| self.analyst_budget(&a.group) > 0)
            .map(|a| Effect::Analyse {
                group: a.group.clone(),
            })
            .collect()
    }

    /// A line for each group whose analyst would start on a runtime that
    /// reports no running cost, so `analyst_budget` cannot hold it.
    pub fn analyst_problems(&self) -> Vec<(String, String)> {
        self.analyst_groups()
            .filter(|g| self.analyst_budget(&g.id) > 0)
            .filter_map(|g| {
                let runtime = self.analyst_runtime(&g.id).unwrap_or_default();
                (!self.cost_runtimes.contains(&runtime)).then(|| {
                    (
                        format!("analyst of {} not started", g.id),
                        format!(
                            "{runtime} reports no running cost, so analyst_budget cannot hold it"
                        ),
                    )
                })
            })
            .collect()
    }

    /// The machine and folder a group's analyst runs in: `analyst-GROUP` beside the
    /// readers' folders, empty and never a checkout, on the machine its `machine`
    /// setting names, else this one.
    pub(crate) fn analyst_place(&self, group: &Group) -> (MachineId, Option<PathBuf>) {
        let scope = self.agent_scope(&group.id, None);
        let machine = self
            .text_at(&scope, Some(Role::Analyst), "machine")
            .map_or_else(
                || self.here().clone(),
                |m| self.on(&MachineId::new(m)).clone(),
            );
        let folder = self
            .readers
            .as_ref()
            .map(|r| r.join(format!("analyst-{}", group.id.0)));
        (machine, folder)
    }

    /// What starting `group`'s analyst takes: the id its analysis recorded,
    /// the machine and readers' folder it runs in and its brief. `None` when
    /// the group runs no analysis.
    pub fn launch_analyst(&self, group: &GroupId) -> Option<Launch> {
        let g = self.groups.get(group)?;
        let analysis = self.analysing(group)?;
        let scope = self.agent_scope(group, None);
        let (machine, folder) = self.analyst_place(g);
        let repos = self.group_repos(g);
        let chosen = self.chosen(group, Role::Analyst, None);
        let account = self.start_account(&scope, Role::Analyst, &chosen, &machine);
        let trend = self
            .trends
            .as_ref()
            .and_then(|t| t.group(&analysis.score_group))
            .cloned();
        Some(Launch {
            discussion: None,
            initial: None,
            check: None,
            agent: analysis.agent.clone(),
            group: group.clone(),
            machine,
            folder: None,
            fresh: None,
            resume: None,
            account,
            variant: None,
            cut: None,
            fork: None,
            config_home: None,
            variant_folder: None,
            stage: None,
            execution: None,
            seat: None,
            spans: Vec::new(),
            prompts: Default::default(),
            brief: crate::launch::Brief {
                runtime: chosen.runtime,
                model: chosen.model,
                effort: chosen.effort,
                permission: self
                    .text_at(&scope, Some(Role::Analyst), "permission")
                    .unwrap_or_default(),
                compact_at: self.count_at(&scope, Some(Role::Analyst), "compact_at"),
                subagent_model: self.text_at(&scope, Some(Role::Analyst), "subagent_model"),
                sandbox: self.sandbox_at(&scope, Role::Analyst, folder.as_deref(), &repos),
                ..crate::brief::analyse(
                    &crate::brief::Analysing {
                        formats: repos
                            .iter()
                            .map(|p| (p.clone(), self.issue_format(p)))
                            .collect(),
                        group: g,
                        analysis,
                        trend,
                        measure: self.main_score(&scope),
                        projects: repos.clone(),
                        budget: self.analyst_budget(group),
                    },
                    crate::brief::Workplace {
                        folder,
                        shared: false,
                        reads: crate::placement::ReadersFolder::Empty,
                        held: Vec::new(),
                        notes: self.brief_notes(&repos, Role::Analyst),
                        issue_notes: Vec::new(),
                        passages: Default::default(),
                        handover: None,
                    },
                    &self.kept_rules(),
                )
            },
        })
    }

    /// The analyst agent `by` names, when it is one.
    fn analyst_agent(&self, by: Option<&AgentId>) -> Option<&crate::model::Agent> {
        self.agents
            .get(by?)
            .filter(|a| a.role == Role::Analyst && a.issue.is_none())
    }

    /// Whether `by` names an analyst: its `cases` reads list the working set
    /// alone and print a case without its hidden tests.
    pub fn is_analyst(&self, by: Option<&AgentId>) -> bool {
        self.analyst_agent(by).is_some()
    }

    /// The running analysis `by` is the analyst of, for `step`, or why not.
    pub(crate) fn analyst(&self, by: Option<&AgentId>, step: &str) -> Result<&Analysis, String> {
        let Some(by) = by else {
            return Err(format!("{step} is the analyst's; a person does not run it"));
        };
        let Some(agent) = self.analyst_agent(Some(by)) else {
            return Err(format!("{step} is the analyst's, and {by} is no analyst"));
        };
        match self.analysing(&agent.group) {
            Some(a) if a.agent == *by && !a.done => Ok(a),
            _ => Err(format!("{by} runs no analysis now, so it cannot {step}")),
        }
    }

    /// Whether the issue is a holdout case's.
    pub fn holdout_issue(&self, issue: &IssueId) -> bool {
        self.cases
            .get(&(issue.project.clone(), issue.key.clone()))
            .is_some_and(|c| c.side == Side::Holdout)
    }

    /// Every holdout case's issue.
    pub fn holdout_issues(&self) -> BTreeSet<IssueId> {
        self.cases
            .values()
            .filter(|c| c.side == Side::Holdout && !c.is_canary())
            .map(|c| IssueId {
                project: c.project.clone(),
                key: c.key.clone(),
            })
            .collect()
    }

    /// The holdout issues whose steps an analyst's `scores` read leaves out:
    /// none for any other sender.
    pub fn scores_hidden(&self, by: Option<&AgentId>) -> BTreeSet<IssueId> {
        if self.analyst_agent(by).is_some() {
            self.holdout_issues()
        } else {
            BTreeSet::new()
        }
    }

    /// The paths an analyst may not read in `project` and no offering may name:
    /// the scorers ([`SCORER_PATHS`]) and every case's hidden tests.
    pub fn hidden_paths(&self, project: &ProjectId) -> Vec<String> {
        let mut out: BTreeSet<String> = SCORER_PATHS.iter().map(|s| (*s).to_string()).collect();
        for c in self.cases_of(project) {
            out.extend(c.tests.iter().cloned());
        }
        out.into_iter().collect()
    }

    /// Whether an analyst may read the text kept under `key` in `project`: a
    /// key a step or agent of an issue outside the holdout names.
    pub fn text_for_analyst(&self, project: &ProjectId, key: &str) -> bool {
        let holdout = self.holdout_issues();
        let corpus_keys = |c: &crate::corpus::Corpus| {
            [c.config.as_ref(), c.work.as_ref()]
                .into_iter()
                .flatten()
                .flat_map(|h| h.files.iter().map(crate::corpus::CorpusFile::key))
                .collect::<Vec<String>>()
        };
        let in_step = self.steps.values().any(|s| {
            s.issue.project == *project
                && !holdout.contains(&s.issue)
                && (s.brief.as_deref() == Some(key)
                    || s.corpus
                        .as_ref()
                        .is_some_and(|c| corpus_keys(c).iter().any(|k| k == key)))
        });
        in_step
            || self.agents.values().any(|a| {
                a.issue
                    .as_ref()
                    .is_some_and(|i| i.project == *project && !holdout.contains(i))
                    && a.corpus
                        .as_ref()
                        .is_some_and(|c| corpus_keys(c).iter().any(|k| k == key))
            })
    }

    /// Why an analyst may not send `command`, if it may not: a read of a holdout issue,
    /// case or list, a build of cases, a `show` or `change` of a hidden path, or a text
    /// no step outside the holdout names. Every other sender may.
    pub fn hidden_from(
        &self,
        by: Option<&AgentId>,
        command: &crate::Command,
    ) -> Result<(), String> {
        use crate::Command as C;
        let Some(agent) = self.analyst_agent(by) else {
            return Ok(());
        };
        let refuse = |what: String| {
            Err(format!(
                "{} is the analyst, which may not read {what}: the holdout, the hidden tests and \
                 the scorers are kept from it",
                agent.id
            ))
        };
        match command {
            C::Version {
                target:
                    crate::version::Target::Issue { issue } | crate::version::Target::Workflow { issue },
            }
            | C::Functions { issue }
            | C::Issue { issue, .. }
            | C::Settings {
                target: crate::settings::Target::Issue(issue),
                json: true,
                ..
            }
            | C::NotesAsRead { issue, .. }
            | C::Notes {
                issue: Some(issue), ..
            }
            | C::Decisions { issue, .. }
            | C::Timeline { issue, .. }
            | C::Runs { issue }
            | C::Change { issue, .. }
            | C::Ci { issue, .. }
            | C::Steps {
                issue: Some(issue), ..
            } if self.holdout_issue(issue) => refuse(format!("{issue}, a holdout case's issue")),
            C::Show { project, path, .. } if is_hidden(&self.hidden_paths(project), path) => {
                refuse(path.clone())
            }
            C::Text { project, key } if !self.text_for_analyst(project, key) => refuse(format!(
                "the text {key}, which no step outside the holdout names"
            )),
            C::Schedule {
                verb: crate::schedule::Verb::Report { .. },
                ..
            } => refuse("a schedule's log".into()),
            C::Cases { holdout: true, .. } => refuse("the holdout list".into()),
            C::Cases {
                project,
                case: Some(key),
                ..
            } if self
                .cases
                .get(&(project.clone(), key.clone()))
                .is_none_or(|c| c.side == Side::Holdout) =>
            {
                refuse(format!("case {key}, which is no working-set case"))
            }
            C::BuildCases { .. } => Err(format!(
                "cases build is a person's: {} is an agent, and no agent builds eval cases",
                agent.id
            )),
            _ => Ok(()),
        }
    }

    /// `command` as it is answered for the sender `by`: an analyst's code reads
    /// leave out the hidden paths, and whatever a client sent in `hide` is replaced for
    /// every sender.
    pub fn narrowed(&self, by: Option<&AgentId>, mut command: crate::Command) -> crate::Command {
        let analyst = self.analyst_agent(by).is_some();
        match &mut command {
            crate::Command::SearchIssues { project, hide, .. } => {
                *hide = self
                    .scores_hidden(by)
                    .into_iter()
                    .filter(|id| id.project == *project)
                    .map(|id| id.key)
                    .collect();
            }
            crate::Command::Offers { project, hide }
            | crate::Command::Search { project, hide, .. }
            | crate::Command::Code { project, hide, .. } => {
                *hide = if analyst {
                    self.hidden_paths(project)
                } else {
                    Vec::new()
                };
            }
            crate::Command::Change { issue, hide, .. } => {
                *hide = if analyst {
                    let mut projects: BTreeSet<ProjectId> = BTreeSet::from([issue.project.clone()]);
                    if let Some(i) = self.issues.get(issue) {
                        projects.extend(i.pulls.keys().cloned());
                    }
                    let paths: BTreeSet<String> =
                        projects.iter().flat_map(|p| self.hidden_paths(p)).collect();
                    paths.into_iter().collect()
                } else {
                    Vec::new()
                };
            }
            _ => {}
        }
        command
    }

    /// The control of a replay of a change to `role`'s brief passages on `project`: the
    /// newest agent of that role there with a runtime, model and launch text whose spans
    /// are kept ([`crate::records::spans_key`]); or why there is none.
    pub fn agent_control(
        &self,
        project: &ProjectId,
        role: Role,
    ) -> Result<crate::replay::AgentControl, String> {
        self.agents
            .values()
            .filter(|a| a.role == role && a.issue.as_ref().is_some_and(|i| i.project == *project))
            .filter_map(|a| {
                let brief = a.brief.clone()?;
                self.text_mark(project, &crate::records::spans_key(&brief))?;
                let control = crate::replay::AgentControl {
                    agent: a.id.to_string(),
                    runtime: a.runtime.clone()?,
                    model: a.model.clone()?,
                    effort: a.effort.clone(),
                    brief,
                };
                Some((a.started, control))
            })
            .max_by_key(|(started, _)| *started)
            .map(|(_, control)| control)
            .ok_or_else(|| {
                format!(
                    "no {} agent of {project} recorded its runtime, model and a brief whose \
                     passage spans are kept, so a brief piece has no recorded brief to go into",
                    role.name()
                )
            })
    }

    /// The paths a corpus record names for `stage`: every file of a step of
    /// that stage, or of an agent of that stage's role, at `place`.
    fn recorded_paths(&self, stage: &str, place: Place) -> BTreeSet<String> {
        let half = |c: &crate::corpus::Corpus| match place {
            Place::Config => c.config.clone(),
            Place::Work => c.work.clone(),
            Place::Brief => None,
        };
        let mut out = BTreeSet::new();
        for c in self
            .steps
            .values()
            .filter(|s| s.stage == stage)
            .filter_map(|s| s.corpus.as_ref())
            .chain(
                self.agents
                    .values()
                    .filter(|a| a.role.name() == stage)
                    .filter_map(|a| a.corpus.as_ref()),
            )
        {
            if let Some(h) = half(c) {
                out.extend(h.files.iter().map(|f| f.path.clone()));
            }
        }
        out
    }

    /// Why a change of pieces for `project`'s `stage` on `runtime` is refused, if it is:
    /// the variant's own checks, a hidden path, a path the runtime loads no instructions
    /// from, a replace or withhold of a path no step loaded, or text a file may not hold.
    fn pieces_refused(
        &self,
        id: OfferingId,
        project: &ProjectId,
        stage: &str,
        runtime: &str,
        pieces: &[Piece],
    ) -> Result<(), String> {
        if pieces.is_empty() {
            return Err("a change of pieces names at least one piece".into());
        }
        crate::variants::Variant {
            id: format!("offering-{}", id.0),
            pieces: pieces.to_vec(),
        }
        .check()?;
        let hidden = self.hidden_paths(project);
        let rules = self.instruction_rules.get(runtime);
        for p in pieces {
            if p.place == Place::Brief {
                continue;
            }
            if is_hidden(&hidden, &p.path) {
                return Err(format!(
                    "{}: a scorer, a hidden test or a case's file may not be changed",
                    p.path
                ));
            }
            let place_rules: &[Rule] = match (rules, p.place) {
                (Some(r), Place::Config) => &r.config,
                (Some(r), Place::Work) => &r.work,
                _ => &[],
            };
            if !p.path.ends_with(".md") || !crate::corpus::matches(place_rules, &p.path) {
                return Err(format!(
                    "{}: {runtime} loads no instructions from that path at {}; a piece is an \
                     instruction file the runtime loads, never a hook, a setting or code",
                    p.path,
                    p.place.word()
                ));
            }
            if matches!(p.action, Do::Replace | Do::Withhold)
                && !self.recorded_paths(stage, p.place).contains(&p.path)
            {
                return Err(format!(
                    "{}: no step of {stage} loaded it at {}, so it cannot be {}",
                    p.path,
                    p.place.word(),
                    if p.action == Do::Replace {
                        "replaced"
                    } else {
                        "withheld"
                    }
                ));
            }
            if let Some(text) = &p.text
                && let Some(why) = piece_text_refused(&p.path, text, place_rules)
            {
                return Err(why);
            }
        }
        Ok(())
    }

    /// The checkout path of `project` on this daemon's machine, from the
    /// configuration's folders: a main folder's path, else a worktree's
    /// checkout.
    pub fn checkout_path(&self, project: &ProjectId) -> Option<String> {
        let mine = |f: &&crate::model::Folder| &f.project == project && self.is_here(&f.machine);
        self.folders
            .values()
            .filter(mine)
            .find(|f| !matches!(f.kind, crate::model::FolderKind::Worktree { .. }))
            .map(|f| f.path.clone())
            .or_else(|| {
                self.folders
                    .values()
                    .filter(mine)
                    .find_map(|f| match &f.kind {
                        crate::model::FolderKind::Worktree { checkout } => Some(checkout.clone()),
                        _ => None,
                    })
            })
    }

    /// The number the next offering takes.
    pub fn next_offering(&self) -> OfferingId {
        OfferingId(self.offerings.keys().next_back().map_or(1, |o| o.0 + 1))
    }

    /// The event an analyst's offer becomes, or why it is refused, logging nothing: from
    /// its group's running analyst with no offering yet, naming a working-set case, for a
    /// stage with no change in flight, with a change that holds up for its kind.
    pub fn offer_offering(
        &self,
        by: Option<&AgentId>,
        offer: &Offer,
        now_ms: u64,
    ) -> Result<Event, String> {
        let analysis = self.analyst(by, "offer")?;
        if analysis.offering.is_some() {
            return Err(
                "this analysis has offered its change already: an analysis offers one".into(),
            );
        }
        if offer.expects_fix.is_empty() && offer.expects_break.is_empty() {
            return Err(
                "an offering names the working-set cases it expects to fix or to break, at \
                 least one, in expects_fix or expects_break: a change that predicts nothing cannot be \
                 checked"
                    .into(),
            );
        }
        let group = self
            .groups
            .get(&analysis.group)
            .ok_or_else(|| format!("there is no group {}", analysis.group))?;
        if !self.group_repos(group).contains(&offer.project) {
            return Err(format!(
                "{} does not work {}, so it offers no change for it",
                group.id, offer.project
            ));
        }
        for case in offer.expects_fix.iter().chain(&offer.expects_break) {
            match self.cases.get(&(offer.project.clone(), case.clone())) {
                Some(c) if c.side == Side::Working && !c.is_canary() => {}
                _ => {
                    return Err(format!(
                        "{case} is no working-set case of {}: an offering names only cases \
                         `temet-work cases {}` lists",
                        offer.project, offer.project
                    ));
                }
            }
        }
        let stage = stage_of(&analysis.score_group).to_string();
        if offer.change.replayed()
            && (self.stage_in_flight(&stage) || self.role_in_flight(offer.role))
        {
            return Err(format!(
                "a change of {stage} ({}) is in flight already: one change at a time per stage",
                offer.role.name()
            ));
        }
        if offer.pattern.trim().is_empty() {
            return Err("an offering names the pattern it answers".into());
        }
        let id = self.next_offering();
        let analyst = self.agents.get(&analysis.agent);
        match &offer.change {
            Change::Pieces { pieces } => {
                let runtime = analysis
                    .score_group
                    .rsplit('|')
                    .next()
                    .and_then(|a| a.split('/').next())
                    .unwrap_or_default()
                    .to_string();
                self.pieces_refused(id, &offer.project, &stage, &runtime, pieces)?;
            }
            Change::Agent {
                runtime: None,
                model: None,
                effort: None,
            } => return Err("an agent change gives a runtime, a model or an effort".into()),
            Change::Agent { .. } => {}
            Change::Code { .. } | Change::Lesson { .. } => {}
        }
        if let Some(replayed) = offer.change.replay_change(id) {
            crate::replay::ReplayStage::parse(&stage).map_err(|why| {
                format!("{why}: a change of pieces or agent is replayed on its stage")
            })?;
            replayed.variant_file()?;
        }
        let change = match &offer.change {
            Change::Code { title, text } => {
                if title.trim().is_empty() {
                    return Err("a code change needs a title".into());
                }
                Change::Code {
                    title: title.trim().into(),
                    text: self
                        .issue_format(&offer.project)
                        .issue_body(text, analyst.and_then(|a| a.session_id.as_deref()))?,
                }
            }
            Change::Lesson { lesson_kind, text } => {
                if !self.takes_lessons {
                    return Err("no part sends lessons to the session store in this build".into());
                }
                if !LESSON_KINDS.contains(&lesson_kind.as_str()) {
                    return Err(format!(
                        "the session store takes lessons of kind {}, not {lesson_kind}",
                        LESSON_KINDS.join(", ")
                    ));
                }
                if text.trim().is_empty() {
                    return Err("a lesson needs its text".into());
                }
                if self.checkout_path(&offer.project).is_none() {
                    return Err(format!(
                        "{} has no checkout on this daemon's machine, which the session store files a lesson \
                         under",
                        offer.project
                    ));
                }
                offer.change.clone()
            }
            other => other.clone(),
        };
        let scope = self.agent_scope(&analysis.group, None);
        Ok(Event::Offered {
            offering: Box::new(Offering {
                id,
                group: analysis.group.clone(),
                analyst: analysis.agent.clone(),
                project: offer.project.clone(),
                role: offer.role,
                stage,
                score_group: analysis.score_group.clone(),
                measure: self.main_score(&scope),
                pattern: offer.pattern.trim().to_string(),
                change,
                expects_fix: offer.expects_fix.clone(),
                expects_break: offer.expects_break.clone(),
                offered_ms: now_ms,
                state: OfferingState::Checking,
                replays: Vec::new(),
                working: None,
                working_cases: Vec::new(),
                holdout: None,
                steps: Vec::new(),
                experiment: None,
                filed: None,
                lesson: None,
                why: None,
            }),
        })
    }

    fn gate_step(o: &Offering, gate: Gate, went_on: bool, why: String, at_ms: u64) -> Event {
        Event::OfferingJudged {
            id: o.id,
            gate,
            went_on,
            why,
            at_ms,
        }
    }

    fn replay_start(o: &Offering, set: Side, run_ms: u64, tries: u32) -> Event {
        Event::OfferingReplayStarted {
            id: o.id,
            set,
            run_ms,
            tries,
        }
    }

    /// The live experiment an offering that won the holdout starts, or why it
    /// cannot.
    fn live_start(&self, o: &Offering) -> Result<Event, String> {
        let variant = match &o.change {
            Change::Agent {
                runtime,
                model,
                effort,
            } => experiment::Variant::Agent {
                role: o.role,
                runtime: runtime.clone(),
                model: model.clone(),
                effort: effort.clone(),
            },
            Change::Pieces { .. } => experiment::Variant::Corpus {
                role: o.role,
                name: format!("offering-{}", o.id.0),
            },
            _ => return Err("only a change of pieces or of an agent runs live".into()),
        };
        let (score, better) = issue_score(&o.measure);
        let replay = o
            .holdout
            .as_ref()
            .map(|r| ReplayMeasure {
                measure: r.measure.clone(),
                difference: r.diff_milli,
                low: r.low_milli,
                high: r.high_milli,
                cost_cents: r.offering_cents,
            })
            .into_iter()
            .collect();
        self.experiment_start(&Start {
            project: o.project.clone(),
            variant,
            share: 50,
            judge: Judge {
                score: score.into(),
                better,
            },
            size: experiment::LEAST_SIZE,
            budget: experiment::Budget::default(),
            origin: Origin::Gate(format!("offering-{}", o.id.0)),
            replay,
        })
    }

    /// What the gates make due for each offering, read from state on every round of the
    /// daemon deciding the global stream: checks, then working set, holdout once, live,
    /// and a filed issue's outcome. A replay started before run `run_ms` was lost.
    pub fn offering_events(&self, now_ms: u64, run_ms: u64) -> Vec<Event> {
        let mut out = Vec::new();
        for o in self.offerings.values() {
            let ratio = self.cost_ratio_milli(&self.agent_scope(&o.group, None));
            match &o.state {
                OfferingState::Checking if o.change.replayed() => {
                    if self.takes_stage_checks && matches!(o.change, Change::Pieces { .. }) {
                        match self.offering_checks.get(&o.id) {
                            None => {
                                out.push(Event::OfferingCheckStarted {
                                    id: o.id,
                                    run_ms,
                                    tries: 1,
                                });
                                continue;
                            }
                            Some(run) if !run.done => {
                                if run.run_ms != run_ms {
                                    out.push(if run.tries < CHECK_TRIES {
                                        Event::OfferingCheckStarted {
                                            id: o.id,
                                            run_ms,
                                            tries: run.tries + 1,
                                        }
                                    } else {
                                        Event::OfferingChecked {
                                            id: o.id,
                                            findings: Vec::new(),
                                            unread: vec!["the check was lost to a restart".into()],
                                            at_ms: now_ms,
                                        }
                                    });
                                }
                                continue;
                            }
                            Some(_) => {}
                        }
                    }
                    if !self.takes_replays {
                        out.push(Self::gate_step(
                            o,
                            Gate::Working,
                            false,
                            "no part in this build runs replays".into(),
                            now_ms,
                        ));
                    } else if self.offering_replay_budget(o) == 0 {
                        out.push(Self::gate_step(
                            o,
                            Gate::Working,
                            false,
                            format!(
                                "replay_budget is 0 for {}, so a replay starts no agent",
                                o.project
                            ),
                            now_ms,
                        ));
                    } else {
                        out.push(Self::replay_start(o, Side::Working, run_ms, 1));
                    }
                }
                OfferingState::Working => {
                    if let Some(report) = &o.working {
                        let (win, why) = judge(report, ratio);
                        out.push(Self::gate_step(o, Gate::Working, win, why, now_ms));
                        if win {
                            out.push(Self::replay_start(o, Side::Holdout, run_ms, 1));
                        }
                        continue;
                    }
                    let Some(last) = o.last_replay(Side::Working) else {
                        out.push(Self::replay_start(o, Side::Working, run_ms, 1));
                        continue;
                    };
                    let lost = last.lost.clone().or_else(|| {
                        (last.run_ms != run_ms).then(|| "lost to a restart".to_string())
                    });
                    if let Some(why) = lost {
                        if last.lost.is_none() {
                            out.push(Event::OfferingReplayLost {
                                id: o.id,
                                set: Side::Working,
                                why: why.clone(),
                            });
                        }
                        if last.tries < WORKING_TRIES {
                            out.push(Self::replay_start(o, Side::Working, run_ms, last.tries + 1));
                        } else {
                            out.push(Self::gate_step(
                                o,
                                Gate::Working,
                                false,
                                format!(
                                    "its working-set replay was lost {WORKING_TRIES} times: {why}"
                                ),
                                now_ms,
                            ));
                        }
                    }
                }
                OfferingState::Holdout => {
                    if let Some(report) = &o.holdout {
                        let (win, why) = judge(report, ratio);
                        out.push(Self::gate_step(o, Gate::Holdout, win, why, now_ms));
                        if win {
                            match self.live_start(o) {
                                Ok(e) => out.push(e),
                                Err(why) => out.push(Event::OfferingSettled {
                                    id: o.id,
                                    state: OfferingState::Won,
                                    why,
                                    at_ms: now_ms,
                                }),
                            }
                        }
                        continue;
                    }
                    match o.last_replay(Side::Holdout) {
                        None if self.takes_replays => {
                            out.push(Self::replay_start(o, Side::Holdout, run_ms, 1));
                        }
                        None => out.push(Self::gate_step(
                            o,
                            Gate::Holdout,
                            false,
                            "no part in this build runs replays".into(),
                            now_ms,
                        )),
                        Some(last) => {
                            let lost = last.lost.clone().or_else(|| {
                                (last.run_ms != run_ms).then(|| "lost to a restart".to_string())
                            });
                            if let Some(why) = lost {
                                out.push(Self::gate_step(
                                    o,
                                    Gate::Holdout,
                                    false,
                                    format!(
                                        "interrupted: {why}; the holdout runs once, so it is not \
                                         run again"
                                    ),
                                    now_ms,
                                ));
                            }
                        }
                    }
                }
                OfferingState::Won if o.experiment.is_none() && o.why.is_none() => {
                    match self.live_start(o) {
                        Ok(e) => out.push(e),
                        Err(why) => out.push(Event::OfferingSettled {
                            id: o.id,
                            state: OfferingState::Won,
                            why,
                            at_ms: now_ms,
                        }),
                    }
                }
                OfferingState::Live => {
                    let ended = o
                        .experiment
                        .and_then(|e| self.experiments.get(&e))
                        .map(|e| e.state);
                    let settled = match ended {
                        Some(experiment::State::Kept) => Some(OfferingState::Kept),
                        Some(experiment::State::Reverted) => Some(OfferingState::Reverted),
                        _ => None,
                    };
                    if let Some(state) = settled {
                        out.push(Event::OfferingSettled {
                            id: o.id,
                            why: format!("its experiment ended {}", state.line()),
                            state,
                            at_ms: now_ms,
                        });
                    }
                }
                OfferingState::Filed => {
                    let Some(issue) = o.filed.as_ref().and_then(|i| self.issues.get(i)) else {
                        continue;
                    };
                    if issue.stage == Stage::Done {
                        let (state, why) = if issue.merged.is_empty() {
                            (
                                OfferingState::Lost { at: Gate::Outcome },
                                format!("{} was closed without a merge", issue.id),
                            )
                        } else {
                            (OfferingState::Kept, format!("{} merged", issue.id))
                        };
                        out.push(Event::OfferingSettled {
                            id: o.id,
                            state,
                            why,
                            at_ms: now_ms,
                        });
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// A close of each still-open issue a withdrawn code offering filed, for the daemon
    /// that holds it, worked out from state on every round.
    pub(crate) fn missing_closes(&self) -> Vec<Effect> {
        self.offerings
            .values()
            .filter(|o| o.state == OfferingState::Withdrawn)
            .filter_map(|o| o.filed.as_ref())
            .filter(|i| self.issues.get(*i).is_some_and(|i| i.stage != Stage::Done))
            .map(|issue| Effect::Close {
                issue: issue.clone(),
            })
            .collect()
    }

    /// The event a person's overturn of offering `id` at `gate` becomes, or why it is
    /// refused: only a person overturns, and only a gate a not-withdrawn offering has
    /// been through.
    pub fn overturn_offering(
        &self,
        by: Option<&AgentId>,
        id: OfferingId,
        gate: Gate,
        reason: &str,
        now_ms: u64,
    ) -> Result<Event, String> {
        if let Some(by) = by {
            return Err(format!(
                "offering overturn is a person's: {by} is an agent, and no agent overturns an \
                 offering"
            ));
        }
        let Some(o) = self.offerings.get(&id) else {
            return Err(format!("there is no offering {}", id.0));
        };
        if reason.trim().is_empty() {
            return Err("an overturn gives its reason".into());
        }
        if o.state == OfferingState::Withdrawn {
            return Err(format!("offering {} is withdrawn already", id.0));
        }
        match gate {
            Gate::Offer => {}
            Gate::Working | Gate::Holdout => {
                if o.last_step(gate).is_none() {
                    return Err(format!(
                        "offering {} has not been judged at {}",
                        id.0,
                        gate.word()
                    ));
                }
                if matches!(
                    o.state,
                    OfferingState::Live | OfferingState::Kept | OfferingState::Reverted
                ) {
                    return Err(format!(
                        "offering {} is live or settled: overturn its experiment's decision with \
                         temet-work overturn",
                        id.0
                    ));
                }
            }
            Gate::Live => {
                return Err(format!(
                    "a live offering's outcome is its experiment's decision: overturn it with \
                     temet-work overturn{}",
                    o.experiment
                        .map(|e| format!(" (experiment {})", e.0))
                        .unwrap_or_default()
                ));
            }
            Gate::Checks | Gate::Outcome => {
                return Err(format!(
                    "the {} gate is not overturned; withdraw the offering with gate offer",
                    gate.word()
                ));
            }
        }
        Ok(Event::OfferingOverturned {
            id,
            gate,
            reason: reason.trim().to_string(),
            by: crate::command::PERSON.to_string(),
            at_ms: now_ms,
        })
    }

    /// Applies an analysis or offering event.
    pub(crate) fn apply_offering(&mut self, event: &Event, out: &mut Vec<Effect>) {
        match event {
            Event::AnalysisStarted {
                group,
                agent,
                trigger,
                score_group,
                at_ms,
            } => {
                if !self.groups.contains_key(group) || self.analysing(group).is_some() {
                    return;
                }
                if let Trigger::Fell { score_group } = trigger
                    && let Some(f) = self.falls.get_mut(score_group)
                {
                    f.acted = true;
                }
                self.analyses.insert(
                    group.clone(),
                    Analysis {
                        group: group.clone(),
                        agent: agent.clone(),
                        agents: vec![agent.clone()],
                        trigger: trigger.clone(),
                        score_group: score_group.clone(),
                        started_ms: *at_ms,
                        ended_ms: None,
                        end: None,
                        done: false,
                        offering: None,
                    },
                );
                out.push(Effect::Analyse {
                    group: group.clone(),
                });
            }
            Event::Analysed { group, agent } => {
                if let Some(a) = self.analyses.get_mut(group)
                    && a.running()
                    && &a.agent == agent
                {
                    a.done = true;
                    out.extend(self.stop_agent(agent));
                }
            }
            Event::AnalysisEnded { group, at_ms, end } => {
                if let Some(a) = self.analyses.get_mut(group)
                    && a.running()
                {
                    a.ended_ms = Some(*at_ms);
                    a.end = Some(end.clone());
                    let agent = a.agent.clone();
                    out.extend(self.stop_agent(&agent));
                }
            }
            Event::TrendsRead { read } => {
                let fallen: BTreeSet<&str> = read
                    .groups
                    .iter()
                    .filter(|g| g.fallen)
                    .map(|g| g.key.as_str())
                    .collect();
                self.falls.retain(|k, _| fallen.contains(k.as_str()));
                for key in fallen {
                    self.falls.entry(key.to_string()).or_insert_with(|| Fall {
                        score_group: key.to_string(),
                        since_ms: read.at_ms,
                        acted: false,
                    });
                }
                self.trends = Some((**read).clone());
            }
            Event::Offered { offering } => {
                if self.offerings.contains_key(&offering.id) {
                    return;
                }
                let mut o = (**offering).clone();
                if let Some(a) = self.analyses.get_mut(&o.group)
                    && a.agent == o.analyst
                {
                    a.offering = Some(o.id);
                }
                match &o.change {
                    Change::Code { title, text } => {
                        let group = self.groups.get(&o.group);
                        out.push(Effect::File {
                            labels: Vec::new(),
                            part_of: None,
                            group: o.group.clone(),
                            agent: o.analyst.clone(),
                            source: o.project.clone(),
                            title: title.clone(),
                            body: text.clone(),
                            milestone: group.and_then(|g| self.filing_milestone(g)),
                            depends_on: Vec::new(),
                        });
                    }
                    Change::Lesson { lesson_kind, text } => {
                        o.state = OfferingState::Sending;
                        out.push(Effect::Lesson {
                            offering: o.id,
                            lesson: NewLesson {
                                project_path: self.checkout_path(&o.project).unwrap_or_default(),
                                kind: lesson_kind.clone(),
                                text: text.clone(),
                                session: self
                                    .agents
                                    .get(&o.analyst)
                                    .and_then(|a| a.session_id.clone()),
                            },
                        });
                    }
                    _ => {}
                }
                self.offerings.insert(o.id, o);
            }
            Event::OfferingReplayStarted {
                id,
                set,
                run_ms,
                tries,
            } => {
                let Some(o) = self.offerings.get_mut(id) else {
                    return;
                };
                o.replays.push(ReplayRun {
                    set: *set,
                    run_ms: *run_ms,
                    tries: *tries,
                    lost: None,
                });
                if o.state == OfferingState::Checking {
                    o.state = OfferingState::Working;
                }
                let o = o.clone();
                if let Some(change) = o.replay_change() {
                    out.push(Effect::Replay {
                        offering: o.id,
                        project: o.project.clone(),
                        role: o.role,
                        stage: o.stage.clone(),
                        set: *set,
                        change,
                        cases: if *set == Side::Working {
                            o.expects_fix
                                .iter()
                                .chain(&o.expects_break)
                                .cloned()
                                .collect()
                        } else {
                            Vec::new()
                        },
                        budget_cents: self.offering_replay_budget(&o),
                        run_ms: *run_ms,
                    });
                }
            }
            Event::OfferingCheckStarted { id, run_ms, tries } => {
                let Some(o) = self.offerings.get(id) else {
                    return;
                };
                let (project, stage, change) =
                    (o.project.clone(), o.stage.clone(), o.change.clone());
                self.offering_checks.insert(
                    *id,
                    CheckRun {
                        run_ms: *run_ms,
                        tries: *tries,
                        done: false,
                    },
                );
                if let Change::Pieces { pieces } = change {
                    out.push(Effect::CheckStages {
                        offering: *id,
                        project,
                        stage,
                        pieces,
                    });
                }
            }
            Event::OfferingChecked {
                id,
                findings,
                unread,
                at_ms,
            } => {
                let Some(o) = self.offerings.get_mut(id) else {
                    return;
                };
                let Some(run) = self.offering_checks.get_mut(id).filter(|r| !r.done) else {
                    return;
                };
                run.done = true;
                let mut why: Vec<String> = findings.clone();
                if !unread.is_empty() {
                    why.push(format!("not read: {}", unread.join("; ")));
                }
                if why.is_empty() {
                    why.push("no conflict between the stages".into());
                }
                let lost = !findings.is_empty();
                o.steps.push(OfferingStep {
                    gate: Gate::Checks,
                    went_on: !lost,
                    why: why.join("; "),
                    at_ms: *at_ms,
                    overturned: None,
                });
                if lost && o.state == OfferingState::Checking {
                    o.state = OfferingState::Lost { at: Gate::Checks };
                }
            }
            Event::OfferingReplayed { id, report, cases } => {
                if let Some(o) = self.offerings.get_mut(id)
                    && o.state == OfferingState::Working
                    && o.working.is_none()
                {
                    o.working = Some(report.clone());
                    o.working_cases = cases.clone();
                }
            }
            Event::OfferingHoldoutReplayed { id, report } => {
                if let Some(o) = self.offerings.get_mut(id)
                    && o.state == OfferingState::Holdout
                    && o.holdout.is_none()
                {
                    o.holdout = Some(report.clone());
                }
            }
            Event::OfferingReplayLost { id, set, why } => {
                if let Some(o) = self.offerings.get_mut(id)
                    && let Some(r) = o.replays.iter_mut().rev().find(|r| r.set == *set)
                    && r.lost.is_none()
                {
                    r.lost = Some(why.clone());
                }
            }
            Event::OfferingJudged {
                id,
                gate,
                went_on,
                why,
                at_ms,
            } => {
                let Some(o) = self.offerings.get_mut(id) else {
                    return;
                };
                o.steps.push(OfferingStep {
                    gate: *gate,
                    went_on: *went_on,
                    why: why.clone(),
                    at_ms: *at_ms,
                    overturned: None,
                });
                o.state = match (gate, went_on) {
                    (Gate::Working, true) => OfferingState::Holdout,
                    (Gate::Holdout, true) => OfferingState::Won,
                    (gate, _) => OfferingState::Lost { at: *gate },
                };
            }
            Event::OfferingSettled {
                id,
                state,
                why,
                at_ms,
            } => {
                if let Some(o) = self.offerings.get_mut(id) {
                    o.state = state.clone();
                    o.why = Some(why.clone());
                    let gate = match state {
                        OfferingState::Kept | OfferingState::Reverted => Gate::Live,
                        OfferingState::Won => Gate::Holdout,
                        _ => Gate::Outcome,
                    };
                    if !matches!(state, OfferingState::Won) {
                        o.steps.push(OfferingStep {
                            gate,
                            went_on: matches!(state, OfferingState::Kept),
                            why: why.clone(),
                            at_ms: *at_ms,
                            overturned: None,
                        });
                    }
                }
            }
            Event::OfferingLessonSent { id, lesson } => {
                if let Some(o) = self.offerings.get_mut(id) {
                    o.lesson = Some(lesson.clone());
                    if o.state == OfferingState::Sending {
                        o.state = OfferingState::Sent;
                    }
                }
            }
            Event::OfferingLessonFailed { id, why } => {
                if let Some(o) = self.offerings.get_mut(id)
                    && o.state == OfferingState::Sending
                {
                    o.state = OfferingState::Lost { at: Gate::Outcome };
                    o.why = Some(why.clone());
                }
            }
            Event::OfferingOverturned {
                id,
                gate,
                reason,
                by,
                at_ms,
            } => self.overturned_offering(*id, *gate, reason, by, *at_ms, out),
            Event::IssueFiled { agent, issue, .. } => {
                if let Some(o) = self.offerings.values_mut().find(|o| {
                    &o.analyst == agent
                        && matches!(o.change, Change::Code { .. })
                        && o.filed.is_none()
                }) {
                    o.filed = Some(issue.clone());
                    if o.state == OfferingState::Checking {
                        o.state = OfferingState::Filed;
                    }
                }
            }
            Event::ExperimentStarted { experiment } => {
                if let Origin::Gate(origin) = &experiment.origin
                    && let Some(n) = origin.strip_prefix("offering-")
                    && let Ok(n) = n.parse::<u64>()
                    && let Some(o) = self.offerings.get_mut(&OfferingId(n))
                    && o.experiment.is_none()
                {
                    o.experiment = Some(experiment.id);
                    if o.state == OfferingState::Won {
                        o.state = OfferingState::Live;
                    }
                }
            }
            Event::AgentStarted { agent, .. } => {
                let Some(a) = self.agents.get(agent) else {
                    return;
                };
                if a.role != Role::Analyst || a.issue.is_some() {
                    return;
                }
                let group = a.group.clone();
                if let Some(an) = self.analyses.get_mut(&group)
                    && an.running()
                    && !an.agents.contains(agent)
                {
                    an.agents.push(agent.clone());
                    an.agent = agent.clone();
                }
            }
            _ => {}
        }
    }

    fn overturned_offering(
        &mut self,
        id: OfferingId,
        gate: Gate,
        reason: &str,
        by: &str,
        at_ms: u64,
        out: &mut Vec<Effect>,
    ) {
        let filed_open = |w: &World, o: &Offering| {
            o.filed
                .as_ref()
                .filter(|i| w.issues.get(*i).is_some_and(|i| i.stage != Stage::Done))
                .cloned()
        };
        let Some(snapshot) = self.offerings.get(&id).cloned() else {
            return;
        };
        let overturn = Overturned {
            reason: reason.to_string(),
            by: by.to_string(),
            at_ms,
        };
        let close = filed_open(self, &snapshot);
        let Some(o) = self.offerings.get_mut(&id) else {
            return;
        };
        match gate {
            Gate::Offer => {
                o.state = OfferingState::Withdrawn;
                o.why = Some(format!("withdrawn by {by}: {reason}"));
                o.steps.push(OfferingStep {
                    gate,
                    went_on: false,
                    why: reason.to_string(),
                    at_ms,
                    overturned: Some(overturn),
                });
                if let Some(issue) = close {
                    out.push(Effect::Close { issue });
                }
                if let Some(lesson) = o.lesson.clone() {
                    out.push(Effect::ForgetLesson {
                        offering: id,
                        lesson,
                    });
                }
            }
            Gate::Working | Gate::Holdout => {
                let Some(step) = o.steps.iter_mut().rev().find(|s| s.gate == gate) else {
                    return;
                };
                let was = step.went_on;
                step.overturned = Some(overturn);
                o.state = match (gate, was) {
                    (_, true) => OfferingState::Lost { at: gate },
                    (Gate::Working, false) => OfferingState::Holdout,
                    (_, false) => OfferingState::Won,
                };
                o.why = None;
            }
            _ => {}
        }
    }

    /// The offerings, newest first, as `temet-work offerings` prints them: no
    /// holdout case is named anywhere, since no report of the holdout holds
    /// one.
    pub fn offerings_text(&self) -> String {
        if self.offerings.is_empty() {
            return "No change has been offered.\n".into();
        }
        let mut out = String::new();
        for o in self.offerings.values().rev() {
            out.push_str(&format!(
                "offering {} for {} ({} of {}), from {}: {}\n  pattern: {}\n  change: {}\n",
                o.id.0,
                o.project,
                o.role.name(),
                o.score_group,
                o.analyst,
                o.state.line(),
                o.pattern,
                o.change.line(),
            ));
            if !o.expects_fix.is_empty() {
                out.push_str(&format!("  expects to fix: {}\n", o.expects_fix.join(", ")));
            }
            if !o.expects_break.is_empty() {
                out.push_str(&format!(
                    "  expects to break: {}\n",
                    o.expects_break.join(", ")
                ));
            }
            let score = |s: Option<i64>| {
                s.map_or_else(
                    || "no score".to_string(),
                    |m| format!("{}.{:03}", m / 1000, (m % 1000).abs()),
                )
            };
            for c in &o.working_cases {
                out.push_str(&format!(
                    "  working case {}: control {}, offering {}\n",
                    c.case,
                    score(c.control),
                    score(c.offering),
                ));
            }
            for s in &o.steps {
                out.push_str(&format!(
                    "  {}: {}: {}{}\n",
                    s.gate.word(),
                    if s.went_on { "went on" } else { "stopped" },
                    s.why,
                    s.overturned
                        .as_ref()
                        .map(|v| format!(" (overturned by {}: {})", v.by, v.reason))
                        .unwrap_or_default()
                ));
            }
            if let Some(e) = o.experiment {
                out.push_str(&format!("  experiment: {}\n", e.0));
            }
            if let Some(i) = &o.filed {
                out.push_str(&format!("  filed as: {i}\n"));
            }
            if let Some(why) = &o.why {
                out.push_str(&format!("  {why}\n"));
            }
        }
        out
    }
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
