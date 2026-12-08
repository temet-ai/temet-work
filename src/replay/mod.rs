//! `temet-work replay`: runs one stage of a project's eval cases with a variant beside the
//! current setup, each session a step on a daemon of the replay's own, and scores both
//! arms in this process ([`temet_work_core::replay`]).

#[cfg(all(
    feature = "store-postgres",
    feature = "store-jsonl",
    feature = "runner",
    feature = "harness"
))]
pub mod live;
pub mod lock;
pub mod work;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use temet_work_core::cases::{Case, CaseWhole};
use temet_work_core::ids::{IssueId, MachineId, ProjectId};
use temet_work_core::model::{IssueStep, StepKind, StepRef, StepResult};
use temet_work_core::replay::{
    Arm, AskedBy, Budget, CaseRef, ControlSpec, Launch as Task, Measure, Outcome, Planned, Point,
    ReplayStage, Report, Run, Session as SetupSession, SessionEnd, Setup, Variant, newest_setup,
    points_found, rounds, schedule, verdict,
};
use temet_work_core::variants::Piece;
use temet_work_core::{Command, Reply};

/// The project the replay's daemon keeps the case issues under.
pub const PROJECT: &str = "replay";

/// What a replay reads from the live daemon: cases only through the person's read.
pub trait Source {
    /// The project's finished cases, the holdout's too when `holdout`.
    fn cases(&mut self, project: &ProjectId, holdout: bool) -> Result<Vec<Case>, String>;
    /// One case whole.
    fn case(&mut self, project: &ProjectId, key: &str, holdout: bool) -> Result<CaseWhole, String>;
    /// The project's recorded steps.
    fn steps(&mut self, project: &ProjectId) -> Result<Vec<IssueStep>, String>;
    /// A text the project keeps, by its key.
    fn text(&mut self, project: &ProjectId, key: &str) -> Result<Option<String>, String>;
}

/// The daemon a replay records its steps on: in this process for tests, a `temet-workd`
/// of its own for `temet-work replay`.
pub trait ReplayDaemon {
    /// Starts it, holding the case issues, each `(key, title, text)`.
    fn start(&mut self, issues: &[(String, String, String)]) -> Result<(), String>;
    /// Sends a person's command.
    fn send(&mut self, command: Command) -> Result<Reply, String>;
    /// Where a session reaches it, for `TEMET_WORK_SOCKET`; none in process.
    fn socket(&self) -> Option<PathBuf>;
    /// Stops it and removes what it made; each step that failed, in words.
    fn stop(&mut self) -> Vec<String>;
}

/// Where a session is, as its runner sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// It works.
    Working,
    /// It waits for input.
    Idle,
    /// Its program has ended.
    Ended,
}

/// One running session of a replay.
pub trait Session {
    /// Where it is now.
    fn state(&mut self) -> State;
    /// What it has cost so far, in cents, when its runtime says.
    fn cost_cents(&mut self) -> Option<u64>;
    /// The model calls it has made and those that read nothing from the prompt cache,
    /// from the last reading taken of it; both 0 before one.
    fn requests(&self) -> (u64, u64) {
        (0, 0)
    }
    /// Stops it and its terminal.
    fn stop(&mut self) -> Result<(), String>;
}

/// What one session is started with.
#[derive(Clone, Debug)]
pub struct Launch {
    /// The case's key.
    pub case: String,
    /// Its arm.
    pub arm: Arm,
    /// The run's number among the case's runs of that arm.
    pub n: u32,
    /// The session's place in its run, from 0.
    pub item: usize,
    /// Its stage, which names its role.
    pub stage: ReplayStage,
    /// Its runtime, model, effort, agent and brief.
    pub setup: SetupSession,
    /// The pieces its config folder is built with: its original step's config files,
    /// when recorded, then the variant's; none for a control with no record.
    pub pieces: Vec<Piece>,
    /// Every path its original step's config record names, kept text or not, when the
    /// session replays that step: its folder then holds no other instruction file.
    pub recorded: Option<Vec<String>>,
    /// The task it starts with.
    pub task: String,
    /// Its work folder.
    pub folder: PathBuf,
    /// The file it writes its result to.
    pub result: PathBuf,
    /// Its environment: each variable to set, an empty value set empty.
    pub env: Vec<(String, String)>,
}

