//! Warm sessions: one for each session stage of a project with `warm` on. It has
//! read the project, and the stage's agents start as forks of it.

use temet_work_model::warm::CHANGED;
pub use temet_work_model::warm::{
    Fork, ForkFailure, Key, LIFE_MINUTES, Line, Phase, READ_WITHIN_MS, Session, Spec, Start, State,
    TASK, WARM, WARM_LIFE, Warm, reason,
};

use std::collections::BTreeSet;

use crate::flow::{Kind, Stage};
use crate::ids::{AgentId, MachineId, ProjectId};
use crate::launch::{Launch, WarmBrief};
use crate::model::{Role, Step};
use crate::settings::{Scope, Value};
use crate::{Effect, Event, Stream, World};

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
