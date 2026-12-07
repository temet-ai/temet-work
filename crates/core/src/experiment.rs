//! Experiments (temet-work#390): a change is tried on a share of one
//! project's new issues, and kept or reverted by how those issues score
//! against the rest ([`crate::scores`]).
//!
//! An experiment names a [`Variant`], the share of new issues that get it,
//! the score it is judged by and in which direction, how many issues each arm
//! needs, and a budget. An issue joins when it first starts at or after the
//! experiment began, by wall-clock milliseconds ([`World::first_start_ms`]).
//! Its arm is a hash of the experiment's and the issue's ids
//! ([`arm_for`]), and the host logs it as [`Event::ExperimentAssigned`]: the
//! apply records the logged arm and never works it out again, so a replay of
//! the log, and a restart from stored rows, give the same members and arms.
//!
//! The variant reaches an issue through the settings chain, at a level of its
//! own between the task and the milestone ([`crate::settings::Level::Experiment`]):
//! a person's or a plan's value for the issue still wins.
//!
//! The judgement needs #387's per-issue scores, which are a fold over the
//! whole log ([`crate::scores::Scorer`]). The core says which experiments are
//! due ([`World::experiments_due`]); the daemon folds the stored log and hands
//! the scores to [`World::experiment_end`], whose [`Event::ExperimentEnded`]
//! carries every value it judged by, so a replay applies the logged result.
//! The end is recorded as a decision a person can overturn
//! ([`DecisionKind::Experiment`]), in the global stream.
//!
//! A rule on trial ([`crate::trial`]) is the other kind of experiment: its
//! rule is the variant, its state stays in [`crate::model::Rule::trial`], it
//! is listed as `rule-N`, and its end records the same decision.

use std::collections::BTreeMap;

use crate::event::Event;
use crate::ids::{AgentId, DecisionId, ExperimentId, IssueId, ProjectId, RuleId};
use crate::model::{Cost, Decision, DecisionKind, Role, RuleState, Stage};
use crate::scores::IssueScore;
use crate::world::World;

/// The fewest issues an arm takes.
pub const LEAST_SIZE: u64 = 5;

/// The fewest scored members an arm needs for an interval.
pub const LEAST_SCORED: u64 = 2;

/// The options of an experiment's outcome decision, in this order.
pub const OPTIONS: [&str; 2] = ["keep the variant", "revert to the control"];

/// What an experiment varies.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Variant {
    /// A role's brief: the text that replaces what the project's own file
    /// `[briefs]` gives that role.
    Brief {
        /// The role.
        role: Role,
        /// The text, at most [`crate::model::WORKFLOW_BYTES`].
        text: String,
    },
    /// A corpus variant the machine file declares (temet-work#393), named for
    /// a role as the `variant` setting names one.
    Corpus {
        /// The role.
        role: Role,
        /// The variant's name.
        name: String,
    },
    /// The runtime, model and effort a role's agents run; at least one.
    Agent {
        /// The role.
        role: Role,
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
    /// A workflow's stages, a JSON list as a client's `set_workflow` takes it.
    Stages {
        /// The stages.
        stages: Vec<serde_json::Value>,
    },
}

impl Variant {
    /// The variant in a line.
    pub fn line(&self) -> String {
        match self {
            Self::Brief { role, text } => {
                format!("the {} brief ({} bytes)", role.name(), text.len())
            }
            Self::Corpus { role, name } => format!("corpus variant {name} for the {}", role.name()),
            Self::Agent {
                role,
                runtime,
                model,
                effort,
            } => {
                let parts: Vec<String> =
                    [("runtime", runtime), ("model", model), ("effort", effort)]
                        .into_iter()
                        .filter_map(|(k, v)| v.as_ref().map(|v| format!("{k} {v}")))
                        .collect();
                format!("the {} runs {}", role.name(), parts.join(", "))
            }
            Self::Stages { stages } => format!("a workflow of {} stages", stages.len()),
        }
    }

    /// The value the variant gives the setting `key` for an agent of `role`:
    /// `brief` for a brief, `variant` for a corpus variant, `runtime`, `model`
    /// and `effort` for an agent.
    pub fn value(&self, role: Role, key: &str) -> Option<&str> {
        match self {
            Self::Brief { role: r, text } if *r == role && key == "brief" => Some(text),
            Self::Corpus { role: r, name } if *r == role && key == crate::variants::VARIANT => {
                Some(name)
            }
            Self::Agent {
                role: r,
                runtime,
                model,
                effort,
            } if *r == role => match key {
                "runtime" => runtime.as_deref(),
                "model" => model.as_deref(),
                "effort" => effort.as_deref(),
                _ => None,
            },
            _ => None,
        }
    }
}