/// Starts a replay's sessions.
pub trait Sessions {
    /// Starts one.
    fn start(&mut self, launch: &Launch) -> Result<Box<dyn Session>, String>;
}

/// Starts every child process a replay makes.
pub trait Spawner: Send + Sync {
    /// Starts `command`.
    fn spawn(&self, command: &mut std::process::Command) -> std::io::Result<std::process::Child>;
}

/// The operating system's own [`Spawner`].
pub struct Os;

impl Spawner for Os {
    fn spawn(&self, command: &mut std::process::Command) -> std::io::Result<std::process::Child> {
        command.spawn()
    }
}

/// What a replay is asked to do.
pub struct Opts {
    /// The project whose cases it runs.
    pub project: ProjectId,
    /// Whether it runs the holdout's cases in place of the working set's.
    pub holdout: bool,
    /// The stage.
    pub stage: ReplayStage,
    /// The variant.
    pub variant: Variant,
    /// The text of a brief variant's file.
    pub variant_brief: Option<String>,
    /// The control file's setups.
    pub control: ControlSpec,
    /// Runs of each arm per case.
    pub runs: u32,
    /// The highest set version to take cases from; the highest held when none.
    pub set: Option<u64>,
    /// The `--budget` flag, in cents.
    pub budget_cents: u64,
    /// The `replay_budget` setting, in cents.
    pub setting_cents: u64,
    /// Who asked.
    pub asked_by: AskedBy,
    /// How long one session may run; the stage's default when none.
    pub limit: Option<Duration>,
    /// The project's checks command, for implement.
    pub check: Option<String>,
    /// How long the checks may run.
    pub check_limit: Duration,
    /// How long a case's tests may run.
    pub case_limit: Duration,
    /// The folder a replay keeps its run folder in.
    pub state: PathBuf,
    /// The project's checkout, which a run folder's commit is fetched from.
    pub checkout: PathBuf,
    /// The machine the steps run on.
    pub machine: MachineId,
    /// Set when a signal asks the replay to stop.
    pub stop: Arc<AtomicBool>,
    /// How often the driver looks at a session.
    pub tick: Duration,
    /// Starts every child process.
    pub spawner: Arc<dyn Spawner>,
    /// Makes run folders and scores implement runs.
    pub workshop: Arc<dyn work::Workshop>,
}

/// Runs a replay: refused before anything starts while `replay_budget` is 0, else each
/// planned run in turn until they are done, the budget is spent or a signal stops it.
pub fn run(
    opts: &Opts,
    source: &mut dyn Source,
    sessions: &mut dyn Sessions,
    daemon: &mut dyn ReplayDaemon,
) -> Report {
    let project = &opts.project.to_string();
    let limit = match temet_work_core::replay::limit(project, opts.setting_cents, opts.budget_cents)
    {
        Ok(l) => l,
        Err(why) => return Report::refused(project, opts.stage, opts.asked_by.clone(), why),
    };
    let refused = |why: String| Report::refused(project, opts.stage, opts.asked_by.clone(), why);
    let _lock = match lock::take(&opts.state) {
        Ok(l) => l,
        Err(why) => return refused(why),
    };
    let mut replay = match Replay::prepare(opts, source, limit) {
        Ok(r) => r,
        Err(why) => return refused(why),
    };
    let issues: Vec<(String, String, String)> = replay
        .cases
        .iter()
        .map(|w| {
            let title = format!("Case {}", w.case.key);
            (
                w.case.key.clone(),
                title,
                w.text.clone().unwrap_or_default(),
            )
        })
        .collect();
    if let Err(why) = daemon.start(&issues) {
        let mut r = refused(format!("the replay's daemon did not start: {why}"));
        r.cleanup = daemon.stop();
        return r;
    }
    let mut report = replay.all(sessions, daemon);
    report.cleanup.extend(daemon.stop());
    report
}

/// A case's original step's config files: those that kept text, by path and text, and
/// every path the record names.
struct Corpus {
    files: Vec<(String, String)>,
    paths: Vec<String>,
}

