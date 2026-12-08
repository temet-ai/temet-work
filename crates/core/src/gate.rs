//! The gate every change to the instructions sessions run under goes through: the pieces
//! of instruction text the starts show, and one gate record per proposal or direct change,
//! with its conflict check, cost, replay, live experiment, judgement and writes.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::ids::{AgentId, DecisionId, GateId, IssueId, MachineId, ProjectId, RuleId};

/// Where a piece of instruction text lives.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PieceScope {
    /// A file of a project's work folder at the default branch's head.
    Work(ProjectId),
    /// A file of a config folder on a machine.
    Config(MachineId, String),
    /// A kept rule, by the path `rule N`.
    Rules,
    /// A project's workflow stages, by the path `stages`.
    Stages(ProjectId),
}

/// A piece of instruction text: its scope and its path there.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct PieceKey {
    /// Where it lives.
    pub scope: PieceScope,
    /// Its path in that scope.
    pub path: String,
}

/// A text a piece was seen to hold.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seen {
    /// Its SHA-256 in hex; empty for a file that was absent.
    pub hash: String,
    /// Its size in bytes.
    pub bytes: u64,
    /// Its size in tokens, counted or estimated from the bytes.
    pub tokens: u64,
    /// When a start first showed it, in milliseconds since the Unix epoch.
    pub first_ms: u64,
}

/// How many starts loaded a piece on one day, by project.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DayLoads {
    /// The day, counted from the Unix epoch.
    pub day: u64,
    /// The starts, by project.
    pub by_project: BTreeMap<ProjectId, u64>,
}

/// A change of a piece's text that a start showed, waiting for its gate to open.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PieceChange {
    /// The hash before; empty for a file that was absent.
    pub before: String,
    /// The hash after; empty for a file that is gone.
    pub after: String,
    /// When the start showed it, in milliseconds since the Unix epoch.
    pub at_ms: u64,
    /// The issue of the start that showed it, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issue: Option<IssueId>,
    /// The start that showed it.
    pub start: crate::corpus::Subject,
}

/// A piece of instruction text and what the starts showed of it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Piece {
    /// Its key.
    pub key: PieceKey,
    /// The texts it was seen to hold, the latest 64.
    pub hashes: Vec<Seen>,
    /// The hash of the text in force; none before the first start showed it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<String>,
    /// The time of the start that set `current`, in milliseconds since the Unix epoch.
    #[serde(default)]
    pub current_ms: u64,
    /// The starts that loaded it on each of the last 7 days.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub loads: Vec<DayLoads>,
    /// The changes seen whose gates have not opened yet.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending: Vec<PieceChange>,
    /// The runtimes whose starts showed it.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub runtimes: BTreeSet<String>,
}

/// A text a gate names: its hash and the key it is kept under in the text store.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextRef {
    /// Its SHA-256 in hex.
    pub hash: String,
    /// The key of the whole text ([`crate::records::text_key`]).
    pub key: String,
}

/// One piece a gate changes. A piece absent before has no `before`; a removal has no
/// `after`. A Stages piece's texts are the stages as JSON.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GateChange {
    /// The piece.
    pub piece: PieceKey,
    /// Its text before the change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<TextRef>,
    /// Its text after the change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<TextRef>,
}

/// Who a gate's change came from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Proposer {
    /// The analyst agent's proposal.
    Analyst(AgentId),
    /// Another agent's proposal.
    Agent(AgentId),
    /// A proposal from the measured effects of the pieces, with the estimate it rests on.
    Effects {
        /// The estimated effect, in thousandths.
        estimate_milli: i64,
        /// The low end of its 95% interval, in thousandths.
        low_milli: i64,
        /// The high end of its 95% interval, in thousandths.
        high_milli: i64,
        /// The sessions it was measured on.
        sessions: u64,
    },
    /// A person's overturn of a decision, tried as a rule.
    Overturn {
        /// The rule.
        rule: RuleId,
        /// The decision overturned.
        decision: DecisionId,
    },
    /// A direct change a start showed, made outside any proposal.
    Person {
        /// The issue of the start that showed it, if any.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        issue: Option<IssueId>,
        /// The start that showed it.
        start: crate::corpus::Subject,
    },
}

impl Proposer {
    /// Whether the change is an agent's proposal, which waits for its checks and is blocked
    /// until it passes.
    pub fn is_agents(&self) -> bool {
        matches!(
            self,
            Self::Analyst(_) | Self::Agent(_) | Self::Effects { .. }
        )
    }
}

/// What a check found in the text: two places that contradict or repeat each other.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictKind {
    /// The two places say opposite things.
    Contradiction,
    /// The two places say the same thing.
    Repeat,
}

/// A line of a file.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Location {
    /// The file's path.
    pub path: String,
    /// The line, from 1.
    pub line: u64,
}