/// Which arm an issue is in.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum Arm {
    /// The project's own setup.
    Control,
    /// The experiment's variant.
    Variant,
}

impl Arm {
    /// The arm in one word.
    pub fn name(self) -> &'static str {
        match self {
            Self::Control => "control",
            Self::Variant => "variant",
        }
    }
}

/// An issue in an experiment, and its arm as logged.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Member {
    /// The issue.
    pub issue: IssueId,
    /// Its arm.
    pub arm: Arm,
}

/// Where an experiment is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    /// It takes new issues.
    Running,
    /// It ended with the variant kept, or a person overturned a revert.
    Kept,
    /// It ended with the variant reverted, or a person overturned a keep.
    Reverted,
}

impl State {
    /// The state in one word.
    pub fn name(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Kept => "kept",
            Self::Reverted => "reverted",
        }
    }
}

/// Which way a score is better.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Better {
    /// Lower is better, as for review rounds or cost.
    Lower,
    /// Higher is better, as for the share merged.
    Higher,
}

impl Better {
    /// The direction in one word.
    pub fn name(self) -> &'static str {
        match self {
            Self::Lower => "lower",
            Self::Higher => "higher",
        }
    }

    /// Reads `lower` or `higher`.
    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "lower" => Ok(Self::Lower),
            "higher" => Ok(Self::Higher),
            _ => Err(format!("--better takes lower or higher, not {s}")),
        }
    }
}

/// What an experiment is judged by: one of #387's per-issue score keys
/// ([`crate::scores::ISSUE_KEYS`]), and which way it is better. Kept on the
/// experiment, so a later change to the scores changes no running judgement.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Judge {
    /// The score key.
    pub score: String,
    /// Which way it is better.
    pub better: Better,
}

/// What an experiment may cost.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Budget {
    /// The most both arms' members may cost in all, in cents: reaching it ends
    /// the experiment and reverts the variant.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spend_cents: Option<u64>,
    /// The most the variant's mean cost per issue may be, as a percent of the
    /// control's: 100 is no more than the control. Over it, the variant is
    /// reverted whatever its score.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_percent: Option<u32>,
}

/// Who started an experiment.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    /// A person, by name.
    Person(String),
    /// A gate (temet-work#394), by the id of the record that started it.
    Gate(String),
}

impl Origin {
    /// Who, in words.
    pub fn line(&self) -> String {
        match self {
            Self::Person(p) if p == "person" => "a person".into(),
            Self::Person(p) => format!("{p}, a person"),
            Self::Gate(id) => format!("gate record {id}"),
        }
    }
}

/// One measure of the replay report a gate had for the variant: the
/// difference, its 95% interval and the cost, each in thousandths.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ReplayMeasure {
    /// The measure.
    pub measure: String,
    /// The difference, variant less control, in thousandths.
    pub difference: i64,
    /// The interval's low end, in thousandths.
    pub low: i64,
    /// The interval's high end, in thousandths.
    pub high: i64,
    /// What the replay cost, in cents; none when not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_cents: Option<u64>,
}

/// One counted member's value and cost, as the end judged them.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Counted {
    /// The issue.
    pub issue: IssueId,
    /// Its value of the score, in thousandths; none when it has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<i64>,
    /// What it cost, in cents; none when not recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_cents: Option<u64>,
}

/// An arm's numbers at the end.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ArmResult {
    /// The members counted, in join order.
    pub counted: Vec<Counted>,
    /// How many of them have the score.
    pub scored: u64,
    /// The mean of the score, in thousandths; none with none scored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mean: Option<i64>,
    /// The mean cost per costed member, in cents; none with none costed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_mean_cents: Option<u64>,
}