struct Replay<'a> {
    opts: &'a Opts,
    limit_cents: u64,
    set_version: u64,
    cases: Vec<CaseWhole>,
    steps: Vec<IssueStep>,
    control: Setup,
    variant: Setup,
    pieces: Vec<Piece>,
    scorer: Option<Setup>,
    started: std::collections::BTreeSet<(String, String)>,
    corpora: std::collections::BTreeMap<String, Corpus>,
    notes: Vec<String>,
    defer_end: bool,
    pending: Option<(IssueId, u32, StepResult)>,
    failures: Vec<String>,
}

impl<'a> Replay<'a> {
    fn prepare(opts: &'a Opts, source: &mut dyn Source, limit_cents: u64) -> Result<Self, String> {
        let stage = opts.stage;
        let listed = source.cases(&opts.project, opts.holdout)?;
        let side = if opts.holdout {
            temet_work_core::cases::Side::Holdout
        } else {
            temet_work_core::cases::Side::Working
        };
        let held = listed.iter().filter_map(|c| c.version).max().unwrap_or(0);
        let set_version = opts.set.unwrap_or(held);
        let mut cases = Vec::new();
        for c in listed.iter().filter(|c| {
            c.side == side && c.finished() && c.version.is_some_and(|v| v <= set_version)
        }) {
            if stage == ReplayStage::Implement && !c.kept() {
                continue;
            }
            if stage != ReplayStage::Implement && c.is_canary() {
                continue;
            }
            cases.push(source.case(&opts.project, &c.key, opts.holdout)?);
        }
        let steps = source.steps(&opts.project)?;
        let mut briefs = std::collections::BTreeMap::new();
        for key in steps.iter().filter_map(|s| s.brief.as_deref()) {
            if !briefs.contains_key(key)
                && let Some(text) = source.text(&opts.project, key)?
            {
                briefs.insert(key.to_string(), text);
            }
        }
        let texts = |key: &str| briefs.get(key).cloned();
        let recorded = |s: ReplayStage| newest_setup(&steps, &texts, s);
        let control = match (&opts.control.stage, &opts.control.agent) {
            (Some(s), _) => s.clone(),
            (None, Some(a)) => {
                let mut kept = |key: &str| -> Result<String, String> {
                    source.text(&opts.project, key)?.ok_or_else(|| {
                        format!(
                            "agent {}'s text {key} is not kept, so it gives no control",
                            a.agent
                        )
                    })
                };
                let brief = kept(&a.brief)?;
                let spans = kept(&temet_work_core::records::spans_key(&a.brief))?;
                a.setup(brief, &spans)?
            }
            (None, None) => recorded(stage)?,
        };
        let scorer = match (stage, &opts.control.scorer) {
            (ReplayStage::Plan, Some(s)) => Some(s.clone()),
            (ReplayStage::Plan, None) => Some(recorded(ReplayStage::PlanReview).map_err(|_| {
                "a plan replay is scored by plan review: no plan-review step records its \
                     setup, so give it as [scorer] in --control"
                    .to_string()
            })?),
            _ => None,
        };
        let (variant, pieces) = opts
            .variant
            .apply(&control, opts.variant_brief.as_deref())
            .map_err(|why| {
                format!(
                    "no case can run the variant, since the control's brief is the newest \
                     recorded {} step's, shared by every case: {why}",
                    stage.name()
                )
            })?;
        let mut corpora = std::collections::BTreeMap::new();
        let mut notes = Vec::new();
        for whole in &cases {
            let key = &whole.case.key;
            let Some(half) = temet_work_core::replay::original_config(&steps, key, stage) else {
                notes.push(format!(
                    "Case {key}: no step recorded the config files its original {} step ran \
                     under, so both arms ran under this machine's config folder.",
                    stage.name()
                ));
                continue;
            };
            let mut files = Vec::new();
            let mut lost = Vec::new();
            for f in &half.files {
                match f.kept.then(|| source.text(&opts.project, &f.key())) {
                    Some(Ok(Some(text))) => files.push((f.path.clone(), text)),
                    _ => lost.push(f.path.clone()),
                }
            }
            if !lost.is_empty() {
                notes.push(format!(
                    "Case {key}: its original step's {} kept no text, so this machine's copy \
                     was used.",
                    lost.join(", ")
                ));
            }
            let paths = half.files.iter().map(|f| f.path.clone()).collect();
            corpora.insert(key.clone(), Corpus { files, paths });
        }
        Ok(Self {
            opts,
            limit_cents,
            set_version,
            cases,
            steps,
            control,
            variant,
            pieces,
            scorer,
            started: Default::default(),
            corpora,
            notes,
            defer_end: false,
            pending: None,
            failures: Vec::new(),
        })
    }

