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
    /// The failed stage and its problem, until one the list now puts before it has passed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held: Option<(String, String)>,
}

/// Why a stage can't start after the merge, the most exact reason last.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum NotDue {
    /// It is no command after the merge.
    Unlisted,
    Passed(String),
    /// The named stage comes first and has not passed.
    Behind(String),
    /// The named stage failed.
    Failed(String),
    /// The named stage failed and the list no longer runs it after the merge.
    Dropped(String),
}

impl std::fmt::Display for NotDue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("this command is not due after merge")?;
        match self {
            Self::Unlisted => Ok(()),
            Self::Passed(name) => write!(f, ": {name} has already passed"),
            Self::Behind(name) => write!(f, ": {name} has to pass first"),
            Self::Failed(name) => write!(
                f,
                ": {name} failed, so start {name} again and let it pass first"
            ),
            Self::Dropped(name) => write!(
                f,
                ": {name} failed and is no longer a stage after the merge, so put it back in the stage list first"
            ),
        }
    }
}

impl Due {
    /// The command of the stage `name` if a person can start it now. After a failure that is
    /// the failed stage, or one the list now puts before it.
    pub fn start(&self, flow: &crate::flow::Flow, name: &str) -> Result<crate::flow::Run, NotDue> {
        let listed = |name: &str| {
            flow.stage_by_name(name)
                .filter(|s| !flow.before_merge(&s.name))
                .and_then(|s| s.run.clone())
        };
        let failed = self.failed();
        if self.fixed
            && let Some((_, run)) = self.remaining.first().filter(|_| failed == Some(name))
        {
            return Ok(run.clone());
        }
        let Some(run) = listed(name) else {
            return Err(match failed {
                Some(failed) if failed == name => NotDue::Dropped(failed.to_owned()),
                _ => NotDue::Unlisted,
            });
        };
        if self.completed.contains(name) {
            return Err(NotDue::Passed(name.to_owned()));
        }
        if let Some(failed) = failed.filter(|f| *f != name) {
            if listed(failed).is_none() {
                return Err(NotDue::Dropped(failed.to_owned()));
            }
            if self.fixed || !flow.ancestors(failed).contains(name) {
                return Err(NotDue::Failed(failed.to_owned()));
            }
        }
        let before = flow.ancestors(name);
        match flow.stages.iter().find(|s| {
            before.contains(s.name.as_str())
                && !flow.before_merge(&s.name)
                && !self.completed.contains(&s.name)
        }) {
            Some(first) => Err(NotDue::Behind(first.name.clone())),
            None => Ok(run),
        }
    }

    /// The stage that failed, until a run passes.
    pub fn failed(&self) -> Option<&str> {
        let problem = self.problem.as_ref()?;
        match &self.held {
            Some((name, held)) if held == problem => Some(name),
            _ => self.next().map(|(name, _)| name.as_str()),
        }
    }

    /// Settles the command at the head. A pass clears the failure unless another stage failed.
    pub fn ran(&mut self, problem: Option<String>) {
        self.problem = problem;
        if self.problem.is_some() {
            return;
        }
        self.completed.insert(self.remaining.remove(0).0);
        if let Some((held, problem)) = self.held.take()
            && let Some(at) = self.remaining.iter().position(|(name, _)| *name == held)
        {
            self.remaining[..=at].rotate_right(1);
            self.problem = Some(problem);
        }
    }

    /// The commands `flow` still owes, in dependency order.
    pub fn owed(&self, flow: &crate::flow::Flow) -> Vec<Named> {
        let mut owed = flow.named_after_merge();
        owed.retain(|(name, _)| !self.completed.contains(name));
        owed
    }

    fn next(&self) -> Option<&Named> {
        self.remaining.first()
    }

    /// Keeps the first permitted command with no owed predecessor at the head through settlement.
    pub fn select(&mut self, flow: &crate::flow::Flow, control: &crate::workflow::Control) {
        let ready = |name: &str| {
            let before = flow.ancestors(name);
            control.allows(name)
                && !self
                    .remaining
                    .iter()
                    .any(|(n, _)| before.contains(n.as_str()))
        };
        if let Some(index) = self.remaining.iter().position(|(name, _)| ready(name)) {
            self.remaining[..=index].rotate_right(1);
        }
    }
}

