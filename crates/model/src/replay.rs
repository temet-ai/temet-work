//! A replay of one stage of a project's eval cases ([`crate::cases`]) with a variant
//! beside the current setup: what runs and in what order, the budget, the scores,
//! and the report with each measure's paired difference and its 95% interval.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::model::{Role, StepResult};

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

#[cfg(test)]
#[path = "replay_tests.rs"]
mod tests;