/// A conflict the corpus reviewer reported.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conflict {
    /// What kind.
    pub kind: ConflictKind,
    /// The first place.
    pub a: Location,
    /// The second place.
    pub b: Location,
    /// Why they conflict.
    pub why: String,
}

/// A changed passage and a passage elsewhere whose word 3-shingles are alike.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NearDuplicate {
    /// The changed passage.
    pub a: Location,
    /// The passage elsewhere.
    pub b: Location,
    /// Their Jaccard similarity, in thousandths.
    pub similarity_milli: u64,
}

/// A person's reason for setting a conflict aside.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Resolution {
    /// The conflict, as an index into the report's conflicts.
    pub conflict: usize,
    /// Why.
    pub reason: String,
    /// Who.
    pub by: String,
    /// When, in milliseconds since the Unix epoch.
    pub at_ms: u64,
}

/// Where a gate's conflict check stands.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewState {
    /// An agent's proposal waits on the setting named, which is 0.
    Waiting {
        /// The setting.
        setting: String,
    },
    /// A direct change or a rule trial goes on without the check, as the setting named is 0.
    Skipped {
        /// The setting.
        setting: String,
    },
    /// Waiting for a corpus reviewer to start; `tries` reviewers ended without a report.
    Queued {
        /// The reviewers that ended without a report.
        #[serde(default)]
        tries: u32,
    },
    /// A corpus reviewer runs.
    Running {
        /// The reviewer.
        agent: AgentId,
        /// Which try, from 1.
        tries: u32,
    },
    /// The reviewer reported.
    Done {
        /// The conflicts.
        conflicts: Vec<Conflict>,
        /// The near duplicates.
        near: Vec<NearDuplicate>,
    },
    /// The check ended with no report.
    NotReviewed {
        /// Why.
        why: String,
    },
}

/// A gate's conflict check and the person's resolutions of its conflicts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewCheck {
    /// Where it stands.
    pub state: ReviewState,
    /// The conflicts a person set aside.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resolutions: Vec<Resolution>,
}

/// Where a gate's replay stands.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplayState {
    /// An agent's proposal waits on the setting named, which is 0.
    Waiting {
        /// The setting.
        setting: String,
    },
    /// A direct change or a rule trial goes on without a replay, as the setting named is 0.
    Skipped {
        /// The setting.
        setting: String,
    },
    /// The change is not replayed, as for a Stages piece.
    NotReplayed {
        /// Why.
        why: String,
    },
    /// Waiting for its turn, after the conflict check.
    Queued,
    /// The replay runs.
    Running {
        /// The run of the daemon that asked.
        run_ms: u64,
        /// Which try, from 1.
        tries: u32,
    },
    /// The replay reported; its effect is in [`GateReplay::effect`].
    Done,
    /// The replay was lost on its last try.
    Lost {
        /// Why.
        why: String,
    },
}

/// A gate's replay on the working set.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GateReplay {
    /// Where it stands.
    pub state: ReplayState,
    /// The stage replayed; none before it is picked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    /// What it measured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effect: Option<GateEffect>,
    /// The prompt-cache shares of its arms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache: Option<CacheCheck>,
}

/// Where an effect or a cache share was measured.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EffectSource {
    /// On the working set's replay.
    Replay,
    /// In the live experiment.
    Live,
}

/// One score's difference between the arms, change minus without, better for the change
/// when positive, with its 95% interval.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScoreDiff {
    /// The score.
    pub score: String,
    /// The difference, in thousandths.
    pub diff_milli: i64,
    /// The low end of its 95% interval, in thousandths.
    pub low_milli: i64,
    /// The high end of its 95% interval, in thousandths.
    pub high_milli: i64,
    /// The control arm's scored members.
    pub n_control: u64,
    /// The variant arm's scored members.
    pub n_variant: u64,
}

/// What a change did to the scores, with 95% intervals.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GateEffect {
    /// Where it was measured.
    pub source: EffectSource,
    /// The main score (`eval_main_score`).
    pub main: String,
    /// Each score's difference.
    pub diffs: Vec<ScoreDiff>,
}

/// The requests one arm's sessions sent, and the share sent in full, with no prompt-cache read.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shares {
    /// The sessions with at least one request.
    pub sessions: u64,
    /// The sessions that gave no counts.
    pub no_reading: u64,
    /// The requests, summed.
    pub requests: u64,
    /// The requests sent in full, summed.
    pub full: u64,
    /// The mean over sessions of each one's share sent in full, in thousandths.
    pub mean_milli: u64,
}

/// Whether a change makes sessions send more requests in full, with its 95% interval.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheCheck {
    /// Where it was measured.
    pub source: EffectSource,
    /// The arm without the change.
    pub without: Shares,
    /// The arm with it.
    pub with: Shares,
    /// The difference in share, with minus without, in thousandths.
    pub diff_milli: i64,
    /// The low end of its 95% interval, in thousandths.
    pub low_milli: i64,
    /// The high end of its 95% interval, in thousandths.
    pub high_milli: i64,
}

