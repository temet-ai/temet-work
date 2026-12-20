pub use temet_work_model::schedule_run::prompt;
pub use temet_work_model::schedule_run::{
    Execution, Given, Key, Phase, Read, Target, Verdict, Window,
};
pub(crate) use temet_work_model::schedule_run::{made_note, reference};

use crate::World;
use crate::ids::{MachineId, ProjectId};
use crate::model::Account;
use crate::route::Who;
use crate::schedule::{Action, Cause, Reached, Run};
use crate::settings::Scope;

impl World {
    /// The machines a run tries, the ones it names first.
    pub fn schedule_machines(&self, run: &Run) -> Vec<MachineId> {
        let mut names = run.work.list("machines");
        names.extend(run.work.option("machine").map(str::to_owned));
        let mut machines: Vec<MachineId> = Vec::new();
        for m in names
            .into_iter()
            .map(|m| self.on(&MachineId::new(m)).clone())
            .chain(self.disk_machines())
        {
            if !machines.contains(&m) {
                machines.push(m);
            }
        }
        machines
    }

    /// Where a run would go on `machine`, or why the machine cannot take it now.
    pub fn schedule_place(
        &self,
        p: &ProjectId,
        run: &Run,
        machine: &MachineId,
    ) -> Result<Target, String> {
        let check = || {
            if !self.disk_machines().contains(machine) {
                return Err("unlisted machine".into());
            }
            if !self.accepts(machine, p) {
                return Err("project not accepted".into());
            }
            if !self.room_for(&run.slot(p, machine.clone())) {
                return Err("no free slot".into());
            }
            if !run.low_disk() && self.disk_short(machine).is_some() {
                return Err("low disk".into());
            }
            self.schedule_target(p, run, machine.clone())
        };
        check().map_err(|why: String| format!("{machine}: {why}"))
    }

    /// Whether a person's own file defines `name`, so its words are the person's.
    fn personal_schedule(&self, p: &ProjectId, name: &str) -> bool {
        self.schedule_plans
            .get(p)
            .and_then(|plan| plan.named(name))
            .is_some_and(|(d, _)| d.personal)
    }

    /// The runtime a run's session starts on `machine`, and what a route gives it. Only a
    /// personal schedule that names its `program` is started past its route.
    fn schedule_agent(
        &self,
        p: &ProjectId,
        run: &Run,
        machine: &MachineId,
    ) -> Result<(String, Option<Given>), String> {
        let work = &run.work;
        let default = || self.schedule_defaults(p).runtime;
        let named = work.option("program").map_or_else(default, String::from);
        if !matches!(work.action, Action::Session { .. }) || !self.routes_work() {
            return Ok((named, None));
        }
        let personal = self.personal_schedule(p, &run.name);
        let at = self.place_in(Some(p.clone()), None, machine);
        let route = self.route_for(&at.job(Who::Schedule, None, None))?;
        let route = route.filter(|_| !personal || work.option("program").is_none());
        let (runtime, given) = match route.and_then(|r| Some((r, r.agents.first()?))) {
            None => (named, None),
            Some((route, agent)) => {
                let own = |key: &str| work.option(key).filter(|_| personal).map(String::from);
                let given = Given {
                    route: route.id.clone(),
                    agent: agent.id.clone(),
                    model: own("model").unwrap_or_else(|| agent.model.clone()),
                    effort: own("effort").or_else(|| agent.effort.clone()),
                };
                (agent.runtime.clone(), Some(given))
            }
        };
        match self.runtime_refused(machine, &runtime) {
            Some(why) => Err(why),
            None => Ok((runtime, given)),
        }
    }

    /// Why the session of `e` may no longer start as it was placed: its route, its
    /// machine's file or its schedule's file changed since.
    pub fn schedule_rerouted(&self, e: &Execution) -> Option<String> {
        if !e.target.session || (e.target.routed.is_none() && !self.routes_work()) {
            return None;
        }
        match self.schedule_agent(&e.window.project, &e.run, &e.target.machine) {
            Err(why) => Some(why),
            Ok((runtime, given)) => {
                let placed = e.target.account.as_ref().map(|a| &a.runtime);
                (placed != Some(&runtime) || given != e.target.routed)
                    .then(|| "its route changed after it was placed".to_string())
            }
        }
    }