/// How an experiment came out.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ExperimentResult {
    /// The control arm.
    pub control: ArmResult,
    /// The variant arm.
    pub variant: ArmResult,
    /// The improvement, in thousandths: control less variant when lower is
    /// better, variant less control when higher is; none without an interval.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub difference: Option<i64>,
    /// Its 95% interval's ends, in thousandths.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interval: Option<(i64, i64)>,
    /// What both arms' members cost in all, in cents.
    pub spent_cents: u64,
    /// Whether the variant is kept.
    pub kept: bool,
    /// Why, in a sentence.
    pub why: String,
}

/// A change tried on a share of one project's new issues.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Experiment {
    /// Its number.
    pub id: ExperimentId,
    /// The project whose new issues it takes.
    pub project: ProjectId,
    /// What it varies.
    pub variant: Variant,
    /// The percent of new issues that get the variant, 1 to 99.
    pub share: u8,
    /// What it is judged by.
    pub judge: Judge,
    /// How many done issues each arm needs, at least [`LEAST_SIZE`].
    pub size: u64,
    /// What it may cost.
    #[serde(default)]
    pub budget: Budget,
    /// Who started it.
    pub origin: Origin,
    /// The replay report the gate had for the variant; empty for a person's.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub replay: Vec<ReplayMeasure>,
    /// When it started, in milliseconds since 1970: the time its start was
    /// applied at. Every join compares a first start with it.
    #[serde(default)]
    pub started_ms: u64,
    /// Its members, in the order they joined, each with its logged arm.
    #[serde(default)]
    pub members: Vec<Member>,
    /// What its members' agents have cost while it ran, in cents: the cents
    /// each one added, counted as its [`Event::AgentUsed`] is applied (or as
    /// its issue joins, for one that reported before). Kept with the
    /// experiment, so a restart that loads no ended agent of a done issue
    /// still knows when the budget's spend is reached.
    #[serde(default)]
    pub spent_cents: u64,
    /// Where it is.
    pub state: State,
    /// How it came out, once it ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<ExperimentResult>,
    /// The decision that records its outcome, once it ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<DecisionId>,
    /// When it ended, in milliseconds since 1970.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_ms: Option<u64>,
}

impl Experiment {
    /// The arm `issue` is in, when it is a member.
    pub fn arm_of(&self, issue: &IssueId) -> Option<Arm> {
        self.members
            .iter()
            .find(|m| &m.issue == issue)
            .map(|m| m.arm)
    }

    /// The members of `arm`, in join order.
    pub fn arm(&self, arm: Arm) -> impl Iterator<Item = &IssueId> {
        self.members
            .iter()
            .filter(move |m| m.arm == arm)
            .map(|m| &m.issue)
    }
}

/// Which experiment a decision records the outcome of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExperimentRef {
    /// A split experiment.
    Split(ExperimentId),
    /// A rule's trial.
    Rule(RuleId),
}

impl ExperimentRef {
    /// Its name on the experiments page: `3`, or `rule-2`.
    pub fn name(self) -> String {
        match self {
            Self::Split(id) => id.0.to_string(),
            Self::Rule(id) => format!("rule-{}", id.0),
        }
    }

    /// The agent id its decision is made by: `experiment-3`, `experiment-rule-2`.
    pub fn by(self) -> AgentId {
        AgentId(format!("experiment-{}", self.name()))
    }
}

/// The arm `issue` gets in `experiment`: FNV-1a 64 of `"{experiment}:{issue}"`,
/// mod 100, below `share` for the variant.
pub fn arm_for(experiment: ExperimentId, issue: &IssueId, share: u8) -> Arm {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in format!("{}:{issue}", experiment.0).bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    if h % 100 < u64::from(share) {
        Arm::Variant
    } else {
        Arm::Control
    }
}

/// The 95% interval of the difference of two means, each from its sample
/// values: `(difference, low, high)` with the difference `a` less `b`, as
/// diff ± 1.96·sqrt(s1²/n1 + s2²/n2). None with fewer than two in either.
pub fn interval(a: &[f64], b: &[f64]) -> Option<(f64, f64, f64)> {
    if a.len() < 2 || b.len() < 2 {
        return None;
    }
    let stats = |v: &[f64]| {
        let n = v.len() as f64;
        let mean = v.iter().sum::<f64>() / n;
        let var = v.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (n - 1.0);
        (mean, var / n)
    };
    let (ma, va) = stats(a);
    let (mb, vb) = stats(b);
    let diff = ma - mb;
    let half = 1.96 * (va + vb).sqrt();
    Some((diff, diff - half, diff + half))
}

