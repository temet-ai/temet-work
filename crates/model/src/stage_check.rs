//! Work on the author's commit before a round reaches its reviewers.

use crate::Effect;
use crate::flow::Run;
use crate::ids::ProjectId;
use crate::model::{Issue, Stage};
use crate::tests_changed::ReadyTests;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Job {
    pub repo: ProjectId,
    pub action: Action,
    pub head: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    Rebase {
        branch: String,
    },
    Check {
        stage: String,
        session: bool,
        run: Run,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResultOf {
    Checked {
        commit: String,
        passed: bool,
        tail: String,
    },
    Updated(Update),
    Conflict {
        branch: String,
        base: String,
        files: String,
    },
    Dirty {
        reason: String,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Update {
    pub head: String,
    pub base: String,
    pub previous: String,
    pub default_branch: String,
    pub merged: Vec<String>,
    pub omitted: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Preparation {
    pub sequence: u64,
    pub jobs: Vec<Job>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waiting: Vec<Job>,
    pub submitted: Option<ReadyTests>,
    pub passes: BTreeSet<(ProjectId, String, String)>,
    pub updates: BTreeMap<ProjectId, Update>,
    pub old_heads: BTreeMap<ProjectId, String>,
}

impl Job {
    pub fn passed(&self, passes: &BTreeSet<(ProjectId, String, String)>) -> bool {
        matches!(&self.action, Action::Check { run, .. }
            if !self.head.is_empty() && passes.contains(&(self.repo.clone(), run.command.clone(), self.head.clone())))
    }
}

impl Preparation {
    pub fn empty(&self) -> bool {
        self.sequence == 0
    }

    pub fn pending(&self) -> bool {
        !self.jobs.is_empty()
    }

    pub fn stale(&self, repo: &ProjectId, head: &str) -> bool {
        self.old_heads.get(repo).is_some_and(|h| h == head)
    }

    pub fn awaiting_push(&self) -> bool {
        !self.old_heads.is_empty()
    }

    pub fn awaiting_head(&self, repo: &ProjectId) -> bool {
        self.old_heads.contains_key(repo)
    }

    pub fn saw_head(&mut self, repo: &ProjectId) {
        self.old_heads.remove(repo);
    }

    pub fn admit_checks(&mut self, flow: &crate::flow::Flow) {
        self.jobs.append(&mut self.waiting);
        for job in std::mem::take(&mut self.jobs) {
            if matches!(&job.action, Action::Check { stage, session: false, .. } if !flow.control.allows(stage))
            {
                self.waiting.push(job);
            } else {
                self.jobs.push(job);
            }
        }
    }

    pub fn replace_head(&mut self, repo: &ProjectId, head: &str, first: bool) {
        if first && let Some(tests) = &mut self.submitted {
            tests.head = head.to_owned();
        }
        for job in self
            .jobs
            .iter_mut()
            .chain(&mut self.waiting)
            .filter(|j| &j.repo == repo)
        {
            job.head = head.to_owned();
        }
        if self.pending() {
            self.sequence += 1;
        }
    }

    pub fn session(&self) -> bool {
        matches!(
            self.jobs.first().map(|j| &j.action),
            Some(Action::Check { session: true, .. })
        )
    }

    pub fn begin(&mut self, tests: &Option<ReadyTests>, first: Option<&ProjectId>) -> bool {
        self.jobs.clear();
        self.waiting.clear();
        self.updates.clear();
        self.old_heads.clear();
        self.submitted = None;
        if let Some(mut saved) = tests.clone().filter(|t| !t.preparation.is_empty()) {
            self.sequence += 1;
            self.jobs = std::mem::take(&mut saved.preparation);
            for job in &mut self.jobs {
                if Some(&job.repo) == first && job.head.is_empty() {
                    job.head.clone_from(&saved.head);
                }
            }
            self.jobs.retain(|job| {
                !matches!(job.action, Action::Check { session: true, .. })
                    || !job.passed(&self.passes)
            });
            if self.session() {
                self.submitted = Some(saved);
                return true;
            }
        }
        false
    }

    pub fn cancel(&mut self) {
        self.waiting.clear();
        if self.pending() {
            self.jobs.clear();
            self.submitted = None;
            self.sequence += 1;
        }
    }
}

impl Issue {
    pub fn preparing(&self) -> Option<&Job> {
        let job = self.preparation.jobs.first()?;
        match self.stage {
            Stage::Working | Stage::Fixing { .. } if self.preparation.session() => Some(job),
            Stage::InReview { .. } | Stage::Arbitration { .. }
                if !self.review_ok && !self.preparation.session() =>
            {
                Some(job)
            }
            _ => None,
        }
    }

    pub fn prepare_effect(&self) -> Option<Effect> {
        let job = self.preparing()?;
        Some(Effect::PrepareReview {
            issue: self.id.clone(),
            repo: job.repo.clone(),
            sequence: self.preparation.sequence,
        })
    }
}