    pub fn schedule_target(
        &self,
        p: &ProjectId,
        run: &Run,
        machine: MachineId,
    ) -> Result<Target, String> {
        let scope = Scope::Project(p.clone());
        let defaults = self.schedule_defaults(p);
        let work = &run.work;
        let plugins = work.list("plugins");
        let mut routed = None;
        let account = if matches!(work.action, Action::Session { .. }) || !plugins.is_empty() {
            let (runtime, given) = self.schedule_agent(p, run, &machine)?;
            let (model, effort) = match &given {
                Some(g) => (Some(g.model.as_str()), g.effort.as_deref()),
                None => (work.option("model"), work.option("effort")),
            };
            if let Some(c) = self.catalog.get("runtime") {
                if !c.allowed.contains(&runtime) {
                    return Err(format!("runtime {runtime} unavailable"));
                }
                if let Some(t) = c.takes.get(&runtime) {
                    if let Some(m) = model {
                        t.check_model(&runtime, m)?;
                    }
                    if let Some(e) = effort {
                        t.check_effort(&runtime, e)?;
                    }
                }
            }
            let names = work
                .option("account")
                .map(crate::accounts::names)
                .or_else(|| self.account_list_for(&scope, None, &runtime));
            let name = names
                .map(|names| {
                    names
                        .into_iter()
                        .find(|n| {
                            self.account_folders
                                .get(n)
                                .is_some_and(|a| a.machine == machine && a.runtime == runtime)
                        })
                        .ok_or_else(|| format!("no configured account for {runtime}"))
                })
                .transpose()?;
            let account = Account {
                machine: machine.clone(),
                runtime,
                name,
            };
            if self.account_failing(&account) {
                return Err("account unavailable".into());
            }
            routed = given;
            Some(account)
        } else {
            None
        };
        Ok(Target {
            machine,
            session: matches!(work.action, Action::Session { .. }),
            runner: defaults.runner,
            account,
            plugins,
            routed,
        })
    }

    pub fn execution(&self, p: &ProjectId, run: &Run, now: u64) -> Result<Execution, String> {
        let entry = &self.schedule_queues[p].entries[&run.name];
        let target = entry.target.clone().ok_or("no schedule target")?;
        self.execution_on(p, run, target, now)
    }

