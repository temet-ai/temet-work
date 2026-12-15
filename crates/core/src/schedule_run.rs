use crate::capacity::Slot;
use crate::ids::{MachineId, ProjectId};
use crate::model::Account;
use crate::schedule::{Action, Cause, Change, Reached, ResultOfRun, Run, fill, shortened};
use crate::schedule_report::{Made, Place};
use crate::settings::Scope;
use crate::{Event, Stream, World};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub type Read = Arc<dyn Fn(&Window) -> Result<String, String> + Send + Sync>;
pub type Key = (ProjectId, u64);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Target {
    pub machine: MachineId,
    pub runner: String,
    pub account: Option<Account>,
    pub plugins: Vec<String>,
    pub session: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Window {
    pub project: ProjectId,
    pub after: Option<String>,
    pub through: Option<String>,
    pub from_ms: u64,
    pub since: Option<String>,
    pub date: String,
    pub repo: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Verdict {
    pub status: Option<i32>,
    pub cpu_ms: Option<u64>,
    pub peak_bytes: Option<u64>,
    pub timed_out: bool,
    #[serde(default)]
    pub truncated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Phase {
    Preparing,
    Setup,
    Launching,
    Running,
    Stopping,
    Retry(u64),
    Ended,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Execution {
    pub run: Run,
    pub target: Target,
    pub window: Window,
    pub slot: Slot,
    pub definition: String,
    pub server: String,
    pub id: String,
    pub admitted_ms: u64,
    pub started_ms: Option<u64>,
    pub ended_ms: Option<u64>,
    pub retry_reason: Option<String>,
    pub attempt: u32,
    pub phase: Phase,
    pub checkout: String,
    pub cwd: String,
    pub scratch: String,
    pub commit: Option<String>,
    pub terminal: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reminder_pending: Option<u64>,
    pub secret: Option<crate::sender::Digest>,
    pub result: Option<ResultOfRun>,
    pub log: Option<String>,
    pub verdict: Option<Verdict>,
    pub cleaned: bool,
    /// The text key of its report, once it ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<String>,
    /// Where its report goes, settled as it was admitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report_on: Option<Place>,
    /// What earlier runs made, as this one was given it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub found: Option<Made>,
    /// Whether what it made is still to be looked for.
    #[serde(default)]
    pub looking: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub made: Option<Made>,
    /// What the daemon says the run did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl Execution {
    pub fn holds_slot(&self) -> bool {
        self.run.work.action.on_machine() && !matches!(self.phase, Phase::Ended | Phase::Retry(_))
    }
    pub fn setup_slot(&self) -> Slot {
        Slot {
            command: true,
            job: format!("{} setup", self.slot.job),
            ..self.slot.clone()
        }
    }

    pub fn key(&self) -> Key {
        (self.window.project.clone(), self.run.id)
    }
    pub fn event(&self) -> Event {
        self.change(Change::Execution(Box::new(self.clone())))
    }
    pub fn change(&self, change: Change) -> Event {
        Event::ScheduleChanged {
            project: self.window.project.clone(),
            name: self.run.name.clone(),
            change: Box::new(change),
        }
    }
    pub fn finish(&mut self, result: ResultOfRun, now: u64) -> Vec<Event> {
        self.secret = None;
        let first = self.result.is_none();
        self.result.get_or_insert_with(|| result.clone());
        if first {
            self.report = Some(self.report_key());
            self.looking = self.run.work.action.on_machine()
                && self.started_ms.is_some()
                && result != ResultOfRun::Unavailable;
        }
        self.ended_ms = Some(now);
        self.phase = if self.phase != Phase::Ended
            && (self.terminal.is_some() || self.phase == Phase::Launching)
        {
            Phase::Stopping
        } else {
            Phase::Ended
        };
        let mut events = vec![self.event()];
        if first {
            events.push(self.change(Change::Finished {
                id: self.run.id,
                result,
            }));
        }
        events
    }
    pub fn log_key(&self) -> String {
        format!("schedule/{}/log", self.id)
    }
    pub fn command(&self) -> bool {
        matches!(self.run.work.action, Action::Run(_))
    }
    pub(crate) fn session(&self) -> bool {
        matches!(self.run.work.action, Action::Session { .. })
    }
    /// Whether the next run reads the changes after this one's.
    pub(crate) fn read_on(&self) -> bool {
        self.commit.is_some()
            || matches!(self.run.work.action, Action::Open(_))
                && self.result == Some(ResultOfRun::Passed)
    }
    pub fn env(&self) -> Vec<(String, String)> {
        let mut env = vec![
            ("TEMET_WORK_SCHEDULE".into(), self.run.name.clone()),
            ("TEMET_WORK_PROJECT".into(), self.window.project.0.clone()),
            ("TEMET_WORK_REPO".into(), self.window.repo.clone()),
            ("TEMET_WORK_FOLDER".into(), self.cwd.clone()),
            (
                "TEMET_WORK_SINCE".into(),
                self.window.since.clone().unwrap_or_default(),
            ),
            (
                "TEMET_WORK_CHANGES".into(),
                format!("{}/changes", self.scratch),
            ),
            ("TEMET_WORK_RUN".into(), self.id.clone()),
            ("TEMET_WORK_RUN_MARKER".into(), self.marker()),
            (
                "TEMET_WORK_MADE".into(),
                self.found.as_ref().map(Made::shown).unwrap_or_default(),
            ),
        ];
        env.extend(self.run.values());
        env
    }

    /// What the reference `{key}` stands for, empty for a field this run lacks; none for a name
    /// that is no reference.
    pub fn reference(&self, key: &str) -> Option<String> {
        reference(&self.run, &self.window.date, &self.window.repo, key)
    }

    pub fn prompt(&self, changes: &str) -> String {
        prompt(
            &self.run,
            &self.window.date,
            &self.window.repo,
            changes,
            &made_note(&self.marker(), self.found.as_ref()),
            &self.id,
        )
    }

    /// Whether this live session may run `command` under its own credential, besides its result.
    pub(crate) fn may_send(&self, command: &crate::Command) -> bool {
        use crate::Command;
        let live = self.result.is_none() && matches!(self.phase, Phase::Launching | Phase::Running);
        let cleans = matches!(&self.run.work.action, Action::Session { skill: Some(skill), .. }
            if skill.trim_start_matches('/') == "temet-work:morning-cleanup");
        live && match command {
            Command::Tidy {
                project: Some(project),
                ..
            } => cleans && *project == self.window.project,
            command => !command.changes() && !command.person_only(),
        }
    }
}

/// What a session reads of the work earlier runs made and of the marker for its own.
pub(crate) fn made_note(marker: &str, found: Option<&Made>) -> String {
    let mut out = String::new();
    if let Some(found) = found.filter(|f| !f.links.is_empty()) {
        out.push_str(&format!(
            "\nEarlier runs of this schedule made {}.",
            found.shown()
        ));
    }
    out.push_str(&format!(
        "\nPut this line on its own in the text of each issue and pull request you open. \
         Later runs find them by it.\n{marker}"
    ));
    out
}

/// As [`Execution::reference`], for a run of `date` in `repo`.
pub(crate) fn reference(run: &Run, date: &str, repo: &str, key: &str) -> Option<String> {
    match key {
        "date" => Some(date.to_owned()),
        "repo" => Some(repo.to_owned()),
        k if k.starts_with("match.") || k.starts_with("event.") => {
            Some(run.lookup(k).unwrap_or_default())
        }
        _ => None,
    }
}

/// The text a session run starts with, its placeholders filled and `made` after them.
pub(crate) fn prompt(
    run: &Run,
    date: &str,
    repo: &str,
    changes: &str,
    made: &str,
    id: &str,
) -> String {
    let Action::Session { skill, brief } = &run.work.action else {
        return String::new();
    };
    let mut out = String::new();
    if let Some(skill) = skill {
        out.push('/');
        out.push_str(skill.trim_start_matches('/'));
        out.push('\n');
    }
    out.push_str(&fill(brief.as_deref().unwrap_or_default(), |key| {
        if key == "changes" {
            return Some(shortened(changes, "\n[Full list in $TEMET_WORK_CHANGES]"));
        }
        reference(run, date, repo, key)
    }));
    out.push_str(made);
    out.push_str(&format!(
        "\nSend your result on standard input to temet-work note --run {id} -"
    ));
    out
}

impl World {
    /// The machines a run tries, the ones it names first.
    pub(crate) fn schedule_machines(&self, run: &Run) -> Vec<MachineId> {
        let mut names = run.work.list("machines");
        names.extend(run.work.option("machine").map(str::to_owned));
        let mut machines: Vec<MachineId> = Vec::new();
        for m in names
            .into_iter()
            .map(MachineId::new)
            .chain(self.disk_machines())
        {
            if !machines.contains(&m) {
                machines.push(m);
            }
        }
        machines
    }

    /// Where a run would go on `machine`, or why the machine cannot take it now.
    pub(crate) fn schedule_place(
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
        let account = if matches!(work.action, Action::Session { .. }) || !plugins.is_empty() {
            let runtime = work
                .option("program")
                .map(String::from)
                .unwrap_or(defaults.runtime);
            if let Some(c) = self.catalog.get("runtime") {
                if !c.allowed.contains(&runtime) {
                    return Err(format!("runtime {runtime} unavailable"));
                }
                if let Some(t) = c.takes.get(&runtime) {
                    if let Some(m) = work.option("model") {
                        t.check_model(&runtime, m)?;
                    }
                    if let Some(e) = work.option("effort") {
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

    pub(crate) fn schedule_current(&self, e: &Execution) -> bool {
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
        !self.held
            && self.schedule_current(e)
            && self.accepts(&e.target.machine, &e.window.project)
            && self.room_for(&e.slot)
            && (self.claims.is_none() || e.slot.limit(self).is_none() || self.granted(&e.slot))
            && (self.disk_short(&e.target.machine).is_none() || e.run.low_disk())
    }
    pub(crate) fn record_execution(&mut self, e: &Execution, _at: u64) {
        for key in e.texts() {
            self.keep_text_mark(&e.window.project, key, 1, 0);
        }
        self.schedule_runs.insert(e.key(), e.clone());
    }
    pub fn live_result(&self, id: &str) -> Result<&Execution, String> {
        self.schedule_runs
            .values()
            .find(|e| {
                e.id == id
                    && e.session()
                    && e.result.is_none()
                    && matches!(e.phase, Phase::Launching | Phase::Running)
                    && self.decides(&e.slot.owner)
            })
            .ok_or_else(|| "no live session accepts this result".into())
    }
}

impl Run {
    /// The variables that carry the change's fields and captures.
    pub(crate) fn values(&self) -> Vec<(String, String)> {
        let mut env = Vec::new();
        let Some(payload) = &self.input.payload else {
            return env;
        };
        for (prefix, fields) in [
            ("event", serde_json::to_value(&payload.event)),
            ("match", serde_json::to_value(&payload.captures)),
        ] {
            let Ok(serde_json::Value::Object(map)) = fields else {
                continue;
            };
            for key in map.keys() {
                if let Some(value) = self.lookup(&format!("{prefix}.{key}")) {
                    let name = format!("{prefix}_{key}")
                        .chars()
                        .map(|c| {
                            if c.is_ascii_alphanumeric() {
                                c.to_ascii_uppercase()
                            } else {
                                '_'
                            }
                        })
                        .collect::<String>();
                    env.push((format!("TEMET_WORK_{name}"), value));
                }
            }
        }
        env
    }
    pub fn low_disk(&self) -> bool {
        matches!(self.work.action, Action::Run(_))
            && self.lookup("event.kind").as_deref() == Some("low_disk")
    }
    pub fn slot(&self, p: &ProjectId, machine: MachineId) -> Slot {
        Slot {
            owner: Stream::Project(p.clone()),
            machine,
            command: matches!(self.work.action, Action::Run(_)),
            job: format!("{p} schedule {} ({})", self.name, self.input.arrival),
        }
    }
}
