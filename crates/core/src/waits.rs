//! Reasons the next stage waits and the open issues it depends on.

use crate::flow::Flow;
use crate::ids::{MachineId, ProjectId};
use crate::model::{Issue, Role, Stage, Step};
use crate::text;
use crate::view::{Dependency, Wait, WaitKind};
use crate::world::{LOCAL, World};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

impl World {
    pub(crate) fn wait_reasons(&self, issue: &Issue, flow: &Flow) -> Vec<Wait> {
        if issue.stage == Stage::Done {
            return Vec::new();
        }
        let mut waits = self.stage_waits(issue);
        let mut add = |kind, words| waits.push(Wait { kind, words });
        if self.held && issue.merged.is_empty() {
            add(WaitKind::Held, "daemon is held".into());
        }
        if let Some(agent) = self.stopped_by(&issue.id) {
            add(WaitKind::Stopped, format!("stopped by a person ({agent})"));
        }
        if issue.merged.is_empty()
            && !self.project_leaving(issue)
            && let Some(group) = issue.group.as_ref().and_then(|g| self.groups.get(g))
            && let Some(what) = self.unlisted(group, issue)
        {
            let why = text::unlisted_reason(&group.id, &what);
            add(WaitKind::OutOfScope, format!("out of scope ({why})"));
        }
        if let Some(words) = self.milestone_wait(issue, flow) {
            add(WaitKind::Milestone, words);
        }
        if let Some(round) = self.bug_test_due(issue) {
            add(
                WaitKind::BugTest,
                format!("bug test due for review round {round}"),
            );
        }
        if !self.slots.is_empty()
            && let Some(machine) = self.waiting_for_build_slot(issue)
        {
            let holders: Vec<_> = self
                .slot_holders
                .iter()
                .filter(|(_, on)| **on == machine)
                .map(|(id, _)| id.to_string())
                .collect();
            let mut why = format!("no free build slot on {machine}");
            if !holders.is_empty() {
                why.push_str(&format!(" (held by {})", holders.join(", ")));
            }
            add(WaitKind::Slot, why);
        }
        if self
            .disk_limits
            .keys()
            .any(|m| self.disk_short(m).is_some())
            && let Some(machine) = self.next_start_machine(issue)
            && let Some((free, limit)) = self.disk_short(&machine)
        {
            let free = crate::disk::gigabytes(free);
            add(
                WaitKind::Disk,
                format!("disk on {machine} is below its floor ({free} free, limit {limit} GB)"),
            );
        }
        waits
    }

    fn waiting_for_build_slot(&self, issue: &Issue) -> Option<MachineId> {
        if issue.stage != Stage::Ready {
            return self.slot_short(issue).filter(|m| !self.slot_free(m));
        }
        let repos = self.repos_of(issue);
        let pinned = self.machine_for(&issue.id, Role::Author);
        let allowed = |m: &MachineId| pinned.as_ref().is_none_or(|p| p == m);
        let folders = self.free_folders(&repos, |f| allowed(&f.machine))?;
        let on = &self.folders.get(folders.first()?)?.machine;
        if self.slot_free(on)
            || (pinned.is_none()
                && self
                    .free_folders(&repos, |f| self.slot_free(&f.machine))
                    .is_some())
        {
            return None;
        }
        Some(on.clone())
    }

    fn next_start_machine(&self, issue: &Issue) -> Option<MachineId> {
        let folder = || {
            self.folders
                .get(issue.folder.as_ref()?)
                .map(|f| f.machine.clone())
        };
        let role = match issue.stage {
            Stage::New | Stage::Refining => Role::Refiner,
            Stage::Ready => {
                if let Some(chosen) = self.author_folders(issue) {
                    return Some(self.folders.get(chosen.first()?)?.machine.clone());
                }
                let repos = self.repos_of(issue);
                let pinned = self.machine_for(&issue.id, Role::Author);
                let allowed = |m: &MachineId| pinned.as_ref().is_none_or(|p| p == m);
                if self
                    .free_folders(&repos, |f| {
                        allowed(&f.machine) && self.disk_short(&f.machine).is_none()
                    })
                    .is_some()
                {
                    return None;
                }
                let chosen = self.free_folders(&repos, |f| allowed(&f.machine))?;
                return Some(self.folders.get(chosen.first()?)?.machine.clone());
            }
            _ if matches!(issue.stage, Stage::Working | Stage::Fixing { .. })
                || issue.fixing_in_review() =>
            {
                return self
                    .running(&issue.id, Role::Author)
                    .is_none()
                    .then(|| folder().unwrap_or_else(|| MachineId::new(LOCAL)));
            }
            Stage::InReview { .. } if self.bug_test_due(issue).is_some() => return folder(),
            Stage::InReview { .. } if !issue.review_ok && !issue.review_waived => Role::Reviewer,
            Stage::Arbitration { .. } if !issue.review_ok => Role::Arbiter,
            _ => return None,
        };
        self.running(&issue.id, role)
            .is_none()
            .then(|| self.reader_place(issue, role).0)
    }

    pub(crate) fn dependencies(
        &self,
        issue: &Issue,
        flows: &BTreeMap<&ProjectId, Flow>,
        waits: &mut Vec<Wait>,
    ) -> (Vec<String>, Vec<Dependency>) {
        let mut open = Vec::new();
        let mut chain = Vec::new();
        if issue.depends_on.is_empty() && issue.pieces.is_empty() {
            return (open, chain);
        }
        let group = if issue.stage == Stage::Ready {
            self.stage_group(issue, Step::Author)
                .as_ref()
                .or(issue.group.as_ref())
                .and_then(|id| self.groups.get(id))
        } else {
            None
        };
        if issue.stage == Stage::Ready && issue.depends_on.contains(&issue.id) {
            let stage = flows[&issue.id.project]
                .place(issue)
                .map_or_else(|| text::stage(issue.stage), |p| p.stage);
            waits.push(Wait {
                kind: WaitKind::Blocker,
                words: text::blocker_wait(&issue.id, &[], &format!("not done ({stage})")),
            });
        }
        let mut seen = BTreeSet::from([&issue.id]);
        let mut next = VecDeque::from([(issue, Vec::new())]);
        while let Some((from, through)) = next.pop_front() {
            for id in from.depends_on.iter().chain(&from.pieces) {
                if !seen.insert(id) {
                    continue;
                }
                let on = self.issues.get(id);
                if on.is_some_and(|i| i.stage == Stage::Done) {
                    continue;
                }
                let stage = on.map(|i| {
                    let mut path = through.clone();
                    path.push(id.clone());
                    next.push_back((i, path));
                    flows
                        .get(&id.project)
                        .map_or_else(
                            || self.project_flow(&id.project).place(i),
                            |flow| flow.place(i),
                        )
                        .map_or_else(|| text::stage(i.stage), |p| p.stage)
                });
                if through.is_empty() {
                    open.push(id.to_string());
                }
                if issue.stage == Stage::Ready {
                    let why = group
                        .and_then(|g| {
                            self.dependency_hold(g, id)
                                .map(|hold| text::hold_reason(&g.id, &hold))
                        })
                        .unwrap_or_else(|| match (&stage, id.unmatched()) {
                            (_, Some(_)) => "out of scope (no group covers it)".to_owned(),
                            (Some(name), _) => format!("not done ({name})"),
                            (None, _) => "never synced".to_owned(),
                        });
                    waits.push(Wait {
                        kind: WaitKind::Blocker,
                        words: text::blocker_wait(id, &through, &why),
                    });
                }
                chain.push(Dependency {
                    id: id.to_string(),
                    stage,
                });
            }
        }
        (open, chain)
    }
}
