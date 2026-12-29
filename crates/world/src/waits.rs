//! Reasons the next stage waits and the open issues it depends on.

use crate::flow::Flow;
use crate::ids::{IssueId, MachineId};
use crate::model::{Issue, Role, Stage, Step};
use crate::placement::Why;
use crate::text;
use crate::view::{Dependency, StageWord, Wait, WaitKind};
use crate::world::World;
use std::collections::{BTreeSet, VecDeque};

impl World {
    pub fn wait_reasons(&self, issue: &Issue, flow: &Flow) -> Vec<Wait> {
        if issue.stage == Stage::Done {
            return Vec::new();
        }
        if issue.publication.comparing {
            return vec![Wait {
                kind: WaitKind::ComparingPlans,
                words: "plans are being compared".into(),
            }];
        }
        let mut waits = self.stage_waits(issue);
        self.workflow_waits(issue, flow, &mut waits);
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
        if issue.selection.deferred.is_none() && !flow.blocks_next(issue) {
            for reason in self.capacity_waits(issue) {
                add(WaitKind::Slot, reason);
            }
            for machine in self.disk_held(issue) {
                if let Some((key, limit, free)) = self.disk_limit_hit(&machine) {
                    let free = crate::disk::gigabytes(free);
                    add(
                        WaitKind::Disk,
                        format!(
                            "disk on {machine} is below its {key} ({free} free, limit {limit} GB)"
                        ),
                    );
                }
            }
        }
        if (issue.stage == Stage::Ready || self.awaits_close(issue))
            && !(issue.blockers().next().is_none() && issue.pieces.is_empty())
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

    pub fn capacity_waits(&self, issue: &Issue) -> Vec<String> {
        let mut waits = Vec::new();
        if issue.stage == Stage::Ready
            && self.waits_for_author(issue)
            && self.author_folders(issue).is_none()
        {
            for repo in self.repos_of(issue) {
                if let Some(cap) = self.worktree_full(&repo) {
                    waits.push(format!("{repo} worktree_cap of {cap} reached"));
                }
            }
        }
        if self.slots.is_empty() {
            return waits;
        }
        let command = self.next_command(issue);
        let slot = command.as_ref().and_then(|e| self.slot_for(e));
        let machine = slot
            .as_ref()
            .map(|s| s.machine.clone())
            .or_else(|| self.next_start_machine(issue));
        if let Some(m) = machine {
            let project = command
                .as_ref()
                .zip(slot.as_ref())
                .and_then(|(e, s)| self.slot_project(e, s))
                .unwrap_or_else(|| self.folders_of(issue));
            if !self.accepts(&m, &project) {
                waits.push(format!("{m} does not accept {project}"));
            } else if slot.as_ref().map_or_else(
                || {
                    if issue.stage == Stage::Ready {
                        !self.author_room(&m)
                    } else {
                        !self.slot_free(&m)
                    }
                },
                |s| !self.active_slots.contains(s) && !self.room_for(s),
            ) {
                let pool = if slot.is_some() { "command" } else { "session" };
                let mut holders = self.holders(&m, slot.is_some());
                if slot.is_none() && issue.stage == Stage::Ready {
                    holders.extend(
                        self.pending_authors(&m)
                            .map(|id| format!("{id} pending author")),
                    );
                }
                waits.push(format!(
                    "no free {pool} slot on {m} (held by {})",
                    holders.join(", ")
                ));
            }
        }
        waits
    }

    /// The machines whose disk holds back the next start or command of `issue`.
    pub(crate) fn disk_held(&self, issue: &Issue) -> Vec<MachineId> {
        if !self.disk_limits.keys().any(|m| self.disk_hold(m).is_some()) {
            return Vec::new();
        }
        let mut held: Vec<MachineId> = self
            .next_start(issue)
            .filter(|(m, role)| self.disk_holds(m, Some(&issue.id), Some(*role)))
            .map(|(m, _)| m)
            .into_iter()
            .collect();
        if !self.paused(issue)
            && !self.stopped_issues.contains_key(&issue.id)
            && let Some(command) = self.next_command(issue)
            && self.waits_for_disk(&command)
            && self
                .slot_for(&command)
                .is_none_or(|s| !self.active_slots.contains(&s))
            && let Some(m) = self.start_machine(&command)
            && !held.contains(&m)
        {
            held.push(m);
        }
        held
    }

    /// The command `issue` runs next or runs now, if any.
    fn next_command(&self, issue: &Issue) -> Option<crate::Effect> {
        issue
            .command_effect()
            .or_else(|| issue.prepare_effect())
            .or_else(|| {
                self.bug_test_due(issue)
                    .map(|round| crate::Effect::RunBugTest {
                        issue: issue.id.clone(),
                        round,
                    })
            })
            .or_else(|| {
                self.projects.values().find_map(|p| {
                    if p.merge_check
                        .as_ref()
                        .is_some_and(|c| c.issue == issue.id && c.main.is_none())
                    {
                        Some(crate::Effect::RunMergeCheck {
                            issue: issue.id.clone(),
                            repo: p.id.clone(),
                        })
                    } else if p
                        .after_merge
                        .running
                        .as_ref()
                        .is_some_and(|r| r.issues.contains(&issue.id))
                    {
                        Some(crate::Effect::RunAfterMerge {
                            project: p.id.clone(),
                        })
                    } else {
                        None
                    }
                })
            })
    }

    pub fn next_start_machine(&self, issue: &Issue) -> Option<MachineId> {
        self.next_start(issue).map(|(machine, _)| machine)
    }

    /// The machine and the role of the agent `issue` needs next and lacks.
    pub(crate) fn next_start(&self, issue: &Issue) -> Option<(MachineId, Role)> {
        if self.paused(issue)
            || self.stopped_issues.contains_key(&issue.id)
            || issue.preparing().is_some()
            || (issue.pending_command().is_some() && issue.active_review().is_none())
        {
            return None;
        }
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
            Stage::New => {
                if issue.from_outside
                    || issue.group.is_some()
                    || !self.groups.values().any(|g| {
                        g.does(Step::Refine)
                            && self.takes(g, issue)
                            && self
                                .next_refiners(g, &mut Default::default())
                                .contains(&issue.id)
                    })
                {
                    return None;
                }
                Role::Refiner
            }
            Stage::Ready => {
                if !self.waits_for_author(issue)
                    || !issue.pieces.is_empty()
                    || self.stage_group(issue, Step::Author).is_none()
                {
                    return None;
                }
                let repos = self.repos_of(issue);
                let pinned = self.machine_for(&issue.id, Role::Author);
                let allowed = |f: &crate::model::Folder| {
                    pinned.as_ref().is_none_or(|p| p == &f.machine)
                        && self.at_home(issue, f)
                        && self.worktree_allowed(f)
                };
                let accepted =
                    |f: &crate::model::Folder| allowed(f) && self.accepts(&f.machine, &f.project);
                let healthy =
                    |f: &crate::model::Folder| accepted(f) && self.disk_short(&f.machine).is_none();
                let chosen = self
                    .free_folders(&repos, |f| healthy(f) && self.author_room(&f.machine))
                    .or_else(|| self.free_folders(&repos, healthy))
                    .or_else(|| self.free_folders(&repos, accepted))
                    .or_else(|| self.free_folders(&repos, allowed))?;
                let first = self.folders.get(chosen.first()?)?;
                return Some((first.machine.clone(), Role::Author));
            }
            _ if matches!(issue.stage, Stage::Working | Stage::Fixing { .. })
                || issue.fixing_in_review() =>
            {
                return self.running(&issue.id, Role::Author).is_none().then(|| {
                    let machine = folder().unwrap_or_else(|| self.issue_machine(issue));
                    (machine, Role::Author)
                });
            }
            Stage::InReview { .. } if issue.review_waived || self.bug_test_due(issue).is_some() => {
                return None;
            }
            _ => Self::stage_needs(issue)?,
        };
        self.running(&issue.id, role)
            .is_none()
            .then(|| (self.reader_place(issue, role).0, role))
    }

