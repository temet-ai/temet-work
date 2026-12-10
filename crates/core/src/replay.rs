//! A replay of one stage of a project's eval cases ([`crate::cases`]) with a variant
//! beside the current setup: what runs and in what order, the budget, the scores,
//! and the report with each measure's paired difference and its 95% interval.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::model::{IssueStep, Role, StepResult};
use crate::variants::{Do, Piece, Place};

/// The setting that gives a project's replays their budget, in cents.
pub const REPLAY_BUDGET: &str = "replay_budget";

/// The stage a replay runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReplayStage {
    /// Writing an issue's plan.
    Plan,
    /// Reviewing a plan.
    PlanReview,
    /// Changing the code.
    Implement,
    /// Reviewing a change.
    Review,
}

impl ReplayStage {
    /// Reads a stage from its name.
    pub fn parse(word: &str) -> Result<Self, String> {
        [Self::Plan, Self::PlanReview, Self::Implement, Self::Review]
            .into_iter()
            .find(|s| s.name() == word)
            .ok_or_else(|| {
                format!(
                    "there is no stage {word} to replay: plan, plan-review, implement or review"
                )
            })
    }

    /// This stage and every stage after it, in workflow order.
    pub fn chain(self) -> &'static [Self] {
        static ALL: [ReplayStage; 4] = [
            ReplayStage::Plan,
            ReplayStage::PlanReview,
            ReplayStage::Implement,
            ReplayStage::Review,
        ];
        let at = ALL.iter().position(|s| *s == self).unwrap_or(0);
        &ALL[at..]
    }

    /// The stage's name, as the workflow names it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Plan => "plan",
            Self::PlanReview => "plan-review",
            Self::Implement => "implement",
            Self::Review => "review",
        }
    }

    /// The stage a review stage reviews; none for a stage of one session.
    pub fn reviews(self) -> Option<Self> {
        match self {
            Self::PlanReview => Some(Self::Plan),
            Self::Review => Some(Self::Implement),
            Self::Plan | Self::Implement => None,
        }
    }

    /// The role its sessions run as.
    pub fn role(self) -> Role {
        match self {
            Self::Plan => Role::Refiner,
            Self::Implement => Role::Author,
            Self::PlanReview | Self::Review => Role::Reviewer,
        }
    }

    /// How long one of its sessions may run when the replay names no limit.
    pub fn default_limit_ms(self) -> u64 {
        let minutes = match self {
            Self::Plan => 30,
            Self::PlanReview => 15,
            Self::Implement => 60,
            Self::Review => 20,
        };
        minutes * 60_000
    }

    /// What it is scored by.
    pub fn measures(self) -> &'static [Measure] {
        match self {
            Self::Implement => &[Measure::HiddenTests, Measure::Checks],
            Self::Plan => &[Measure::PlanReviewPass],
            Self::PlanReview | Self::Review => &[Measure::PointsFound, Measure::BlocksMerged],
        }
    }
}

/// Which setup a run has.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Arm {
    /// The setup with the variant applied.
    Variant,
    /// The current setup.
    Control,
}

impl Arm {
    /// The arm in a word.
    pub fn word(self) -> &'static str {
        match self {
            Self::Variant => "variant",
            Self::Control => "control",
        }
    }
}

/// A case a replay may run: its key and whether it is a canary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaseRef {
    /// The case's key.
    pub key: String,
    /// Whether it is a canary.
    pub canary: bool,
}

/// One run the replay means to make.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Planned {
    /// The case's key.
    pub case: String,
    /// Whether the case is a canary.
    pub canary: bool,
    /// Its arm.
    pub arm: Arm,
    /// Its number among the case's runs of that arm, from 0.
    pub n: u32,
}

/// The runs of `cases` for `stage`, `runs` of each arm per case: for each case and
/// each n, the variant then the control. Canaries run in implement replays only.
pub fn schedule(stage: ReplayStage, cases: &[CaseRef], runs: u32) -> Vec<Planned> {
    let mut out = Vec::new();
    for case in cases
        .iter()
        .filter(|c| !c.canary || stage == ReplayStage::Implement)
    {
        for n in 0..runs {
            for arm in [Arm::Variant, Arm::Control] {
                out.push(Planned {
                    case: case.key.clone(),
                    canary: case.canary,
                    arm,
                    n,
                });
            }
        }
    }
    out
}

/// A replay's money: its limit, what its finished runs spent, and the dearest of them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Budget {
    /// The most it may spend, in cents.
    pub limit_cents: u64,
    /// What its finished runs spent, in cents.
    pub spent_cents: u64,
    /// What the dearest finished run cost, in cents.
    pub dearest_cents: u64,
}

impl Budget {
    /// A budget of `limit_cents` with nothing spent.
    pub fn new(limit_cents: u64) -> Self {
        Self {
            limit_cents,
            ..Self::default()
        }
    }

    /// Whether another run may start: one as dear as the dearest yet still fits.
    pub fn may_start(&self) -> bool {
        self.spent_cents + self.dearest_cents <= self.limit_cents && self.limit_cents > 0
    }

    /// Whether a run that has spent `running_cents` so far has used up the budget.
    pub fn reached(&self, running_cents: u64) -> bool {
        self.spent_cents + running_cents >= self.limit_cents
    }

    /// Counts a finished run that cost `cents`.
    pub fn add(&mut self, cents: u64) {
        self.spent_cents += cents;
        self.dearest_cents = self.dearest_cents.max(cents);
    }
}