    pub(crate) fn execution_on(
        &self,
        p: &ProjectId,
        run: &Run,
        target: Target,
        now: u64,
    ) -> Result<Execution, String> {
        let entry = &self.schedule_queues[p].entries[&run.name];
        let schedule = &self.schedule_plans[p].entries[&run.name];
        let zone = schedule
            .zone(&self.schedule_zones)
            .ok_or("missing time zone")?;
        let date = jiff::Timestamp::from_millisecond(now as i64)
            .map_err(|e| e.to_string())?
            .to_zoned_datetime(zone)
            .date()
            .to_string();
        let previous = self
            .schedule_runs
            .values()
            .filter(|e| {
                &e.window.project == p
                    && e.definition == entry.key
                    && e.run.id > entry.activated_after
                    && e.result.is_some()
                    && e.read_on()
            })
            .max_by_key(|e| e.run.id)
            .map(|e| Reached {
                run: e.run.id,
                through: e.window.through.clone(),
                commit: e.commit.clone(),
            })
            .into_iter()
            .chain(entry.reached.clone())
            .max_by_key(|r| r.run);
        let retry = run.input.causes.iter().find_map(|c| match c {
            Cause::Retry(id) if run.input.attempt > 0 && *id > entry.activated_after => {
                self.schedule_runs.get(&(p.clone(), *id))
            }
            _ => None,
        });
        let window = retry.map(|e| e.window.clone()).unwrap_or_else(|| Window {
            project: p.clone(),
            after: previous
                .as_ref()
                .map_or_else(|| entry.cursor.clone(), |r| r.through.clone()),
            through: self
                .repository_feeds
                .get(p)
                .and_then(|f| f.last_change.clone()),
            from_ms: previous.as_ref().map_or_else(
                || {
                    now.saturating_sub(86_400_000)
                        .max(entry.since.map_or(0, |a| a.at_ms))
                },
                |_| 0,
            ),
            since: previous.and_then(|r| r.commit),
            date,
            repo: self.projects[p].repo.clone(),
        });
        let log = self.log.as_deref().unwrap_or_default();
        let id =
            crate::corpus::hash_of(format!("{log}\0{p}\0{}\0{}", run.id, entry.key).as_bytes());
        let checkout = self
            .checkout_on(p, &target.machine)
            .map(|c| c.path)
            .unwrap_or_default();
        Ok(Execution {
            report_on: self.report_place(p, run),
            report: None,
            found: None,
            looking: false,
            made: None,
            run: run.clone(),
            slot: run.slot(p, target.machine.clone()),
            target,
            window,
            server: String::new(),
            id,
            admitted_ms: now,
            started_ms: None,
            ended_ms: None,
            retry_reason: None,
            phase: Phase::Preparing,
            attempt: 0,
            definition: entry.key.clone(),
            checkout,
            cwd: String::new(),
            scratch: String::new(),
            commit: None,
            terminal: None,
            reminder_pending: None,
            secret: None,
            result: None,
            log: None,
            verdict: None,
            cleaned: false,
            note: None,
        })
    }

    pub fn locate_schedule(&self, e: &mut Execution, base: &std::path::Path) {
        let p = &e.window.project;
        if e.checkout.is_empty() {
            e.checkout = base
                .join("checkouts")
                .join(crate::corpus::hash_of(p.0.as_bytes()))
                .to_string_lossy()
                .into_owned();
        }
        e.cwd = match e.run.work.option("checkout") {
            Some("folder") => e.checkout.clone(),
            Some("readers") => self
                .readers_folder_in(p, &e.checkout)
                .to_string_lossy()
                .into_owned(),
            _ => format!("{}/schedule-{}", self.worktrees_root(p, &e.checkout), e.id),
        };
        e.scratch = base.join("runs").join(&e.id).to_string_lossy().into_owned();
    }

    pub fn schedule_setup_admitted(&self, e: &Execution) -> bool {
        let s = e.setup_slot();
        self.granted(&s) && self.room_for(&s)
    }

    pub fn schedule_current(&self, e: &Execution) -> bool {
        let p = &e.window.project;
        self.decides(&e.slot.owner)
            && self
                .schedule_queues
                .get(p)
                .and_then(|q| q.entries.get(&e.run.name))
                .is_some_and(|entry| {
                    e.run.id > entry.activated_after || entry.active.contains_key(&e.run.id)
                })
            && self.projects.get(p).is_some_and(|project| !project.leaving)
            && self
                .schedule_plans
                .get(p)
                .and_then(|plan| plan.entries.get(&e.run.name))
                .is_some_and(|d| {
                    d.key == e.definition && d.schedule.work.action == e.run.work.action
                })
    }
    pub fn may_start_schedule(&self, e: &Execution) -> bool {
        self.project_held(&e.window.project).is_none()
            && self.schedule_current(e)
            && self.accepts(&e.target.machine, &e.window.project)
            && self.room_for(&e.slot)
            && (self.claims.is_none()
                || self.slot_limit(&e.slot).is_none()
                || self.granted(&e.slot))
            && (self.disk_short(&e.target.machine).is_none() || e.run.low_disk())
    }
    pub(crate) fn record_execution(&mut self, e: &Execution, _at: u64) {
        for key in e.texts() {
            self.keep_text_mark(&e.window.project, key, 1, 0);
        }
        self.schedule_runs.insert(e.key(), e.clone());
    }
}
