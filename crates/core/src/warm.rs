//! Warm sessions: one for each session stage of a project with `warm` on. It has
//! read the project, and the stage's agents start as forks of it.

use std::collections::BTreeSet;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::flow::{Kind, Stage};
use crate::ids::{AgentId, MachineId, ProjectId};
use crate::launch::{Launch, WarmBrief};
use crate::model::{Account, AgentAccount, Role, Step};
use crate::placement::Checkout;
use crate::settings::{Scope, Value};
use crate::{Effect, Event, Stream, World};

/// The setting that keeps a warm session for each session stage.
pub const WARM: &str = "warm";
/// The setting for how long a warm session is used, in minutes.
pub const WARM_LIFE: &str = "warm_life";
/// The built-in value of [`WARM_LIFE`].
pub const LIFE_MINUTES: u64 = 60;
/// How long a warm session may take to read its project.
pub const READ_WITHIN_MS: u64 = 15 * 60_000;

/// What a warm session is told.
pub const TASK: &str = "\
Read this project and stop. Agents that work on its issues start as forks of this session, so \
read what each of them needs to know about the project.

Read README.md, then AGENTS.md or the instruction file the project keeps in its place, then \
.temet/flow.toml, where they exist, and the documents they name as the ones to read first. Read \
files in this folder only. Write no summary, and end your turn when you have read them.

A fork gets a prompt of its own, which replaces these instructions. It works only in the folder \
that prompt names, where the same files are at the same paths. It reads a file again before it \
relies on it, as the file may have changed.";

const CHANGED: &str =
    "the project or the stage's machine, runtime, account or model changed after it started";

/// A project's session stage.
pub type Key = (ProjectId, String);

/// What a warm session is started as.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Spec {
    pub project: ProjectId,
    pub stage: String,
    pub machine: MachineId,
    pub runtime: String,
    /// None for the daemon's own sign-in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<AgentAccount>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// The digest of the project's repository, checkout and stage file.
    pub source: String,
}

impl Spec {
    pub fn key(&self) -> Key {
        (self.project.clone(), self.stage.clone())
    }

    /// Whether an agent started as `other` may fork this session.
    fn serves(&self, other: &Self) -> bool {
        self.key() == other.key()
            && self.source == other.source
            && self.machine == other.machine
            && self.runtime == other.runtime
            && self.account == other.account
            && self.model == other.model
    }

    /// The account it runs under.
    pub fn account(&self) -> Account {
        Account {
            runtime: self.runtime.clone(),
            machine: self.machine.clone(),
            name: self.account.as_ref().map(|a| a.name.clone()),
        }
    }
}

/// The first 256 characters of a runner's words, on one line and without credentials.
pub fn reason(text: &str) -> String {
    let line = crate::redact::text(text).replace(char::is_control, " ");
    line.chars().take(256).collect()
}

/// How far a warm session is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Phase {
    /// Its folder is being prepared and its terminal started.
    Starting,
    /// It reads the project.
    Reading,
    /// Its terminal is being stopped, after it read the project or for `failed`.
    Stopping {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        failed: Option<String>,
    },
    /// It read the project and its terminal is gone.
    Ready,
    /// It cannot be used.
    Failed { why: String, at_ms: u64 },
}

/// One warm session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    pub spec: Spec,
    /// The id its runtime knows it by.
    pub id: String,
    /// The runner its terminal is on.
    pub runner: String,
    /// The folder it reads the project in.
    pub folder: PathBuf,
    pub started_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal: Option<String>,
    pub phase: Phase,
}

impl Session {
    /// Whether it still has a terminal or is getting one.
    pub fn live(&self) -> bool {
        matches!(
            self.phase,
            Phase::Starting | Phase::Reading | Phase::Stopping { .. }
        )
    }

    /// This session, unusable from `now_ms` for `why`, kept as [`reason`] gives it.
    pub fn failed(&self, why: &str, now_ms: u64) -> Self {
        let why = reason(why);
        Self {
            terminal: None,
            phase: Phase::Failed { why, at_ms: now_ms },
            ..self.clone()
        }
    }