/// The limit of a replay of `project`: the smaller of the `replay_budget` setting and
/// the `--budget` flag, in cents. Refused, with the reason, while the setting is 0.
pub fn limit(project: &str, setting_cents: u64, flag_cents: u64) -> Result<u64, String> {
    if setting_cents == 0 {
        return Err(format!(
            "{REPLAY_BUDGET} is 0 for {project}: a replay starts no agent until a person sets \
             it above 0"
        ));
    }
    Ok(setting_cents.min(flag_cents))
}

/// Who asked for a replay.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AskedBy {
    /// A person, from a shell.
    Person,
    /// A gate record, by its id.
    Gate(String),
}

impl AskedBy {
    /// Reads `person` or `gate:ID`, the id 1 to 100 characters of `A-Za-z0-9._:-`.
    pub fn parse(word: &str) -> Result<Self, String> {
        if word == "person" {
            return Ok(Self::Person);
        }
        match word.strip_prefix("gate:") {
            Some(id) if id_ok(id) => Ok(Self::Gate(id.to_string())),
            _ => Err(format!(
                "--asked-by takes person or gate:ID, the id 1 to 100 of A-Za-z0-9._:-, not {word}"
            )),
        }
    }

    /// Who asked, in words.
    pub fn words(&self) -> String {
        match self {
            Self::Person => "a person".into(),
            Self::Gate(id) => format!("gate record {id}"),
        }
    }
}

/// Whether `id` is 1 to 100 characters of `A-Za-z0-9._:-`.
pub fn id_ok(id: &str) -> bool {
    (1..=100).contains(&id.len())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '-'))
}

/// What a run is scored by.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Measure {
    /// Implement: 1 when the case's hidden tests pass.
    HiddenTests,
    /// Implement: 1 when the project's checks pass.
    Checks,
    /// Plan: 1 when every reviewer of plan review passes the plan.
    PlanReviewPass,
    /// Review stages: the share of the recorded points the review found.
    PointsFound,
    /// Review stages: 1 when the review blocks the change that merged.
    BlocksMerged,
}

impl Measure {
    /// Its name.
    pub fn name(self) -> &'static str {
        match self {
            Self::HiddenTests => "hidden tests",
            Self::Checks => "checks",
            Self::PlanReviewPass => "plan review passes",
            Self::PointsFound => "points found",
            Self::BlocksMerged => "blocks the merged change",
        }
    }

    /// Whether a lower value is better.
    pub fn lower_is_better(self) -> bool {
        self == Self::BlocksMerged
    }

    /// Its worst value, which a failed run scores.
    pub fn worst(self) -> f64 {
        if self.lower_is_better() { 1.0 } else { 0.0 }
    }
}

/// How one session of a run ended.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// It wrote its result, given here.
    Noted(String),
    /// It ran past its time limit and was stopped.
    TimedOut,
    /// It failed, with why.
    Failed(String),
    /// The budget or a signal stopped it: the run is counted apart, not scored.
    Stopped,
}

impl Outcome {
    /// The step result the replay daemon records for it, given the note that holds a
    /// noted result.
    pub fn step_result(&self, note: Option<&str>) -> StepResult {
        match self {
            Self::Noted(_) => StepResult::Note(note.unwrap_or_default().to_string()),
            Self::TimedOut => StepResult::Failed("time limit".into()),
            Self::Failed(why) => StepResult::Failed(why.clone()),
            Self::Stopped => StepResult::Stopped(()),
        }
    }
}

/// One session of a run, as it ended.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionEnd {
    /// How it ended.
    pub outcome: Outcome,
    /// What it cost, in cents.
    pub cost_cents: u64,
    /// How long it ran, in milliseconds.
    pub elapsed_ms: u64,
}

/// A measure a run was left out of, and why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeftOut {
    /// The case.
    pub case: String,
    /// The measure.
    pub measure: Measure,
    /// Why.
    pub why: String,
}

/// One finished run.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Run {
    /// The case's key.
    pub case: String,
    /// Whether the case is a canary.
    pub canary: bool,
    /// Its arm.
    pub arm: Arm,
    /// Its number among the case's runs of that arm.
    pub n: u32,
    /// Its score on each measure it has one for.
    pub scores: BTreeMap<Measure, f64>,
    /// The measures it is left out of, and why.
    #[serde(default)]
    pub left_out: Vec<(Measure, String)>,
    /// Its sessions, as they ended.
    pub sessions: Vec<SessionEnd>,
}

impl Run {
    /// Whether the budget or a signal stopped one of its sessions.
    pub fn stopped(&self) -> bool {
        self.sessions.iter().any(|s| s.outcome == Outcome::Stopped)
    }

    /// What its sessions cost, in cents.
    pub fn cost_cents(&self) -> u64 {
        self.sessions.iter().map(|s| s.cost_cents).sum()
    }

    /// Scores every measure of `stage` at its worst, as for a run that failed.
    pub fn at_worst(&mut self, stage: ReplayStage) {
        for m in stage.measures() {
            self.scores.insert(*m, m.worst());
        }
    }
}

/// What a measure's interval says.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Finding {
    /// The variant is better.
    Better,
    /// The variant is worse.
    Worse,
    /// The interval spans zero, or there are fewer than two pairs.
    NoDifference,
}

/// The mean of `diffs` and its 95% interval, mean ± t(0.975, n−1)·sd/√n; none for
/// fewer than two.
pub fn interval(diffs: &[f64]) -> Option<(f64, f64, f64)> {
    if diffs.len() < 2 {
        return None;
    }
    let n = diffs.len() as f64;
    let mean = diffs.iter().sum::<f64>() / n;
    let var = diffs.iter().map(|d| (d - mean).powi(2)).sum::<f64>() / (n - 1.0);
    let half = t975(diffs.len() - 1) * var.sqrt() / n.sqrt();
    Some((mean, mean - half, mean + half))
}