    pub fn dependencies(&self, issue: &Issue) -> (Vec<String>, Vec<Dependency>) {
        let mut open = Vec::new();
        let mut chain = Vec::new();
        self.visit_dependencies(issue, |direct, id, on| {
            if direct {
                open.push(id.to_string());
            }
            chain.push(Dependency {
                id: id.to_string(),
                stage: on.map(|i| StageWord::from(i.stage)),
            });
        });
        (open, chain)
    }

    pub fn visit_dependencies<'a>(
        &'a self,
        issue: &'a Issue,
        visit: impl FnMut(bool, &'a IssueId, Option<&'a Issue>),
    ) {
        if issue.blockers().next().is_some() {
            self.walk(issue, |from| from.blockers(), visit);
        }
    }

    pub fn walk<'a, Edges>(
        &'a self,
        issue: &'a Issue,
        mut edges: impl FnMut(&'a Issue) -> Edges,
        mut visit: impl FnMut(bool, &'a IssueId, Option<&'a Issue>),
    ) where
        Edges: IntoIterator<Item = &'a IssueId>,
    {
        let mut seen = BTreeSet::from([&issue.id]);
        let mut next = VecDeque::from([issue]);
        while let Some(from) = next.pop_front() {
            for id in edges(from) {
                if !seen.insert(id) {
                    continue;
                }
                let on = self.issues.get(id);
                if on.is_some_and(|i| i.stage == Stage::Done) {
                    continue;
                }
                next.extend(on);
                visit(from.id == issue.id, id, on);
            }
        }
    }
}