    fn all(&mut self, sessions: &mut dyn Sessions, daemon: &mut dyn ReplayDaemon) -> Report {
        let opts = self.opts;
        let refs: Vec<CaseRef> = self
            .cases
            .iter()
            .map(|w| CaseRef {
                key: w.case.key.clone(),
                canary: w.case.is_canary(),
            })
            .collect();
        let planned = schedule(opts.stage, &refs, opts.runs);
        let mut budget = Budget::new(self.limit_cents);
        let mut runs: Vec<Run> = Vec::new();
        let mut stopped = None;
        for p in &planned {
            if opts.stop.load(Ordering::SeqCst) {
                stopped = Some(format!("a signal stopped it after {} runs", runs.len()));
                break;
            }
            if !budget.may_start() {
                stopped = Some(format!(
                    "it stopped at the budget after {} runs: another as dear as the dearest \
                     would pass {}",
                    runs.len(),
                    dollars(self.limit_cents)
                ));
                break;
            }
            let run = self.one(p, &budget, sessions, daemon);
            budget.add(run.cost_cents());
            let cut = run.stopped();
            runs.push(run);
            if cut {
                stopped = Some(if opts.stop.load(Ordering::SeqCst) {
                    format!("a signal stopped it during run {}", runs.len())
                } else {
                    format!("it stopped at the budget during run {}", runs.len())
                });
                break;
            }
        }
        let mut report = Report::new(
            &opts.project.to_string(),
            opts.stage,
            self.set_version,
            opts.asked_by.clone(),
            self.limit_cents,
            &runs,
        );
        report.stopped = stopped;
        report.cleanup.append(&mut self.failures);
        report.notes.append(&mut self.notes);
        report
    }

    fn setup(&self, arm: Arm) -> (&Setup, Vec<Piece>) {
        match arm {
            Arm::Variant => (&self.variant, self.pieces.clone()),
            Arm::Control => (&self.control, Vec::new()),
        }
    }

    fn one(
        &mut self,
        p: &Planned,
        budget: &Budget,
        sessions: &mut dyn Sessions,
        daemon: &mut dyn ReplayDaemon,
    ) -> Run {
        let mut run = Run {
            case: p.case.clone(),
            canary: p.canary,
            arm: p.arm,
            n: p.n,
            scores: Default::default(),
            left_out: Vec::new(),
            sessions: Vec::new(),
        };
        let Some(whole) = self.cases.iter().find(|w| w.case.key == p.case).cloned() else {
            return run;
        };
        match self.opts.stage {
            ReplayStage::Implement => self.implement(&whole, p, budget, sessions, daemon, &mut run),
            ReplayStage::Plan => self.plan(&whole, p, budget, sessions, daemon, &mut run),
            ReplayStage::PlanReview | ReplayStage::Review => {
                self.review(&whole, p, budget, sessions, daemon, &mut run);
            }
        }
        run
    }