/// The 0.975 quantile of Student's t with `df` degrees of freedom, 1.96 past 30.
fn t975(df: usize) -> f64 {
    const T: [f64; 30] = [
        12.706, 4.303, 3.182, 2.776, 2.571, 2.447, 2.365, 2.306, 2.262, 2.228, 2.201, 2.179, 2.160,
        2.145, 2.131, 2.120, 2.110, 2.101, 2.093, 2.086, 2.080, 2.074, 2.069, 2.064, 2.060, 2.056,
        2.052, 2.048, 2.045, 2.042,
    ];
    T.get(df.wrapping_sub(1)).copied().unwrap_or(1.96)
}

/// What paired differences `diffs` say about `measure`.
pub fn finding(measure: Measure, diffs: &[f64]) -> Finding {
    match interval(diffs) {
        Some((mean, low, high)) if low > 0.0 || high < 0.0 => {
            if (mean > 0.0) != measure.lower_is_better() {
                Finding::Better
            } else {
                Finding::Worse
            }
        }
        _ => Finding::NoDifference,
    }
}

/// One measure's result.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MeasureResult {
    /// The measure.
    pub measure: Measure,
    /// The variant's mean over its scored runs.
    pub variant: Option<f64>,
    /// The control's mean.
    pub control: Option<f64>,
    /// The cases with a score in both arms.
    pub n: usize,
    /// The mean paired difference, variant less control.
    pub difference: Option<f64>,
    /// Its 95% interval.
    pub interval: Option<(f64, f64)>,
    /// What it says.
    pub finding: Finding,
}

/// One arm's sessions, outcomes, cost and time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArmCost {
    /// Its runs, stopped ones included.
    pub runs: usize,
    /// Its sessions.
    pub sessions: usize,
    /// Its sessions that failed.
    pub failed: usize,
    /// Its sessions that ran past their limit.
    pub timed_out: usize,
    /// Its sessions the budget or a signal stopped.
    pub stopped: usize,
    /// What its sessions cost, in cents.
    pub cost_cents: u64,
    /// How long its sessions ran, in milliseconds.
    pub elapsed_ms: u64,
}

impl ArmCost {
    /// Counts `run`'s sessions, outcomes, cost and time; not the run itself.
    pub fn add_sessions(&mut self, run: &Run) {
        for s in &run.sessions {
            self.sessions += 1;
            self.cost_cents += s.cost_cents;
            self.elapsed_ms += s.elapsed_ms;
            match s.outcome {
                Outcome::Failed(_) => self.failed += 1,
                Outcome::TimedOut => self.timed_out += 1,
                Outcome::Stopped => self.stopped += 1,
                Outcome::Noted(_) => {}
            }
        }
    }
}

/// One stage of a chain replay: its measures in both arms and what its sessions cost.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StageReport {
    /// The stage.
    pub stage: ReplayStage,
    /// Each of the stage's measures, with the variant's and the control's mean.
    pub measures: Vec<MeasureResult>,
    /// What the stage's sessions cost in both arms, in cents.
    pub cost_cents: u64,
    /// Whether the budget or a signal cut the stage short, or stopped the chain before it.
    pub stopped: bool,
}

impl StageReport {
    /// The report of `stage` from its `runs`; stopped and canary runs are not scored.
    pub fn new(stage: ReplayStage, runs: &[Run], cut: bool) -> Self {
        let scored: Vec<&Run> = runs.iter().filter(|r| !r.canary && !r.stopped()).collect();
        Self {
            stage,
            measures: stage
                .measures()
                .iter()
                .map(|m| measure_result(*m, &scored))
                .collect(),
            cost_cents: runs.iter().map(Run::cost_cents).sum(),
            stopped: cut || runs.iter().any(Run::stopped),
        }
    }
}

/// What a replay found.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Report {
    /// The project.
    pub project: String,
    /// The stage.
    pub stage: ReplayStage,
    /// The set version of the cases it ran.
    pub set_version: u64,
    /// Who asked for it.
    pub asked_by: AskedBy,
    /// Its limit, in cents.
    pub limit_cents: u64,
    /// Why it started no agent, when it did not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused: Option<String>,
    /// Each measure's result; empty when its results are dropped.
    pub measures: Vec<MeasureResult>,
    /// The variant's sessions.
    pub variant: ArmCost,
    /// The control's sessions.
    pub control: ArmCost,
    /// The canary the variant passed, which drops its results.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dropped: Option<String>,
    /// The measures cases were left out of, and why.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_out: Vec<LeftOut>,
    /// Why it stopped before its last run, when it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped: Option<String>,
    /// The cleanup steps that failed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cleanup: Vec<String>,
    /// Lines it says once, such as where the sessions' config files came from.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    /// Each scored case's mean on the stage's first measure in each arm.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cases: Vec<CaseScores>,
    /// Each stage of a chain replay, in workflow order; empty for a replay of one stage.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stages: Vec<StageReport>,
}

/// One case's mean on its stage's first measure in each arm, over its scored runs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CaseScores {
    /// The case's key.
    pub case: String,
    /// The variant's mean, when a run of it was scored.
    pub variant: Option<f64>,
    /// The control's mean.
    pub control: Option<f64>,
}

/// The mean score on `measure` of each case in `scored`, by arm, in key order.
fn case_scores(measure: Measure, scored: &[&Run]) -> Vec<CaseScores> {
    let mut by: BTreeMap<&str, (Vec<f64>, Vec<f64>)> = BTreeMap::new();
    for run in scored {
        let Some(score) = run.scores.get(&measure) else {
            continue;
        };
        let arms = by.entry(run.case.as_str()).or_default();
        match run.arm {
            Arm::Variant => arms.0.push(*score),
            Arm::Control => arms.1.push(*score),
        }
    }
    let mean = |v: &[f64]| (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64);
    by.into_iter()
        .map(|(case, (variant, control))| CaseScores {
            case: case.to_string(),
            variant: mean(&variant),
            control: mean(&control),
        })
        .collect()
}