fn thousandths(v: f64) -> i64 {
    (v * 1000.0).round() as i64
}

/// The `experiment start` refusal for a project that already runs one.
fn running_on(project: &ProjectId, what: &str) -> String {
    format!("{project} already runs {what}; a project tries one change at a time")
}

/// What a person gives to start an experiment.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Start {
    /// The project.
    pub project: ProjectId,
    /// What it varies.
    pub variant: Variant,
    /// The percent of new issues that get it.
    pub share: u8,
    /// What it is judged by.
    pub judge: Judge,
    /// How many done issues each arm needs.
    pub size: u64,
    /// What it may cost.
    #[serde(default)]
    pub budget: Budget,
    /// Who starts it.
    pub origin: Origin,
    /// The gate's replay report.
    #[serde(default)]
    pub replay: Vec<ReplayMeasure>,
}

impl World {
    /// The number the next experiment takes.
    pub fn next_experiment(&self) -> u64 {
        let held = self.experiments.keys().next_back().map_or(0, |e| e.0);
        self.decision_number(held + 1)
    }

    /// When `issue` first started, in milliseconds since 1970: the earlier of
    /// its first agent's start ([`crate::model::Start::at_ms`], when known)
    /// and its first step's. None for an issue that has not started; an issue
    /// started by an agent before this build, with no step, counts as started
    /// at 0.
    pub fn first_start_ms(&self, issue: &IssueId) -> Option<u64> {
        let i = self.issues.get(issue)?;
        let agent = i.started_by.as_ref().map(|s| s.at_ms);
        let step = self
            .steps
            .range((issue.clone(), 0)..=(issue.clone(), u32::MAX))
            .map(|(_, s)| s.started_ms)
            .min();
        match (agent, step) {
            (Some(0), Some(s)) => Some(s),
            (Some(a), Some(s)) => Some(a.min(s)),
            (Some(a), None) => Some(a),
            (None, s) => s,
        }
    }

    /// The experiment whose variant reaches `issue`, and the variant: while it
    /// runs, a member of its variant arm, and an open issue of its project
    /// that has not started, or started since it began and is not assigned
    /// yet, whose [`arm_for`] is the variant; once it ends
    /// kept, its variant-arm members and every open issue of its project in no
    /// arm whose first start is none or at or after it began; once it ends
    /// reverted, its variant-arm members only. Members keep their arm. Among
    /// several, the newest wins.
    pub fn experiment_for(&self, issue: &IssueId) -> Option<(&Experiment, &Variant)> {
        let i = self.issues.get(issue)?;
        self.experiments
            .values()
            .rev()
            .filter(|e| e.project == issue.project)
            .find(|e| match e.arm_of(issue) {
                Some(arm) => arm == Arm::Variant,
                None if i.stage == Stage::Done => false,
                None => {
                    let first = self.first_start_ms(issue);
                    match e.state {
                        // Not yet assigned: read by the same hash the
                        // assignment will log.
                        State::Running => {
                            first.is_none_or(|t| t >= e.started_ms)
                                && arm_for(e.id, issue, e.share) == Arm::Variant
                        }
                        State::Kept => first.is_none_or(|t| t >= e.started_ms),
                        State::Reverted => false,
                    }
                }
            })
            .map(|e| (e, &e.variant))
    }

    /// What the experiments page reads of this world, and nothing else: the
    /// experiments, the rules, the experiments' decisions and their members'
    /// and the rule trials' issues ([`crate::text::experiments_page`]). A
    /// reader that answers away from the loop takes this, not the world.
    pub fn experiments_part(&self) -> World {
        let mut issues: Vec<&IssueId> = self
            .experiments
            .values()
            .flat_map(|e| e.members.iter().map(|m| &m.issue))
            .collect();
        issues.extend(
            self.rules
                .values()
                .filter_map(|r| r.trial.as_ref())
                .flat_map(|t| t.issues.iter()),
        );
        World {
            experiments: self.experiments.clone(),
            rules: self.rules.clone(),
            decisions: self
                .decisions
                .iter()
                .filter(|(_, d)| matches!(d.kind, DecisionKind::Experiment { .. }))
                .map(|(k, d)| (*k, d.clone()))
                .collect(),
            issues: issues
                .into_iter()
                .filter_map(|i| self.issues.get_key_value(i))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
            ..World::default()
        }
    }

