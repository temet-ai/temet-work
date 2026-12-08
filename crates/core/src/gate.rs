//! The gate every change to the instructions sessions run under goes through: the pieces
//! of instruction text the starts show, and one gate record per proposal or direct change,
//! with its conflict check, cost, replay, live experiment, judgement and writes.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::ids::{AgentId, DecisionId, GateId, IssueId, MachineId, ProjectId, RuleId};
use crate::model::Role;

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
    /// A direct change: one a start showed, made outside any proposal, or a person's keep
    /// or drop of a rule.
    Person {
        /// The issue of the start that showed it, or of the rule, if any.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        issue: Option<IssueId>,
        /// The start that showed it; none for a rule a person answered.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        start: Option<crate::corpus::Subject>,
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
        /// The group it runs for.
        group: crate::ids::GroupId,
        /// Which try, from 1.
        tries: u32,
        /// When it was asked for, in milliseconds since the Unix epoch.
        #[serde(default)]
        since_ms: u64,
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
    /// The replay was lost; it runs again until it has been lost [`REPLAY_TRIES`] times.
    Lost {
        /// Why.
        why: String,
        /// The tries lost so far.
        #[serde(default)]
        tries: u32,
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
    /// Whether it undoes the write before it ([`crate::Effect::Withdraw`]) rather than
    /// being proposed ([`crate::Effect::ProposeFiles`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub withdraws: bool,
    /// Whether the code host carried it out, with or without a pull request.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub carried: bool,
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
    /// The issue of the start that showed its proposed text in place, once one has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub landed_on: Option<IssueId>,
    /// The reason for the latest judgement.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why: String,
    /// The decision that records its outcome.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<DecisionId>,
    /// The texts it puts in place.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub writes: Vec<GateWrite>,
    /// The analyst's offering it checks, whose replays and experiment are its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offering: Option<crate::ids::OfferingId>,
    /// The texts a proposal or a rule names, by their keys ([`crate::records::text_key`]).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub texts: BTreeMap<String, String>,
}

impl Gate {
    /// Its name as agent ids and branches use it: `gate-N`.
    pub fn name(&self) -> String {
        name(self.id)
    }

    /// Adds a write of `text`, one that undoes the write before it when `withdraws`, and
    /// gives its index.
    pub fn write(&mut self, text: WriteText, withdraws: bool) -> usize {
        self.writes.push(GateWrite {
            text,
            pull: None,
            applied: false,
            withdraws,
            carried: false,
        });
        self.writes.len() - 1
    }

    /// Whether it is judged as a direct change: a person's, or a proposal whose text
    /// was put in place before it was judged.
    pub fn direct(&self) -> bool {
        matches!(self.proposer, Proposer::Person { .. }) || self.landed
    }

    /// The rule it puts on trial, for a person's overturn tried as a rule.
    pub fn trial(&self) -> Option<RuleId> {
        match self.proposer {
            Proposer::Overturn { rule, .. } => Some(rule),
            _ => None,
        }
    }

    /// Whether it has come to its end.
    pub fn settled(&self) -> bool {
        matches!(
            self.state,
            GateState::Passed
                | GateState::Refused
                | GateState::Kept
                | GateState::Reverted
                | GateState::Superseded
        )
    }

    /// Whether its conflict check is over: reported, skipped or ended with no report.
    pub fn reviewed(&self) -> bool {
        matches!(
            self.review.state,
            ReviewState::Done { .. }
                | ReviewState::Skipped { .. }
                | ReviewState::NotReviewed { .. }
        )
    }

    /// The indexes of the reported conflicts no person has set aside.
    pub fn open_conflicts(&self) -> Vec<usize> {
        let ReviewState::Done { conflicts, .. } = &self.review.state else {
            return Vec::new();
        };
        (0..conflicts.len())
            .filter(|n| !self.review.resolutions.iter().any(|r| r.conflict == *n))
            .collect()
    }

    /// Whether it changes a project's workflow stages.
    pub fn stages(&self) -> bool {
        self.changes
            .iter()
            .any(|c| matches!(c.piece.scope, PieceScope::Stages(_)))
    }

    /// The paths it changes, joined for a line.
    pub fn paths(&self) -> String {
        let all: Vec<&str> = self.changes.iter().map(|c| c.piece.path.as_str()).collect();
        all.join(", ")
    }

    /// The hash of `text` for `change`: empty for a text that is absent.
    pub fn hash_of(change: &GateChange, text: WriteText) -> String {
        let t = match text {
            WriteText::After => &change.after,
            WriteText::Before => &change.before,
        };
        t.as_ref().map_or_else(String::new, |t| t.hash.clone())
    }

    /// The whole text `t` names, when the gate holds it.
    pub fn text(&self, t: Option<&TextRef>) -> Option<&str> {
        self.texts.get(&t?.key).map(String::as_str)
    }
}

/// Each corpus a corpus reviewer reads, by project: its files as (place:path, text key).
pub type Corpora = Vec<(ProjectId, Vec<(String, String)>)>;

/// The most texts a piece keeps.
pub const HASHES_KEPT: usize = 64;

/// The days of loads a piece keeps.
pub const LOAD_DAYS: u64 = 7;

/// A day, in milliseconds.
pub const DAY_MS: u64 = 86_400_000;

/// How long a corpus reviewer asked for may take to appear as an agent before its try
/// counts as ended, in milliseconds.
pub const REVIEWER_START_MS: u64 = 10 * 60 * 1000;

/// The corpus reviewers a gate starts before its check counts as not reviewed.
pub const REVIEW_TRIES: u32 = 2;

/// The replays a gate starts before its replay counts as not measured.
pub const REPLAY_TRIES: u32 = 2;

/// The corpora a corpus reviewer is given, the most loaded first.
pub const CORPORA: usize = 5;

/// The similarity at or over which two passages are near duplicates, in thousandths.
pub const NEAR_MILLI: u64 = 500;

/// The fewest words a passage has to be compared.
pub const NEAR_WORDS: usize = 8;

/// The stages a replay runs, in the order a tie goes to.
pub const REPLAYED_STAGES: [&str; 4] = ["plan", "review", "plan-review", "implement"];

/// The options of a direct change's revert decision, in this order.
pub const DECISION_OPTIONS: [&str; 2] = ["keep the change", "revert the change"];

/// What a check waits on when no group's corpus reviewer reports a running cost.
pub const NO_REVIEWER: &str = "a corpus reviewer whose runtime reports its cost";

/// The tokens `bytes` of text come to, estimated at four bytes a token.
pub fn tokens(bytes: u64) -> u64 {
    bytes.div_ceil(4)
}

/// A value in thousandths with its sign, as `+0.120`.
pub fn signed(v: i64) -> String {
    let s = crate::experiment::milli(v);
    if v >= 0 { format!("+{s}") } else { s }
}

/// A score's difference and interval in words: `+0.120, 95% [-0.050, +0.290]`.
pub fn interval_line(d: &ScoreDiff) -> String {
    format!(
        "{}, 95% [{}, {}]",
        signed(d.diff_milli),
        signed(d.low_milli),
        signed(d.high_milli)
    )
}

/// What the gate makes of `g` as it stands: conflicts first, then the latest effect and
/// cost. Pending means it goes on to its next check, or waits for one to report.
pub fn judge(g: &Gate) -> Judgement {
    use Judgement::{Keep, Pass, Pending, Refuse, Revert};
    let direct = g.direct();
    let agents = !direct && g.trial().is_none();
    match &g.review.state {
        ReviewState::Waiting { setting } => {
            return Pending(format!("waits on {setting}"));
        }
        ReviewState::Queued { .. } | ReviewState::Running { .. } => {
            return Pending("the conflict check has not reported".into());
        }
        ReviewState::NotReviewed { why } if agents => {
            return Refuse(format!("not reviewed: {why}"));
        }
        ReviewState::Done { conflicts, .. } => {
            let open = g.open_conflicts();
            if let Some(first) = open.first().map(|n| &conflicts[*n]) {
                let why = format!(
                    "{} unresolved conflict{}, the first {} {}:{} against {}:{}: {}",
                    open.len(),
                    if open.len() == 1 { "" } else { "s" },
                    match first.kind {
                        ConflictKind::Contradiction => "a contradiction of",
                        ConflictKind::Repeat => "a repeat of",
                    },
                    first.a.path,
                    first.a.line,
                    first.b.path,
                    first.b.line,
                    first.why
                );
                return if direct { Revert(why) } else { Refuse(why) };
            }
        }
        _ => {}
    }
    let Some(effect) = &g.effect else {
        return Pending("no effect measured yet".into());
    };
    let live = effect.source == EffectSource::Live;
    let main = effect.diffs.iter().find(|d| d.score == effect.main);
    let worse_main = main.filter(|m| m.high_milli < 0);
    if direct {
        if let Some(m) = worse_main {
            return Revert(format!(
                "{} is worse with the change: {}",
                m.score,
                interval_line(m)
            ));
        }
        let why = match main {
            Some(m) => format!(
                "{} is no worse with the change: {}",
                m.score,
                interval_line(m)
            ),
            None => format!(
                "{} was not measured, so nothing shows it worse",
                effect.main
            ),
        };
        return if live { Keep(why) } else { Pending(why) };
    }
    if g.trial().is_some() {
        if let Some(m) = worse_main {
            return Refuse(format!(
                "{} is worse with the rule on the replay: {}",
                m.score,
                interval_line(m)
            ));
        }
        return Pending("the trial decides".into());
    }
    let pass = if let Some(m) = main.filter(|m| m.low_milli > 0) {
        format!("{} is better: {}", m.score, interval_line(m))
    } else if let Some(w) = effect.diffs.iter().find(|d| d.high_milli < 0) {
        return Refuse(format!("{} is worse: {}", w.score, interval_line(w)));
    } else if g.cost.per_day < 0 && g.cost.breaks_cache == Some(true) {
        return Refuse(format!(
            "it saves {} tokens a day but breaks the prompt cache",
            -g.cost.per_day
        ));
    } else if g.cost.per_day < 0 {
        format!(
            "it saves {} tokens a day and no score is worse",
            -g.cost.per_day
        )
    } else {
        let main_line = main.map_or_else(|| "not measured".to_string(), interval_line);
        return Refuse(format!(
            "it saves no tokens and {} is not better: {main_line}",
            effect.main
        ));
    };
    if live {
        Pass(pass)
    } else {
        Pending(format!("{pass}; it goes live"))
    }
}

/// Whether `j` ends the gate.
pub fn is_final(j: &Judgement) -> bool {
    !matches!(j, Judgement::Pending(_))
}

/// One arm's shares of requests sent in full, from each session's `(requests, full)`; a
/// session with no requests counts as giving no reading.
pub fn shares(sessions: &[(u64, u64)]) -> Shares {
    let read: Vec<(u64, u64)> = sessions.iter().copied().filter(|(r, _)| *r > 0).collect();
    let mean = if read.is_empty() {
        0
    } else {
        read.iter()
            .map(|(r, f)| f.saturating_mul(1000) / r)
            .sum::<u64>()
            / read.len() as u64
    };
    Shares {
        sessions: read.len() as u64,
        no_reading: (sessions.len() - read.len()) as u64,
        requests: read.iter().map(|(r, _)| r).sum(),
        full: read.iter().map(|(_, f)| f).sum(),
        mean_milli: mean,
    }
}

/// The cache check of two arms of sessions, each `(requests, full)`: the difference in
/// the share sent in full, with less without, and its 95% interval.
pub fn cache_check(
    source: EffectSource,
    without: &[(u64, u64)],
    with: &[(u64, u64)],
) -> CacheCheck {
    let share = |v: &[(u64, u64)]| -> Vec<f64> {
        v.iter()
            .filter(|(r, _)| *r > 0)
            .map(|(r, f)| *f as f64 / *r as f64)
            .collect()
    };
    let (a, b) = (share(with), share(without));
    let (s_with, s_without) = (shares(with), shares(without));
    let diff = s_with.mean_milli as i64 - s_without.mean_milli as i64;
    let (low, high) = crate::experiment::interval(&a, &b).map_or((diff, diff), |(_, l, h)| {
        ((l * 1000.0).round() as i64, (h * 1000.0).round() as i64)
    });
    CacheCheck {
        source,
        without: s_without,
        with: s_with,
        diff_milli: diff,
        low_milli: low,
        high_milli: high,
    }
}

/// Whether `c` shows the change breaks the prompt cache: none until each arm has two
/// sessions with requests.
pub fn breaks_cache(c: &CacheCheck) -> Option<bool> {
    (c.without.sessions >= 2 && c.with.sessions >= 2).then_some(c.low_milli > 0)
}

/// The full-sends line of a cache check, as the pages show it.
pub fn cache_line(c: Option<&CacheCheck>) -> String {
    let Some(c) = c else {
        return "full sends: not measured yet".into();
    };
    let pct = |m: u64| (m + 5) / 10;
    let points = |m: i64| {
        let p = (m.abs() + 5) / 10;
        if m < 0 {
            format!("-{p}")
        } else {
            format!("+{p}")
        }
    };
    let verdict = match breaks_cache(c) {
        Some(true) => ": breaks the prompt cache",
        Some(false) => ": keeps the prompt cache",
        None => ": too few sessions to tell",
    };
    format!(
        "full sends: {}% of requests without, {}% with ({} points, 95% [{}, {}], {}, {} and {} \
         sessions){verdict}",
        pct(c.without.mean_milli),
        pct(c.with.mean_milli),
        points(c.diff_milli),
        points(c.low_milli),
        points(c.high_milli),
        match c.source {
            EffectSource::Replay => "replay",
            EffectSource::Live => "live",
        },
        c.without.sessions,
        c.with.sessions
    )
}

/// `effect` turned to say what the change does when it was measured with the before
/// text restored against the change: each difference and interval negated.
pub fn turned(effect: &GateEffect) -> GateEffect {
    GateEffect {
        source: effect.source,
        main: effect.main.clone(),
        diffs: effect
            .diffs
            .iter()
            .map(|d| ScoreDiff {
                score: d.score.clone(),
                diff_milli: -d.diff_milli,
                low_milli: -d.high_milli,
                high_milli: -d.low_milli,
                n_control: d.n_variant,
                n_variant: d.n_control,
            })
            .collect(),
    }
}

/// `c` with its arms swapped, for a change measured with the before text restored.
pub fn turned_cache(c: &CacheCheck) -> CacheCheck {
    CacheCheck {
        source: c.source,
        without: c.with.clone(),
        with: c.without.clone(),
        diff_milli: -c.diff_milli,
        low_milli: -c.high_milli,
        high_milli: -c.low_milli,
    }
}

/// A passage of a text: its first line, from 1, and its lower-case words.
fn passages(text: &str) -> Vec<(u64, Vec<String>)> {
    let mut out = Vec::new();
    let mut current: Option<(u64, Vec<String>)> = None;
    let words = |line: &str| -> Vec<String> {
        line.split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(str::to_lowercase)
            .collect()
    };
    for (n, line) in text.lines().enumerate() {
        let at = n as u64 + 1;
        let trimmed = line.trim_start();
        let item = trimmed.starts_with("- ")
            || trimmed.starts_with("* ")
            || trimmed
                .split_once(". ")
                .is_some_and(|(d, _)| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()));
        if trimmed.is_empty() || item || trimmed.starts_with('#') {
            if let Some(p) = current.take() {
                out.push(p);
            }
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
        }
        match current.as_mut() {
            Some((_, w)) => w.extend(words(line)),
            None => current = Some((at, words(line))),
        }
    }
    out.extend(current);
    out.retain(|(_, w)| w.len() >= NEAR_WORDS);
    out
}