    /// This session while its terminal is stopped, with why it failed as [`reason`] gives it.
    pub fn stopping(&self, failed: Option<&str>) -> Self {
        Self {
            phase: Phase::Stopping {
                failed: failed.map(reason),
            },
            ..self.clone()
        }
    }

    pub fn event(self) -> Event {
        Event::WarmChanged {
            session: Box::new(self),
        }
    }
}

/// What the world keeps for one stage's warm session.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Warm {
    /// Goes up with each change.
    pub revision: u64,
    /// Whether a person asked for a new one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub asked: bool,
    /// The last one started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<Session>,
}

/// Whether a stage's agents can start as forks now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// It is being started or reads the project.
    Warming,
    /// Agents of the stage start as forks of it.
    Ready,
    /// Agents of the stage start fresh.
    Cold,
}

impl State {
    pub fn word(self) -> &'static str {
        match self {
            Self::Warming => "warming",
            Self::Ready => "ready",
            Self::Cold => "cold",
        }
    }
}

/// A stage's warm session as the view gives it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Line {
    pub stage: String,
    pub state: State,
    /// When it goes or went cold, in milliseconds since 1970; none before the first one
    /// and for one that failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cold_at_ms: Option<u64>,
    /// Why it is cold, other than by its age.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// The version a `warm` command sends.
    pub version: u64,
}

/// That an agent could not start as a fork of a warm session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForkFailure {
    /// The warm session's id.
    pub warm: String,
    /// Why not, as [`reason`] gives it.
    pub why: String,
    pub at_ms: u64,
}

/// The session a fresh agent starts as a fork of.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fork {
    /// The warm session's id.
    pub session: String,
    /// The folder the warm session ran in.
    pub folder: PathBuf,
}

/// What the part that runs terminals needs to start a warm session.
#[derive(Clone, Debug, PartialEq)]
pub struct Start {
    pub runner: String,
    pub folder: PathBuf,
    pub checkout: Checkout,
    /// Whether another session reads in the folder now, so it is used as it stands.
    pub in_use: bool,
    pub brief: WarmBrief,
}

impl World {
    /// Whether `project` keeps warm sessions.
    pub fn warms(&self, project: &ProjectId) -> bool {
        let at = Scope::Project(project.clone());
        self.resolve(&at, None, "warm")
            .is_some_and(|r| r.value == Value::Flag(true))
    }

    fn warm_until(&self, s: &Session) -> u64 {
        let at = Scope::Project(s.spec.project.clone());
        let life = self
            .number_at(&at, None, "warm_life")
            .saturating_mul(60_000);
        s.started_ms.saturating_add(life)
    }

    fn warm_stages(&self, project: &ProjectId) -> Vec<(Stage, Role)> {
        let stages = self.project_flow(project).stages;
        let sessions = stages.into_iter().filter(|s| s.kind == Kind::Session);
        sessions
            .map(|s| {
                let role = if s.is_worktree() {
                    Role::Author
                } else {
                    Role::Refiner
                };
                (s, role)
            })
            .collect()
    }

