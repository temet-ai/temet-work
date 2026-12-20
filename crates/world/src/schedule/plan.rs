use super::{Change, Schedule, Timing};
use crate::{Effect, Event, Stream, World, ids::ProjectId};
use std::collections::BTreeSet;
pub use temet_work_model::schedule::plan::Definition;
pub use temet_work_model::schedule::plan::event;
use temet_work_model::schedule::plan::{LAST_RUN, Plan, Resolved, WAITING, ZoneRequest};

impl World {
    pub(crate) fn schedule_inputs(&mut self, project: &ProjectId, at: u64) {
        let mut plan = Plan::default();
        if self.projects.contains_key(project) {
            let book = self.project_flow(project).schedules;
            let personal = self.personal_schedules.get(project);
            let mut problems = book.problems;
            let mut add = |name: String, schedule: Schedule, mine: bool| {
                let raw = match &schedule.timing {
                    Timing::On(trigger) => serde_json::to_string(&(project, &name, mine, trigger)),
                    _ => {
                        let mut runs = schedule.clone();
                        runs.work
                            .options
                            .retain(|k, _| !matches!(k.as_str(), "report_on" | "keep"));
                        serde_json::to_string(&(project, &name, mine, &runs))
                    }
                }
                .expect("schedule input");
                let key = crate::records::text_key(&raw);
                let entries = if schedule.enabled {
                    &mut plan.entries
                } else {
                    &mut plan.disabled
                };
                entries.insert(
                    name,
                    Definition {
                        key,
                        schedule,
                        personal: mine,
                    },
                );
            };
            for (name, entry) in &book.entries {
                if personal.is_some_and(|p| p.contains_key(name)) {
                    problems.push(format!("schedule {name} is in both this project's flow and the personal config.toml. Choose a distinct name for each."));
                } else {
                    add(name.clone(), entry.clone(), false);
                }
            }
            for (name, entry) in personal.into_iter().flatten() {
                if !book.entries.contains_key(name) {
                    add(name.clone(), entry.clone(), true);
                }
            }
            plan.problems = problems;
        }
        self.install_triggers(project, &plan, at);
        if plan.entries.is_empty() && plan.disabled.is_empty() && plan.problems.is_empty() {
            self.schedule_plans.remove(project);
        } else {
            self.schedule_plans.insert(project.clone(), plan);
        }
        let used: BTreeSet<_> = self
            .schedule_plans
            .values()
            .flat_map(|p| p.entries.values().map(|e| &e.schedule.zone))
            .collect();
        self.schedule_zones.retain(|k, _| used.contains(k));
    }

    fn install_triggers(&mut self, project: &ProjectId, plan: &Plan, at_ms: u64) {
        let position = self
            .repository_feeds
            .get(project)
            .map_or(0, |feed| feed.position());
        if let Some(queue) = self.schedule_queues.get_mut(project) {
            queue.entries.retain(|name, e| {
                e.since.is_none() || plan.entries.get(name).is_some_and(|d| d.key == e.key)
            });
        }
        for (name, d) in &plan.entries {
            if !matches!(d.schedule.timing, Timing::On(_)) {
                continue;
            }
            let queue = self.schedule_queues.entry(project.clone()).or_default();
            if queue.off(name) {
                continue;
            }
            let e = queue.entries.entry(name.clone()).or_default();
            if e.key != d.key || e.since.is_none() || e.dormant {
                *e = super::Entry::activated(&d.key, queue.serial, Some(std::mem::take(e)));
                e.since = Some(super::Activation { at_ms, position });
                e.cursor = self
                    .repository_feeds
                    .get(project)
                    .and_then(|f| f.last_change.clone());
            }
        }
    }

    pub fn match_schedules(&self, input: &crate::repository_change::Change) -> Vec<Event> {
        let p = &input.project;
        if !self.decides(&Stream::Project(p.clone()))
            || self.projects.get(p).is_none_or(|v| v.leaving)
        {
            return Vec::new();
        }
        let (Some(plan), Some(queue), Some(feed)) = (
            self.schedule_plans.get(p),
            self.schedule_queues.get(p),
            self.repository_feeds.get(p),
        ) else {
            return Vec::new();
        };
        let mut events = Vec::new();
        for (name, d) in &plan.entries {
            if let Timing::On(trigger) = &d.schedule.timing
                && let Some(e) = queue.entries.get(name)
                && e.key == d.key
                && !e.dormant
                && e.since.is_some_and(|a| feed.position() > a.position)
                && let Some(payload) = trigger.matches(input)
            {
                events.push(event(
                    p,
                    name,
                    Change::Matched {
                        payload: Box::new(payload),
                    },
                ));
            }
        }
        events
    }

