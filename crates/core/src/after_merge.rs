//! Commands following merges, one stage at a time in each project.

use crate::ids::{IssueId, ProjectId};
use crate::model::{Note, NoteKind, Stage};
use crate::selection::{CommandInput, CommandStart};
use crate::{Effect, World};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// One merged commit and the issues its commands cover.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Run {
    /// The merged commit.
    pub commit: String,
    /// The commands at the time of the merge.
    pub commands: Vec<crate::flow::Run>,
    /// The issues waiting for this run.
    pub issues: BTreeSet<IssueId>,
}

impl Run {
    pub fn key(&self) -> String {
        Sha256::digest(serde_json::to_vec(self).expect("command run"))
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Failure {
    commands: Vec<crate::flow::Run>,
    issues: BTreeSet<IssueId>,
    problem: String,
}

type Named = (String, crate::flow::Run);

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Due {
    issue: IssueId,
    commit: String,
    covered_at: u64,
    completed: BTreeSet<String>,
    remaining: Vec<Named>,
    problem: Option<String>,
    fixed: bool,
}

impl Due {
    fn available(&self, flow: &crate::flow::Flow, name: &str) -> Option<crate::flow::Run> {
        let stage = flow.stage_by_name(name)?;
        if self.problem.is_some()
            || self.completed.contains(name)
            || flow.before_merge(name)
            || flow
                .ancestors(name)
                .iter()
                .any(|s| !flow.before_merge(s) && !self.completed.contains(*s))
        {
            return None;
        }
        stage.run.clone()
    }

    fn next(&self) -> Option<&Named> {
        self.remaining.first()
    }

    /// Keeps the first permitted command in dependency order at the head through settlement.
    fn select(&mut self, control: &crate::workflow::Control) {
        if let Some(index) = self
            .remaining
            .iter()
            .position(|(name, _)| control.allows(name))
        {
            self.remaining[..=index].rotate_right(1);
        }
    }
}

fn zero<T: Default + PartialEq>(n: &T) -> bool {
    *n == T::default()
}

/// A project's running and waiting commands and its unresolved failures.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Queue {
    /// The run in progress.
    pub running: Option<Run>,
    /// The next merged commit waiting to run.
    pub waiting: Option<Run>,
    #[serde(default, skip_serializing_if = "VecDeque::is_empty")]
    rest: VecDeque<Run>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    failures: Vec<Failure>,
    /// Issues a later passing run must close.
    pub failed: BTreeSet<IssueId>,
    /// The most recent failure's output tail.
    pub problem: Option<String>,
    #[serde(default, skip_serializing_if = "zero")]
    serial: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stage: Option<String>,
    #[serde(default, skip_serializing_if = "zero")]
    slot: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    due: Vec<Due>,
}

impl Queue {
    pub(crate) fn waiting_for_admission(&self) -> bool {
        self.running.is_none() && self.due.iter().any(|d| d.problem.is_none())
    }

    pub(crate) fn is_unwritten(&self) -> bool {
        self.serial == 0 && self.is_empty()
    }

    pub fn slot(&self) -> usize {
        self.slot
    }

    pub fn active_stage(&self) -> Option<&str> {
        self.stage.as_deref()
    }

    pub fn execution_key(&self, project: &ProjectId) -> Option<String> {
        let run = self.running.as_ref()?;
        let identity = (project, self.serial, &self.stage, self.slot, run);
        let digest: String =
            Sha256::digest(serde_json::to_vec(&identity).expect("stage execution"))
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
        Some(format!("{}-{digest}", self.serial))
    }

    pub(crate) fn rename(&mut self, issue: &IssueId, names: &BTreeMap<String, String>) {
        for due in self
            .due
            .iter_mut()
            .filter(|d| &d.issue == issue && !d.fixed)
        {
            due.completed = std::mem::take(&mut due.completed)
                .into_iter()
                .map(|name| names.get(&name).cloned().unwrap_or(name))
                .collect();
            for (name, _) in &mut due.remaining {
                if let Some(new) = names.get(name) {
                    name.clone_from(new);
                }
            }
        }
    }

    fn refresh_problems(&mut self) {
        self.failed = self
            .failures
            .iter()
            .flat_map(|f| f.issues.iter().cloned())
            .collect();
        self.problem = self.failures.last().map(|f| f.problem.clone());
        for due in &self.due {
            if let Some(problem) = &due.problem {
                self.failed.insert(due.issue.clone());
                self.problem = Some(problem.clone());
            }
        }
    }

    fn cover_old_failures(
        &mut self,
        next: &Named,
        allowed: &mut impl FnMut(&IssueId, &str) -> bool,
    ) {
        let mut recovered = Vec::new();
        for failure in &self.failures {
            let Some(peer) = self.due.iter().find(|due| {
                !due.fixed
                    && due.problem.is_none()
                    && due.next() == Some(next)
                    && allowed(&due.issue, &next.0)
                    && due
                        .remaining
                        .iter()
                        .map(|(_, run)| run)
                        .eq(&failure.commands)
            }) else {
                continue;
            };
            for id in &failure.issues {
                if allowed(id, &next.0)
                    && !self.due.iter().chain(&recovered).any(|d| &d.issue == id)
                {
                    recovered.push(Due {
                        issue: id.clone(),
                        fixed: true,
                        completed: BTreeSet::new(),
                        ..peer.clone()
                    });
                }
            }
        }
        self.due.extend(recovered);
    }

    pub(crate) fn executions<'a>(
        &'a self,
        id: &'a IssueId,
    ) -> impl Iterator<Item = (&'a str, bool)> {
        let run = self.running.as_ref().is_some_and(|r| r.issues.contains(id));
        self.due
            .iter()
            .filter(move |d| &d.issue == id)
            .flat_map(move |d| {
                d.completed.iter().map(|s| (s.as_str(), true)).chain(
                    d.next()
                        .filter(|_| run || d.problem.is_some())
                        .map(|s| (s.0.as_str(), false)),
                )
            })
    }

    pub(crate) fn waiting_stage(&self, id: &IssueId) -> Option<&str> {
        if self.running.as_ref().is_some_and(|r| r.issues.contains(id)) {
            return None;
        }
        self.due
            .iter()
            .find(|d| &d.issue == id && d.problem.is_none())?
            .next()
            .map(|s| s.0.as_str())
    }

    fn admit(
        &mut self,
        project: &ProjectId,
        out: &mut Vec<Effect>,
        mut allowed: impl FnMut(&IssueId, &str) -> bool,
    ) {
        let Some(next) = self
            .due
            .iter()
            .find(|d| {
                d.problem.is_none() && d.next().is_some_and(|(name, _)| allowed(&d.issue, name))
            })
            .and_then(Due::next)
            .cloned()
        else {
            return;
        };
        self.cover_old_failures(&next, &mut allowed);
        let compatible = |d: &&Due| d.next() == Some(&next) && allowed(&d.issue, &next.0);
        let newest = self
            .due
            .iter()
            .filter(compatible)
            .max_by_key(|d| d.covered_at)
            .expect("eligible issue");
        let covered_at = newest.covered_at;
        let commit = newest.commit.clone();
        let mut issues = BTreeSet::new();
        for due in self.due.iter_mut().filter(|d| d.next() == Some(&next)) {
            if allowed(&due.issue, &next.0) {
                due.covered_at = covered_at;
                due.commit.clone_from(&commit);
                issues.insert(due.issue.clone());
            }
        }
        self.serial += 1;
        self.stage = Some(next.0);
        self.running = Some(Run {
            commit,
            commands: vec![next.1],
            issues,
        });
        out.push(Effect::RunAfterMerge {
            project: project.clone(),
        });
    }

    pub(crate) fn group_prior_failures(&mut self, commands: Vec<crate::flow::Run>) {
        if !self.failed.is_empty() && self.failures.is_empty() {
            self.failures.push(Failure {
                commands,
                issues: self.failed.clone(),
                problem: self.problem.clone().unwrap_or_default(),
            });
        }
    }

    /// Whether no command or unresolved failure remains.
    pub fn is_empty(&self) -> bool {
        self.running.is_none()
            && self.waiting.is_none()
            && self.failed.is_empty()
            && self.problem.is_none()
            && self.due.is_empty()
    }
}