    /// What `stage`'s warm session is started as, or why it can have none.
    fn warm_spec(&self, project: &ProjectId, stage: &Stage, role: Role) -> Result<Spec, String> {
        let name = &stage.name;
        let group = self
            .groups
            .values()
            .find(|g| !g.leaving && g.does(Step::of(role)) && self.group_repos(g).contains(project))
            .ok_or_else(|| format!("no group works on {project}'s stage {name}"))?;
        let chosen = self.chosen_at(Some(&group.id), role, None, Some(stage), None);
        let runtime = chosen
            .runtime
            .clone()
            .or_else(|| self.catalog.get("runtime")?.default.clone())
            .ok_or_else(|| format!("no runtime is named for {project}'s stage {name}"))?;
        if !self.fork_runtimes.contains(&runtime) {
            return Err(format!("{runtime} cannot fork a session"));
        }
        let at = Scope::Project(project.clone());
        let machine = match self.text_at(&at, Some(role), "machine") {
            Some(named) => self.on(&MachineId::new(named)).clone(),
            None => self.here().clone(),
        };
        let machine = if role == Role::Author && self.checkout_on(project, &machine).is_none() {
            let mut folders = self.folders.values().filter(|f| f.project == *project);
            folders
                .find(|f| self.checkout_on(project, &f.machine).is_some())
                .map_or(machine, |f| f.machine.clone())
        } else {
            machine
        };
        if self.readers.is_none() || self.checkout_on(project, &machine).is_none() {
            return Err(format!("{project} has no checkout on {machine}"));
        }
        Ok(Spec {
            project: project.clone(),
            stage: name.clone(),
            account: self.start_account(&at, role, &chosen, &machine),
            source: self.warm_source(project, &machine),
            machine,
            runtime,
            model: chosen.model,
            effort: chosen.effort,
        })
    }

    fn warm_source(&self, project: &ProjectId, machine: &MachineId) -> String {
        let p = self.projects.get(project);
        let checkout = self.checkout_on(project, machine).map(|c| c.path);
        let of = serde_json::json!([
            project,
            p.map(|p| (&p.tracker, &p.repo, &p.code_host)),
            self.clone_addresses.get(project),
            checkout,
            self.flow_text(project),
        ]);
        crate::corpus::hash_of(of.to_string().as_bytes())
    }

    /// When `s` stopped being usable, and why when not by its age; none while it is.
    fn warm_cold(&self, s: &Session, now: Option<&Spec>) -> Option<(u64, Option<String>)> {
        match &s.phase {
            Phase::Failed { why, at_ms } => Some((at_ms.saturating_add(1), Some(why.clone()))),
            Phase::Ready => {
                let until = self.warm_until(s);
                if self.clock.now_ms >= until {
                    return Some((until, None));
                }
                now.is_some_and(|spec| !s.spec.serves(spec))
                    .then(|| (s.started_ms, Some(CHANGED.to_string())))
            }
            _ => None,
        }
    }

    /// Whether an agent of `stage` started with no earlier session at `since_ms` or later.
    fn started_fresh(&self, project: &ProjectId, stage: &str, role: Role, since_ms: u64) -> bool {
        use crate::admission::{Key as Work, Phase as Launch};
        let of_stage = |key: &Work| match key {
            Work::Seat {
                issue, stage: s, ..
            } => issue.project == *project && s == stage,
            Work::Issue { issue, role: r } => issue.project == *project && *r == role,
            Work::Group { .. } => false,
        };
        self.launches
            .iter()
            .filter(|(key, _)| of_stage(key))
            .flat_map(|(_, attempts)| attempts)
            .filter(|a| a.at_ms >= since_ms && a.phase != Launch::Pending)
            .filter_map(|a| self.agents.get(&a.agent))
            .any(|a| {
                a.resumed_from.is_none()
                    && a.forked_from.is_none()
                    && a.discussion.is_none()
                    && !a.not_started
            })
    }

    fn warm_account_waits(&self, spec: &Spec) -> bool {
        let account = spec.account();
        let quota = crate::quota::Key::new(&account.runtime, account.name.as_deref());
        self.account_failing(&account) || self.quota_wait(&quota, |_| false).is_some()
    }

