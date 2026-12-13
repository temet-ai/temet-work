//! Reasons the next stage waits and the open issues it depends on.

use crate::flow::Flow;
use crate::ids::MachineId;
use crate::model::{Issue, Role, Stage, Step};
use crate::placement::Why;
use crate::text;
use crate::view::{Dependency, StageWord, Wait, WaitKind};
use crate::world::{LOCAL, World};
use std::collections::{BTreeSet, VecDeque};

impl World {
    pub(crate) fn wait_reasons(&self, issue: &Issue, flow: &Flow) -> Vec<Wait> {
        if issue.stage == Stage::Done {
            return Vec::new();
        }
        let mut waits = self.stage_waits(issue);
        let mut add = |kind, words| waits.push(Wait { kind, words });
        for id in issue.folder.iter().chain(&issue.other_folders) {
            if let Some(hold) = self.branch_holds.get(&(id.clone(), issue.id.clone()))
                && self
                    .folders
                    .get(id)
                    .is_some_and(|f| !f.ready_for(&issue.id))
            {
                add(
                    WaitKind::BranchInUse,
                    format!("branch {} is checked out in {}", hold.branch, hold.holder),
                );
            }
        }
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
        {
            let start = self.next_start_machine(issue);
            let bug_test = self
                .bug_test_due(issue)
                .and(issue.folder.as_ref())
                .and_then(|id| self.folders.get(id))
                .map(|f| &f.machine)
                .filter(|m| Some(*m) != start.as_ref());
            for machine in start.iter().chain(bug_test) {
                if let Some((free, limit)) = self.disk_short(machine) {
                    let free = crate::disk::gigabytes(free);
                    add(
                        WaitKind::Disk,
                        format!(
                            "disk on {machine} is below its floor ({free} free, limit {limit} GB)"
                        ),
                    );
                }
            }
        }
        if issue.stage == Stage::Ready
            && !(issue.depends_on.is_empty() && issue.pieces.is_empty())
            && let Some(group) = self
                .stage_group(issue, Step::Author)
                .as_ref()
                .or(issue.group.as_ref())
                .and_then(|id| self.groups.get(id))
        {
            for wait in self.start_waits(group, issue) {
                if matches!(wait.why, Why::On { .. }) {
                    add(WaitKind::Blocker, text::start_wait(&wait));
                }
            }
        }
        for wait in &self.readiness_waits {
            if wait.key.stream() == crate::Stream::Issue(issue.id.clone()) {
                add(WaitKind::Readiness, wait.reason.clone());
            }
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
            stage
                if !matches!(stage, Stage::Arbitration { .. })
                    && issue.group.is_some()
                    && issue.open_question().is_some() =>
            {
                Role::Arbiter
            }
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
            Stage::InReview { .. } if self.bug_test_due(issue).is_some() => return None,
            Stage::InReview { .. } if !issue.review_ok && !issue.review_waived => Role::Reviewer,
            Stage::Arbitration { .. } if !issue.review_ok => Role::Arbiter,
            _ => return None,
        };
        self.running(&issue.id, role)
            .is_none()
            .then(|| self.reader_place(issue, role).0)
    }

    pub(crate) fn dependencies(&self, issue: &Issue) -> (Vec<String>, Vec<Dependency>) {
        let mut open = Vec::new();
        let mut chain = Vec::new();
        if issue.depends_on.is_empty() {
            return (open, chain);
        }
        let mut seen = BTreeSet::from([&issue.id]);
        let mut next = VecDeque::from([issue]);
        while let Some(from) = next.pop_front() {
            for id in &from.depends_on {
                if !seen.insert(id) {
                    continue;
                }
                let on = self.issues.get(id);
                if on.is_some_and(|i| i.stage == Stage::Done) {
                    continue;
                }
                if from.id == issue.id {
                    open.push(id.to_string());
                }
                next.extend(on);
                chain.push(Dependency {
                    id: id.to_string(),
                    stage: on.map(|i| StageWord::from(i.stage)),
                });
            }
        }
        (open, chain)
    }
}