    /// The value the experiment that reaches `issue` gives the setting `key`
    /// for an agent of `role`, and which experiment gives it.
    pub fn experiment_value(
        &self,
        issue: &IssueId,
        role: Role,
        key: &str,
    ) -> Option<(String, ExperimentId)> {
        let (e, v) = self.experiment_for(issue)?;
        v.value(role, key).map(|s| (s.to_string(), e.id))
    }

    /// The stages the experiment that reaches `issue` gives it.
    pub fn experiment_stages(&self, issue: &IssueId) -> Option<&Vec<serde_json::Value>> {
        match &self.experiment_for(issue)?.1 {
            Variant::Stages { stages } => Some(stages),
            _ => None,
        }
    }

    /// The experiment that runs over `project`'s issues: a split experiment
    /// that runs on it, or a rule on trial in a group that takes it.
    fn running_over(&self, project: &ProjectId) -> Option<String> {
        if let Some(e) = self
            .experiments
            .values()
            .find(|e| e.state == State::Running && &e.project == project)
        {
            return Some(format!("experiment {}", e.id.0));
        }
        self.rules
            .values()
            .filter(|r| r.state == RuleState::OnTrial)
            .find(|r| {
                r.trial.as_ref().is_some_and(|t| {
                    self.groups
                        .get(&t.group)
                        .is_some_and(|g| self.group_repos(g).contains(project))
                })
            })
            .map(|r| format!("a trial of rule {}", r.id.0))
    }

    /// Why a rule cannot go on trial in `group` now: a split experiment runs
    /// on a project the group takes.
    pub(crate) fn trial_overlap(&self, group: &crate::ids::GroupId) -> Result<(), String> {
        let Some(g) = self.groups.get(group) else {
            return Ok(());
        };
        let repos = self.group_repos(g);
        match self
            .experiments
            .values()
            .find(|e| e.state == State::Running && repos.contains(&e.project))
        {
            Some(e) => Err(running_on(&e.project, &format!("experiment {}", e.id.0))),
            None => Ok(()),
        }
    }

    /// The event that starts an experiment, or why it cannot start: the share
    /// is 1 to 99, the score is one of #387's per-issue keys, each arm takes
    /// at least [`LEAST_SIZE`], the variant is well formed, the project is
    /// known, and no other experiment runs over its issues. A brief, corpus or
    /// agent variant needs a group that takes the project: only agents the
    /// loop starts read them.
    pub(crate) fn experiment_start(&self, start: &Start) -> Result<Event, String> {
        if !(1..=99).contains(&start.share) {
            return Err(format!(
                "--share takes a percent from 1 to 99, not {}",
                start.share
            ));
        }
        if !crate::scores::ISSUE_KEYS.contains(&start.judge.score.as_str()) {
            return Err(format!(
                "no score {}; an experiment is judged by one of {}",
                start.judge.score,
                crate::scores::ISSUE_KEYS.join(", ")
            ));
        }
        if start.size < LEAST_SIZE {
            return Err(format!(
                "--issues takes at least {LEAST_SIZE} per arm, not {}: fewer gives no interval \
                 worth trusting",
                start.size
            ));
        }
        if !self.projects.contains_key(&start.project) {
            return Err(format!("there is no project {}", start.project));
        }
        match &start.variant {
            Variant::Brief { text, .. } if text.len() > crate::model::WORKFLOW_BYTES => {
                return Err(format!(
                    "a brief variant takes at most {} bytes",
                    crate::model::WORKFLOW_BYTES
                ));
            }
            Variant::Corpus { name, .. } if !self.variants.contains_key(name) => {
                return Err(format!("the machine file declares no variant {name}"));
            }
            Variant::Agent {
                runtime: None,
                model: None,
                effort: None,
                ..
            } => return Err("an agent variant gives a runtime, a model or an effort".into()),
            Variant::Stages { stages } => {
                let bytes = serde_json::to_string(stages).map_or(0, |s| s.len());
                if stages.is_empty() || bytes > crate::model::WORKFLOW_BYTES {
                    return Err(format!(
                        "a stages variant takes 1 or more stages, at most {} bytes as JSON",
                        crate::model::WORKFLOW_BYTES
                    ));
                }
            }
            _ => {}
        }
        if !matches!(start.variant, Variant::Stages { .. })
            && !self
                .groups
                .values()
                .any(|g| self.group_repos(g).contains(&start.project))
        {
            return Err(format!(
                "no group takes {}, so no agent the loop starts would read the variant; vary its \
                 stages instead",
                start.project
            ));
        }
        if let Variant::Agent {
            role,
            runtime,
            model,
            effort,
        } = &start.variant
        {
            // Each is checked as a person's `set` of that key for the role is.
            for (key, _) in [("runtime", runtime), ("model", model), ("effort", effort)] {
                crate::settings::check_role(key, &format!("the {} variant", role.name()))?;
            }
            for (key, value) in [("runtime", runtime), ("model", model), ("effort", effort)] {
                if let Some(v) = value {
                    let value = crate::settings::parse_value(key, v)?;
                    self.check_choice(key, &value)?;
                }
            }
        }
        if let Some(what) = self.running_over(&start.project) {
            return Err(running_on(&start.project, &what));
        }
        if start.budget.cost_percent.is_some()
            && !self.issues.values().any(|i| {
                i.id.project == start.project
                    && i.stage == Stage::Done
                    && self.agents.values().any(|a| {
                        a.issue.as_ref() == Some(&i.id)
                            && a.used.is_some_and(|u| u.added_cents.is_some())
                    })
            })
        {
            return Err(format!(
                "no done issue of {} has a cost recorded, so a cost limit could never be judged; \
                 leave out --cost-percent",
                start.project
            ));
        }
        Ok(Event::ExperimentStarted {
            experiment: Box::new(Experiment {
                id: ExperimentId(self.next_experiment()),
                project: start.project.clone(),
                variant: start.variant.clone(),
                share: start.share,
                judge: start.judge.clone(),
                size: start.size,
                budget: start.budget,
                origin: start.origin.clone(),
                replay: start.replay.clone(),
                started_ms: 0,
                members: Vec::new(),
                spent_cents: 0,
                state: State::Running,
                result: None,
                decision: None,
                ended_ms: None,
            }),
        })
    }