    /// The warm sessions to start now: a stage's first, one a person asked for, and one a
    /// fresh start found cold.
    pub(crate) fn missing_warms(&self) -> Vec<Effect> {
        if self.held {
            return Vec::new();
        }
        let mut out = Vec::new();
        for p in self.projects.values().filter(|p| !p.leaving) {
            if !self.warms(&p.id) || !self.decides(&Stream::Project(p.id.clone())) {
                continue;
            }
            for (stage, role) in self.warm_stages(&p.id) {
                let warm = self.warm.get(&(p.id.clone(), stage.name.clone()));
                let last = warm.and_then(|w| w.session.as_ref());
                if last.is_some_and(Session::live) {
                    continue;
                }
                let Ok(spec) = self.warm_spec(&p.id, &stage, role) else {
                    continue;
                };
                let due = warm.is_some_and(|w| w.asked)
                    || last.is_none_or(|s| {
                        self.warm_cold(s, Some(&spec)).is_some_and(|(since, _)| {
                            self.started_fresh(&p.id, &stage.name, role, since)
                        })
                    });
                if due && self.reaches(&spec.machine) && !self.warm_account_waits(&spec) {
                    out.push(Effect::Warm {
                        spec: Box::new(spec),
                    });
                }
            }
        }
        out
    }

    /// Whether `s`, still running, is of no more use: warm sessions were turned off, or its
    /// project or stage went.
    pub fn warm_unwanted(&self, s: &Session) -> bool {
        let p = &s.spec.project;
        self.projects.get(p).is_none_or(|p| p.leaving)
            || !self.warms(p)
            || !self
                .warm_stages(p)
                .iter()
                .any(|(stage, _)| stage.name == s.spec.stage)
    }

    /// Whether `s` is what its stage's warm session would be started as now.
    fn warm_current(&self, s: &Session) -> bool {
        let project = &s.spec.project;
        self.warm_stages(project)
            .iter()
            .filter(|(stage, _)| stage.name == s.spec.stage)
            .filter_map(|(stage, role)| self.warm_spec(project, stage, *role).ok())
            .any(|spec| s.spec.serves(&spec))
    }