    #[allow(clippy::too_many_arguments)]
    fn session(
        &mut self,
        whole: &CaseWhole,
        p: &Planned,
        item: usize,
        setup: &SetupSession,
        pieces: Vec<Piece>,
        stage: ReplayStage,
        start: &str,
        plan: Option<&str>,
        input: Option<&str>,
        spent: u64,
        sessions: &mut dyn Sessions,
        daemon: &mut dyn ReplayDaemon,
    ) -> (SessionEnd, Option<work::Folder>) {
        let opts = self.opts;
        let failed = |why: String| SessionEnd {
            outcome: Outcome::Failed(why),
            cost_cents: 0,
            elapsed_ms: 0,
            requests: 0,
            full_requests: 0,
        };
        let folder = match opts.workshop.folder(opts, start) {
            Ok(f) => f,
            Err(why) => return (failed(why), None),
        };
        let issue = IssueId::new(PROJECT, &whole.case.key);
        let seat = (stage.reviews().is_some()).then(|| format!("reviewer-{}", item % 100 + 1));
        let again = !self
            .started
            .insert((whole.case.key.clone(), format!("{}{seat:?}", stage.name())));
        let body = serde_json::json!({"replay": {
            "case": whole.case.key, "arm": p.arm.word(), "n": p.n, "item": item,
        }});
        let started = daemon.send(Command::StartStep {
            issue: issue.clone(),
            stage: stage.name().into(),
            seat,
            kind: StepKind::Session,
            machine: opts.machine.clone(),
            body: body.as_object().cloned().unwrap_or_default(),
            again,
            expect: None,
            brief: Some(setup.brief.clone()),
            runtime: Some(setup.runtime.clone()),
            model: Some(setup.model.clone()),
            effort: setup.effort.clone(),
            session: None,
            agent: setup.agent.clone(),
            base: Some(start.to_string()),
        });
        let step = match started {
            Ok(Reply::Steps { steps }) if !steps.is_empty() => steps[0].step,
            Ok(other) => {
                return (
                    failed(format!("the step did not start: {other:?}")),
                    Some(folder),
                );
            }
            Err(why) => {
                return (
                    failed(format!("the step did not start: {why}")),
                    Some(folder),
                );
            }
        };
        let task = Task {
            stage,
            title: &format!("Case {}", whole.case.key),
            issue_text: whole.text.as_deref().unwrap_or_default(),
            plan,
            input,
            brief: &setup.brief,
            result_path: &folder.result.to_string_lossy(),
        }
        .text();
        let recorded = (stage == opts.stage)
            .then(|| self.corpora.get(&whole.case.key))
            .flatten();
        let launch = Launch {
            case: whole.case.key.clone(),
            arm: p.arm,
            n: p.n,
            item,
            stage,
            setup: setup.clone(),
            pieces: recorded.map_or(pieces.clone(), |r| {
                temet_work_core::replay::with_recorded(&r.files, &pieces)
            }),
            recorded: recorded.map(|r| r.paths.clone()),
            task,
            folder: folder.work.clone(),
            result: folder.result.clone(),
            env: folder.env(daemon.socket().as_deref()),
        };
        let end = self.drive(&launch, spent, sessions, daemon, &issue, step);
        (end, Some(folder))
    }