    /// What the host logs for experiments after each batch: an
    /// [`Event::ExperimentAssigned`] for each issue of a running experiment's
    /// project that first started at or after it began and is no member yet,
    /// then the end of each rule trial whose issues have all merged
    /// ([`World::trial_events`]), each followed by the decision that records
    /// it. A split experiment ends through [`World::experiment_end`].
    pub fn experiment_events(&self) -> Vec<Event> {
        let mut out = Vec::new();
        for e in self
            .experiments
            .values()
            .filter(|e| e.state == State::Running)
        {
            let mut joins: Vec<(u64, &IssueId)> = self
                .issues
                .keys()
                .filter(|id| id.project == e.project && e.arm_of(id).is_none())
                .filter_map(|id| {
                    self.first_start_ms(id)
                        .filter(|t| *t >= e.started_ms)
                        .map(|t| (t, id))
                })
                .collect();
            joins.sort();
            out.extend(joins.into_iter().map(|(_, id)| Event::ExperimentAssigned {
                experiment: e.id,
                issue: id.clone(),
                arm: arm_for(e.id, id, e.share),
            }));
        }
        let mut n = self.next_decision();
        for end in self.trial_events() {
            if let Event::RuleTrialEnded {
                rule, issues, kept, ..
            } = &end
                && let Some(issue) = issues.last()
            {
                let decision = outcome_decision(
                    DecisionId(n),
                    issue.clone(),
                    ExperimentRef::Rule(*rule),
                    *kept,
                    if *kept {
                        "the trial's issues were no worse on overturns and review rounds than as \
                         many before it"
                            .into()
                    } else {
                        "the trial's issues were worse on overturns or review rounds than as many \
                         before it"
                            .into()
                    },
                );
                n = self.decision_number(n + 1);
                out.push(end);
                out.push(Event::DecisionMade { decision });
            } else {
                out.push(end);
            }
        }
        out
    }

    /// The first `size` members of each arm of `e`, in join order, when every
    /// one of them is done; a member the world no longer holds counts as done.
    fn counted(&self, e: &Experiment) -> Option<(Vec<IssueId>, Vec<IssueId>)> {
        let size = usize::try_from(e.size).unwrap_or(usize::MAX);
        let done = |id: &IssueId| self.issues.get(id).is_none_or(|i| i.stage == Stage::Done);
        let take = |arm| -> Option<Vec<IssueId>> {
            let list: Vec<IssueId> = e.arm(arm).take(size).cloned().collect();
            (list.len() == size && list.iter().all(done)).then_some(list)
        };
        Some((take(Arm::Control)?, take(Arm::Variant)?))
    }