    /// Why the terminal of `s`, whose folder is ready, must not start now.
    pub fn warm_refused(&self, s: &Session) -> Option<&'static str> {
        if self.held {
            Some("the daemon was held before it started")
        } else if self.warm_unwanted(s) {
            Some("it was not wanted any more")
        } else if !self.warm_current(s) {
            Some(CHANGED)
        } else if self.disk_short(&s.spec.machine).is_some() {
            Some("the machine is low on disk space")
        } else if self.warm_account_waits(&s.spec) {
            Some("its account is paused")
        } else {
            None
        }
    }

    /// The session `launch`, which starts fresh, forks; none when it starts on its own, as
    /// with a corpus variant or on another project, machine, runtime, account or model.
    pub(crate) fn warm_fork(&self, launch: &Launch) -> Option<Fork> {
        let project = &launch.brief.issue.as_ref()?.project;
        if launch.resume.is_some()
            || launch.discussion.is_some()
            || launch.variant.is_some()
            || launch.brief.folder.is_none()
            || !self.warms(project)
        {
            return None;
        }
        let key = (project.clone(), launch.stage.clone()?);
        let s = self.warm.get(&key)?.session.as_ref()?;
        let runtime = launch
            .brief
            .runtime
            .clone()
            .or_else(|| self.catalog.get("runtime")?.default.clone())?;
        let agent = Spec {
            stage: key.1,
            machine: launch.machine.clone(),
            account: launch.account.clone(),
            model: launch.brief.model.clone(),
            effort: launch.brief.effort.clone(),
            source: self.warm_source(project, &launch.machine),
            project: key.0,
            runtime,
        };
        let usable = s.phase == Phase::Ready
            && self.fork_runtimes.contains(&agent.runtime)
            && self.warm_cold(s, Some(&agent)).is_none();
        usable.then(|| Fork {
            session: s.id.clone(),
            folder: s.folder.clone(),
        })
    }

    /// The warm sessions that hold a session place on `machine`.
    pub(crate) fn live_warms<'a>(
        &'a self,
        machine: &'a MachineId,
    ) -> impl Iterator<Item = &'a Session> {
        let sessions = self.warm.values().filter_map(|w| w.session.as_ref());
        sessions.filter(move |s| s.live() && s.spec.machine == *machine)
    }

    pub(crate) fn warm_reader(&self, project: &ProjectId, machine: &MachineId) -> bool {
        self.live_warms(machine).any(|s| s.spec.project == *project)
    }

    /// What starting `spec`'s session takes.
    pub fn warm_start(&self, spec: &Spec) -> Result<Start, String> {
        let p = &spec.project;
        let checkout = self
            .checkout_on(p, &spec.machine)
            .ok_or_else(|| format!("{p} has no checkout on {}", spec.machine))?;
        let folder = self
            .readers_folder(p, &spec.machine)
            .ok_or("the daemon keeps no readers' folder")?;
        Ok(Start {
            runner: self.schedule_defaults(p).runner,
            in_use: self.readers_folder_in_use(p, &spec.machine, None),
            brief: WarmBrief {
                task: TASK.into(),
                folder: folder.clone(),
                model: spec.model.clone(),
                effort: spec.effort.clone(),
                account: spec.account.clone(),
                session: String::new(),
            },
            folder,
            checkout,
        })
    }

    /// When the first session of `agent`'s own work started, for one whose session began as a
    /// fork: what its transcript holds from before that is the warm session's.
    pub fn forked_ms(&self, agent: &AgentId) -> Option<u64> {
        let mut a = self.agents.get(agent)?;
        let mut left = self.agents.len();
        while a.forked_from.is_none() && left > 0 {
            a = self.agents.get(a.resumed_from.as_ref()?)?;
            left -= 1;
        }
        self.activity
            .started_ms(&a.id)
            .filter(|_| a.forked_from.is_some())
    }

    /// Each session stage's warm session, for a project that keeps them.
    pub fn warm_lines(&self, project: &ProjectId) -> Vec<Line> {
        if !self.warms(project) {
            return Vec::new();
        }
        let mine = self.decides(&Stream::Project(project.clone()));
        let mut out = Vec::new();
        for (stage, role) in self.warm_stages(project) {
            let warm = self.warm.get(&(project.clone(), stage.name.clone()));
            let last = warm.and_then(|w| w.session.as_ref());
            let spec = self.warm_spec(project, &stage, role);
            let mut line = Line {
                stage: stage.name,
                state: State::Cold,
                cold_at_ms: None,
                why: None,
                version: warm.map_or(0, |w| w.revision),
            };
            match last {
                Some(s) if s.live() => {
                    line.state = State::Warming;
                    line.cold_at_ms = Some(self.warm_until(s));
                }
                Some(s) => match self.warm_cold(s, spec.as_ref().ok().filter(|_| mine)) {
                    None => {
                        line.state = State::Ready;
                        line.cold_at_ms = Some(self.warm_until(s));
                    }
                    Some((at, None)) => line.cold_at_ms = Some(at),
                    Some((_, why)) => line.why = why,
                },
                None => line.why = spec.err().filter(|_| mine),
            }
            out.push(line);
        }
        out
    }

    /// The version a `warm` command for this stage is checked against.
    pub(crate) fn warm_version(&self, project: &ProjectId, stage: &str) -> Result<u64, String> {
        if !self.projects.contains_key(project) {
            return Err(format!("there is no project {project}"));
        }
        let stages = self.warm_stages(project);
        if !stages.iter().any(|(s, _)| s.name == stage) {
            let names: Vec<&str> = stages.iter().map(|(s, _)| s.name.as_str()).collect();
            return Err(format!(
                "{project} has no session stage {stage}; its session stages are: {}",
                names.join(", ")
            ));
        }
        let key = (project.clone(), stage.to_string());
        Ok(self.warm.get(&key).map_or(0, |w| w.revision))
    }

    /// The event of a person's `warm` command, or why it is refused.
    pub(crate) fn warm_events(&self, project: &ProjectId, stage: &str) -> Result<Event, String> {
        self.warm_version(project, stage)?;
        if !self.warms(project) {
            return Err(format!(
                "{project} keeps no warm sessions; turn them on with temet-work set {project} \
                 warm true"
            ));
        }
        let key = (project.clone(), stage.to_string());
        let last = self.warm.get(&key).and_then(|w| w.session.as_ref());
        if last.is_some_and(Session::live) {
            return Err(format!("{project}'s stage {stage} is warming already"));
        }
        if let Some((found, role)) = self
            .warm_stages(project)
            .into_iter()
            .find(|(s, _)| s.name == stage)
        {
            self.warm_spec(project, &found, role)?;
        }
        Ok(Event::WarmAsked {
            project: project.clone(),
            stage: stage.to_string(),
        })
    }

    /// Keeps on the issue of `agent` that it could not fork the warm session `warm`, while that
    /// is its stage's, and takes the session out of use.
    pub(crate) fn fork_failed(&mut self, agent: &AgentId, warm: &str, why: &str, at_ms: u64) {
        let current = self.current_warms().contains(warm);
        let issue = self.agents.get(agent).and_then(|a| a.issue.clone());
        let Some(issue) = issue.filter(|_| current) else {
            return;
        };
        let failure = ForkFailure {
            warm: warm.to_string(),
            why: reason(why),
            at_ms,
        };
        self.fail_warm(&failure);
        let kept = self.fork_failures.entry(issue).or_default();
        if !kept.iter().any(|f| f.warm == failure.warm) {
            kept.push(failure);
        }
    }

    fn current_warms(&self) -> BTreeSet<String> {
        let sessions = self.warm.values().filter_map(|w| w.session.as_ref());
        sessions.map(|s| s.id.clone()).collect()
    }

    /// Drops what is kept of a session that another took the place of.
    fn forget_forks(&mut self) {
        if self.fork_failures.is_empty() {
            return;
        }
        let current = self.current_warms();
        self.fork_failures.retain(|_, kept| {
            kept.retain(|f| current.contains(&f.warm));
            !kept.is_empty()
        });
    }

    /// Takes the warm session of `failure` out of use, while it is its stage's and ready.
    fn fail_warm(&mut self, failure: &ForkFailure) {
        let of_id = |w: &&mut Warm| {
            let last = w.session.as_ref();
            last.is_some_and(|s| s.id == failure.warm && s.phase == Phase::Ready)
        };
        if let Some(warm) = self.warm.values_mut().find(of_id)
            && let Some(s) = &warm.session
        {
            let why = format!("an agent could not fork it: {}", failure.why);
            warm.session = Some(s.failed(&why, failure.at_ms));
            warm.revision += 1;
        }
    }

    /// Takes out of use each warm session an issue's kept failure names, for a world loaded from
    /// a store whose project row was not written since. The earliest failure counts, and a
    /// session that is not ready stays as it is.
    pub(crate) fn settle_forks(&mut self) {
        self.forget_forks();
        let mut failures: Vec<ForkFailure> =
            self.fork_failures.values().flatten().cloned().collect();
        failures.sort_by_key(|f| f.at_ms);
        for failure in &failures {
            self.fail_warm(failure);
        }
    }

    pub(crate) fn apply_warm(&mut self, event: &Event) {
        match event {
            Event::WarmAsked { project, stage } => {
                let key = (project.clone(), stage.clone());
                let warm = self.warm.entry(key).or_default();
                warm.revision += 1;
                warm.asked = true;
            }
            Event::WarmChanged { session } => {
                let warm = self.warm.entry(session.spec.key()).or_default();
                let live = warm.session.as_ref().filter(|s| s.live());
                let fresh = session.phase == Phase::Starting && live.is_none();
                if !fresh && live.is_none_or(|s| s.id != session.id) {
                    return;
                }
                warm.revision += 1;
                warm.asked &= !fresh;
                warm.session = Some((**session).clone());
                if fresh {
                    self.forget_forks();
                }
            }
            _ => {}
        }
    }
}