#[cfg(test)]
thread_local! {
    static SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl World {
    pub(crate) fn repository_stages(
        &self,
        i: &crate::model::Issue,
        flow: &crate::flow::Flow,
    ) -> Vec<crate::flow::Stage> {
        let mut stages = Vec::new();
        if i.after_merge.is_empty() || !self.after_merge_stages_enabled() {
            return stages;
        }
        let mut names: BTreeSet<_> = flow.stages.iter().map(|s| s.name.clone()).collect();
        for project in self.repos_of(i) {
            if !i.after_merge.contains(&project) || project == i.id.project {
                continue;
            }
            let Some(due) = self
                .projects
                .get(&project)
                .and_then(|p| p.after_merge.due.iter().find(|d| d.issue == i.id))
            else {
                continue;
            };
            let repo = self.latest_flow(&i.id, &project);
            for stage in &repo.stages {
                if stage.run.is_some()
                    && !repo.before_merge(&stage.name)
                    && !due.completed.contains(&stage.name)
                    && names.insert(stage.name.clone())
                {
                    stages.push(stage.clone());
                }
            }
        }
        stages
    }

    pub(crate) fn after_merge_start(
        &self,
        i: &crate::model::Issue,
        name: &str,
    ) -> Result<CommandStart, String> {
        if i.stage != Stage::Merging || !self.after_merge_stages_enabled() {
            return Err("this command is not due after merge".into());
        }
        for project in self.repos_of(i) {
            if !i.after_merge.contains(&project) {
                continue;
            }
            let Some(q) = self.projects.get(&project).map(|p| &p.after_merge) else {
                continue;
            };
            if q.running.as_ref().is_some_and(|r| r.issues.contains(&i.id)) {
                return Err("a command is already running after merge".into());
            }
            let Some(due) = q.due.iter().find(|d| d.issue == i.id) else {
                continue;
            };
            let flow = self.latest_flow(&i.id, &project);
            let Some(run) = due.available(&flow, name) else {
                continue;
            };
            if self
                .workflow_control(&i.id, &project, &flow, false)
                .beyond_milestone(name)
            {
                return Err("the milestone blocks this command".into());
            }
            if due.commit.trim().is_empty() {
                return Err("the merge commit is missing".into());
            }
            return Ok(CommandStart {
                request: i.selection.requests + 1,
                project,
                run,
                input: CommandInput::Merged(due.commit.clone()),
            });
        }
        Err("this command is not due after merge".into())
    }

    pub fn after_merge_stages_enabled(&self) -> bool {
        self.counters.after_merge_stages
    }

    fn finish_after_merge(&mut self, id: &IssueId, project: &ProjectId, out: &mut Vec<Effect>) {
        let Some(i) = self.issues.get_mut(id) else {
            return;
        };
        if i.after_merge.remove(project)
            && i.after_merge.is_empty()
            && i.stage == Stage::Merging
            && i.pulls.keys().all(|p| i.merged.contains(p))
        {
            i.stage = Stage::Done;
            i.closed_by_loop = true;
            out.push(Effect::Close { issue: id.clone() });
        }
    }

    pub(crate) fn recover_after_merge(&mut self, project: &ProjectId) {
        let q = &self.projects[project].after_merge;
        if q.waiting_for_admission() {
            self.admit_after_merge(project, &mut Vec::new());
        }
    }

    pub(crate) fn release_after_merge(
        &mut self,
        id: &IssueId,
        out: &mut Vec<Effect>,
        pass: &mut crate::workflow::Pass,
    ) {
        let Some(i) = self.issues.get(id) else { return };
        for project in i.after_merge.clone() {
            if pass.queues.insert(project.clone())
                && self
                    .projects
                    .get(&project)
                    .is_some_and(|p| p.after_merge.waiting_for_admission())
            {
                self.admit_after_merge(&project, out);
            }
        }
    }

    fn admit_after_merge(&mut self, project: &ProjectId, out: &mut Vec<Effect>) {
        #[cfg(test)]
        SCANS.set(SCANS.get() + 1);
        let mut q = std::mem::take(&mut self.projects.get_mut(project).unwrap().after_merge);
        let mut finished = BTreeSet::new();
        let mut policies = std::collections::BTreeMap::new();
        q.due.retain_mut(|due| {
            if !due.fixed && due.problem.is_none() {
                let flow = self.latest_flow(&due.issue, project);
                due.remaining = flow.named_after_merge();
                due.remaining
                    .retain(|(name, _)| !due.completed.contains(name));
                if self.controlled(&due.issue) {
                    let mut control = self.workflow_control(&due.issue, project, &flow, false);
                    if let Some(i) = self.issues.get(&due.issue)
                        && let Some(request) = &i.selection.start
                        && let Some(target) = &request.command
                        && target.project == *project
                        && matches!(&target.input, CommandInput::Merged(commit) if commit == &due.commit)
                        && due.available(&flow, &request.stage).as_ref() == Some(&target.run)
                        && self.command_dependencies_met(i)
                    {
                        control.request(&request.stage);
                    }
                    due.select(&control);
                    policies.insert(due.issue.clone(), control);
                }
            }
            if due.remaining.is_empty() {
                finished.insert(due.issue.clone());
                false
            } else {
                true
            }
        });
        for failure in &mut q.failures {
            failure.issues.retain(|id| !finished.contains(id));
        }
        q.failures.retain(|failure| !failure.issues.is_empty());
        q.refresh_problems();
        q.admit(project, out, |id, name| {
            self.issues.get(id).is_none_or(|i| {
                !self.held
                    && self.stopped_by(id).is_none()
                    && !self.out_of_scope(i)
                    && !self.milestone_blocks(i)
            }) && (!self.controlled(id)
                || policies
                    .entry(id.clone())
                    .or_insert_with(|| {
                        self.workflow_control(id, project, &self.latest_flow(id, project), false)
                    })
                    .allows(name))
        });
        if let Some(run) = &q.running {
            for id in &run.issues {
                if let Some(i) = self.issues.get_mut(id)
                    && i.selection.start.as_ref().is_some_and(|r| {
                        Some(&r.stage) == q.stage.as_ref()
                            && r.command.as_ref().is_some_and(|c| c.project == *project)
                    })
                {
                    i.selection.start = None;
                }
            }
        }
        self.projects.get_mut(project).unwrap().after_merge = q;
        for id in finished {
            self.finish_after_merge(&id, project, out);
        }
    }

    fn stage_ran_after_merge(
        &mut self,
        project: &ProjectId,
        key: &str,
        passed: bool,
        tail: &str,
    ) -> Vec<Effect> {
        let q = &mut self.projects.get_mut(project).unwrap().after_merge;
        let run = q.running.take().expect("active stage");
        let name = q.stage.take().expect("stage name");
        let commit = &run.commit;
        let execution = q.serial;
        for due in q.due.iter_mut().filter(|d| run.issues.contains(&d.issue)) {
            if passed {
                due.completed.insert(due.remaining.remove(0).0);
                due.problem = None;
            } else {
                due.problem = Some(format!("{name} at {commit}: {tail}"));
            }
        }
        let mut out = Vec::new();
        self.admit_after_merge(project, &mut out);
        let outcome = if passed { "passed" } else { "failed" };
        for id in run.issues {
            let Some(i) = self.issues.get_mut(&id) else {
                continue;
            };
            if !passed {
                i.closed_by_loop = false;
                out.push(Effect::Reopen { issue: id.clone() });
            }
            let text = format!(
                "After-merge stage {name} {outcome} in {project} at {commit} (execution {execution}, covering {id})\n{tail}"
            );
            self.command_result(&id, project, commit, &format!("after-merge:{key}"), text);
        }
        out
    }

    pub(crate) fn queue_after_merge(
        &mut self,
        issue: &IssueId,
        project: &ProjectId,
        commit: &str,
        out: &mut Vec<Effect>,
    ) {
        if self.after_merge_stages_enabled() {
            let remaining = self.latest_flow(issue, project).named_after_merge();
            if remaining.is_empty() {
                return;
            }
            let Some(p) = self.projects.get_mut(project) else {
                return;
            };
            self.issues
                .get_mut(issue)
                .expect("merged issue")
                .after_merge
                .insert(project.clone());
            let q = &mut p.after_merge;
            q.due.push(Due {
                issue: issue.clone(),
                commit: commit.into(),
                covered_at: self.applied,
                completed: BTreeSet::new(),
                remaining,
                problem: None,
                fixed: false,
            });
            if q.running.is_none() {
                self.admit_after_merge(project, out);
            }
            return;
        }
        let commands = self.after_merge_commands(issue, project);
        let grouped = self.issue_flows_enabled();
        if commands.is_empty() {
            return;
        }
        let Some(p) = self.projects.get_mut(project) else {
            return;
        };
        self.issues
            .get_mut(issue)
            .expect("merged issue")
            .after_merge
            .insert(project.clone());
        let q = &mut p.after_merge;
        let mut run = Run {
            commit: commit.into(),
            commands,
            issues: BTreeSet::from([issue.clone()]),
        };
        if q.running.is_some() {
            if let Some(last) = q.rest.back_mut().or(q.waiting.as_mut()) {
                if !grouped || last.commands == run.commands {
                    run.issues.append(&mut last.issues);
                    *last = run;
                } else {
                    q.rest.push_back(run);
                }
            } else {
                q.waiting = Some(run);
            }
        } else {
            q.running = Some(run);
            out.push(Effect::RunAfterMerge {
                project: project.clone(),
            });
        }
    }

    pub(crate) fn after_merge_ran(
        &mut self,
        project: &ProjectId,
        commit: &str,
        key: Option<&str>,
        passed: bool,
        output: &str,
    ) -> Vec<Effect> {
        let grouped = self.issue_flows_enabled();
        let named = self.after_merge_stages_enabled();
        let Some(p) = self.projects.get_mut(project) else {
            return Vec::new();
        };
        let q = &mut p.after_merge;
        let Some(run) = q.running.as_ref().filter(|r| r.commit == commit) else {
            return Vec::new();
        };
        let current = q.execution_key(project);
        let individual = key.is_some() && key == current.as_deref();
        let tail = crate::tests_changed::tail(output);
        if q.stage.is_some() {
            return if individual {
                self.stage_ran_after_merge(project, current.as_deref().unwrap(), passed, &tail)
            } else {
                Vec::new()
            };
        }
        if individual {
            if passed && q.slot + 1 < run.commands.len() {
                q.slot += 1;
                return vec![Effect::RunAfterMerge {
                    project: project.clone(),
                }];
            }
        } else if q.slot != 0 || key.map_or(grouped, |k| k != run.key()) {
            return Vec::new();
        }
        q.slot = 0;
        let run = q.running.take().expect("running commit");
        let mut issues = run.issues.clone();
        if passed {
            if grouped {
                q.failures.retain(|failure| {
                    if failure.commands == run.commands {
                        issues.extend(failure.issues.iter().cloned());
                        false
                    } else {
                        true
                    }
                });
                q.failed.retain(|id| !issues.contains(id));
                q.problem = q.failures.last().map(|f| f.problem.clone());
            } else {
                issues.append(&mut q.failed);
                q.problem = None;
            }
        } else {
            q.failed.extend(issues.iter().cloned());
            let problem = format!("{commit}: {tail}");
            if grouped {
                q.failures.push(Failure {
                    commands: run.commands,
                    issues: run.issues,
                    problem: problem.clone(),
                });
            }
            q.problem = Some(problem);
        }
        q.running = q.waiting.take();
        q.waiting = q.rest.pop_front();
        let mut out = Vec::new();
        if q.running.is_some() {
            out.push(Effect::RunAfterMerge {
                project: project.clone(),
            });
        } else if named && !q.due.is_empty() {
            self.admit_after_merge(project, &mut out);
        }
        for id in issues {
            let Some(i) = self.issues.get_mut(&id) else {
                continue;
            };
            if passed {
                i.after_merge.remove(project);
                if i.after_merge.is_empty()
                    && i.stage == Stage::Merging
                    && i.pulls.keys().all(|p| i.merged.contains(p))
                {
                    i.stage = Stage::Done;
                    i.closed_by_loop = true;
                    out.push(Effect::Close { issue: id.clone() });
                }
            } else {
                i.closed_by_loop = false;
                out.push(Effect::Reopen { issue: id.clone() });
            }
            let outcome = if passed { "passed" } else { "failed" };
            let text = format!(
                "After-merge commands {outcome} in {project} at {commit}; this run covers {id}:\n{tail}"
            );
            let kind =
                key.map_or_else(|| "after-merge".to_string(), |k| format!("after-merge:{k}"));
            self.command_result(&id, project, commit, &kind, text);
        }
        out
    }

    pub(crate) fn command_result(
        &mut self,
        id: &IssueId,
        project: &ProjectId,
        commit: &str,
        kind: &str,
        text: String,
    ) -> String {
        let hash = Sha256::digest(format!("{kind}:{project}:{commit}:{id}").as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        let key = format!(
            "{}-{}-{}-{}-{}",
            &hash[..8],
            &hash[8..12],
            &hash[12..16],
            &hash[16..20],
            &hash[20..32]
        );
        self.notes.entry(key.clone()).or_insert(Note {
            id: key.clone(),
            issue: id.clone(),
            kind: NoteKind::Result,
            by: None,
            stage: None,
            round: None,
            step: None,
            session: None,
            heads: BTreeMap::from([(project.clone(), commit.into())]),
            replaces: None,
            at: self.applied,
            at_ms: self.activity.as_of_ms().unwrap_or_default(),
            text,
        });
        key
    }

    /// The current after-merge failures, for the problem and notify channels.
    pub fn after_merge_problems(&self) -> BTreeMap<String, String> {
        let mut problems = BTreeMap::new();
        for p in self.projects.values() {
            let Some(latest) = p.after_merge.problem.as_ref() else {
                continue;
            };
            let prefix = format!("after merge of {}", p.id);
            problems.insert(prefix.clone(), latest.clone());
            let other = p
                .after_merge
                .due
                .iter()
                .filter_map(|d| d.problem.as_ref())
                .chain(p.after_merge.failures.iter().map(|f| &f.problem))
                .filter(|problem| *problem != latest)
                .collect::<BTreeSet<_>>();
            for (n, problem) in other.into_iter().enumerate() {
                problems.insert(format!("{prefix} ({})", n + 2), problem.clone());
            }
        }
        problems
    }

    pub(crate) fn after_merge_again(&self) -> Vec<Effect> {
        self.projects
            .values()
            .filter(|p| p.after_merge.running.is_some())
            .map(|p| Effect::RunAfterMerge {
                project: p.id.clone(),
            })
            .collect()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::Event;

    fn project(w: &mut World, name: &str, run: bool) -> ProjectId {
        let id = ProjectId::new(name);
        w.apply(&Event::ProjectAdded {
            project: id.clone(),
            tracker: "fake".into(),
            name: format!("ankh-morpork/{name}"),
            code_host: None,
            repo: None,
        });
        if run {
            w.apply(&Event::ProjectFileRead { project: id.clone(), commit: "c0".into(), text: None,
                briefs: BTreeMap::from([(crate::flow::FILE.into(), "[[stage]]\nname = 'merge'\nmerge = true\n[[stage]]\nname = 'deploy'\nafter = 'build'\nrun = 'make deploy'\non = 'morpork'\n[[stage]]\nname = 'build'\nafter = 'merge'\nrun = 'make build'\non = 'morpork'\n".into())]) });
        }
        id
    }

    fn sync(w: &mut World, project: &ProjectId, n: &str) -> IssueId {
        let issue = IssueId::new(&project.0, n);
        w.apply(&synced(&issue));
        issue
    }

    fn synced(issue: &IssueId) -> Event {
        Event::IssueSynced {
            labels: None,
            issue: issue.clone(),
            title: format!("Light lamp {}", issue.key),
            milestone: None,
            depends_on: Vec::new(),
            order: 0,
            from_outside: false,
            closed: false,
        }
    }

    pub(crate) fn merge(w: &mut World, project: &ProjectId, n: &str) -> Vec<Effect> {
        let issue = sync(w, project, n);
        let i = w.issues.get_mut(&issue).expect("issue");
        i.stage = Stage::Merging;
        i.pulls.insert(project.clone(), n.into());
        w.apply(&Event::Merged {
            snapshot: None,
            issue,
            repo: Some(project.clone()),
            commit: Some(format!("c{n}")),
        })
    }

    pub(crate) fn start_named() -> (World, ProjectId) {
        let mut w = World::default();
        let p = project(&mut w, "watch", true);
        w.apply(&Event::IssueFlowsEnabled);
        w.apply(&Event::AfterMergeStagesEnabled);
        (w, p)
    }

    fn merge_with(
        w: &mut World,
        p: &ProjectId,
        key: &str,
        stages: serde_json::Value,
        head: &str,
    ) -> Vec<Effect> {
        let id = sync(w, p, key);
        w.apply(&crate::flow::tests::saved(&id, stages, 1));
        let i = w.issues.get_mut(&id).unwrap();
        i.stage = Stage::Merging;
        i.pulls.insert(p.clone(), key.into());
        w.apply(&Event::Merged {
            snapshot: None,
            issue: id,
            repo: Some(p.clone()),
            commit: Some(head.into()),
        })
    }

    pub(crate) fn outcome(w: &World, p: &ProjectId, passed: bool) -> Event {
        let q = &w.projects[p].after_merge;
        Event::AfterMergeRan {
            key: q.execution_key(p),
            project: p.clone(),
            commit: q.running.as_ref().unwrap().commit.clone(),
            passed,
            tail: if passed {
                "ok".into()
            } else {
                format!("hidden\n{}failure", "long output\n".repeat(400))
            },
        }
    }

    #[test]
    fn a_workflow_stop_keeps_its_second_command_across_recovery_and_another_merge() {
        let (mut w, p) = start_named();
        let id = IssueId::new("watch", "12");
        let other = IssueId::new("watch", "13");
        let stages = serde_json::json!([
            {"name":"land","merge":true},
            {"name":"deploy","run":"make deploy","on":"morpork"},
            {"name":"verify","run":"make verify","on":"morpork","after":"deploy"}
        ]);
        let dispatch = Effect::RunAfterMerge { project: p.clone() };
        assert_eq!(
            merge_with(&mut w, &p, "12", stages.clone(), "first"),
            std::slice::from_ref(&dispatch)
        );
        let mut policy = w.workflows[&id].clone();
        policy.until = Some("deploy".into());
        policy.at_ms = 2;
        assert!(
            w.apply(&Event::WorkflowSet {
                workflow: policy.clone()
            })
            .is_empty()
        );
        let deploy = outcome(&w, &p, true);
        assert!(w.apply(&deploy).is_empty());
        assert!(w.projects[&p].after_merge.running.is_none());
        assert!(w.after_merge_again().is_empty());
        let mut w = World::from_loaded(w.objects(), Default::default());
        assert_eq!(
            w.projects[&p].after_merge.waiting_stage(&id),
            Some("verify")
        );
        assert!(w.after_merge_again().is_empty());
        let view = crate::view::View::new(&w, &Default::default());
        let row = view.issues.iter().find(|i| i.id == id.to_string()).unwrap();
        assert_eq!(row.workflow_stop_state, crate::view::StopState::At);
        assert!(row.waits.iter().any(|w| w.words == "stopped at deploy"));
        assert_eq!(
            merge_with(&mut w, &p, "13", stages, "second"),
            std::slice::from_ref(&dispatch)
        );
        let peer = IssueId::new("watch", "14");
        let siblings = serde_json::json!([
            {"name":"land","merge":true},
            {"name":"publish","run":"make publish","on":"morpork","after":"land"},
            {"name":"verify","run":"make verify","on":"morpork","after":"land"}
        ]);
        assert!(merge_with(&mut w, &p, "14", siblings, "third").is_empty());
        let mut sibling = w.workflows[&peer].clone();
        sibling.until = Some("verify".into());
        sibling.at_ms = 2;
        assert!(
            w.apply(&Event::WorkflowSet {
                workflow: sibling.clone()
            })
            .is_empty()
        );
        let second = outcome(&w, &p, true);
        assert_eq!(w.apply(&second), std::slice::from_ref(&dispatch));
        let verify = outcome(&w, &p, true);
        assert_eq!(
            w.projects[&p].after_merge.running.as_ref().unwrap().issues,
            BTreeSet::from([other.clone(), peer.clone()])
        );
        let mut w = World::from_loaded(w.objects(), Default::default());
        let q = &w.projects[&p].after_merge;
        assert_eq!(q.active_stage(), Some("verify"));
        assert_eq!(q.executions(&peer).collect::<Vec<_>>(), [("verify", false)]);
        assert_eq!(outcome(&w, &p, true), verify);
        assert_eq!(w.apply(&verify), [Effect::Close { issue: other }]);
        assert!(w.apply(&verify).is_empty());
        let mut w = World::from_loaded(w.objects(), Default::default());
        let q = &w.projects[&p].after_merge;
        assert_eq!(q.executions(&peer).collect::<Vec<_>>(), [("verify", true)]);
        assert_eq!(q.waiting_stage(&peer), Some("publish"));
        assert!(q.running.is_none());
        sibling.until = None;
        sibling.at_ms = 3;
        let publish = Event::WorkflowSet { workflow: sibling };
        assert_eq!(w.apply(&publish), std::slice::from_ref(&dispatch));
        assert!(w.apply(&publish).is_empty());
        let q = &w.projects[&p].after_merge;
        assert_eq!(q.active_stage(), Some("publish"));
        assert_eq!(
            q.running.as_ref().unwrap().commands[0].command,
            "make publish"
        );
        let published = outcome(&w, &p, true);
        assert_eq!(w.apply(&published), [Effect::Close { issue: peer }]);
        assert!(w.apply(&published).is_empty());
        assert_ne!(w.issues[&id].stage, Stage::Done);
        policy.until = None;
        policy.at_ms = 1;
        assert!(
            w.apply(&Event::WorkflowSet {
                workflow: policy.clone()
            })
            .is_empty()
        );
        policy.at_ms = 3;
        policy.runs = false;
        assert!(
            w.apply(&Event::WorkflowSet {
                workflow: policy.clone()
            })
            .is_empty()
        );
        assert!(w.missing().start.is_empty());
        policy.at_ms = 4;
        policy.runs = true;
        let mut missed = w.clone();
        missed.workflows.insert(id.clone(), policy.clone());
        let recovered = World::from_loaded(missed.objects(), Default::default());
        let release = Event::WorkflowSet { workflow: policy };
        let mut issue_owner = w.clone();
        issue_owner.claims = Some(crate::Claims {
            issues: [id.clone()].into(),
            ..Default::default()
        });
        assert!(issue_owner.apply(&release).is_empty());
        assert_eq!(w.apply(&release), std::slice::from_ref(&dispatch));
        assert_eq!(
            w.projects[&p].after_merge,
            recovered.projects[&p].after_merge
        );
        assert_eq!(
            w.start_machine(&dispatch),
            Some(crate::ids::MachineId::new("morpork"))
        );
        assert_eq!(
            w.projects[&p].after_merge.running.as_ref().unwrap().commit,
            "first"
        );
        assert!(w.apply(&release).is_empty());
        let last = outcome(&w, &p, true);
        assert_ne!(verify, last);
        assert!(w.apply(&verify).is_empty());
        assert_eq!(
            issue_owner.apply(&last),
            [Effect::Close { issue: id.clone() }]
        );
        assert!(issue_owner.apply(&last).is_empty());
        assert_eq!(w.apply(&last), [Effect::Close { issue: id.clone() }]);
        assert_eq!(w.issues[&id].stage, Stage::Done);
        assert!(w.projects[&p].after_merge.is_empty());
    }

    pub(crate) fn checkout(w: &mut World, project: &ProjectId) {
        w.apply(&Event::FolderAdded {
            folder: crate::ids::FolderId::new("watch-main"),
            project: project.clone(),
            machine: crate::ids::MachineId::new("morpork"),
            path: "/watch".into(),
            kind: crate::model::FolderKind::Main,
        });
    }

    fn requested_commands() {
        use crate::follow::tests::compare_start;
        use crate::world::tests::named;
        let (mut w, p) = start_named();
        let dispatch = Effect::RunAfterMerge { project: p.clone() };
        let id = |key: &str| IssueId::new("watch", key);
        let definition = |prior: &str| Event::ProjectFileRead {
            project: p.clone(),
            commit: "fade".into(),
            text: None,
            briefs: [(
                crate::flow::FILE.into(),
                format!(
                    r#"[[stage]]
name="land"
merge=true
{prior}[[stage]]
name="deploy"
run="make deploy"
check="make check"
on="morpork"
[[stage]]
name="verify"
after="deploy"
run="make verify"
on="morpork"
"#
                ),
            )]
            .into(),
        };
        w.apply(&definition(""));
        let add = |w: &mut World, key: &str| {
            let Event::WorkflowSet { mut workflow } =
                crate::flow::tests::saved(&id(key), serde_json::Value::Null, 1)
            else {
                unreachable!()
            };
            workflow.runs = false;
            workflow.until = Some("land".into());
            w.apply(&Event::WorkflowSet { workflow });
            assert!(merge(w, &p, key).is_empty());
        };
        let start = |w: &mut World, key, name| {
            let request = w.events(None, &named(w, &id(key), name)).unwrap();
            assert_eq!(request.len(), 1);
            w.apply(&request[0])
        };
        add(&mut w, "1");
        let policy = w.workflows[&id("1")].clone();
        compare_start(&w, &id("1"), "deploy", "unavailable");
        checkout(&mut w, &p);
        let mut missing = w.clone();
        missing.projects.get_mut(&p).unwrap().after_merge.due[0]
            .commit
            .clear();
        compare_start(&missing, &id("1"), "deploy", "commit");
        compare_start(&w, &id("1"), "verify", "not due");
        compare_start(&w, &id("1"), "deploy", "");
        assert_eq!(
            start(&mut w, "1", "deploy"),
            std::slice::from_ref(&dispatch)
        );
        compare_start(&w, &id("1"), "deploy", "running");
        assert_eq!(
            w.start_machine(&dispatch),
            Some(crate::ids::MachineId::new("morpork"))
        );
        let first = outcome(&w, &p, true);
        for key in ["2", "3", "4"] {
            add(&mut w, key);
            if key != "4" {
                assert!(start(&mut w, key, "deploy").is_empty());
                compare_start(&w, &id(key), "deploy", "pending");
            }
        }
        let mut edited = w.clone();
        let mut edit = definition("[[stage]]\nname='build'\nrun='make build'\non='morpork'\n");
        if let Event::ProjectFileRead { commit, .. } = &mut edit {
            *commit = "bead".into();
        }
        assert!(edited.apply(&edit).is_empty());
        for key in ["2", "3"] {
            assert!(edited.issues[&id(key)].selection.start.is_none());
            compare_start(&edited, &id(key), "deploy", "not due");
            compare_start(&edited, &id(key), "build", "");
        }
        assert!(edited.apply(&first).is_empty());
        assert_eq!(
            start(&mut edited, "2", "build"),
            std::slice::from_ref(&dispatch)
        );
        assert_eq!(
            edited.projects[&p].after_merge.active_stage(),
            Some("build")
        );
        let built = outcome(&edited, &p, true);
        assert!(edited.apply(&built).is_empty());
        compare_start(&edited, &id("2"), "deploy", "");
        assert_eq!(
            start(&mut edited, "2", "deploy"),
            std::slice::from_ref(&dispatch)
        );
        assert!(!edited.workflows[&id("2")].runs);
        let mut w = World::from_loaded(w.objects(), Default::default());
        assert_eq!(w.apply(&first), std::slice::from_ref(&dispatch));
        let run = w.projects[&p].after_merge.running.as_ref().unwrap();
        assert_eq!(run.issues, BTreeSet::from([id("2"), id("3")]));
        assert_eq!(run.commit, "c3");
        assert_eq!(run.commands[0].check.as_deref(), Some("make check"));
        assert!(w.apply(&first).is_empty());
        for (exit, reason) in [(9, "run"), (7, "check"), (124, "timed out")] {
            let mut failed = w.clone();
            let mut event = outcome(&failed, &p, false);
            if let Event::AfterMergeRan { tail, .. } = &mut event {
                *tail = format!("{reason} exit {exit}");
            }
            let out = failed.apply(&event);
            assert_eq!(out.len(), 2);
            for key in ["2", "3"] {
                assert!(out.contains(&Effect::Reopen { issue: id(key) }));
                let notes: Vec<_> = failed
                    .notes
                    .values()
                    .filter(|n| n.issue == id(key))
                    .collect();
                assert_eq!(notes.len(), 1);
                assert!(notes[0].text.contains(&format!("{reason} exit {exit}")));
            }
            assert!(
                failed
                    .after_merge_problems()
                    .values()
                    .any(|s| s.contains("deploy"))
            );
            assert!(failed.apply(&event).is_empty());
            assert!(failed.after_merge_again().is_empty());
        }
        let next = outcome(&w, &p, true);
        assert!(w.apply(&next).is_empty());
        assert_eq!(w.workflows[&id("1")], policy);
        compare_start(&w, &id("1"), "verify", "");
        assert_eq!(start(&mut w, "1", "verify"), [dispatch]);
        assert_eq!(
            w.projects[&p].after_merge.running.as_ref().unwrap().commit,
            "c1"
        );
        let last = outcome(&w, &p, true);
        assert_eq!(w.apply(&last), [Effect::Close { issue: id("1") }]);
        assert!(w.apply(&last).is_empty());
        assert_eq!(w.issues[&id("4")].stage, Stage::Merging);
    }

    fn requested_area_commands() {
        use crate::follow::tests::compare_start;
        use crate::world::tests::named;
        let (mut w, watch) = start_named();
        let guild = project(&mut w, "guild", false);
        let area = ProjectId::new("city");
        let repos = vec![watch.clone(), guild.clone()];
        w.apply(&Event::AreaDefined {
            area: area.clone(),
            name: "Ankh-Morpork".into(),
            projects: repos.clone(),
            tracker: "fake".into(),
            tracker_name: "CITY".into(),
        });
        let issue = sync(&mut w, &area, "12");
        let Event::WorkflowSet { mut workflow } =
            crate::flow::tests::saved(&issue, serde_json::Value::Null, 1)
        else {
            unreachable!()
        };
        workflow.runs = false;
        w.apply(&Event::WorkflowSet { workflow });
        let targets = [(&watch, "morpork", "cafe"), (&guild, "ankh", "fade")];
        for (repo, machine, _) in targets {
            let text = format!(
                "[[stage]]\nname='land'\nmerge=true\n[[stage]]\nname='deploy'\nrun='make deploy'\non='{machine}'\n"
            );
            w.apply(&Event::ProjectFileRead {
                project: repo.clone(),
                commit: "bead".into(),
                text: None,
                briefs: [(crate::flow::FILE.into(), text)].into(),
            });
            w.apply(&Event::FolderAdded {
                folder: crate::ids::FolderId::new(format!("{repo}-main")),
                project: repo.clone(),
                machine: crate::ids::MachineId::new(machine),
                path: format!("/{repo}"),
                kind: crate::model::FolderKind::Main,
            });
        }
        let i = w.issues.get_mut(&issue).unwrap();
        i.stage = Stage::Merging;
        i.plan = Some(crate::model::Plan {
            repos,
            ..Default::default()
        });
        i.pulls.insert(watch.clone(), "1".into());
        i.pulls.insert(guild.clone(), "2".into());
        for (repo, _, commit) in targets {
            let effects = w.apply(&Event::Merged {
                snapshot: None,
                issue: issue.clone(),
                repo: Some(repo.clone()),
                commit: Some(commit.into()),
            });
            assert!(
                !effects
                    .iter()
                    .any(|e| matches!(e, Effect::RunAfterMerge { .. } | Effect::Close { .. }))
            );
            if repo == &watch {
                let mut writing = w.clone();
                let attempt = crate::model::MergeAttempt {
                    execution: writing.issues[&issue].selection.merge_execution,
                    serial: writing.applied,
                    repo: guild.clone(),
                    number: "2".into(),
                    head: "fade".into(),
                };
                writing.apply(&Event::MergeIssued {
                    issue: issue.clone(),
                    attempt: attempt.clone(),
                });
                let request = writing.events(None, &named(&writing, &issue, "deploy"));
                assert_eq!(
                    writing.apply(&request.unwrap()[0]),
                    [Effect::RunAfterMerge {
                        project: watch.clone()
                    }]
                );
                let selection = &writing.issues[&issue].selection;
                assert_eq!(selection.issued.as_ref(), Some(&attempt));
                assert_eq!(selection.merge_execution, attempt.execution);
            }
        }
        assert!(w.workflows[&issue].stages.is_none());
        assert!(w.issue_flow(&issue).stage_by_name("deploy").is_none());
        for (repo, machine, commit) in targets {
            compare_start(&w, &issue, "deploy", "");
            let events = w.events(None, &named(&w, &issue, "deploy")).unwrap();
            let dispatch = Effect::RunAfterMerge {
                project: repo.clone(),
            };
            assert_eq!(w.apply(&events[0]), std::slice::from_ref(&dispatch));
            assert_eq!(
                w.start_machine(&dispatch),
                Some(crate::ids::MachineId::new(machine))
            );
            assert_eq!(
                w.projects[repo]
                    .after_merge
                    .running
                    .as_ref()
                    .unwrap()
                    .commit,
                commit
            );
            compare_start(&w, &issue, "deploy", "running");
            let passed = outcome(&w, repo, true);
            let effects = w.apply(&passed);
            if repo == &watch {
                assert!(effects.is_empty());
                assert_eq!(w.issues[&issue].stage, Stage::Merging);
            } else {
                assert_eq!(
                    effects,
                    [Effect::Close {
                        issue: issue.clone()
                    }]
                );
                assert_eq!(w.issues[&issue].stage, Stage::Done);
            }
            assert!(w.apply(&passed).is_empty());
        }
    }

    fn named_failures() {
        use serde_json::json;
        let (mut w, p) = start_named();
        let id = |key| IssueId::new("watch", key);
        let dispatch = Effect::RunAfterMerge { project: p.clone() };
        let deploy =
            json!([{"name":"land","merge":true},{"name":"deploy","run":"deploy","on":"morpork"}]);
        let unrelated =
            json!([{"name":"land","merge":true},{"name":"status","run":"deploy","on":"morpork"}]);
        assert_eq!(
            merge_with(&mut w, &p, "1", deploy.clone(), "c"),
            std::slice::from_ref(&dispatch)
        );
        assert!(merge_with(&mut w, &p, "2", unrelated, "c").is_empty());
        let failed = outcome(&w, &p, false);
        let mut bad = failed.clone();
        if let Event::AfterMergeRan { key, .. } = &mut bad {
            *key = None;
        }
        let before = w.projects[&p].after_merge.clone();
        assert!(w.apply(&bad).is_empty());
        assert_eq!(before, w.projects[&p].after_merge);
        assert_eq!(
            w.apply_at(11, &failed),
            [dispatch.clone(), Effect::Reopen { issue: id("1") }]
        );
        assert_eq!(w.projects[&p].after_merge.active_stage(), Some("status"));
        let problem = &w.after_merge_problems()["after merge of watch"];
        assert!(
            problem.starts_with("deploy at c: ")
                && problem.ends_with("failure")
                && !problem.contains("hidden")
        );
        assert!(problem.lines().count() <= 30 && problem.len() <= 4120);
        let mut w = World::from_loaded(w.objects(), Default::default());
        assert!(w.apply(&failed).is_empty());
        let success = outcome(&w, &p, true);
        assert_eq!(w.apply_at(14, &success), [Effect::Close { issue: id("2") }]);
        assert_eq!(w.projects[&p].after_merge.failed, BTreeSet::from([id("1")]));
        assert_eq!(w.issues[&id("1")].stage, Stage::Merging);
        assert!(!w.after_merge_problems().is_empty());
        assert!(w.after_merge_again().is_empty());
        assert_eq!(merge_with(&mut w, &p, "3", deploy.clone(), "c"), [dispatch]);
        let last = outcome(&w, &p, true);
        assert!(w.apply(&failed).is_empty());
        assert!(w.apply(&success).is_empty());
        let mut replay = w.clone();
        let closes = w.apply_at(17, &last);
        assert_eq!(
            closes,
            [
                Effect::Close { issue: id("1") },
                Effect::Close { issue: id("3") }
            ]
        );
        assert_eq!(replay.replay_event_at(17, &last), closes);
        assert_eq!(w.notes, replay.notes);
        assert!(w.apply(&last).is_empty());
        assert!(w.after_merge_problems().is_empty());
        let notes: Vec<_> = w.notes.values().filter(|n| n.issue == id("1")).collect();
        assert_eq!(notes.len(), 2);
        assert!(notes.iter().all(|n| n.heads[&p] == "c"
            && n.text.contains("deploy")
            && !n.text.contains("hidden")));
        assert!(
            notes
                .iter()
                .any(|n| n.at_ms == 11 && n.text.contains("failed"))
        );
        assert!(
            notes
                .iter()
                .any(|n| n.at_ms == 17 && n.text.contains("passed"))
        );
        assert!(w.projects[&p].after_merge.is_empty());
        let mut w = World::from_loaded(w.objects(), Default::default());
        assert_eq!(w.projects[&p].after_merge.serial, 3);
        merge_with(&mut w, &p, "4", deploy, "c");
        assert_eq!(w.projects[&p].after_merge.serial, 4);
        assert!(w.apply(&last).is_empty());
    }

    fn named_order() {
        use serde_json::json;
        let (mut w, p) = start_named();
        let id = |key| IssueId::new("watch", key);
        let dispatch = Effect::RunAfterMerge { project: p.clone() };
        let parent = sync(&mut w, &p, "9");
        let i = w.issues.get_mut(&parent).unwrap();
        i.stage = Stage::Ready;
        i.pieces = vec![id("1"), id("2"), id("3")];
        assert_eq!(merge(&mut w, &p, "1"), std::slice::from_ref(&dispatch));
        let first = outcome(&w, &p, true);
        let stages = json!([{"name":"land","merge":true},{"name":"deploy","run":"make deploy","on":"morpork"},
            {"name":"verify","run":"make verify","on":"morpork","after":"deploy"}]);
        assert!(merge_with(&mut w, &p, "2", stages, "c2").is_empty());
        let short = json!([{"name":"land","merge":true},{"name":"deploy","run":"make deploy","on":"morpork"}]);
        assert!(merge_with(&mut w, &p, "3", short, "c3").is_empty());
        let q = &w.projects[&p].after_merge;
        assert_eq!(q.active_stage(), Some("build"));
        assert_eq!(
            q.running.as_ref().unwrap().issues,
            BTreeSet::from([id("1")])
        );
        assert_eq!(q.running.as_ref().unwrap().commands.len(), 1);
        assert_eq!(w.apply(&first), std::slice::from_ref(&dispatch));
        let mut w = World::from_loaded(w.objects(), Default::default());
        let q = &w.projects[&p].after_merge;
        assert_eq!(q.active_stage(), Some("deploy"));
        let run = q.running.as_ref().unwrap();
        assert_eq!(run.commit, "c3");
        assert_eq!(run.issues, BTreeSet::from([id("1"), id("2"), id("3")]));
        let deploy = outcome(&w, &p, true);
        let Event::WorkflowSet { workflow } = crate::flow::tests::saved(
            &id("2"),
            json!([
            {"name":"land","merge":true},
            {"name":"ship","run":"different","on":"morpork"},
            {"name":"verify","run":"new check","on":"morpork","after":"ship"}]),
            2,
        ) else {
            unreachable!()
        };
        w.apply(&Event::WorkflowRenamed {
            workflow,
            renames: BTreeMap::from([("deploy".into(), "ship".into())]),
        });
        assert_eq!(outcome(&w, &p, true), deploy);
        assert!(w.apply(&first).is_empty());
        assert_eq!(
            w.apply(&deploy),
            [
                dispatch,
                Effect::Close { issue: id("1") },
                Effect::Close { issue: id("3") }
            ]
        );
        let q = &w.projects[&p].after_merge;
        assert_eq!(q.active_stage(), Some("verify"));
        let run = q.running.as_ref().unwrap();
        assert_eq!(run.commit, "c3");
        assert_eq!(run.commands[0].command, "new check");
        assert_eq!(w.issues[&parent].stage, Stage::Ready);
        assert!(w.apply(&deploy).is_empty());
        let last = outcome(&w, &p, true);
        let out = w.apply(&last);
        assert!(out.contains(&Effect::Close { issue: id("2") }));
        assert_eq!(
            out.iter()
                .filter(|e| matches!(e,Effect::Close{issue} if *issue==parent))
                .count(),
            1
        );
        assert!(w.apply(&last).is_empty());
        let none = json!([{"name":"land","merge":true}]);
        assert_eq!(
            merge_with(&mut w, &p, "4", none, ""),
            [Effect::Close { issue: id("4") }]
        );
        assert!(w.projects[&p].after_merge.is_empty());
    }

    fn restored_batches() {
        use serde_json::json;
        let mut w = World::default();
        let p = project(&mut w, "watch", false);
        for key in ["1", "2", "3"] {
            let id = sync(&mut w, &p, key);
            let item = w.issues.get_mut(&id).unwrap();
            item.stage = Stage::Merging;
            item.after_merge.insert(p.clone());
        }
        let queue:Queue=serde_json::from_value(json!({
            "running":{"commit":"first","commands":[
                {"command":"prepare","on":"ankh","timeout_minutes":4},
                {"command":"ring","on":"watch","timeout_minutes":5}],
                "issues":[{"project":"watch","key":"1"}]},
            "waiting":{"commit":"last","commands":[{"command":"ship","on":"watch","timeout_minutes":5}],
                "issues":[{"project":"watch","key":"2"}]},
            "failed":[{"project":"watch","key":"3"}],"problem":"not ready"
        })).unwrap();
        w.projects.get_mut(&p).unwrap().after_merge = queue;
        let old: Event = serde_json::from_value(
            json!({"AfterMergeRan":{"project":"watch","commit":"first","passed":true,"tail":"ok"}}),
        )
        .unwrap();
        let mut replay = w.clone();
        let dispatch = Effect::RunAfterMerge { project: p.clone() };
        let out = replay.apply(&old);
        assert!(out.contains(&dispatch));
        assert_eq!(
            out.iter()
                .filter(|e| matches!(e, Effect::Close { .. }))
                .count(),
            2
        );
        assert!(replay.apply(&old).is_empty());
        assert!(replay.projects[&p].after_merge.problem.is_none());
        w.apply(&Event::IssueFlowsEnabled);
        w.apply(&Event::AfterMergeStagesEnabled);
        let first = outcome(&w, &p, true);
        assert_eq!(w.apply(&first), std::slice::from_ref(&dispatch));
        assert!(w.apply(&old).is_empty());
        let mut w = World::from_loaded(w.objects(), Default::default());
        assert!(w.apply(&first).is_empty());
        let q = &w.projects[&p].after_merge;
        assert_eq!(q.slot(), 1);
        assert_eq!(
            q.running.as_ref().unwrap().commands[q.slot()].command,
            "ring"
        );
        let second = outcome(&w, &p, true);
        assert_ne!(first, second);
        assert_eq!(
            w.apply(&second),
            [
                dispatch,
                Effect::Close {
                    issue: IssueId::new("watch", "1")
                }
            ]
        );
        let q = &w.projects[&p].after_merge;
        assert_eq!(q.slot(), 0);
        assert_eq!(q.running.as_ref().unwrap().commit, "last");
        assert_eq!(q.running.as_ref().unwrap().commands[0].command, "ship");
        assert!(w.apply(&second).is_empty());
        let end = outcome(&w, &p, true);
        assert_eq!(
            w.apply(&end),
            [Effect::Close {
                issue: IssueId::new("watch", "2")
            }]
        );
        assert!(w.after_merge_again().is_empty());
        assert!(
            w.projects[&p]
                .after_merge
                .failed
                .contains(&IssueId::new("watch", "3"))
        );
    }

    fn compatible_steps() {
        use crate::ids::MachineId;
        let command = crate::flow::Run {
            command: "deploy".into(),
            on: MachineId::new("ankh"),
            check: Some("verify".into()),
            timeout_minutes: 4,
        };
        let (w, p) = start_named();
        for change in ["command", "check", "machine", "timeout", "name", "none"] {
            let mut other = command.clone();
            let mut stage = "ship";
            match change {
                "command" => other.command = "make".into(),
                "check" => other.check = None,
                "machine" => other.on = MachineId::new("watch"),
                "timeout" => other.timeout_minutes = 5,
                "name" => stage = "send",
                _ => {}
            }
            let mut q = w.projects[&p].after_merge.clone();
            for (id, action, n) in [
                ("1", ("ship".to_string(), command.clone()), 1),
                ("2", (stage.to_string(), other), 2),
            ] {
                q.due.push(Due {
                    issue: IssueId::new("watch", id),
                    commit: id.into(),
                    covered_at: n,
                    completed: BTreeSet::new(),
                    remaining: vec![action],
                    problem: None,
                    fixed: false,
                });
            }
            let mut out = Vec::new();
            q.admit(&p, &mut out, |_, _| true);
            let run = q.running.unwrap();
            assert_eq!(out.len(), 1, "{change}");
            assert_eq!(
                run.issues.len(),
                if change == "none" { 2 } else { 1 },
                "{change}"
            );
            assert_eq!(
                run.commit,
                if change == "none" { "2" } else { "1" },
                "{change}"
            );
        }
    }

    fn claims_and_repositories() {
        use crate::{Host, Outcome, Part};
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };
        struct Calls(Arc<AtomicUsize>);
        impl Part for Calls {
            fn id(&self) -> &'static str {
                "after_merge"
            }
            fn carry_out(&mut self, effect: &Effect, _: &World, _: u64) -> Outcome {
                if matches!(effect, Effect::RunAfterMerge { .. }) {
                    self.0.fetch_add(1, Ordering::SeqCst);
                    Outcome::done()
                } else {
                    Outcome::NotMine
                }
            }
        }
        let (mut w, p) = start_named();
        let other = project(&mut w, "guild", true);
        let issue = sync(&mut w, &p, "9");
        let i = w.issues.get_mut(&issue).unwrap();
        i.stage = Stage::Merging;
        i.pulls.insert(p.clone(), "first".into());
        i.pulls.insert(other.clone(), "second".into());
        for repo in [&p, &other] {
            let event = Event::Merged {
                snapshot: None,
                issue: issue.clone(),
                repo: Some(repo.clone()),
                commit: Some("head".into()),
            };
            assert_eq!(
                w.apply(&event),
                [Effect::RunAfterMerge {
                    project: repo.clone()
                }]
            );
            assert!(w.apply(&event).is_empty());
        }
        assert_ne!(outcome(&w, &p, true), outcome(&w, &other, true));
        let recover = |mut world: World, claimed: bool, calls: usize| {
            if !claimed {
                world.claims = Some(Default::default());
            }
            let count = Arc::new(AtomicUsize::new(0));
            let mut host = Host::new(world, vec![Box::new(Calls(count.clone()))]);
            for now in [1, 2, 3] {
                host.recover(now).unwrap();
                assert!(host.take_batch().is_empty());
            }
            assert_eq!(count.load(Ordering::SeqCst), calls);
        };
        let (mut stopped, repo) = start_named();
        let member = IssueId::new("watch", "12");
        let m = crate::ids::MilestoneId::new("2");
        let run = |until: Option<&str>| Event::MilestoneRunSet {
            project: repo.clone(),
            milestone: m.clone(),
            action: crate::milestone_run::Action::Run,
            until: None,
            until_stage: until.map(str::to_owned),
        };
        let dispatch = Effect::RunAfterMerge {
            project: repo.clone(),
        };
        assert_eq!(
            merge(&mut stopped, &repo, "12"),
            std::slice::from_ref(&dispatch)
        );
        stopped.issues.get_mut(&member).unwrap().milestone = Some(m.clone());
        stopped.apply(&run(Some("build")));
        let built = outcome(&stopped, &repo, true);
        assert!(stopped.apply(&built).is_empty());
        recover(stopped.clone(), true, 0);
        let mut stopped = World::from_loaded(stopped.objects(), Default::default());
        recover(stopped.clone(), true, 0);
        assert!(
            crate::text::issue_stage(&stopped, &stopped.issues[&member])
                .contains("2 runs only to build")
        );
        let mut moved = stopped.clone();
        let transfer = synced(&member);
        let saved = moved.workflows.clone();
        assert_eq!(moved.apply(&transfer), std::slice::from_ref(&dispatch));
        assert!(moved.apply(&transfer).is_empty());
        assert_eq!(moved.workflows, saved);
        assert_eq!(
            moved.projects[&repo].after_merge.active_stage(),
            Some("deploy")
        );
        let mut independent = stopped.clone();
        let Event::WorkflowSet { mut workflow } =
            crate::flow::tests::saved(&member, serde_json::Value::Null, 2)
        else {
            unreachable!()
        };
        workflow.until = Some("build".into());
        independent.apply(&Event::WorkflowSet { workflow });
        let saved = independent.workflows.clone();
        assert!(independent.apply(&transfer).is_empty());
        assert_eq!(independent.workflows, saved);
        assert!(independent.after_merge_again().is_empty());
        let mut pair = stopped.clone();
        let second = IssueId::new("watch", "14");
        assert_eq!(
            merge(&mut pair, &repo, "14"),
            std::slice::from_ref(&dispatch)
        );
        pair.issues.get_mut(&second).unwrap().milestone = Some(m.clone());
        let build = outcome(&pair, &repo, true);
        assert!(pair.apply(&build).is_empty());
        SCANS.set(0);
        assert!(pair.apply(&run(Some("build"))).is_empty());
        assert_eq!(SCANS.get(), 1);
        crate::milestone_run::TRAVERSALS.set(0);
        crate::view::View::new(&pair, &Default::default());
        assert_eq!(crate::milestone_run::TRAVERSALS.get(), 1);
        SCANS.set(0);
        assert_eq!(pair.apply(&run(None)), std::slice::from_ref(&dispatch));
        assert_eq!(SCANS.get(), 1);
        let combined = pair.projects[&repo].after_merge.running.as_ref().unwrap();
        assert_eq!(combined.issues, BTreeSet::from([member.clone(), second]));
        assert_eq!(combined.commit, "c14");
        assert_eq!(
            merge(&mut stopped, &repo, "13"),
            std::slice::from_ref(&dispatch)
        );
        for stage in ["build", "deploy"] {
            assert_eq!(
                stopped.projects[&repo].after_merge.active_stage(),
                Some(stage)
            );
            let next = outcome(&stopped, &repo, true);
            stopped.apply(&next);
        }
        assert_ne!(stopped.issues[&member].stage, Stage::Done);
        recover(stopped.clone(), true, 0);
        let count = Arc::new(AtomicUsize::new(0));
        let mut host = Host::new(stopped, vec![Box::new(Calls(count.clone()))]);
        host.handle(4, run(None)).unwrap();
        assert_eq!(count.load(Ordering::SeqCst), 1);
        assert_eq!(
            host.world().start_machine(&dispatch),
            Some(crate::ids::MachineId::new("morpork"))
        );
        let active = host.world().projects[&repo]
            .after_merge
            .running
            .as_ref()
            .unwrap();
        assert_eq!(active.commit, "c12");
        let mut failed = host.world().clone();
        let fail = outcome(&failed, &repo, false);
        failed.apply(&fail);
        assert!(!failed.after_merge_problems().is_empty());
        let success = outcome(host.world(), &repo, true);
        host.handle(5, success).unwrap();
        assert_eq!(host.world().issues[&member].stage, Stage::Done);
        recover(host.world().clone(), true, 0);
        assert_eq!(count.load(Ordering::SeqCst), 1);
        recover(w.clone(), false, 0);
        recover(w.clone(), true, 6);
        let mut limited = w.clone();
        let build = Effect::RunAfterMerge { project: p.clone() };
        let deploy = Effect::RunAfterMerge {
            project: other.clone(),
        };
        let place = limited.slot_for(&build).unwrap();
        limited.slots.insert(
            place.machine.clone(),
            crate::machine::Limits {
                commands: Some(1),
                ..Default::default()
            },
        );
        let mut target = limited.clone();
        target.projects.get_mut(&p).unwrap().after_merge.running = None;
        target.slots.get_mut(&place.machine).unwrap().accept = Some(vec![p.clone()]);
        assert_eq!(
            target.capacity_waits(&target.issues[&issue]),
            [format!("{} does not accept {other}", place.machine)]
        );
        target.slots.get_mut(&place.machine).unwrap().accept = Some(vec![other.clone()]);
        assert!(target.capacity_waits(&target.issues[&issue]).is_empty());
        limited.active_slots.insert(place.clone());
        assert!(!limited.missing().start.contains(&deploy));
        limited.active_slots.remove(&place);
        assert!(limited.missing().start.contains(&deploy));
        for (n, repo) in [&p, &other].into_iter().enumerate() {
            let build = outcome(&w, repo, true);
            assert_eq!(
                w.apply(&build),
                [Effect::RunAfterMerge {
                    project: repo.clone()
                }]
            );
            let deploy = outcome(&w, repo, true);
            assert!(w.apply(&build).is_empty());
            let out = w.apply(&deploy);
            assert_eq!(
                out.contains(&Effect::Close {
                    issue: issue.clone()
                }),
                n == 1
            );
            assert_eq!(w.issues[&issue].closed_by_loop, n == 1);
        }
        recover(w, true, 0);
    }

    fn only_a_matching_list_covers_a_failed_or_waiting_issue() {
        use crate::flow::tests::saved;
        use serde_json::json;
        let mut w = World::default();
        let old = project(&mut w, "guild", true);
        merge(&mut w, &old, "7");
        w.apply(&Event::AfterMergeRan {
            key: None,
            project: old.clone(),
            commit: "c7".into(),
            passed: false,
            tail: "broken".into(),
        });
        let p = project(&mut w, "watch", false);
        let other = old;
        w.apply(&Event::IssueFlowsEnabled);
        let dispatch = Effect::RunAfterMerge { project: p.clone() };
        let id = |key| IssueId::new("watch", key);
        for (key, machine) in [
            ("1", "morpork"),
            ("2", "quirm"),
            ("3", "quirm"),
            ("4", "morpork"),
            ("5", ""),
        ] {
            let repo = if machine.is_empty() { &other } else { &p };
            let issue = sync(&mut w, repo, key);
            let i = w.issues.get_mut(&issue).unwrap();
            i.stage = Stage::Merging;
            i.pulls.insert(repo.clone(), key.into());
            let mut list = json!([{"name":"land","merge":true}]);
            if !machine.is_empty() {
                list.as_array_mut()
                    .unwrap()
                    .push(json!({"name":"ring","run":"make bell","on":machine}));
            }
            w.apply(&saved(&issue, list, 1));
            w.apply(&saved(&issue, json!(null), 2));
            let event = Event::Merged {
                snapshot: None,
                issue: issue.clone(),
                repo: Some(repo.clone()),
                commit: (!machine.is_empty()).then(|| "feed".into()),
            };
            let out = w.apply(&event);
            assert!(w.apply(&event).is_empty());
            match key {
                "1" => assert_eq!(out, std::slice::from_ref(&dispatch)),
                "5" => assert_eq!(out, [Effect::Close { issue }]),
                _ => assert!(out.is_empty(), "{key}"),
            }
        }
        let finish = |w: &World, passed| Event::AfterMergeRan {
            project: p.clone(),
            commit: "feed".into(),
            passed,
            tail: "bells".into(),
            key: Some(w.projects[&p].after_merge.running.as_ref().unwrap().key()),
        };
        let failed = finish(&w, false);
        assert_eq!(
            w.apply(&failed),
            [dispatch.clone(), Effect::Reopen { issue: id("1") }]
        );
        let mut w = World::from_loaded(w.objects(), Default::default());
        assert!(w.apply(&failed).is_empty());
        assert_eq!(w.after_merge_again(), std::slice::from_ref(&dispatch));
        let passed = finish(&w, true);
        assert_eq!(
            w.apply(&passed),
            [
                dispatch,
                Effect::Close { issue: id("2") },
                Effect::Close { issue: id("3") }
            ]
        );
        assert!(w.apply(&passed).is_empty());
        assert_eq!(w.projects[&p].after_merge.failed, BTreeSet::from([id("1")]));
        assert!(!w.after_merge_problems().is_empty());
        let last = finish(&w, true);
        assert_eq!(
            w.apply(&last),
            [
                Effect::Close { issue: id("1") },
                Effect::Close { issue: id("4") }
            ]
        );
        assert!(w.projects[&p].after_merge.is_empty());
        assert!(w.after_merge_again().is_empty());
        assert_eq!(
            merge(&mut w, &other, "8"),
            [Effect::RunAfterMerge {
                project: other.clone()
            }]
        );
        let key = w.projects[&other]
            .after_merge
            .running
            .as_ref()
            .unwrap()
            .key();
        let committed = w.apply(&Event::AfterMergeRan {
            key: Some(key),
            project: other.clone(),
            commit: "c8".into(),
            passed: true,
            tail: "done".into(),
        });
        assert_eq!(
            committed
                .iter()
                .filter(|e| matches!(e, Effect::Close { .. }))
                .count(),
            2
        );
        assert!(w.projects[&other].after_merge.is_empty());
    }

    #[test]
    fn after_merge_coalesces_waiting_commits_and_closes_only_after_success() {
        requested_commands();
        requested_area_commands();
        named_failures();
        named_order();
        compatible_steps();
        restored_batches();
        claims_and_repositories();
        only_a_matching_list_covers_a_failed_or_waiting_issue();
        for passed in [true, false] {
            let mut w = World::default();
            let p = project(&mut w, "watch", true);
            let other = project(&mut w, "guild", false);
            let run = Effect::RunAfterMerge { project: p.clone() };
            let id = |n| IssueId::new("watch", n);
            let parent = sync(&mut w, &p, "5");
            let split = w.issues.get_mut(&parent).unwrap();
            split.stage = Stage::Ready;
            split.pieces = vec![id("1"), id("3")];
            assert_eq!(merge(&mut w, &p, "1"), vec![run.clone()]);
            assert!(merge(&mut w, &p, "2").is_empty());
            assert!(merge(&mut w, &p, "3").is_empty());
            let q = &w.projects[&p].after_merge;
            for run in [&q.running, &q.waiting].into_iter().flatten() {
                assert_eq!(
                    run.commands
                        .iter()
                        .map(|c| c.command.as_str())
                        .collect::<Vec<_>>(),
                    ["make build", "make deploy"]
                );
            }
            assert_eq!(q.waiting.as_ref().expect("waiting").commit, "c3");
            assert_eq!(
                q.waiting.as_ref().expect("waiting").issues,
                BTreeSet::from([id("2"), id("3")])
            );
            assert_eq!(
                merge(&mut w, &other, "4"),
                vec![Effect::Close {
                    issue: IssueId::new("guild", "4")
                }]
            );
            assert!(
                !w.missing()
                    .start
                    .iter()
                    .any(|e| matches!(e, Effect::Merge { .. }))
            );
            let event = Event::AfterMergeRan {
                key: None,
                project: p.clone(),
                commit: "c1".into(),
                passed,
                tail: "last output line".into(),
            };
            let out = w.apply(&event);
            assert_eq!(w.issues[&parent].stage, Stage::Ready);
            assert_eq!(out.iter().filter(|e| **e == run).count(), 1);
            assert_eq!(out.contains(&Effect::Close { issue: id("1") }), passed);
            assert_eq!(out.contains(&Effect::Reopen { issue: id("1") }), !passed);
            assert_eq!(
                w.notes.values().any(|n| n.kind == NoteKind::Result
                    && n.text.contains("failed")
                    && n.text.contains("last output line")),
                !passed
            );
            assert_eq!(w.after_merge_problems().is_empty(), passed);
            assert!(
                w.apply(&event).is_empty(),
                "a repeated completion does nothing"
            );
            let (w, out) = w.replay_onto(&[Event::AfterMergeRan {
                key: None,
                project: p.clone(),
                commit: "c3".into(),
                passed: true,
                tail: "done".into(),
            }]);
            assert_eq!(w.issues[&parent].stage, Stage::Done);
            let close = Effect::Close { issue: parent };
            assert_eq!(out.iter().filter(|e| **e == close).count(), 1);
            assert_eq!(
                out.iter()
                    .filter(|e| matches!(e, Effect::Close { .. }))
                    .count(),
                if passed { 3 } else { 4 }
            );
            for n in ["1", "2", "3"] {
                assert_eq!(w.issues[&id(n)].stage, Stage::Done);
                assert!(w.issues[&id(n)].closed_by_loop);
            }
            assert!(w.notes.values().any(|n| n.issue == id("2")
                && n.text.contains("passed")
                && n.heads.get(&p).is_some_and(|c| c == "c3")));
            assert!(w.after_merge_problems().is_empty());
            assert!(w.projects[&p].after_merge.running.is_none());
            assert!(w.after_merge_again().is_empty());
        }
    }
}