    /// Adds `cents` to what each running experiment that `issue` is a member
    /// of has spent; a negative `cents` takes back what an agent's earlier
    /// reading counted, which a later one of the same agent replaces.
    pub(crate) fn spend_on(&mut self, issue: &IssueId, cents: i128) {
        for e in self.experiments.values_mut() {
            if e.state == State::Running && e.arm_of(issue).is_some() {
                let spent = i128::from(e.spent_cents) + cents;
                e.spent_cents = u64::try_from(spent.max(0)).unwrap_or(u64::MAX);
            }
        }
    }

    /// The cents the agents of `issue` the world holds have added.
    pub(crate) fn added_on(&self, issue: &IssueId) -> u64 {
        self.agents
            .values()
            .filter(|a| a.issue.as_ref() == Some(issue))
            .filter_map(|a| a.used.and_then(|u| u.added_cents))
            .sum()
    }

    /// The running experiments that may end now: each arm's first `size`
    /// members are done, or what their members cost has reached the budget.
    /// The daemon that decides the global stream folds the log for them and
    /// passes the scores to [`World::experiment_end`].
    pub fn experiments_due(&self) -> Vec<ExperimentId> {
        self.experiments
            .values()
            .filter(|e| e.state == State::Running)
            .filter(|e| {
                self.counted(e).is_some()
                    || e.budget.spend_cents.is_some_and(|b| e.spent_cents >= b)
            })
            .map(|e| e.id)
            .collect()
    }

    /// The end of experiment `id` from #387's per-issue `scores`: its
    /// [`Event::ExperimentEnded`] and the [`Event::DecisionMade`] that records
    /// it, or nothing when it is not due by them. With each arm's first `size`
    /// members done, the variant is kept when the 95% interval of the
    /// improvement on the score lies above zero and its mean cost per issue is
    /// within the budget's percent of the control's; else reverted, with why.
    /// Before that, it ends reverted when its members' cost reaches the
    /// budget's spend.
    pub fn experiment_end(&self, id: ExperimentId, scores: &[IssueScore]) -> Vec<Event> {
        let Some(e) = self
            .experiments
            .get(&id)
            .filter(|e| e.state == State::Running)
        else {
            return Vec::new();
        };
        let by_issue: BTreeMap<&IssueId, &IssueScore> =
            scores.iter().map(|s| (&s.issue, s)).collect();
        let cost = |i: &IssueId| by_issue.get(i).and_then(|s| s.cost_cents);
        let spent: u64 = e.members.iter().filter_map(|m| cost(&m.issue)).sum();
        let arm_result = |list: &[IssueId]| -> ArmResult {
            let counted: Vec<Counted> = list
                .iter()
                .map(|i| Counted {
                    issue: i.clone(),
                    value: by_issue
                        .get(i)
                        .and_then(|s| crate::scores::issue_value(s, &e.judge.score))
                        .map(thousandths),
                    cost_cents: cost(i),
                })
                .collect();
            let values: Vec<i64> = counted.iter().filter_map(|c| c.value).collect();
            let costs: Vec<u64> = counted.iter().filter_map(|c| c.cost_cents).collect();
            ArmResult {
                scored: values.len() as u64,
                mean: (!values.is_empty())
                    .then(|| values.iter().sum::<i64>() / values.len() as i64),
                cost_mean_cents: (!costs.is_empty())
                    .then(|| costs.iter().sum::<u64>() / costs.len() as u64),
                counted,
            }
        };
        let result = match self.counted(e) {
            Some((control, variant)) => {
                let (control, variant) = (arm_result(&control), arm_result(&variant));
                judge(e, control, variant, spent)
            }
            None => match e.budget.spend_cents.filter(|b| spent >= *b) {
                Some(b) => {
                    let arm = |a| arm_result(&e.arm(a).cloned().collect::<Vec<_>>());
                    ExperimentResult {
                        control: arm(Arm::Control),
                        variant: arm(Arm::Variant),
                        difference: None,
                        interval: None,
                        spent_cents: spent,
                        kept: false,
                        why: format!(
                            "its members cost {spent} cents, reaching its budget of {b} before \
                             each arm had {} done",
                            e.size
                        ),
                    }
                }
                None => return Vec::new(),
            },
        };
        let issue = e
            .members
            .iter()
            .rev()
            .find(|m| {
                result.control.counted.iter().any(|c| c.issue == m.issue)
                    || result.variant.counted.iter().any(|c| c.issue == m.issue)
            })
            .or(e.members.last())
            .map(|m| m.issue.clone());
        let Some(issue) = issue else {
            return Vec::new();
        };
        let decision = outcome_decision(
            DecisionId(self.next_decision()),
            issue,
            ExperimentRef::Split(id),
            result.kept,
            result.why.clone(),
        );
        vec![
            Event::ExperimentEnded {
                experiment: id,
                result: Box::new(result),
            },
            Event::DecisionMade { decision },
        ]
    }
}