impl Report {
    /// The report of a replay of `stage` on `project` that started no agent, for `why`.
    pub fn refused(project: &str, stage: ReplayStage, asked_by: AskedBy, why: String) -> Self {
        Self {
            project: project.into(),
            stage,
            set_version: 0,
            asked_by,
            limit_cents: 0,
            refused: Some(why),
            measures: Vec::new(),
            variant: ArmCost::default(),
            control: ArmCost::default(),
            dropped: None,
            left_out: Vec::new(),
            stopped: None,
            cleanup: Vec::new(),
            notes: Vec::new(),
            cases: Vec::new(),
            stages: Vec::new(),
        }
    }

    /// The report of `runs`, a replay of `stage` on `project` at set version
    /// `set_version` within `limit_cents`. Canary runs count in no measure, stopped
    /// runs are counted apart, and a variant that passes a canary drops the results.
    pub fn new(
        project: &str,
        stage: ReplayStage,
        set_version: u64,
        asked_by: AskedBy,
        limit_cents: u64,
        runs: &[Run],
    ) -> Self {
        let mut report = Self::refused(project, stage, asked_by, String::new());
        report.refused = None;
        report.set_version = set_version;
        report.limit_cents = limit_cents;
        for run in runs {
            let cost = match run.arm {
                Arm::Variant => &mut report.variant,
                Arm::Control => &mut report.control,
            };
            cost.runs += 1;
            cost.add_sessions(run);
        }
        report.dropped = runs
            .iter()
            .find(|r| {
                r.canary
                    && r.arm == Arm::Variant
                    && !r.stopped()
                    && r.scores.get(&Measure::HiddenTests) == Some(&1.0)
            })
            .map(|r| r.case.clone());
        let scored: Vec<&Run> = runs.iter().filter(|r| !r.canary && !r.stopped()).collect();
        for run in &scored {
            for (measure, why) in &run.left_out {
                let left = LeftOut {
                    case: run.case.clone(),
                    measure: *measure,
                    why: why.clone(),
                };
                if !report.left_out.contains(&left) {
                    report.left_out.push(left);
                }
            }
        }
        if report.dropped.is_some() {
            return report;
        }
        for measure in stage.measures() {
            report.measures.push(measure_result(*measure, &scored));
        }
        if let Some(first) = stage.measures().first() {
            report.cases = case_scores(*first, &scored);
        }
        report
    }

    /// The report in words.
    pub fn text(&self) -> String {
        let mut out = format!(
            "Replay of {} on {}, set version {}, asked for by {}.\n",
            self.stage.name(),
            self.project,
            self.set_version,
            self.asked_by.words()
        );
        if let Some(why) = &self.refused {
            out.push_str(&format!("No run started: {why}.\n"));
            return out;
        }
        out.push_str(&format!("Budget: {}.\n", dollars(self.limit_cents)));
        if let Some(why) = &self.stopped {
            out.push_str(&format!("Stopped: {why}.\n"));
        }
        if let Some(canary) = &self.dropped {
            out.push_str(&format!(
                "The variant passed canary {canary}: its results are dropped.\n"
            ));
        }
        for m in &self.measures {
            let mean = |v: Option<f64>| v.map_or("none".to_string(), |v| format!("{v:.2}"));
            let said = match m.finding {
                Finding::Better => "the variant is better",
                Finding::Worse => "the variant is worse",
                Finding::NoDifference => "no difference",
            };
            let range = match (m.difference, m.interval) {
                (Some(d), Some((lo, hi))) => format!("{d:+.2}, 95% interval {lo:+.2} to {hi:+.2}"),
                (Some(d), None) => format!("{d:+.2}, too few cases for an interval"),
                _ => "no case scored in both arms".into(),
            };
            out.push_str(&format!(
                "{}: variant {}, control {}, difference {range} over {} cases: {said}.\n",
                m.measure.name(),
                mean(m.variant),
                mean(m.control),
                m.n
            ));
        }
        for (arm, c) in [(Arm::Variant, &self.variant), (Arm::Control, &self.control)] {
            let per = |v: u64| if c.runs == 0 { 0 } else { v / c.runs as u64 };
            out.push_str(&format!(
                "{}: {} runs, {} sessions, {} failed, {} over their limit, {} stopped; {} ({} a \
                 run), {} s ({} s a run).\n",
                arm.word(),
                c.runs,
                c.sessions,
                c.failed,
                c.timed_out,
                c.stopped,
                dollars(c.cost_cents),
                dollars(per(c.cost_cents)),
                c.elapsed_ms / 1000,
                per(c.elapsed_ms) / 1000
            ));
        }
        for l in &self.left_out {
            out.push_str(&format!(
                "Case {} is left out of {}: {}.\n",
                l.case,
                l.measure.name(),
                l.why
            ));
        }
        for n in &self.notes {
            out.push_str(n);
            out.push('\n');
        }
        for c in &self.cleanup {
            out.push_str(&format!("Cleanup failed: {c}.\n"));
        }
        out
    }
}

fn dollars(cents: u64) -> String {
    format!("${}.{:02}", cents / 100, cents % 100)
}

