//! Experiments: a change is tried on a share of one project's new issues, and
//! kept or reverted by how those issues score against the rest, its end a
//! decision a person can overturn.

use crate::ids::{AgentId, DecisionId, ExperimentId, IssueId, ProjectId, RuleId};
use crate::model::{Cost, Decision, DecisionKind, Role};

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
    /// A corpus variant the machine file declares, named for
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

/// What an experiment is judged by: one of the per-issue score keys
/// ([`crate::scores::ISSUE_KEYS`]), and which way it is better.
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
    /// A gate, by the id of the record that started it.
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
    /// What its members' agents have cost while it ran, in cents, counted as
    /// each [`Event::AgentUsed`] is applied.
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

pub fn thousandths(v: f64) -> i64 {
    (v * 1000.0).round() as i64
}

/// The `experiment start` refusal for a project that already runs one.
pub fn running_on(project: &ProjectId, what: &str) -> String {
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

/// The judgement of an experiment whose arms are full.
pub fn judge(
    e: &Experiment,
    control: ArmResult,
    variant: ArmResult,
    spent: u64,
) -> ExperimentResult {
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
pub fn outcome_decision(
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