    fn drive(
        &mut self,
        launch: &Launch,
        spent: u64,
        sessions: &mut dyn Sessions,
        daemon: &mut dyn ReplayDaemon,
        issue: &IssueId,
        step: u32,
    ) -> SessionEnd {
        let opts = self.opts;
        let began = Instant::now();
        let limit = opts
            .limit
            .unwrap_or_else(|| Duration::from_millis(opts.stage.default_limit_ms()));
        let budget = Budget {
            limit_cents: self.limit_cents,
            spent_cents: spent,
            dearest_cents: 0,
        };
        let mut cost = 0;
        let mut counts = (0, 0);
        let outcome = match sessions.start(launch) {
            Err(why) => Outcome::Failed(format!("the session did not start: {why}")),
            Ok(mut session) => {
                let mut renewed = Instant::now();
                loop {
                    if let Some(c) = session.cost_cents() {
                        cost = cost.max(c);
                    }
                    let ended = if opts.stop.load(Ordering::SeqCst) || budget.reached(cost) {
                        Some(Outcome::Stopped)
                    } else if began.elapsed() >= limit {
                        Some(Outcome::TimedOut)
                    } else {
                        match session.state() {
                            State::Idle => read_result(&launch.result).map(Outcome::Noted),
                            State::Ended => Some(read_result(&launch.result).map_or_else(
                                || Outcome::Failed("the session ended with no result".into()),
                                Outcome::Noted,
                            )),
                            State::Working => None,
                        }
                    };
                    if let Some(outcome) = ended {
                        counts = session.requests();
                        let _ = session.stop();
                        break outcome;
                    }
                    if renewed.elapsed() >= Duration::from_secs(60) {
                        renewed = Instant::now();
                        let _ = daemon.send(Command::RenewSteps {
                            machine: opts.machine.clone(),
                            steps: vec![StepRef {
                                issue: issue.clone(),
                                step,
                            }],
                        });
                    }
                    std::thread::sleep(opts.tick);
                }
            }
        };
        let note = match &outcome {
            Outcome::Noted(text) => {
                let id = crate::cli::fresh_id().unwrap_or_default();
                let sent = daemon.send(Command::Note {
                    issue: issue.clone(),
                    id: id.clone(),
                    kind: "result".into(),
                    text: text.clone(),
                    replaces: None,
                    step: Some(step),
                });
                sent.ok()
                    .filter(|r| !matches!(r, Reply::Refused { .. }))
                    .map(|_| id)
            }
            _ => None,
        };
        let result = match (&outcome, note) {
            (Outcome::Noted(_), None) => StepResult::Failed("its result could not be noted".into()),
            (o, n) => o.step_result(n.as_deref()),
        };
        if self.defer_end {
            self.pending = Some((issue.clone(), step, result));
        } else {
            self.end_step(daemon, issue.clone(), step, result);
        }
        SessionEnd {
            outcome,
            cost_cents: cost,
            elapsed_ms: u64::try_from(began.elapsed().as_millis()).unwrap_or(u64::MAX),
            requests: counts.0,
            full_requests: counts.1,
        }
    }

    fn end_step(
        &mut self,
        daemon: &mut dyn ReplayDaemon,
        issue: IssueId,
        step: u32,
        result: StepResult,
    ) {
        let what = format!("ending step {step} of {issue}");
        match daemon.send(Command::EndStep {
            issue,
            step,
            result,
            expect: None,
        }) {
            Ok(Reply::Refused { why }) | Err(why) => self.failures.push(format!("{what}: {why}")),
            Ok(_) => {}
        }
    }

    fn implement(
        &mut self,
        whole: &CaseWhole,
        p: &Planned,
        budget: &Budget,
        sessions: &mut dyn Sessions,
        daemon: &mut dyn ReplayDaemon,
        run: &mut Run,
    ) {
        let Some(base) = whole.case.base.clone() else {
            return;
        };
        let (setup, pieces) = self.setup(p.arm);
        let Some(session) = setup.sessions.first().cloned() else {
            return;
        };
        let plan = plan_text(whole);
        self.defer_end = true;
        let (end, folder) = self.session(
            whole,
            p,
            0,
            &session,
            pieces,
            ReplayStage::Implement,
            &base,
            plan.as_deref(),
            None,
            budget.spent_cents,
            sessions,
            daemon,
        );
        self.defer_end = false;
        let pending = self.pending.take();
        let noted = matches!(end.outcome, Outcome::Noted(_));
        let stopped = end.outcome == Outcome::Stopped;
        run.sessions.push(end);
        let mut cut = false;
        match folder {
            None => run.at_worst(ReplayStage::Implement),
            Some(folder) => {
                if !stopped && !noted {
                    run.at_worst(ReplayStage::Implement);
                } else if noted {
                    let machine = self.opts.machine.clone();
                    let mut renewed = Instant::now();
                    let refs: Vec<StepRef> = pending
                        .iter()
                        .map(|(issue, step, _)| StepRef {
                            issue: issue.clone(),
                            step: *step,
                        })
                        .collect();
                    let mut renew = || {
                        if renewed.elapsed() >= Duration::from_secs(60) {
                            renewed = Instant::now();
                            let _ = daemon.send(Command::RenewSteps {
                                machine: machine.clone(),
                                steps: refs.clone(),
                            });
                        }
                    };
                    match self
                        .opts
                        .workshop
                        .score(self.opts, &folder, whole, &mut renew)
                    {
                        work::Scored::Scores(scores, left) => {
                            run.scores = scores;
                            run.left_out = left;
                        }
                        work::Scored::Stopped => {
                            cut = true;
                            if let Some(s) = run.sessions.last_mut() {
                                s.outcome = Outcome::Stopped;
                            }
                        }
                    }
                }
                folder.remove();
            }
        }
        if let Some((issue, step, result)) = pending {
            let result = if cut { StepResult::Stopped(()) } else { result };
            self.end_step(daemon, issue, step, result);
        }
    }

