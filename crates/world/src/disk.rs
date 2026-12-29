//! The free space on the disk that holds each machine's work folders, and its two limits in
//! the machine file: below `disk_free_min` only issues with a worktree there go on, and
//! below `disk_free_stop` nothing starts there but a `low_disk` schedule.

use temet_work_model::disk::KEY;
pub use temet_work_model::disk::{
    FREE_STOP, GB, Hold, Limits, STALE_MS, WAITING, gigabytes, of_disk, waiting,
};

use std::collections::{BTreeMap, BTreeSet};

use crate::effect::Effect;
use crate::ids::{IssueId, MachineId};
use crate::model::{DiskReading, Role, Stage};
use crate::world::World;

#[cfg(any(test, feature = "fixture"))]
thread_local! {
    pub static PASSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl World {
    /// This machine, listed work folders and the candidates of waiting schedules.
    pub fn disk_machines(&self) -> Vec<MachineId> {
        let mut machines: BTreeSet<MachineId> = self
            .folders
            .values()
            .filter(|f| !f.leaving)
            .map(|f| f.machine.clone())
            .collect();
        let queued = self
            .schedule_queues
            .values()
            .any(|q| q.entries.values().any(|e| e.waiting.is_some()));
        if queued {
            machines.extend(self.slots.keys().chain(self.disk_limits.keys()).cloned());
        }
        machines.extend(
            self.schedule_runs
                .values()
                .filter(|e| e.result.is_none() && e.run.work.action.on_machine())
                .map(|e| e.target.machine.clone()),
        );
        machines.insert(self.here().clone());
        let reached = self.reached();
        machines.retain(|m| reached.host(m).is_ok());
        machines.into_iter().collect()
    }

    /// The paths on `machine` whose disks are read: each work folder there the
    /// configuration still lists, then the daemon's worktrees and readers'
    /// folders, each once.
    pub fn disk_paths(&self, machine: &MachineId) -> Vec<String> {
        let mut paths: Vec<String> = Vec::new();
        let folders = self
            .folders
            .values()
            .filter(|f| !f.leaving && &f.machine == machine)
            .flat_map(|f| [Some(f.path.clone()), f.work.clone()])
            .flatten();
        let daemon = [&self.worktrees, &self.readers]
            .into_iter()
            .flatten()
            .map(|p| p.to_string_lossy().into_owned());
        for path in folders.chain(daemon) {
            if !path.is_empty() && !paths.contains(&path) {
                paths.push(path);
            }
        }
        paths
    }

    /// The free bytes and the `disk_free_min` of `machine`, when its latest reading
    /// is below it. A machine with no limit, or not read yet, is never short.
    pub fn disk_short(&self, machine: &MachineId) -> Option<(u64, u64)> {
        self.disk_hold(machine)?;
        Some((
            self.disk_free.get(machine)?.free_bytes,
            self.disk_limits.get(machine)?.free_min,
        ))
    }

    /// What the disk of `machine` holds back; none when it has room, no limit or no reading.
    pub fn disk_hold(&self, machine: &MachineId) -> Option<Hold> {
        let limits = self.disk_limits.get(machine)?;
        limits.hold(self.disk_free.get(machine)?.free_bytes)
    }

    /// Whether the disk of `machine` keeps an agent of `role` on `issue`, or a command of
    /// `issue` for no role, from starting there.
    pub fn disk_holds(
        &self,
        machine: &MachineId,
        issue: Option<&IssueId>,
        role: Option<Role>,
    ) -> bool {
        match self.disk_hold(machine) {
            None => false,
            Some(Hold::NewWork) => {
                let goes_on = matches!(
                    role,
                    None | Some(Role::Author | Role::Reviewer | Role::Arbiter)
                );
                !(goes_on && issue.is_some_and(|i| self.worktree_on(i, machine)))
            }
            Some(Hold::Everything | Hold::Unknown) => true,
        }
    }

    /// Whether `issue` holds a folder on `machine` that is ready for it and an author of
    /// it has started there.
    fn worktree_on(&self, issue: &IssueId, machine: &MachineId) -> bool {
        let Some(i) = self.issues.get(issue) else {
            return false;
        };
        i.folder
            .iter()
            .chain(&i.other_folders)
            .filter_map(|id| self.folders.get(id))
            .any(|f| {
                &f.machine == machine && f.holder.as_ref() == Some(issue) && f.ready_for(issue)
            })
            && self.agents.values().any(|a| {
                a.role == Role::Author
                    && a.issue.as_ref() == Some(issue)
                    && &a.machine == machine
                    && a.discussion.is_none()
                    && (!a.not_started || a.resumed_from.is_some())
            })
    }

    pub fn disk_crossings(
        &self,
        now: u64,
        samples: &mut BTreeMap<MachineId, u64>,
        scope_changed: bool,
    ) -> Vec<crate::Event> {
        use crate::repository_change::{Change, Detail, Source, Update};
        if scope_changed {
            samples.retain(|m, _| self.disk_free.contains_key(m));
        }
        let mut fresh = BTreeSet::new();
        for (machine, reading) in &self.disk_free {
            if reading.read_ms <= now
                && now - reading.read_ms <= STALE_MS
                && samples.get(machine).is_none_or(|t| *t < reading.read_ms)
            {
                samples.insert(machine.clone(), reading.read_ms);
                if self.disk_limits.contains_key(machine) {
                    fresh.insert(machine);
                }
            }
        }
        if fresh.is_empty() && !scope_changed {
            return Vec::new();
        }
        let local = self.here();
        let mut events = Vec::new();
        for (p, project) in &self.projects {
            let feed = self.repository_feeds.get(p);
            if fresh.is_empty() && feed.is_none_or(|f| f.disk.is_empty()) {
                continue;
            }
            if project.leaving || !self.decides(&crate::Stream::Project(p.clone())) {
                continue;
            }
            let machines: BTreeSet<_> = self
                .folders
                .values()
                .filter(|f| !f.leaving && &f.project == p)
                .map(|f| &f.machine)
                .chain([local])
                .filter(|m| self.disk_limits.contains_key(*m))
                .collect();
            let mut position = feed.map_or(0, |f| f.position());
            let mut update = Update::default();
            for (m, state) in feed.into_iter().flat_map(|f| &f.disk) {
                if !machines.contains(m) {
                    update.cleared.insert(m.clone(), None);
                } else if state
                    .limit
                    .is_some_and(|l| l != self.disk_limits[m].free_min)
                    && !fresh.contains(m)
                {
                    update.cleared.insert(m.clone(), Some(now));
                }
            }
            for machine in machines.intersection(&fresh).copied() {
                let state = feed.and_then(|f| f.disk.get(machine));
                if state.is_some_and(|old| self.disk_free[machine].read_ms <= old.at_ms) {
                    continue;
                }
                let previous = state.and_then(|s| s.limit);
                if let Some((free_bytes, disk_free_min)) = self.disk_short(machine) {
                    if previous == Some(disk_free_min) {
                        continue;
                    }
                    position += 1;
                    events.push(crate::Event::RepositoryChanged {
                        change: Box::new(Change {
                            project: p.clone(),
                            id: format!("disk-{p}-{position}"),
                            at_ms: now,
                            source: Source::Machine,
                            detail: Detail::LowDisk {
                                machine: machine.clone(),
                                free_bytes,
                                disk_free_min,
                            },
                        }),
                    });
                } else if previous.is_some() {
                    update.cleared.insert(machine.clone(), Some(now));
                }
            }
            if !update.cleared.is_empty() {
                events.push(crate::Event::RepositoryObserved {
                    project: p.clone(),
                    update: Box::new(update),
                });
            }
        }
        events
    }

    /// The machine `effect` would start something on: an agent, or the
    /// preparation of a work folder. `None` for an effect that starts nothing.
    pub fn start_machine(&self, effect: &Effect) -> Option<MachineId> {
        let folder_machine = |f| self.folders.get(f).map(|f| f.machine.clone());
        match effect {
            Effect::StartAgent {
                role,
                issue,
                folder,
                ..
            } => match folder {
                Some(f) => folder_machine(f),
                None if *role == Role::Author => Some(self.issue_machine(self.issues.get(issue)?)),
                None => Some(self.reader_place(self.issues.get(issue)?, *role).0),
            },
            Effect::StartReview { issue, .. } if self.running(issue, Role::Reviewer).is_none() => {
                Some(self.reader_place(self.issues.get(issue)?, Role::Reviewer).0)
            }
            Effect::Discuss { issue, role, .. } => {
                Some(self.reader_place(self.issues.get(issue)?, *role).0)
            }
            Effect::ResumeAgent { agent, .. } => Some(self.agents.get(agent)?.machine.clone()),
            Effect::Run { launch, .. } => Some(launch.machine.clone()),
            Effect::Warm { spec } => Some(spec.machine.clone()),
            Effect::RunSchedule { run, .. } if run.work.action.on_machine() => {
                let named = run.work.options.get("machine").and_then(|v| v.as_str());
                Some(named.map_or_else(
                    || self.here().clone(),
                    |m| self.on(&MachineId::new(m)).clone(),
                ))
            }
            Effect::RunCase { project, .. } => Some(self.case_machine(project)),
            Effect::RunMergeCheck { issue, repo } => {
                Some(self.on(&self.merge_command(issue, repo)?.on).clone())
            }
            Effect::RunAfterMerge { project } => {
                let q = &self.projects.get(project)?.after_merge;
                Some(
                    self.on(&q.running.as_ref()?.commands.get(q.slot())?.on)
                        .clone(),
                )
            }
            Effect::Prepare { folder, .. } => folder_machine(folder),
            Effect::PrepareReview { issue, repo, .. } => Some(
                self.stage_folder(self.issues.get(issue)?, repo)?
                    .machine
                    .clone(),
            ),
            Effect::RunStage { issue, .. } => {
                let run = &self.issues.get(issue)?.pending_command()?.run;
                Some(self.on(&run.on).clone())
            }
            Effect::RunBugTest { issue, .. } => {
                folder_machine(self.issues.get(issue)?.folder.as_ref()?)
            }
            Effect::Investigate { group } => {
                Some(self.investigator_place(self.groups.get(group)?).0)
            }
            Effect::Analyse { group } => Some(self.analyst_place(self.groups.get(group)?).0),
            _ => None,
        }
    }

    /// Whether the disk of the machine `effect` starts on holds it back
    /// ([`World::disk_holds`]). The loop drops it, and [`World::missing`] asks again
    /// after each batch.
    pub(crate) fn waits_for_disk(&self, effect: &Effect) -> bool {
        if let Effect::RunSchedule { run, .. } = effect
            && run.low_disk()
        {
            return false;
        }
        let Some(machine) = self.start_machine(effect) else {
            return false;
        };
        let (issue, role) = match effect {
            Effect::StartAgent { issue, role, .. } => (Some(issue), Some(*role)),
            Effect::StartReview { issue, .. } => (Some(issue), Some(Role::Reviewer)),
            Effect::ResumeAgent { agent, .. } => {
                let a = self.agents.get(agent).filter(|a| a.discussion.is_none());
                (a.and_then(|a| a.issue.as_ref()), a.map(|a| a.role))
            }
            Effect::Run { launch, .. } => (launch.disk_issue(), Some(launch.brief.role)),
            Effect::PrepareReview { issue, .. }
            | Effect::RunStage { issue, .. }
            | Effect::RunBugTest { issue, .. }
            | Effect::RunMergeCheck { issue, .. } => (Some(issue), None),
            _ => (None, None),
        };
        self.disk_holds(&machine, issue, role)
    }

    /// The open issues whose next start or command each machine's disk holds back; works
    /// nothing out while no machine is short.
    pub fn disk_waits(&self) -> BTreeMap<MachineId, Vec<IssueId>> {
        let mut waits: BTreeMap<MachineId, Vec<IssueId>> = BTreeMap::new();
        if !self.disk_limits.keys().any(|m| self.disk_hold(m).is_some()) {
            return waits;
        }
        #[cfg(any(test, feature = "fixture"))]
        PASSES.set(PASSES.get() + 1);
        let mut pass = crate::workflow::Pass::default();
        for i in self
            .issues
            .values()
            .filter(|i| !matches!(i.stage, Stage::New | Stage::Done))
        {
            let held = self.disk_held(i);
            if held.is_empty() || pass.blocked(self, i) {
                continue;
            }
            for machine in held {
                waits.entry(machine).or_default().push(i.id.clone());
            }
        }
        waits
    }

    /// The name and gigabytes of the limit that holds `machine`, with its free bytes.
    pub(crate) fn disk_limit_hit(&self, machine: &MachineId) -> Option<(&'static str, u64, u64)> {
        let (key, gb) = self
            .disk_limits
            .get(machine)?
            .behind(self.disk_hold(machine)?);
        Some((key, gb, self.disk_free.get(machine)?.free_bytes))
    }

    /// A Problems line for each machine its disk holds, by its key (`disk on MACHINE`): the
    /// limit it is below, what still starts and the issues waiting, with how old the reading
    /// is once it is older than [`STALE_MS`] at `now_ms`.
    pub fn disk_problems(&self, now_ms: u64) -> BTreeMap<String, String> {
        let waits = self.disk_waits();
        self.disk_machines()
            .into_iter()
            .filter_map(|m| {
                let hold = self.disk_hold(&m)?;
                let (key, limit, free) = self.disk_limit_hit(&m)?;
                let age = self
                    .disk_free
                    .get(&m)
                    .map_or(0, |r| now_ms.saturating_sub(r.read_ms));
                let old = if age > STALE_MS {
                    format!(", read {} minutes ago", age / 60_000)
                } else {
                    String::new()
                };
                let waiting = waiting(waits.get(&m).map_or(&[][..], Vec::as_slice));
                Some((
                    format!("{KEY}{m}"),
                    format!(
                        "{} free on the disk of its work folders, below its {key} of \
                         {limit} GB; {}{waiting}{old}",
                        gigabytes(free),
                        hold.says()
                    ),
                ))
            })
            .collect()
    }

    /// What `temet-work status` says of `machine`'s disk: its free space, its limits, and
    /// while it is below one, which, what still starts and the issues `waits` lists.
    pub fn disk_line(&self, machine: &MachineId, waits: &[String]) -> String {
        let free = self.disk_free.get(machine).map_or_else(
            || "not read yet".to_string(),
            |r: &DiskReading| format!("{} free", gigabytes(r.free_bytes)),
        );
        let limit = match self.disk_limits.get(machine) {
            None => "no limit".to_string(),
            Some(l) if l.free_stop == l.free_min => format!("disk_free_min {} GB", l.free_min),
            Some(l) => format!(
                "disk_free_min {} GB, disk_free_stop {} GB",
                l.free_min, l.free_stop
            ),
        };
        let held = match (self.disk_hold(machine), self.disk_limit_hit(machine)) {
            (Some(hold), Some((key, ..))) => {
                format!("; below {key}, {}{}", hold.says(), waiting(waits))
            }
            _ => String::new(),
        };
        format!("{free}, {limit}{held}")
    }
}