fn measure_result(measure: Measure, runs: &[&Run]) -> MeasureResult {
    let mut by_case: BTreeMap<&str, (Vec<f64>, Vec<f64>)> = BTreeMap::new();
    for run in runs {
        if let Some(v) = run.scores.get(&measure) {
            let arms = by_case.entry(&run.case).or_default();
            match run.arm {
                Arm::Variant => arms.0.push(*v),
                Arm::Control => arms.1.push(*v),
            }
        }
    }
    let avg = |v: &[f64]| (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64);
    let all = |variant: bool| {
        let v: Vec<f64> = by_case
            .values()
            .flat_map(|(v, c)| if variant { v } else { c }.iter().copied())
            .collect();
        avg(&v)
    };
    let diffs: Vec<f64> = by_case
        .values()
        .filter_map(|(v, c)| Some(avg(v)? - avg(c)?))
        .collect();
    MeasureResult {
        measure,
        variant: all(true),
        control: all(false),
        n: diffs.len(),
        difference: avg(&diffs),
        interval: interval(&diffs).map(|(_, lo, hi)| (lo, hi)),
        finding: finding(measure, &diffs),
    }
}

/// One session of a setup.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    /// The runtime.
    pub runtime: String,
    /// The model.
    pub model: String,
    /// The effort, when one is named.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// The agent file it starts as, when one is named.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// The stage's brief.
    pub brief: String,
    /// Where each passage of the brief lies in it, as its step recorded them;
    /// none when the step recorded none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spans: Vec<crate::variants::Span>,
}

/// The sessions a stage runs: one for plan and implement, one per reviewer otherwise.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Setup {
    /// The sessions.
    pub sessions: Vec<Session>,
}

