//! Commands following merges, one stage at a time in each project.

use crate::Effect;
use crate::ids::{IssueId, ProjectId};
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
pub struct Failure {
    pub commands: Vec<crate::flow::Run>,
    pub issues: BTreeSet<IssueId>,
    pub problem: String,
}

pub type Named = (String, crate::flow::Run);

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Due {
    pub issue: IssueId,
    pub commit: String,
    pub covered_at: u64,
    pub completed: BTreeSet<String>,
    pub remaining: Vec<Named>,
    pub problem: Option<String>,
    pub fixed: bool,
}

impl Due {
    pub fn available(&self, flow: &crate::flow::Flow, name: &str) -> Option<crate::flow::Run> {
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
    pub fn select(&mut self, control: &crate::workflow::Control) {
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
    pub rest: VecDeque<Run>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failures: Vec<Failure>,
    /// Issues a later passing run must close.
    pub failed: BTreeSet<IssueId>,
    /// The most recent failure's output tail.
    pub problem: Option<String>,
    #[serde(default, skip_serializing_if = "zero")]
    pub serial: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    #[serde(default, skip_serializing_if = "zero")]
    pub slot: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub due: Vec<Due>,
}

impl Queue {
    pub fn waiting_for_admission(&self) -> bool {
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

    pub fn rename(&mut self, issue: &IssueId, names: &BTreeMap<String, String>) {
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

    pub fn refresh_problems(&mut self) {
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

    pub fn executions<'a>(&'a self, id: &'a IssueId) -> impl Iterator<Item = (&'a str, bool)> {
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

    pub fn waiting_stage(&self, id: &IssueId) -> Option<&str> {
        if self.running.as_ref().is_some_and(|r| r.issues.contains(id)) {
            return None;
        }
        self.due
            .iter()
            .find(|d| &d.issue == id && d.problem.is_none())?
            .next()
            .map(|s| s.0.as_str())
    }

    pub fn admit(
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

    pub fn group_prior_failures(&mut self, commands: Vec<crate::flow::Run>) {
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
