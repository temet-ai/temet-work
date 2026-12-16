//! A replay of one stage of a project's eval cases ([`crate::cases`]) with a variant
//! beside the current setup: what runs and in what order, the budget, the scores,
//! and the report with each measure's paired difference and its 95% interval.

pub use temet_work_model::replay::{
    Arm, ArmCost, AskedBy, CaseScores, Finding, LeftOut, Measure, MeasureResult, Outcome,
    REPLAY_BUDGET, ReplayStage, Report, Run, SessionEnd, StageReport, finding, id_ok, interval,
};

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::model::{IssueStep, StepResult};
use crate::variants::{Do, Piece, Place};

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