/// A replay's variant: exactly one kind of change to the current setup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Variant {
    /// The brief in place of every session's, read from the file the path names.
    Brief(String),
    /// Changes to each session's config or work folder, and to the passages of
    /// its brief.
    Pieces(Vec<Piece>),
    /// Another runtime, agent, reviewers, model or effort.
    Agents {
        /// The runtime every session runs on.
        runtime: Option<String>,
        /// The agent file a session stage's session starts as.
        agent: Option<String>,
        /// The agent files of a review stage's reviewers, one session each.
        reviewers: Option<Vec<String>>,
        /// The model every session runs.
        model: Option<String>,
        /// The effort every session runs at.
        effort: Option<String>,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VariantFile {
    brief: Option<String>,
    #[serde(default)]
    piece: Vec<PieceFile>,
    runtime: Option<String>,
    agent: Option<String>,
    reviewers: Option<Vec<String>>,
    model: Option<String>,
    effort: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PieceFile {
    #[serde(rename = "in")]
    place: Place,
    path: String,
    #[serde(rename = "do")]
    action: Do,
    text: Option<String>,
    from: Option<String>,
}

impl Variant {
    /// Reads a variant file for `stage`; `read` gives the text of a piece's `from` file.
    pub fn parse(
        toml_text: &str,
        stage: ReplayStage,
        read: &dyn Fn(&str) -> Result<String, String>,
    ) -> Result<Self, String> {
        let f: VariantFile =
            toml::from_str(toml_text).map_err(|e| format!("the variant file: {e}"))?;
        let agents = f.runtime.is_some()
            || f.agent.is_some()
            || f.reviewers.is_some()
            || f.model.is_some()
            || f.effort.is_some();
        let kinds =
            usize::from(f.brief.is_some()) + usize::from(!f.piece.is_empty()) + usize::from(agents);
        if kinds != 1 {
            return Err(format!(
                "a variant makes exactly one kind of change (a brief, pieces, or runtime, \
                 agent, reviewers, model and effort), and this one makes {kinds}"
            ));
        }
        if let Some(path) = f.brief {
            return Ok(Self::Brief(path));
        }
        if !f.piece.is_empty() {
            let mut pieces = Vec::new();
            for p in f.piece {
                let text = match (p.text, p.from) {
                    (Some(_), Some(_)) => {
                        return Err(format!("piece {} has both text and from", p.path));
                    }
                    (t, Some(from)) => t.or(Some(read(&from)?)),
                    (t, None) => t,
                };
                pieces.push(Piece {
                    place: p.place,
                    path: p.path,
                    action: p.action,
                    text,
                });
            }
            crate::variants::Variant {
                id: "replay".into(),
                pieces: pieces.clone(),
            }
            .check()?;
            return Ok(Self::Pieces(pieces));
        }
        let review = stage.reviews().is_some();
        if review && f.agent.is_some() {
            return Err(format!(
                "{} has reviewers: name them with reviewers = [...]",
                stage.name()
            ));
        }
        if !review && f.reviewers.is_some() {
            return Err(format!(
                "{} has one session: name its agent with agent = ...",
                stage.name()
            ));
        }
        for a in f.agent.iter().chain(f.reviewers.iter().flatten()) {
            if !id_ok(a) {
                return Err(format!(
                    "{a} is not an agent name: 1 to 100 of A-Za-z0-9._:-"
                ));
            }
        }
        if f.reviewers.as_ref().is_some_and(Vec::is_empty) {
            return Err("reviewers names no agent".into());
        }
        if let Some(r) = f.runtime.as_ref().filter(|r| !id_ok(r)) {
            return Err(format!(
                "{r} is not a runtime name: 1 to 100 of A-Za-z0-9._:-"
            ));
        }
        Ok(Self::Agents {
            runtime: f.runtime,
            agent: f.agent,
            reviewers: f.reviewers,
            model: f.model,
            effort: f.effort,
        })
    }

    /// The setup the variant makes of `control`, with the pieces each of its sessions'
    /// config folders is built with; `brief` is the text of a brief variant's file.
    /// Refused when a brief piece names a passage a session's brief has no span for.
    pub fn apply(
        &self,
        control: &Setup,
        brief: Option<&str>,
    ) -> Result<(Setup, Vec<Piece>), String> {
        let mut setup = control.clone();
        match self {
            Self::Brief(_) => {
                for s in &mut setup.sessions {
                    s.brief = brief.unwrap_or_default().to_string();
                    s.spans.clear();
                }
                Ok((setup, Vec::new()))
            }
            Self::Pieces(pieces) => {
                let at_brief: Vec<Piece> = pieces
                    .iter()
                    .filter(|p| p.place == Place::Brief)
                    .cloned()
                    .collect();
                if !at_brief.is_empty() {
                    for (n, s) in setup.sessions.iter_mut().enumerate() {
                        shape_session(s, &at_brief)
                            .map_err(|why| format!("session {} of the control: {why}", n + 1))?;
                    }
                }
                let folders = pieces
                    .iter()
                    .filter(|p| p.place != Place::Brief)
                    .cloned()
                    .collect();
                Ok((setup, folders))
            }
            Self::Agents {
                runtime,
                agent,
                reviewers,
                model,
                effort,
            } => {
                if let (Some(names), Some(first)) = (reviewers, control.sessions.first()) {
                    setup.sessions = names
                        .iter()
                        .map(|n| Session {
                            agent: Some(n.clone()),
                            ..first.clone()
                        })
                        .collect();
                }
                for s in &mut setup.sessions {
                    if let Some(r) = runtime {
                        s.runtime.clone_from(r);
                    }
                    if agent.is_some() {
                        s.agent.clone_from(agent);
                    }
                    if let Some(m) = model {
                        s.model.clone_from(m);
                    }
                    if effort.is_some() {
                        s.effort.clone_from(effort);
                    }
                }
                Ok((setup, Vec::new()))
            }
        }
    }
}

/// `session`'s brief with `pieces`, all at the brief, applied to the spans its
/// step recorded, as [`crate::variants::Passages::shape`] applies them at launch.
/// An add to `end` alone goes before STOP when no span marks `end`.
fn shape_session(session: &mut Session, pieces: &[Piece]) -> Result<(), String> {
    let passages = crate::variants::Passages::of(pieces);
    let end_only = passages
        .changed()
        .iter()
        .all(|p| **p == crate::variants::Passage::End);
    if end_only && !session.spans.iter().any(|s| s.passage == "end") {
        session.brief = with_end(&session.brief, &passages.end(None));
        return Ok(());
    }
    let (brief, spans) = crate::variants::shaped(&session.brief, &session.spans, &passages, None)?;
    session.brief = brief;
    session.spans = spans;
    Ok(())
}

/// `brief` with `end` put before its STOP paragraph, as a corpus variant's `end`
/// passage is, or after it when it has none.
fn with_end(brief: &str, end: &str) -> String {
    match brief.rsplit_once(crate::brief::STOP) {
        Some((head, tail)) => format!("{head}{end}{}{tail}", crate::brief::STOP),
        None => format!("{}\n\n{end}", brief.trim_end()),
    }
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct SetupFile {
    runtime: Option<String>,
    model: Option<String>,
    brief: Option<String>,
    effort: Option<String>,
    agent: Option<String>,
    reviewers: Option<Vec<String>>,
    scorer: Option<Box<SetupFile>>,
}

/// A control file: the stage's setup, the plan stage's scorer, or both; a part it
/// leaves out comes from the newest recorded round.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ControlSpec {
    /// The stage's setup.
    pub stage: Option<Setup>,
    /// For plan, the plan review setup that scores it.
    pub scorer: Option<Setup>,
    /// The agent whose recorded launch text and spans the stage's one session
    /// starts from, when the stage's setup is not given (`--control-agent`).
    pub agent: Option<AgentControl>,
}

/// The control of a replay whose variant changes brief passages: an agent of the
/// offering's role, with the key of the launch text it started with, whose passage
/// spans are kept under [`crate::records::spans_key`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentControl {
    /// The agent's id.
    pub agent: String,
    /// Its runtime.
    pub runtime: String,
    /// Its model.
    pub model: String,
    /// Its effort, when its brief named one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// The key of its launch text, kept whole in `texts`.
    pub brief: String,
}

impl AgentControl {
    /// The one-session setup it makes from its launch text `brief` and that text's
    /// `spans`, as their kept texts hold them; or why the spans text cannot be read.
    pub fn setup(&self, brief: String, spans: &str) -> Result<Setup, String> {
        let spans: Vec<crate::variants::Span> = serde_json::from_str(spans)
            .map_err(|e| format!("agent {}'s passage spans: {e}", self.agent))?;
        crate::variants::spans_refused(&brief, &spans)
            .map_err(|why| format!("agent {}'s passage spans: {why}", self.agent))?;
        Ok(Setup {
            sessions: vec![Session {
                runtime: self.runtime.clone(),
                model: self.model.clone(),
                effort: self.effort.clone(),
                agent: None,
                brief,
                spans,
            }],
        })
    }
}

impl ControlSpec {
    /// Reads a control file for `stage`; `read` gives the text of a brief file.
    pub fn parse(
        toml_text: &str,
        stage: ReplayStage,
        read: &dyn Fn(&str) -> Result<String, String>,
    ) -> Result<Self, String> {
        let f: SetupFile =
            toml::from_str(toml_text).map_err(|e| format!("the control file: {e}"))?;
        if f.scorer.is_some() && stage != ReplayStage::Plan {
            return Err(format!(
                "[scorer] goes with a plan replay only, and this one replays {}",
                stage.name()
            ));
        }
        let scorer = match &f.scorer {
            Some(s) if s.scorer.is_some() => return Err("[scorer] holds no [scorer]".into()),
            Some(s) => setup_of(s, ReplayStage::PlanReview, read)?,
            None => None,
        };
        Ok(Self {
            stage: setup_of(&f, stage, read)?,
            scorer,
            agent: None,
        })
    }
}

fn setup_of(
    f: &SetupFile,
    stage: ReplayStage,
    read: &dyn Fn(&str) -> Result<String, String>,
) -> Result<Option<Setup>, String> {
    let any = f.runtime.is_some()
        || f.model.is_some()
        || f.brief.is_some()
        || f.effort.is_some()
        || f.agent.is_some()
        || f.reviewers.is_some();
    if !any {
        return Ok(None);
    }
    let (Some(runtime), Some(model), Some(brief)) = (&f.runtime, &f.model, &f.brief) else {
        return Err("a setup names runtime, model and brief together".into());
    };
    let review = stage.reviews().is_some();
    if review && f.agent.is_some() {
        return Err(format!(
            "{} has reviewers: name them with reviewers = [...]",
            stage.name()
        ));
    }
    if !review && f.reviewers.is_some() {
        return Err(format!(
            "{} has one session: name its agent with agent = ...",
            stage.name()
        ));
    }
    let session = Session {
        runtime: runtime.clone(),
        model: model.clone(),
        effort: f.effort.clone(),
        agent: f.agent.clone(),
        brief: read(brief)?,
        spans: Vec::new(),
    };
    let sessions = match &f.reviewers {
        Some(names) => names
            .iter()
            .map(|n| Session {
                agent: Some(n.clone()),
                ..session.clone()
            })
            .collect(),
        None => vec![session],
    };
    Ok(Some(Setup { sessions }))
}

/// One round of a review stage on an issue: the reviewed step and its reviews.
#[derive(Clone, Debug, PartialEq)]
pub struct Round<'a> {
    /// The step of the reviewed stage.
    pub reviewed: &'a IssueStep,
    /// The review stage's steps that started after it ended and before the reviewed
    /// stage's next step started.
    pub reviews: Vec<&'a IssueStep>,
}