/// The issues whose failed stage a person asked to run again, each with the commands it still
/// owes, the requested one first.
pub type Asked = BTreeMap<IssueId, Vec<Named>>;

/// A stage name as a shell takes it.
fn quoted(name: &str) -> String {
    if name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    {
        name.to_owned()
    } else {
        format!("'{}'", name.replace('\'', "'\\''"))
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
            for name in due
                .remaining
                .iter_mut()
                .map(|(name, _)| name)
                .chain(due.held.as_mut().map(|(name, _)| name))
            {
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
                        held: None,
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

    /// The stage that failed for `id`, unless a command runs for it now.
    pub fn failed_stage(&self, id: &IssueId) -> Option<&str> {
        if self.running.as_ref().is_some_and(|r| r.issues.contains(id)) {
            return None;
        }
        self.due.iter().find(|d| &d.issue == id)?.failed()
    }

    /// A stored failure with the command that starts its stage again, if a person can start it.
    pub fn again(&self, problem: &str) -> String {
        let mut failed = self
            .due
            .iter()
            .filter(|d| d.problem.as_deref() == Some(problem));
        let Some((first, stage)) = failed.next().and_then(|d| Some((d, d.failed()?))) else {
            return problem.to_owned();
        };
        let head = format!("{stage} at {}: ", first.commit);
        let others: Vec<_> = failed.map(|d| d.issue.to_string()).collect();
        let others = if others.is_empty() {
            String::new()
        } else {
            format!(" (or {})", others.join(", "))
        };
        format!(
            "{head}start it again with temet-work start \"{}\" --stage {}{others} once the cause is gone\n{}",
            first.issue,
            quoted(stage),
            problem.strip_prefix(&head).unwrap_or(problem),
        )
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
        allowed: impl FnMut(&IssueId, &str) -> bool,
    ) {
        self.admit_asked(project, &Asked::new(), out, allowed);
    }

    /// Starts the first eligible command. A failed stage in `asked` runs again at its own
    /// issue's commit, and any other at the newest commit it covers.
    pub fn admit_asked(
        &mut self,
        project: &ProjectId,
        asked: &Asked,
        out: &mut Vec<Effect>,
        mut allowed: impl FnMut(&IssueId, &str) -> bool,
    ) {
        let owed = |d: &Due| asked.get(&d.issue).filter(|_| d.problem.is_some());
        let next_of = |d: &Due| owed(d).map_or_else(|| d.next().cloned(), |o| o.first().cloned());
        let Some((next, again)) = self.due.iter().find_map(|d| {
            if d.problem.is_some() && owed(d).is_none() {
                return None;
            }
            let next = next_of(d).filter(|(name, _)| allowed(&d.issue, name))?;
            let again = d
                .problem
                .is_some()
                .then(|| (d.covered_at, d.commit.clone()));
            Some((next, again))
        }) else {
            return;
        };
        self.cover_old_failures(&next, &mut allowed);
        let (covered_at, commit) = again.clone().unwrap_or_else(|| {
            self.due
                .iter()
                .filter(|d| next_of(d).as_ref() == Some(&next) && allowed(&d.issue, &next.0))
                .max_by_key(|d| d.covered_at)
                .map(|d| (d.covered_at, d.commit.clone()))
                .expect("eligible issue")
        });
        let mut issues = BTreeSet::new();
        for due in &mut self.due {
            if next_of(due).as_ref() == Some(&next)
                && (again.is_none() || due.covered_at <= covered_at)
                && allowed(&due.issue, &next.0)
            {
                if let Some(owed) = owed(due) {
                    if let Some(failed) = due.failed().filter(|f| *f != next.0) {
                        due.held = Some(failed.to_owned()).zip(due.problem.clone());
                    }
                    due.remaining.clone_from(owed);
                }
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