/// The word 3-shingles of `words`.
fn shingles(words: &[String]) -> BTreeSet<String> {
    words.windows(3).map(|w| w.join(" ")).collect()
}

/// The Jaccard similarity of two shingle sets, in thousandths.
fn similarity(a: &BTreeSet<String>, b: &BTreeSet<String>) -> u64 {
    let union = a.union(b).count() as u64;
    if union == 0 {
        return 0;
    }
    a.intersection(b).count() as u64 * 1000 / union
}

/// Each passage of the `changed` texts (path, text) paired with every passage of a file
/// of `corpus` (path, text) at another path at least [`NEAR_MILLI`] alike. The corpus
/// holds the change applied, so a changed file's own passages are never paired.
pub fn near_duplicates(
    changed: &[(String, String)],
    corpus: &[(String, String)],
) -> Vec<NearDuplicate> {
    let ours: Vec<(&str, u64, BTreeSet<String>)> = changed
        .iter()
        .flat_map(|(path, text)| {
            passages(text)
                .into_iter()
                .map(move |(line, w)| (path.as_str(), line, shingles(&w)))
        })
        .collect();
    let mut out = Vec::new();
    for (other, text) in corpus
        .iter()
        .filter(|(p, _)| !changed.iter().any(|(c, _)| c == p))
    {
        for (line, words) in passages(text) {
            let theirs = shingles(&words);
            for (path, at, mine) in &ours {
                let s = similarity(mine, &theirs);
                if s >= NEAR_MILLI {
                    out.push(NearDuplicate {
                        a: Location {
                            path: (*path).to_string(),
                            line: *at,
                        },
                        b: Location {
                            path: other.clone(),
                            line,
                        },
                        similarity_milli: s,
                    });
                }
            }
        }
    }
    out
}

/// The variant piece's place for a piece of `scope`; none for workflow stages.
pub fn place_of(scope: &PieceScope) -> Option<crate::variants::Place> {
    match scope {
        PieceScope::Work(_) => Some(crate::variants::Place::Work),
        PieceScope::Config(..) => Some(crate::variants::Place::Config),
        PieceScope::Rules => Some(crate::variants::Place::Brief),
        PieceScope::Stages(_) => None,
    }
}

/// The role whose sessions a replay of `stage` runs.
pub fn role_of_stage(stage: &str) -> Role {
    match stage {
        "implement" => Role::Author,
        "review" | "plan-review" => Role::Reviewer,
        _ => Role::Refiner,
    }
}

#[path = "gate_flow.rs"]
mod flow;

pub(crate) use flow::conflicts_of;
pub use flow::{replay_cache, replay_event};

#[cfg(test)]
#[path = "gate_tests.rs"]
mod tests;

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

/// A text a proposal names for a piece: the whole new text, or none for a removal.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposedText {
    /// The piece.
    pub piece: PieceKey,
    /// The new text; none to remove the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}
