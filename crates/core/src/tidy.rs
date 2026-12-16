//! Evidence for explicit cleanup, kept independently of released work slots.

use crate::ids::{AgentId, IssueId, MachineId, ProjectId};
use crate::model::{AgentState, FolderKind, Stage};
use crate::{Stream, World};
use std::collections::BTreeMap;
pub use temet_work_model::tidy::{
    Action, Answers, Book, Branch, Checked, Checks, Item, Ledger, Machine, Permit, Proof, Report,
    Request, Reservation, Retire, Source, Terminal, Write, describe, full_oid, proof, render,
    stream,
};
pub(crate) use temet_work_model::tidy::{Watch, failures, preview};

impl World {
    pub fn owns_branch(&self, issue: &IssueId, project: &ProjectId, name: &str) -> bool {
        self.issues.get(issue).is_some_and(|i| {
            i.tidy
                .branches
                .iter()
                .any(|b| &b.project == project && b.name == name && b.source.is_none())
        })
    }

    pub fn launch_proof(&self, agent: &AgentId) -> Option<&Terminal> {
        let a = self.agents.get(agent)?;
        let book = &self.issues.get(a.issue.as_ref()?)?.tidy;
        book.terminals.iter().find(|t| {
            t.agent == *agent
                && t.started == a.started
                && t.machine == a.machine
                && a.secret_digest.as_ref().is_some_and(|d| d.0 == t.launch)
        })
    }

    pub(crate) fn record_tidy(&mut self, issue: &IssueId, proof: &Proof) {
        let Some(i) = self.issues.get_mut(issue) else {
            return;
        };
        match proof {
            Proof::Created { project, branch } => {
                if branch.issue == *issue
                    && &branch.project == project
                    && branch.source.is_none()
                    && full_oid(&branch.origin)
                    && self
                        .projects
                        .get(project)
                        .is_some_and(|p| p.repo == branch.repo && p.code_host == branch.host)
                {
                    i.tidy.branches.retain(|b| {
                        b.project != *project
                            || b.machine != branch.machine
                            || b.checkout != branch.checkout
                    });
                    i.tidy.branches.push(*branch.clone());
                }
            }
            Proof::Merged(source) => {
                if i.stage == Stage::Merging
                    && full_oid(&source.head)
                    && i.pulls.get(&source.project) == Some(&source.number)
                    && !i.merged.contains(&source.project)
                    && !i.fork_pulls.contains(&source.project)
                {
                    for b in &mut i.tidy.branches {
                        if b.project == source.project
                            && b.name == source.branch
                            && b.host == source.host
                            && b.repo == source.repo
                            && b.source.is_none()
                        {
                            b.source = Some(source.clone());
                        }
                    }
                }
            }
            Proof::Opened(t) | Proof::Closed(t) => {
                if &t.issue == issue
                    && !t.terminal.is_empty()
                    && self.agents.get(&t.agent).is_some_and(|a| {
                        a.started == t.started
                            && t.group == a.group.0
                            && (!matches!(proof, Proof::Opened(_))
                                || (!t.closed && t.ended == (a.state == AgentState::Ended)))
                            && a.secret_digest.as_ref().is_some_and(|d| d.0 == t.launch)
                            && a.machine == t.machine
                            && a.issue.as_ref() == Some(issue)
                    })
                {
                    if matches!(proof, Proof::Opened(_)) {
                        i.tidy.terminals.retain(|prior| {
                            prior.agent != t.agent
                                && (prior.machine != t.machine
                                    || prior.runner != t.runner
                                    || prior.terminal != t.terminal)
                        });
                        i.tidy.terminals.push(t.clone());
                    } else if let Some(launch) =
                        i.tidy.terminals.iter_mut().find(|prior| *prior == t)
                    {
                        launch.closed = true;
                    }
                }
            }
        }
    }

    pub fn reservation(&self) -> Option<&Reservation> {
        self.tidy.get(&Stream::Global)?.pending.as_ref()
    }

    pub(crate) fn reserve_tidy(&mut self, reservation: &Reservation) {
        let state = self.tidy.entry(Stream::Global).or_default();
        if reservation.id <= state.last {
            return;
        }
        if let Some(lost) = state.pending.take() {
            state.retired.extend(lost.targets);
        }
        state.last = reservation.id;
        state.pending = Some(reservation.clone());
    }

    pub(crate) fn retire_tidy(&mut self, report: &Report) {
        if !report.dry_run {
            self.tidy
                .entry(stream(&report.project))
                .or_default()
                .retired
                .extend(report.retired.iter().cloned());
        }
    }

    pub(crate) fn finish_tidy(&mut self, request: u64) {
        if let Some(state) = self.tidy.get_mut(&Stream::Global)
            && state.last == request
        {
            state.pending = None;
        }
    }

    pub fn allow_tidy(&self, project: &Option<ProjectId>, dry_run: bool) -> Result<(), String> {
        if let Some(id) = project
            && self.projects.get(id).is_none_or(|p| p.leaving)
        {
            return Err(format!("unknown project {id}"));
        }
        if !self.decides(&stream(project)) || (!dry_run && !self.decides(&Stream::Global)) {
            return Err(format!(
                "{} belongs to another daemon",
                describe(project, dry_run)
            ));
        }
        Ok(())
    }