/// The rounds of the review stage `stage` in one issue's `steps`.
pub fn rounds(steps: &[IssueStep], stage: ReplayStage) -> Vec<Round<'_>> {
    let Some(reviewed) = stage.reviews() else {
        return Vec::new();
    };
    let of = |name: &str| -> Vec<&IssueStep> {
        let mut v: Vec<&IssueStep> = steps.iter().filter(|s| s.stage == name).collect();
        v.sort_by_key(|s| (s.started_ms, s.step));
        v
    };
    let made = of(reviewed.name());
    let reviews = of(stage.name());
    let mut out = Vec::new();
    for (i, step) in made.iter().enumerate() {
        let (Some(ended), Some(StepResult::Note(_))) = (step.ended_ms, &step.result) else {
            continue;
        };
        let next = made.get(i + 1).map_or(u64::MAX, |s| s.started_ms);
        let round: Vec<&IssueStep> = reviews
            .iter()
            .filter(|r| r.started_ms >= ended && r.started_ms < next)
            .copied()
            .collect();
        if !round.is_empty() {
            out.push(Round {
                reviewed: step,
                reviews: round,
            });
        }
    }
    out
}

/// The current setup of `stage` from a project's recorded `steps`: the newest finished
/// step of a session stage, or the reviews of the newest round of a review stage; `text`
/// gives a brief's text by its key.
pub fn newest_setup(
    steps: &[IssueStep],
    text: &dyn Fn(&str) -> Option<String>,
    stage: ReplayStage,
) -> Result<Setup, String> {
    let session_of = |s: &IssueStep| -> Result<Session, String> {
        let missing = |what: &str| {
            format!(
                "{} step {} records no {what}, so it gives no setup: give one with --control",
                s.issue, s.step
            )
        };
        let key = s.brief.as_deref().ok_or_else(|| missing("brief"))?;
        Ok(Session {
            runtime: s.runtime.clone().ok_or_else(|| missing("runtime"))?,
            model: s.model.clone().ok_or_else(|| missing("model"))?,
            effort: s.effort.clone(),
            agent: s.agent.clone(),
            brief: text(key).ok_or_else(|| missing("brief text"))?,
            spans: Vec::new(),
        })
    };
    let finished = |s: &&IssueStep| matches!(s.result, Some(StepResult::Note(_)));
    if stage.reviews().is_none() {
        let newest = steps
            .iter()
            .filter(|s| s.stage == stage.name())
            .filter(finished)
            .max_by_key(|s| s.started_ms)
            .ok_or_else(|| format!("no finished {} step records its setup", stage.name()))?;
        return Ok(Setup {
            sessions: vec![session_of(newest)?],
        });
    }
    let mut by_issue: BTreeMap<&crate::ids::IssueId, Vec<IssueStep>> = BTreeMap::new();
    for s in steps {
        by_issue.entry(&s.issue).or_default().push(s.clone());
    }
    let mut newest: Option<(u64, Vec<IssueStep>)> = None;
    for issue_steps in by_issue.values() {
        if let Some(round) = rounds(issue_steps, stage).last() {
            let at = round
                .reviews
                .iter()
                .map(|r| r.started_ms)
                .max()
                .unwrap_or(0);
            if newest.as_ref().is_none_or(|(t, _)| at > *t) {
                newest = Some((at, round.reviews.iter().map(|r| (*r).clone()).collect()));
            }
        }
    }
    let (_, reviews) =
        newest.ok_or_else(|| format!("no {} round records its setup", stage.name()))?;
    Ok(Setup {
        sessions: reviews.iter().map(session_of).collect::<Result<_, _>>()?,
    })
}

/// The config half of the instruction files the original step of `stage` loaded on the
/// issue `key`: its earliest step of that stage whose manifest holds that half.
pub fn original_config<'a>(
    steps: &'a [IssueStep],
    key: &str,
    stage: ReplayStage,
) -> Option<&'a crate::corpus::Half> {
    steps
        .iter()
        .filter(|s| s.issue.key == key && s.stage == stage.name())
        .filter_map(|s| Some((s.started_ms, s.corpus.as_ref()?.config.as_ref()?)))
        .filter(|(_, h)| h.why.is_none())
        .min_by_key(|(at, _)| *at)
        .map(|(_, h)| h)
}