/// The judgement of an experiment whose arms are full.
fn judge(e: &Experiment, control: ArmResult, variant: ArmResult, spent: u64) -> ExperimentResult {
    let values = |a: &ArmResult| -> Vec<f64> {
        a.counted
            .iter()
            .filter_map(|c| c.value)
            .map(|v| v as f64 / 1000.0)
            .collect()
    };
    let (c, v) = (values(&control), values(&variant));
    let found = match e.judge.better {
        Better::Lower => interval(&c, &v),
        Better::Higher => interval(&v, &c),
    };
    let mut out = ExperimentResult {
        control,
        variant,
        difference: found.map(|(d, _, _)| thousandths(d)),
        interval: found.map(|(_, l, h)| (thousandths(l), thousandths(h))),
        spent_cents: spent,
        kept: false,
        why: String::new(),
    };
    let score = &e.judge.score;
    let thin = [(&out.control, Arm::Control), (&out.variant, Arm::Variant)]
        .into_iter()
        .find(|(a, _)| a.scored < LEAST_SCORED);
    out.why = if let Some((a, arm)) = thin {
        format!(
            "the {} arm has {} scored on {score}, and an interval needs {LEAST_SCORED}",
            arm.name(),
            a.scored
        )
    } else if let Some((low, high)) = out.interval.filter(|(low, _)| *low <= 0) {
        format!(
            "the 95% interval of the improvement on {score}, [{}, {}], does not lie above zero",
            milli(low),
            milli(high)
        )
    } else if let Some(percent) = e.budget.cost_percent {
        match (out.control.cost_mean_cents, out.variant.cost_mean_cents) {
            (None, _) => "no cost recorded for the control arm".into(),
            (_, None) => "no cost recorded for the variant arm".into(),
            (Some(c), Some(v)) if u128::from(v) * 100 > u128::from(c) * u128::from(percent) => {
                format!(
                    "the variant cost {v} cents per issue, over {percent}% of the control's {c}"
                )
            }
            _ => String::new(),
        }
    } else {
        String::new()
    };
    if out.why.is_empty() {
        let (low, high) = out.interval.unwrap_or_default();
        out.kept = true;
        out.why = format!(
            "the 95% interval of the improvement on {score}, [{}, {}], lies above zero",
            milli(low),
            milli(high)
        );
    }
    out
}

/// A value in thousandths, as a decimal.
pub fn milli(v: i64) -> String {
    let sign = if v < 0 { "-" } else { "" };
    format!(
        "{sign}{}.{:03}",
        v.unsigned_abs() / 1000,
        v.unsigned_abs() % 1000
    )
}

/// The decision that records an experiment's outcome: the daemon makes it,
/// in the global stream; overturning it throws away no work.
fn outcome_decision(
    id: DecisionId,
    issue: IssueId,
    of: ExperimentRef,
    kept: bool,
    reason: String,
) -> Decision {
    Decision {
        id,
        issue,
        by: of.by(),
        kind: DecisionKind::Experiment { experiment: of },
        question: format!("whether experiment {} keeps its variant", of.name()),
        options: OPTIONS.iter().map(|o| (*o).to_string()).collect(),
        chosen: usize::from(!kept),
        reason,
        overturned_to: None,
        overturn_reason: String::new(),
        cost: Some(Cost::Low),
        point: None,
        outcome: None,
        ran_as: None,
    }
}

#[cfg(test)]
#[path = "experiment_tests.rs"]
mod tests;