    fn protects(&self, branch: &Branch, source: &Source) -> Option<&'static str> {
        let repo = &source.project;
        if self
            .projects
            .get(repo)
            .is_none_or(|p| p.repo != source.repo || p.code_host != source.host)
            || branch.project != *repo
            || branch.name != source.branch
            || branch.host != source.host
            || branch.repo != source.repo
        {
            return Some("source repository changed");
        }
        if !self.issues.get(&branch.issue).is_some_and(|i| {
            i.stage == Stage::Done
                && i.has_merged
                && i.merged.contains(repo)
                && i.pulls.get(repo) == Some(&source.number)
                && i.branches.get(repo).is_none_or(|b| b == &branch.name)
        }) {
            return Some("issue has no matching completed merge");
        }
        let same = |id: &ProjectId| {
            self.projects
                .get(id)
                .is_some_and(|p| p.code_host == source.host && p.repo == source.repo)
        };
        if self.issues.values().any(|other| {
            other.stage != Stage::Done
                && other
                    .branches
                    .iter()
                    .any(|(id, name)| same(id) && name == &branch.name)
        }) {
            return Some("branch in use");
        }
        if self.folders.values().any(|f| {
            f.removing.as_ref().is_some_and(|r| {
                r.machine == branch.machine
                    && r.checkout == branch.checkout
                    && r.path == branch.path
            }) || f.holder.as_ref().is_some_and(|holder| {
                holder == &branch.issue
                    || self
                        .worktree_for(&f.id, holder)
                        .is_some_and(|(path, name)| {
                            (path == branch.path && f.machine == branch.machine)
                                || (name == branch.name && same(&f.project))
                        })
            })
        }) {
            return Some("worktree held or removal pending");
        }
        if self.agents.values().any(|a| {
            a.state != AgentState::Ended
                && (a.issue.as_ref() == Some(&branch.issue)
                    || a.issue.as_ref().is_some_and(|issue| {
                        a.held.iter().chain(a.folder.iter()).any(|f| {
                            self.worktree_for(f, issue).is_some_and(|(path, name)| {
                                (a.machine == branch.machine && path == branch.path)
                                    || (name == branch.name
                                        && self.folders.get(f).is_some_and(|f| same(&f.project)))
                            })
                        })
                    }))
        }) {
            return Some("active agent");
        }
        None
    }

    pub fn tidy_request(
        &self,
        project: &Option<ProjectId>,
        dry_run: bool,
    ) -> Result<Request, String> {
        self.select_tidy(project, dry_run, None)
    }

    pub fn select_tidy(
        &self,
        project: &Option<ProjectId>,
        dry_run: bool,
        continuing: Option<u64>,
    ) -> Result<Request, String> {
        self.allow_tidy(project, dry_run)?;
        let pending = self.reservation();
        if let Some(id) = continuing
            && !dry_run
            && pending.is_none_or(|r| r.id != id || &r.project != project)
        {
            return Err("tidy reservation changed, check the earlier run".into());
        }
        let retired = |target: &Retire| {
            self.tidy.values().any(|s| s.retired.contains(target))
                || pending.is_some_and(|r| Some(r.id) != continuing && r.targets.contains(target))
        };
        let id = self
            .tidy
            .get(&Stream::Global)
            .map_or(1, |s| s.last.saturating_add(1));
        let mut machines = BTreeMap::<MachineId, Machine>::new();
        for f in self.folders.values() {
            let p = &f.project;
            if f.leaving
                || !self.keeps(f)
                || project.as_ref().is_some_and(|id| id != p)
                || self.projects.get(p).is_none_or(|p| p.leaving)
                || !self.accepts(&f.machine, p)
            {
                continue;
            }
            let path = match &f.kind {
                FolderKind::Worktree { checkout } => checkout,
                FolderKind::Main | FolderKind::Clone => &f.path,
            };
            machines
                .entry(f.machine.clone())
                .or_default()
                .paths
                .entry(path.clone())
                .or_default()
                .insert(p.clone());
        }
        for i in self.issues.values() {
            for b in &i.tidy.branches {
                let Some(targets) = machines.get_mut(&b.machine) else {
                    continue;
                };
                if !targets
                    .paths
                    .get(&b.checkout)
                    .is_some_and(|ps| ps.contains(&b.project))
                {
                    continue;
                }
                let Some(source) = &b.source else { continue };
                let mut branch = b.clone();
                branch.local_done = retired(&b.local());
                branch.remote_done = retired(&Retire::Remote(source.clone()));
                if branch.local_done && branch.remote_done {
                    continue;
                }
                if let Some(why) = self.protects(b, source) {
                    targets.kept.push(Item {
                        target: format!("branch {} in {}", b.name, b.checkout),
                        action: Action::Keep(why.into()),
                    });
                } else {
                    targets.branches.push(branch);
                }
            }
            for t in &i.tidy.terminals {
                if let Some(targets) = machines.get_mut(&t.machine)
                    && targets.paths.values().any(|ps| {
                        ps.contains(&i.id.project)
                            || i.pulls.keys().any(|p| ps.contains(p))
                            || i.tidy
                                .branches
                                .iter()
                                .any(|b| b.machine == t.machine && ps.contains(&b.project))
                    })
                    && t.ended
                    && !retired(&Retire::Terminal(t.clone()))
                    && self.agents.get(&t.agent).is_none_or(|a| {
                        a.state == AgentState::Ended && self.launch_proof(&t.agent) == Some(t)
                    })
                    && !self.launch_pending(&t.agent)
                {
                    targets.terminals.push(t.clone());
                }
            }
        }
        Ok(Request {
            permit: Default::default(),
            id,
            project: project.clone(),
            dry_run,
            machines,
        })
    }
}