/// What a change costs in tokens the sessions load.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GateCost {
    /// The changed pieces' tokens before.
    pub tokens_before: u64,
    /// Their tokens after.
    pub tokens_after: u64,
    /// After less before.
    pub delta: i64,
    /// The sessions a day that load the pieces, over the last 7 days, in thousandths.
    pub sessions_per_day_milli: u64,
    /// The tokens a day the change adds, negative when it saves.
    pub per_day: i64,
    /// The prompt-cache shares, once measured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache: Option<CacheCheck>,
    /// Whether the change breaks the prompt cache; none until each arm has 2 sessions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub breaks_cache: Option<bool>,
}

/// Where a gate stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GateState {
    /// Its conflict check is not done.
    Checking,
    /// Its replay is not done.
    Replaying,
    /// Its live experiment runs.
    Live,
    /// An agent's proposal passed.
    Passed,
    /// An agent's proposal was refused.
    Refused,
    /// A direct change was kept.
    Kept,
    /// A direct change was reverted.
    Reverted,
    /// A newer change to its pieces took its place.
    Superseded,
}

/// Which text of a gate's changes a write puts in place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WriteText {
    /// The text after the change.
    After,
    /// The text before it.
    Before,
}

/// A pull request a gate's write opened.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatePull {
    /// Its number on the code host.
    pub number: String,
    /// Its address.
    pub address: String,
}

/// A text a gate puts in place: by a pull request for a Work piece, by `temet-work corpus
/// apply` for a Config piece. The last write is the one in force.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GateWrite {
    /// Which text.
    pub text: WriteText,
    /// The pull request that carries it, once opened.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pull: Option<GatePull>,
    /// Whether a start has shown it in place.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub applied: bool,
}

/// One gate: a change to the instructions with every check on it and what came of it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gate {
    /// Its id.
    pub id: GateId,
    /// The project it is measured on and charged to.
    pub project: ProjectId,
    /// The pieces it changes.
    pub changes: Vec<GateChange>,
    /// Who it came from.
    pub proposer: Proposer,
    /// The proposer's reason; empty for a direct change.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reason: String,
    /// When it opened, in milliseconds since the Unix epoch.
    pub opened_ms: u64,
    /// What it costs.
    pub cost: GateCost,
    /// Its conflict check.
    pub review: ReviewCheck,
    /// Its replay.
    pub replay: GateReplay,
    /// Its live experiment, once started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub experiment: Option<crate::experiment::ExperimentRef>,
    /// The latest effect measured, from the replay or the live experiment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effect: Option<GateEffect>,
    /// Where it stands.
    pub state: GateState,
    /// Whether a proposal's text was put in place before it was judged, so it is judged as
    /// a direct change.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub landed: bool,
    /// The reason for the latest judgement.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why: String,
    /// The decision that records its outcome.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<DecisionId>,
    /// The texts it puts in place.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub writes: Vec<GateWrite>,
}

impl Gate {
    /// Its name as agent ids and branches use it: `gate-N`.
    pub fn name(&self) -> String {
        name(self.id)
    }
}

/// A gate's name as agent ids, variants and branches use it: `gate-N`.
pub fn name(id: GateId) -> String {
    format!("gate-{}", id.0)
}

/// What the gate makes of a change, at one of its checks.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Judgement {
    /// Not decided yet.
    Pending(String),
    /// An agent's proposal passes.
    Pass(String),
    /// An agent's proposal is refused.
    Refuse(String),
    /// A direct change is kept.
    Keep(String),
    /// A direct change is reverted.
    Revert(String),
}

impl crate::world::World {
    /// `gate_budget` for `project`, in cents: at 0 no corpus reviewer starts.
    pub fn gate_budget(&self, project: &ProjectId) -> u64 {
        let scope = crate::settings::Scope::Project(project.clone());
        self.count_at(&scope, None, "gate_budget").unwrap_or(0)
    }

    /// `experiment_budget` for `project`, in cents: at 0 no live experiment starts.
    pub fn experiment_budget(&self, project: &ProjectId) -> u64 {
        let scope = crate::settings::Scope::Project(project.clone());
        self.count_at(&scope, None, "experiment_budget")
            .unwrap_or(0)
    }

    /// Applies a gate's event to the pieces and gates, adding the effects it asks for.
    pub(crate) fn apply_gate(
        &mut self,
        _event: &crate::event::Event,
        _out: &mut Vec<crate::effect::Effect>,
    ) {
    }
}

/// A text a proposal names for a piece: the whole new text, or none for a removal.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposedText {
    /// The piece.
    pub piece: PieceKey,
    /// The new text; none to remove the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}