    pub(crate) fn set_personal_schedules(&mut self, defs: &super::Personal, at: u64) {
        let changed: BTreeSet<_> = self
            .personal_schedules
            .keys()
            .chain(defs.keys())
            .filter(|p| self.personal_schedules.get(p) != defs.get(p))
            .cloned()
            .collect();
        self.personal_schedules.clone_from(defs);
        for project in changed {
            self.schedule_inputs(&project, at);
        }
    }

    fn schedules_here(&self, project: &ProjectId) -> bool {
        self.project_held(project).is_none()
            && self.projects.get(project).is_some_and(|p| !p.leaving)
            && self.decides(&Stream::Project(project.clone()))
    }

    pub fn schedule_zones_needed(&self) -> ZoneRequest {
        let mut needed = ZoneRequest::new();
        for (project, plan) in &self.schedule_plans {
            if !self.schedules_here(project) {
                continue;
            }
            for d in plan.entries.values() {
                let name = &d.schedule.zone;
                if !self.schedule_zones.contains_key(name) && name != "UTC" {
                    needed
                        .entry(name.clone())
                        .or_default()
                        .insert(d.key.clone());
                }
            }
        }
        needed
    }

    pub fn accept_schedule_zones(&mut self, request: &ZoneRequest, resolved: Resolved) {
        let pending = self.schedule_zones_needed();
        for (name, result) in resolved {
            if request.contains_key(&name) && request.get(&name) == pending.get(&name) {
                self.schedule_zones.insert(name, result);
            }
        }
    }

    pub(crate) fn schedule_problems(&self) -> Vec<(String, String)> {
        let mut out = self.report_problems();
        for (p, q) in &self.schedule_queues {
            for (name, entry) in &q.entries {
                if let Some(why) = &entry.waits {
                    let key = format!("schedules of {p}, {name}{WAITING}");
                    out.push((key, why.text().to_owned()));
                }
            }
        }
        for (p, plan) in &self.schedule_plans {
            let stamp = self
                .project_files
                .get(p)
                .map_or("unknown", |s| s.commit.get(..12).unwrap_or(&s.commit));
            let source = format!("{p}'s {} at {stamp}", crate::flow::FILE);
            for (n, why) in plan.problems.iter().enumerate() {
                out.push((
                    format!("schedules of {source}, entry {}", n + 1),
                    why.clone(),
                ));
            }
            for e in self
                .schedule_runs
                .values()
                .filter(|e| &e.window.project == p && e.result.is_none())
            {
                if let Some(why) = &e.retry_reason {
                    out.push((
                        format!("schedules of {p}, {} run {}", e.run.name, e.run.id),
                        why.clone(),
                    ));
                }
            }
            for (name, d) in &plan.entries {
                let place = if d.personal {
                    "personal config.toml".into()
                } else {
                    source.clone()
                };
                let key = format!("schedules of {p}, {place}, {name}");
                if let Some(Err(why)) = self.schedule_zones.get(&d.schedule.zone) {
                    out.push((
                        key,
                        format!("zone {} cannot be read. {why}", d.schedule.zone),
                    ));
                } else if let Some(problem) = self
                    .schedule_queues
                    .get(p)
                    .and_then(|q| q.entries.get(name))
                    .filter(|e| e.key == d.key)
                    .and_then(|e| e.problem.as_ref())
                {
                    out.push((format!("{key}{LAST_RUN}"), problem.description()));
                }
            }
        }
        out
    }

    pub fn schedule_removals(&self) -> Vec<Event> {
        let mut events = vec![];
        for (project, q) in &self.schedule_queues {
            if !self.decides(&Stream::Project(project.clone())) {
                continue;
            }
            for (name, active) in &q.entries {
                let current = self
                    .schedule_plans
                    .get(project)
                    .and_then(|p| p.entries.get(name));
                if current
                    .is_none_or(|d| self.project_held(project).is_some() && d.key != active.key)
                {
                    events.push(event(project, name, Change::Removed));
                }
            }
        }
        events
    }

    pub fn configure_schedules(&self, now: u64) -> Vec<Event> {
        let mut events = self.schedule_removals();
        for (project, plan) in &self.schedule_plans {
            if !self.schedules_here(project) {
                continue;
            }
            let q = self.schedule_queues.get(project);
            for (name, d) in &plan.entries {
                let active = q.and_then(|q| q.entries.get(name));
                if q.is_some_and(|q| q.off(name))
                    || active.is_some_and(|e| e.key == d.key && !e.dormant)
                {
                    continue;
                }
                if let Some(zone) = d.zone(&self.schedule_zones) {
                    let next = d.initial(project, name, &zone, now);
                    events.push(event(
                        project,
                        name,
                        Change::Enabled {
                            key: d.key.clone(),
                            next,
                        },
                    ));
                } else if active.is_some() {
                    events.push(event(project, name, Change::Removed));
                }
            }
        }
        events
    }

