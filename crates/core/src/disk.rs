//! The free space on the disk that holds each machine's work folders, and the
//! limit a person sets for it (`disk_free_min` in the machine file). Below its
//! limit a machine starts no new agent; the agents running there go on.

use std::collections::{BTreeMap, BTreeSet};

use crate::effect::Effect;
use crate::ids::MachineId;
use crate::model::{DiskReading, Role};
use crate::world::World;

/// Bytes in a gigabyte, as `disk_free_min` counts them.
pub const GB: u64 = 1_000_000_000;

/// How old a reading may be before the Problems line says how old it is.
pub const STALE_MS: u64 = 5 * 60_000;

/// The start of the key of each machine's Problems line.
const KEY: &str = "disk on ";

/// Whether `key` is a machine's disk line in Problems, so the host can drop
/// the old ones before it puts in the current ones.
pub fn of_disk(key: &str) -> bool {
    key.starts_with(KEY)
}

/// `bytes` as gigabytes, to one decimal place: `12.3 GB`.
pub fn gigabytes(bytes: u64) -> String {
    let tenths = bytes / (GB / 10);
    format!("{}.{} GB", tenths / 10, tenths % 10)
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

    /// The free bytes and the limit in gigabytes of `machine`, when it has a
    /// limit and its latest reading is below it. A machine with no limit, or
    /// not read yet, is never short.
    pub fn disk_short(&self, machine: &MachineId) -> Option<(u64, u64)> {
        let limit = *self.disk_limits.get(machine)?;
        let reading = self.disk_free.get(machine)?;
        (reading.free_bytes < limit.saturating_mul(GB)).then_some((reading.free_bytes, limit))
    }

    pub(crate) fn disk_crossings(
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
                } else if state.limit.is_some_and(|l| l != self.disk_limits[m])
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

    /// Whether `effect` would start something on a machine whose disk is below
    /// its limit ([`World::disk_short`]). The loop drops it, and
    /// [`World::missing`] asks again after each batch.
    pub(crate) fn waits_for_disk(&self, effect: &Effect) -> bool {
        if let Effect::RunSchedule { run, .. } = effect
            && run.low_disk()
        {
            return false;
        }
        self.start_machine(effect)
            .is_some_and(|m| self.disk_short(&m).is_some())
    }

    /// A Problems line for each machine below its limit, by its key
    /// (`disk on MACHINE`): its free space and its limit, with how old the
    /// reading is once it is older than [`STALE_MS`] at `now_ms`.
    pub fn disk_problems(&self, now_ms: u64) -> BTreeMap<String, String> {
        self.disk_machines()
            .into_iter()
            .filter_map(|m| {
                let (free, limit) = self.disk_short(&m)?;
                let age = self
                    .disk_free
                    .get(&m)
                    .map_or(0, |r| now_ms.saturating_sub(r.read_ms));
                let old = if age > STALE_MS {
                    format!(", read {} minutes ago", age / 60_000)
                } else {
                    String::new()
                };
                Some((
                    format!("{KEY}{m}"),
                    format!(
                        "{} free on the disk of its work folders, below its disk_free_min of \
                         {limit} GB; no new agent starts there{old}",
                        gigabytes(free)
                    ),
                ))
            })
            .collect()
    }

    /// What `temet-work status` says of `machine`'s disk: its free space or
    /// that it is not read yet, then its limit or that it has none, and that no
    /// agent starts there while it is below the limit.
    pub fn disk_line(&self, machine: &MachineId) -> String {
        let free = self.disk_free.get(machine).map_or_else(
            || "not read yet".to_string(),
            |r: &DiskReading| format!("{} free", gigabytes(r.free_bytes)),
        );
        let limit = self
            .disk_limits
            .get(machine)
            .map_or_else(|| "no limit".to_string(), |gb| format!("limit {gb} GB"));
        let held = if self.disk_short(machine).is_some() {
            "; no agent starts there"
        } else {
            ""
        };
        format!("{free}, {limit}{held}")
    }
}
