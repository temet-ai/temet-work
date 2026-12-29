//! Commands following merges, one stage at a time in each project.

use temet_work_model::after_merge::{Asked, Due, Failure, NotDue};
pub use temet_work_model::after_merge::{Queue, Run};

use crate::ids::{IssueId, ProjectId};
use crate::model::{Note, NoteKind, Stage};
use crate::selection::{CommandInput, CommandStart};
use crate::{Effect, World};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

#[cfg(any(test, feature = "fixture"))]
thread_local! {
    pub static SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl World {
    pub fn repository_stages(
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
        let mut why = NotDue::Unlisted;
        if i.stage != Stage::Merging || !self.after_merge_stages_enabled() {
            return Err(why.to_string());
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
            let run = match due.start(&flow, name) {
                Ok(run) => run,
                Err(not) => {
                    why = why.max(not);
                    continue;
                }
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
        Err(why.to_string())
    }

    /// The command of `due` a person asked to start and nothing has started yet.
    fn asked_to_run<'a>(
        &'a self,
        project: &ProjectId,
        due: &Due,
    ) -> Option<(&'a str, crate::flow::Flow)> {
        let i = self.issues.get(&due.issue)?;
        let request = i.selection.start.as_ref()?;
        let target = request.command.as_ref().filter(|c| {
            c.project == *project && c.input == CommandInput::Merged(due.commit.clone())
        })?;
        let flow = self.latest_flow(&due.issue, project);
        (due.start(&flow, &request.stage).as_ref() == Ok(&target.run)
            && self.command_dependencies_met(i))
        .then_some((request.stage.as_str(), flow))
    }

    /// The failed issues of `q` whose stage a person asked to run again.
    fn asked_again(&self, project: &ProjectId, q: &Queue) -> Asked {
        q.due
            .iter()
            .filter(|due| due.problem.is_some())
            .filter_map(|due| {
                let (stage, flow) = self.asked_to_run(project, due)?;
                let mut owed = if due.fixed {
                    due.remaining.clone()
                } else {
                    due.owed(&flow)
                };
                let at = owed.iter().position(|(name, _)| name == stage)?;
                owed[..=at].rotate_right(1);
                Some((due.issue.clone(), owed))
            })
            .collect()
    }

    /// Whether the queue of `project` has a command to admit and nothing runs in it.
    fn admits_after_merge(&self, project: &ProjectId) -> bool {
        self.projects.get(project).is_some_and(|p| {
            let q = &p.after_merge;
            q.waiting_for_admission()
                || (q.running.is_none() && !self.asked_again(project, q).is_empty())
        })
    }

    /// The stages that failed after the merge of `i` and wait for a person to start them again.
    pub fn failed_after_merge<'a>(&'a self, i: &'a crate::model::Issue) -> Vec<&'a str> {
        let mut stages: Vec<&str> = Vec::new();
        for (project, q) in self.after_merge_queues(i) {
            if let Some(stage) = q.failed_stage(&i.id)
                && !i.asked_after_merge(project)
                && !stages.contains(&stage)
            {
                stages.push(stage);
            }
        }
        stages
    }

    fn after_merge_queues<'a>(
        &'a self,
        i: &'a crate::model::Issue,
    ) -> impl Iterator<Item = (&'a ProjectId, &'a Queue)> {
        i.after_merge
            .iter()
            .filter_map(|id| Some((id, &self.projects.get(id)?.after_merge)))
    }

    /// Whether the merged issue moves on only when a person starts a stage.
    pub fn waits_after_merge(&self, i: &crate::model::Issue) -> bool {
        let queues = || self.after_merge_queues(i);
        i.stage == Stage::Merging
            && i.pulls.keys().all(|p| i.merged.contains(p))
            && !queues().any(|(project, q)| {
                i.asked_after_merge(project)
                    || q.running.as_ref().is_some_and(|r| r.issues.contains(&i.id))
            })
            && queues().any(|(project, q)| {
                q.failed_stage(&i.id).is_some()
                    || (self.controlled(&i.id)
                        && q.waiting_stage(&i.id).is_some_and(|stage| {
                            let flow = self.latest_flow(&i.id, project);
                            !self
                                .workflow_control(&i.id, project, &flow, false)
                                .continues(stage)
                        }))
            })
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
        if self.admits_after_merge(project) {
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
            if pass.queues.insert(project.clone()) && self.admits_after_merge(&project) {
                self.admit_after_merge(&project, out);
            }
        }
    }

    fn admit_after_merge(&mut self, project: &ProjectId, out: &mut Vec<Effect>) {
        #[cfg(any(test, feature = "fixture"))]
        SCANS.set(SCANS.get() + 1);
        let mut q = std::mem::take(&mut self.projects.get_mut(project).unwrap().after_merge);
        let mut finished = BTreeSet::new();
        let mut policies = std::collections::BTreeMap::new();
        let asked = self.asked_again(project, &q);
        for (id, owed) in &asked {
            if self.controlled(id) {
                let flow = self.latest_flow(id, project);
                let mut control = self.workflow_control(id, project, &flow, false);
                control.request(&owed[0].0);
                policies.insert(id.clone(), control);
            }
        }
        q.due.retain_mut(|due| {
            if !due.fixed && due.problem.is_none() {
                let flow = self.latest_flow(&due.issue, project);
                due.remaining = due.owed(&flow);
                if self.controlled(&due.issue) {
                    let mut control = self.workflow_control(&due.issue, project, &flow, false);
                    if let Some((stage, _)) = self.asked_to_run(project, due) {
                        control.request(stage);
                    }
                    due.select(&flow, &control);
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
        q.admit_asked(project, &asked, out, |id, name| {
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
            due.ran((!passed).then(|| format!("{name} at {commit}: {tail}")));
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
                held: None,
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
            problems.insert(prefix.clone(), p.after_merge.again(latest));
            let other = p
                .after_merge
                .due
                .iter()
                .filter_map(|d| d.problem.as_ref())
                .chain(p.after_merge.failures.iter().map(|f| &f.problem))
                .filter(|problem| *problem != latest)
                .collect::<BTreeSet<_>>();
            for (n, problem) in other.into_iter().enumerate() {
                problems.insert(
                    format!("{prefix} ({})", n + 2),
                    p.after_merge.again(problem),
                );
            }
        }
        problems
    }

    pub fn after_merge_again(&self) -> Vec<Effect> {
        self.projects
            .values()
            .filter(|p| p.after_merge.running.is_some())
            .map(|p| Effect::RunAfterMerge {
                project: p.id.clone(),
            })
            .collect()
    }
}