    fn for_each_schedule(&self, mut f: impl FnMut(&ProjectId, &str, &Definition, &super::Entry)) {
        for (p, q) in &self.schedule_queues {
            if !self.schedules_here(p) {
                continue;
            }
            let Some(plan) = self.schedule_plans.get(p) else {
                continue;
            };
            for (name, e) in &q.entries {
                if let Some(d) = plan
                    .entries
                    .get(name)
                    .filter(|d| e.key == d.key && !e.dormant)
                    && d.zone(&self.schedule_zones).is_some()
                {
                    f(p, name, d, e);
                }
            }
        }
    }

    pub fn schedule_due_ms(&self) -> Option<u64> {
        self.schedule_deadline(&BTreeSet::new())
    }

    pub fn schedule_deadline(&self, blocked: &BTreeSet<(ProjectId, String)>) -> Option<u64> {
        let mut due = None;
        self.for_each_schedule(|p, name, d, e| {
            due = due
                .into_iter()
                .chain(e.next.map(|a| a.wake_ms))
                .chain(e.ready(&d.schedule).filter(|_| {
                    blocked.is_empty() || !blocked.contains(&(p.clone(), name.to_owned()))
                }))
                .min();
        });
        due
    }

    pub fn schedule_elapsed(&self, now: u64) -> Vec<Event> {
        let mut events = vec![];
        self.for_each_schedule(|p, name, d, e| {
            if let Some(a) = e.next.filter(|a| a.wake_ms <= now)
                && let Some(zone) = d.zone(&self.schedule_zones)
            {
                events.push(event(p, name, d.elapsed(p, name, &zone, a, now)));
            }
        });
        events
    }

    pub fn schedules_ready(&self, now: u64) -> Vec<(ProjectId, String)> {
        let mut order = vec![];
        self.for_each_schedule(|p, name, d, e| {
            if let Some(at) = e.ready(&d.schedule).filter(|&at| at <= now)
                && let Some(w) = &e.waiting
            {
                order.push((
                    at,
                    std::cmp::Reverse(d.schedule.priority),
                    w.arrival,
                    p.clone(),
                    name.to_owned(),
                ));
            }
        });
        order.sort_unstable();
        order
            .into_iter()
            .map(|(_, _, _, p, name)| (p, name))
            .collect()
    }

    pub fn waiting_schedule(&self, p: &ProjectId, name: &str) -> Option<Effect> {
        let q = self.schedule_queues.get(p)?;
        let d = &self.schedule_plans.get(p)?.entries.get(name)?.schedule;
        let run = super::Run {
            name: name.to_owned(),
            id: q.serial.checked_add(1)?,
            input: q.entries.get(name)?.waiting.clone()?,
            work: d.work.clone(),
        };
        Some(Effect::RunSchedule {
            project: p.clone(),
            run: Box::new(run),
        })
    }

    pub fn request_schedule(&self, p: &ProjectId, name: &str) -> Option<Event> {
        let q = self.schedule_queues.get(p)?;
        let id = q.serial.checked_add(1)?;
        Some(event(p, name, Change::Requested { id }))
    }

    pub(crate) fn apply_schedule(
        &mut self,
        p: &ProjectId,
        name: &str,
        at: u64,
        change: &Change,
        out: &mut Vec<Effect>,
    ) {
        if !self.projects.contains_key(p) {
            return;
        }
        if let Change::Execution(run) = change {
            self.record_execution(run, at);
            return;
        }
        self.apply_report(p, name, at, change);
        let empty = Plan::default();
        let plan = self.schedule_plans.get(p).unwrap_or(&empty);
        let queue = self.schedule_queues.entry(p.clone()).or_default();
        if matches!(change, Change::Enabled { .. }) {
            queue.apply(plan, name, at, change);
            if let Some(entry) = queue.entries.get_mut(name) {
                entry.since.get_or_insert(super::Activation {
                    at_ms: at,
                    position: self.repository_feeds.get(p).map_or(0, |f| f.position()),
                });
                entry.cursor = self
                    .repository_feeds
                    .get(p)
                    .and_then(|f| f.last_change.clone());
            }
            return;
        }
        if let Some(run) = queue.apply(plan, name, at, change) {
            out.push(Effect::RunSchedule {
                project: p.clone(),
                run: Box::new(run),
            });
        }
        if matches!(change, Change::Switched { .. }) {
            self.schedule_inputs(p, at);
        }
    }
}