    fn plan(
        &mut self,
        whole: &CaseWhole,
        p: &Planned,
        budget: &Budget,
        sessions: &mut dyn Sessions,
        daemon: &mut dyn ReplayDaemon,
        run: &mut Run,
    ) {
        let Some(base) = whole.case.base.clone() else {
            return;
        };
        let (setup, pieces) = self.setup(p.arm);
        let Some(session) = setup.sessions.first().cloned() else {
            return;
        };
        let (end, folder) = self.session(
            whole,
            p,
            0,
            &session,
            pieces,
            ReplayStage::Plan,
            &base,
            None,
            None,
            budget.spent_cents,
            sessions,
            daemon,
        );
        if let Some(f) = folder {
            f.remove();
        }
        let plan = match &end.outcome {
            Outcome::Noted(text) => Some(text.clone()),
            _ => None,
        };
        let stopped = end.outcome == Outcome::Stopped;
        run.sessions.push(end);
        if stopped {
            return;
        }
        let Some(plan) = plan else {
            run.at_worst(ReplayStage::Plan);
            return;
        };
        let scorer = self.scorer.clone().unwrap_or_default();
        let mut passes = true;
        for (i, reviewer) in scorer.sessions.iter().enumerate() {
            let spent = budget.spent_cents + run.cost_cents();
            let (end, folder) = self.session(
                whole,
                p,
                i + 1,
                reviewer,
                Vec::new(),
                ReplayStage::PlanReview,
                &base,
                None,
                Some(&plan),
                spent,
                sessions,
                daemon,
            );
            if let Some(f) = folder {
                f.remove();
            }
            let said = match &end.outcome {
                Outcome::Noted(text) => verdict(text),
                _ => None,
            };
            let unscored = !matches!(end.outcome, Outcome::Noted(_)) || said.is_none();
            run.sessions.push(end);
            if run.stopped() {
                return;
            }
            if unscored {
                run.left_out.push((
                    Measure::PlanReviewPass,
                    "a plan review session gave no verdict, which is the scorer's fault".into(),
                ));
                return;
            }
            passes &= said == Some(true);
        }
        run.scores
            .insert(Measure::PlanReviewPass, if passes { 1.0 } else { 0.0 });
    }