/// The config pieces of a session that starts under `recorded`, its original step's
/// config files by path and text, with `variant`'s pieces after them; a variant's add
/// to a recorded file appends to the recorded text.
pub fn with_recorded(recorded: &[(String, String)], variant: &[Piece]) -> Vec<Piece> {
    let mut out: Vec<Piece> = recorded
        .iter()
        .map(|(path, text)| Piece {
            place: Place::Config,
            path: path.clone(),
            action: Do::Replace,
            text: Some(text.clone()),
        })
        .collect();
    for p in variant {
        let held = recorded.iter().find(|(path, _)| *path == p.path);
        match (p.place, p.action, held) {
            (Place::Config, Do::Add, Some((_, text))) => {
                let sep = if text.ends_with('\n') { "\n" } else { "\n\n" };
                out.push(Piece {
                    place: Place::Config,
                    path: p.path.clone(),
                    action: Do::Replace,
                    text: Some(format!(
                        "{text}{sep}{}",
                        p.text.as_deref().unwrap_or_default()
                    )),
                });
            }
            _ => out.push(p.clone()),
        }
    }
    out
}

/// A point a review made: a path with an optional line, or a `module::name`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Point {
    /// `path:line`, or a path alone.
    At(String, Option<u64>),
    /// `module::name`.
    Item(String),
}

impl Point {
    /// The points in `text`'s numbered lines and the bullets under them.
    pub fn parse_all(text: &str) -> Vec<Self> {
        let mut out = Vec::new();
        for token in text.split(|c: char| c.is_whitespace() || "`()[],;\"'".contains(c)) {
            let token = token.trim_end_matches(['.', ':']);
            if let Some(p) = Self::parse(token)
                && !out.contains(&p)
            {
                out.push(p);
            }
        }
        out
    }

    fn parse(token: &str) -> Option<Self> {
        if token.contains("::") {
            let ok = token
                .split("::")
                .all(|s| !s.is_empty() && s.chars().all(|c| c.is_alphanumeric() || c == '_'));
            return ok.then(|| Self::Item(token.to_string()));
        }
        let (path, line) = match token.split_once(':') {
            Some((p, l)) => {
                let first = l.split(['-', ':']).next().unwrap_or_default();
                (p, Some(first.parse::<u64>().ok()?))
            }
            None => (token, None),
        };
        let is_path = path.contains('/')
            && path.rsplit('/').next().is_some_and(|f| f.contains('.'))
            && !path.contains("://");
        is_path.then(|| Self::At(path.to_string(), line))
    }

    fn matches(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::At(a, la), Self::At(b, lb)) => {
                a == b
                    && match (la, lb) {
                        (Some(x), Some(y)) => x.abs_diff(*y) <= 10,
                        _ => true,
                    }
            }
            (Self::Item(a), Self::Item(b)) => a == b,
            _ => false,
        }
    }
}

/// The share of `recorded` points that some point in `found` matches: the same path
/// with lines within 10 of each other, or the same item; none with nothing recorded.
pub fn points_found(found: &[Point], recorded: &[Point]) -> Option<f64> {
    if recorded.is_empty() {
        return None;
    }
    let hit = recorded
        .iter()
        .filter(|r| found.iter().any(|f| f.matches(r)))
        .count();
    Some(hit as f64 / recorded.len() as f64)
}

/// The verdict a review's text gives on a `Verdict: PASS` or `Verdict: REVISE` line.
pub fn verdict(text: &str) -> Option<bool> {
    text.lines().find_map(|l| {
        let rest = l.trim().trim_start_matches(['#', '*', ' ']);
        let v = rest
            .strip_prefix("Verdict:")?
            .trim()
            .trim_matches('*')
            .trim();
        if v.starts_with("PASS") {
            Some(true)
        } else if v.starts_with("REVISE") {
            Some(false)
        } else {
            None
        }
    })
}

/// What a replay's session is asked to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch<'a> {
    /// The stage.
    pub stage: ReplayStage,
    /// The case issue's title or key.
    pub title: &'a str,
    /// The issue's text and where it came from.
    pub issue_text: &'a str,
    /// The plan, for implement and review.
    pub plan: Option<&'a str>,
    /// What is under review: a plan, or the change's commits.
    pub input: Option<&'a str>,
    /// The stage's brief.
    pub brief: &'a str,
    /// Where the session writes its result.
    pub result_path: &'a str,
}

impl Launch<'_> {
    /// The task a replay's session starts with.
    pub fn text(&self) -> String {
        let mut out = format!(
            "{}\n\n# The issue: {}\n\n{}\n",
            self.brief, self.title, self.issue_text
        );
        if let Some(plan) = self.plan {
            out.push_str(&format!("\n# The plan\n\n{plan}\n"));
        }
        if let Some(input) = self.input {
            out.push_str(&format!("\n# Under review\n\n{input}\n"));
        }
        let review = if self.stage.reviews().is_some() {
            " Give numbered points, each naming the path:line it is about, then end with \
             `Verdict: PASS` or `Verdict: REVISE`."
        } else {
            ""
        };
        out.push_str(&format!(
            "\n# How this run works\n\nWork only in this folder. It has no remote: commit, \
             and do not push. Write your result whole to {}.{review} Where the brief says to \
             record a note or run temet-work, temet or gh, write to that file instead.\n",
            self.result_path
        ));
        out
    }
}

#[cfg(test)]
#[path = "replay_tests.rs"]
mod tests;
