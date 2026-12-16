//! Admission of sessions and project commands on a machine.

use crate::ids::{MachineId, ProjectId};
use crate::model::{AgentState, Role};
use crate::{Effect, Stream, World};
use std::collections::BTreeSet;

#[cfg(test)]
thread_local! {
    pub(crate) static SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub struct Slot {
    pub owner: Stream,
    pub machine: MachineId,
    pub command: bool,
    pub job: String,
}

impl World {
    pub fn slot_limit(&self, slot: &Slot) -> Option<usize> {
        let m = self.slots.get(&slot.machine)?;
        if slot.command { m.commands } else { m.sessions }
    }

    pub fn session_allowed(&self, launch: &crate::launch::Launch) -> bool {
        let m = &launch.machine;
        let eligible = match &launch.brief.issue {
            Some(id) => self.accepts(
                m,
                &self
                    .issues
                    .get(id)
                    .map_or_else(|| id.project.clone(), |i| self.folders_of(i)),
            ),
            None => self.accepts_group(m, &launch.group),
        };
        if self.disk_short(m).is_some() || !eligible {
            return false;
        }
        self.slots.get(m).and_then(|l| l.sessions).is_none_or(|n| {
            let used = self.slots_in_use(m);
            let key = crate::admission::Key::new(
                &launch.group,
                launch.brief.issue.as_ref(),
                launch.brief.role,
            );
            let owned = self.held_slots().any(|s| {
                !s.command && &s.machine == m && s.owner == key.stream() && s.job == key.to_string()
            });
            used < n || (owned && used == n)
        })
    }

    pub fn accepts(&self, machine: &MachineId, project: &ProjectId) -> bool {
        self.slots
            .get(machine)
            .and_then(|m| m.accept.as_ref())
            .is_none_or(|ps| ps.contains(project))
    }

    pub(crate) fn slot_for(&self, e: &Effect) -> Option<Slot> {
        use Effect::*;
        let machine = self.start_machine(e)?;
        if let RunSchedule { project, run } = e {
            return Some(run.slot(project, machine));
        }
        if let Warm { spec } = e {
            return Some(Slot {
                owner: Stream::Project(spec.project.clone()),
                machine,
                command: false,
                job: format!("{} warm {}", spec.project, spec.stage),
            });
        }
        let (owner, role) = match e {
            Discuss { issue, role, .. } | StartAgent { issue, role, .. } => {
                (Stream::Issue(issue.clone()), Some(*role))
            }
            StartReview { issue, .. } => (Stream::Issue(issue.clone()), Some(Role::Reviewer)),
            Investigate { .. } | Analyse { .. } => (
                Stream::Global,
                Some(if matches!(e, Investigate { .. }) {
                    Role::Investigator
                } else {
                    Role::Analyst
                }),
            ),
            ResumeAgent { agent, .. } => {
                let a = self.agents.get(agent)?;
                (Stream::Issue(a.issue.clone()?), Some(a.role))
            }
            Run { launch, .. } => (
                launch
                    .brief
                    .issue
                    .clone()
                    .map_or(Stream::Global, Stream::Issue),
                Some(launch.brief.role),
            ),
            Prepare { issue, folder } => {
                let f = self.folders.get(folder)?;
                self.setup_command(&f.project)?;
                (Stream::Issue(issue.clone()), None)
            }
            PrepareReview { issue, .. }
                if matches!(
                    self.issues.get(issue)?.preparing()?.action,
                    crate::stage_check::Action::Rebase { .. }
                ) =>
            {
                return None;
            }
            RunStage { issue, .. }
            | RunBugTest { issue, .. }
            | PrepareReview { issue, .. }
            | RunMergeCheck { issue, .. } => (Stream::Issue(issue.clone()), None),
            RunCase { project, .. } | RunAfterMerge { project } => {
                (Stream::Project(project.clone()), None)
            }
            _ => return None,
        };
        let job = match (&owner, role) {
            (Stream::Issue(i), Some(r)) => format!("{i} {}", r.name()),
            (_, Some(r)) => {
                let group = match e {
                    Run { launch, .. } => &launch.group,
                    Investigate { group } | Analyse { group } => group,
                    _ => return None,
                };
                format!("{group} {}", r.name())
            }
            _ => e.describe(),
        };
        Some(Slot {
            owner,
            machine,
            command: role.is_none(),
            job,
        })
    }

    pub fn setup_command(&self, project: &ProjectId) -> Option<String> {
        self.flow_of(project)
            .0
            .facts
            .setup
            .or_else(|| {
                self.text_at(
                    &crate::settings::Scope::Project(project.clone()),
                    None,
                    "setup",
                )
            })
            .filter(|s| !s.trim().is_empty())
    }

    fn accepts_group(&self, machine: &MachineId, group: &crate::ids::GroupId) -> bool {
        self.slots.get(machine).is_none_or(|m| m.accept.is_none())
            || self.groups.get(group).is_some_and(|g| {
                let mut projects = g
                    .projects
                    .iter()
                    .chain(
                        g.areas
                            .iter()
                            .filter_map(|id| self.areas.get(id))
                            .flat_map(|a| &a.projects),
                    )
                    .peekable();
                projects.peek().is_some() && projects.all(|p| self.accepts(machine, p))
            })
    }

    pub(crate) fn eligible(&self, e: &Effect, s: &Slot) -> bool {
        if self.waits_for_disk(e) {
            return false;
        }
        if let Some(p) = self.slot_project(e, s) {
            return self.accepts(&s.machine, &p);
        }
        match e {
            Effect::Run { launch, .. } => self.accepts_group(&s.machine, &launch.group),
            Effect::Investigate { group } | Effect::Analyse { group } => {
                self.accepts_group(&s.machine, group)
            }
            _ => false,
        }
    }

    pub(crate) fn slot_project(&self, e: &Effect, s: &Slot) -> Option<ProjectId> {
        match e {
            Effect::PrepareReview { repo, .. } | Effect::RunMergeCheck { repo, .. } => {
                Some(repo.clone())
            }
            Effect::Prepare { folder, .. } => Some(self.folders.get(folder)?.project.clone()),
            _ => match &s.owner {
                Stream::Issue(i) => Some(
                    self.issues
                        .get(i)
                        .map_or_else(|| i.project.clone(), |i| self.folders_of(i)),
                ),
                Stream::Project(p) => Some(p.clone()),
                Stream::Global | Stream::Origin(_) => None,
            },
        }
    }

    pub(crate) fn granted(&self, s: &Slot) -> bool {
        self.requests
            .get(s)
            .is_some_and(|n| *n == 0 || self.grants.get(s) == Some(n))
    }

    pub(crate) fn held_slots(&self) -> impl Iterator<Item = &Slot> {
        self.active_slots.iter().chain(
            self.requests
                .keys()
                .filter(|s| !self.active_slots.contains(*s) && self.granted(s)),
        )
    }

    pub fn holders(&self, machine: &MachineId, command: bool) -> Vec<String> {
        let mut holders: Vec<_> = self
            .held_slots()
            .filter(|s| s.machine == *machine && s.command == command)
            .map(|s| s.job.clone())
            .collect();
        if !command {
            holders.extend(
                self.agents
                    .values()
                    .filter(|a| a.machine == *machine && a.state != AgentState::Ended)
                    .map(|a| {
                        let who = a
                            .issue
                            .as_ref()
                            .map_or_else(|| a.group.to_string(), ToString::to_string);
                        format!("{who} {} ({})", a.role.name(), a.id)
                    }),
            );
            holders.extend(
                self.live_warms(machine)
                    .map(|s| format!("{} warm {}", s.spec.project, s.spec.stage)),
            );
        }
        holders
    }

    pub fn slots_in_use(&self, machine: &MachineId) -> usize {
        self.once(
            |m| &mut m.sessions,
            machine.clone(),
            || self.count_sessions(machine),
        )
    }

    fn count_sessions(&self, machine: &MachineId) -> usize {
        #[cfg(test)]
        SCANS.set(SCANS.get() + 1);
        self.agents
            .values()
            .filter(|a| a.machine == *machine && a.state != AgentState::Ended)
            .count()
            + self
                .held_slots()
                .filter(|s| s.machine == *machine && !s.command)
                .count()
            + self.live_warms(machine).count()
    }

    pub fn slot_free(&self, machine: &MachineId) -> bool {
        self.slots
            .get(machine)
            .and_then(|m| m.sessions)
            .is_none_or(|n| self.slots_in_use(machine) < n)
    }

    pub(crate) fn room_for(&self, s: &Slot) -> bool {
        self.slot_limit(s).is_none_or(|n| {
            let used = if s.command {
                self.held_slots()
                    .filter(|j| j.command && j.machine == s.machine)
                    .count()
            } else {
                self.slots_in_use(&s.machine)
            };
            used < n || (self.granted(s) && used <= n)
        })
    }

    pub fn waits_for_slot(&self, e: &Effect) -> bool {
        if self.slots.is_empty() && self.active_slots.is_empty() && self.requests.is_empty() {
            return false;
        }
        self.slot_for(e).is_some_and(|s| {
            !self.eligible(e, &s) || !self.room_for(&s) || self.active_slots.contains(&s)
        })
    }

    pub(crate) fn idle_for_capacity(&self) -> Vec<Effect> {
        let mut full = BTreeSet::new();
        for m in self.slots.keys().filter(|m| !self.slot_free(m)) {
            if self.requests.keys().any(|s| {
                !s.command
                    && &s.machine == m
                    && !self.granted(s)
                    && !matches!(s.owner, Stream::Issue(_))
            }) || self.issues.values().any(|i| {
                self.disk_short(m).is_none()
                    && self.next_start_machine(i).as_ref() == Some(m)
                    && self.accepts(m, &self.folders_of(i))
                    && (i.stage != crate::model::Stage::Ready || self.waits_for_author(i))
            }) {
                full.insert(m.clone());
            }
        }
        self.agents
            .values()
            .filter(|a| {
                a.state == AgentState::Idle
                    && !a.by_person
                    && self.looks_after(&a.id)
                    && a.issue
                        .as_ref()
                        .and_then(|id| self.issues.get(id))
                        .is_some_and(|i| {
                            !self.needs(i, a.role) && self.unheard(&i.id, a.role).is_empty()
                        })
                    && full.remove(&a.machine)
            })
            .map(|a| Effect::StopAgent {
                agent: a.id.clone(),
            })
            .collect()
    }
}