    fn review(
        &mut self,
        whole: &CaseWhole,
        p: &Planned,
        budget: &Budget,
        sessions: &mut dyn Sessions,
        daemon: &mut dyn ReplayDaemon,
        run: &mut Run,
    ) {
        let stage = self.opts.stage;
        let Some(base) = whole.case.base.clone() else {
            return;
        };
        let issue_steps: Vec<IssueStep> = self
            .steps
            .iter()
            .filter(|s| s.issue.key == whole.case.key)
            .cloned()
            .collect();
        let found = rounds(&issue_steps, stage);
        let first = found.first();
        let note_text = |s: &IssueStep| match &s.result {
            Some(StepResult::Note(id)) => whole
                .notes
                .iter()
                .find(|n| &n.id == id)
                .map(|n| n.text.clone()),
            _ => None,
        };
        let recorded: Vec<Point> = first
            .map(|r| {
                r.reviews
                    .iter()
                    .filter_map(|s| note_text(s))
                    .flat_map(|t| Point::parse_all(&t))
                    .collect()
            })
            .unwrap_or_default();
        let (first_start, first_input) = match stage {
            ReplayStage::PlanReview => (
                Some(base.clone()),
                first.and_then(|r| note_text(r.reviewed)),
            ),
            _ => {
                let bases: std::collections::BTreeSet<String> = first
                    .map(|r| {
                        r.reviews
                            .iter()
                            .filter(|s| s.base_given)
                            .filter_map(|s| s.base.clone())
                            .collect()
                    })
                    .unwrap_or_default();
                let one = (bases.len() == 1)
                    .then(|| bases.into_iter().next())
                    .flatten();
                let input = one
                    .as_ref()
                    .map(|h| format!("The change from {base} to {h}."));
                (one, input)
            }
        };
        let (final_start, final_input) = match stage {
            ReplayStage::PlanReview => (
                Some(base.clone()),
                issue_steps
                    .iter()
                    .filter(|s| s.stage == "plan")
                    .max_by_key(|s| s.started_ms)
                    .and_then(note_text)
                    .or_else(|| plan_text(whole)),
            ),
            _ => (
                whole.case.head.clone(),
                whole
                    .case
                    .head
                    .as_ref()
                    .map(|h| format!("The change from {base} to {h}.")),
            ),
        };
        let (setup, pieces) = self.setup(p.arm);
        let setup = setup.clone();
        let plan = plan_text(whole);
        let mut found_points = Vec::new();
        let mut first_ran = false;
        let mut blocks = None;
        let mut item = 0;
        for (round, start, input) in [(0, first_start, first_input), (1, final_start, final_input)]
        {
            let (Some(start), Some(input)) = (start, input) else {
                continue;
            };
            for reviewer in &setup.sessions {
                let spent = budget.spent_cents + run.cost_cents();
                let (end, folder) = self.session(
                    whole,
                    p,
                    item,
                    reviewer,
                    pieces.clone(),
                    stage,
                    &start,
                    plan.as_deref().filter(|_| stage == ReplayStage::Review),
                    Some(&input),
                    spent,
                    sessions,
                    daemon,
                );
                item += 1;
                if let Some(f) = folder {
                    f.remove();
                }
                let text = match &end.outcome {
                    Outcome::Noted(t) => Some(t.clone()),
                    _ => None,
                };
                run.sessions.push(end);
                if run.stopped() {
                    return;
                }
                match (round, text) {
                    (0, Some(t)) => {
                        first_ran = true;
                        found_points.extend(Point::parse_all(&t));
                    }
                    (0, None) => first_ran = true,
                    (_, Some(t)) => {
                        let revise = verdict(&t) == Some(false);
                        blocks = Some(blocks.unwrap_or(false) || revise);
                    }
                    (_, None) => blocks = Some(blocks.unwrap_or(false)),
                }
            }
        }
        if first_ran {
            match points_found(&found_points, &recorded) {
                Some(share) => {
                    run.scores.insert(Measure::PointsFound, share);
                }
                None => run.left_out.push((
                    Measure::PointsFound,
                    "its first round recorded no points".into(),
                )),
            }
        } else {
            run.left_out.push((
                Measure::PointsFound,
                "no first-round commit or input is recorded for it".into(),
            ));
        }
        if let Some(b) = blocks {
            run.scores
                .insert(Measure::BlocksMerged, if b { 1.0 } else { 0.0 });
        }
        if run
            .sessions
            .iter()
            .any(|s| matches!(s.outcome, Outcome::Failed(_) | Outcome::TimedOut))
        {
            run.at_worst(stage);
        }
    }
}

/// The machine file of a replay's daemon: one project, `replay`, on the local code host
/// and tracker kept under `local`, with its store on `database`, and no group, so its
/// loop starts no agent.
pub fn machine_file(project: &str, local: &Path, database: &str) -> String {
    format!(
        "[store]\ndatabase = {database:?}\n\n[[project]]\nid = {project:?}\nrepo = \"local:{project}\"\npath = {:?}\n",
        local.join(project).join("work").to_string_lossy()
    )
}

fn plan_text(whole: &CaseWhole) -> Option<String> {
    whole.plan.as_ref().map(|p| {
        p.checks
            .iter()
            .enumerate()
            .map(|(i, c)| format!("{}. {}", i + 1, c.done_when))
            .collect::<Vec<_>>()
            .join("\n")
    })
}

fn read_result(path: &Path) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()
        .filter(|t| !t.trim().is_empty())
}

fn dollars(cents: u64) -> String {
    format!("${}.{:02}", cents / 100, cents % 100)
}
