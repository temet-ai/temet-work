//! Work seen by this daemon that no live issue holds.

use crate::World;
use crate::ids::{FolderId, IssueId, MachineId, ProjectId};
use crate::model::{Role, Stage};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct PullId {
    pub host: String,
    pub repo: String,
    pub number: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Observation {
    /// An open pull from this repository, or a terminal state without a branch.
    Pull { id: PullId, branch: Option<String> },
    Worktree {
        project: ProjectId,
        machine: MachineId,
        folder: FolderId,
        path: String,
        dirty: bool,
    },
}

const PULL: &str = "unheld pull ";
const TREE: &str = "unheld worktree ";

pub(crate) fn listed(key: &str) -> bool {
    key.starts_with(PULL) || key.starts_with(TREE)
}

type Location = (ProjectId, MachineId, PathBuf);

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
struct Assignment {
    project: ProjectId,
    issue: IssueId,
    host: String,
    repo: String,
    branch: String,
}

fn location(project: &ProjectId, machine: &MachineId, path: &str) -> Location {
    let mut clean = PathBuf::new();
    for part in Path::new(path).components() {
        if part == std::path::Component::ParentDir && clean.file_name().is_some() {
            clean.pop();
        } else {
            clean.push(part);
        }
    }
    (project.clone(), machine.clone(), clean)
}

#[derive(Default)]
pub(crate) struct Unheld {
    assigned: BTreeSet<Assignment>,
    replaced: BTreeSet<PullId>,
    applied: Option<u64>,
    pulls: BTreeMap<PullId, String>,
    trees: BTreeMap<Location, (FolderId, usize)>,
}

impl Unheld {
    pub fn forget(&mut self, project: &ProjectId) {
        self.assigned.retain(|a| a.project != *project);
    }

    pub fn author_started(&mut self, w: &World, issue: &IssueId) {
        let Some(i) = w.issues.get(issue) else { return };
        let stage = w.launch_stage(issue, Role::Author);
        for project in w.repos_of(i) {
            let Some(p) = w.projects.get(&project).filter(|p| !p.leaving) else {
                continue;
            };
            let (flow, _, default, _) =
                w.stage_source(issue, &project, Role::Author, stage.as_deref());
            let facts = if default {
                Default::default()
            } else {
                flow.facts
            };
            let branch = w.issue_branch(issue, &project, facts.branch(&issue.key));
            self.assigned.insert(Assignment {
                project,
                issue: issue.clone(),
                host: p.code_host.clone(),
                repo: p.repo.clone(),
                branch,
            });
        }
    }

    pub fn before_ready(
        &mut self,
        w: &World,
        issue: &IssueId,
        pull: Option<&String>,
        pulls: &BTreeMap<ProjectId, String>,
    ) {
        let Some(i) = w.issues.get(issue) else { return };
        let first = pull.and_then(|n| w.repos_of(i).into_iter().next().map(|r| (r, n)));
        for (repo, next) in first.iter().map(|(r, n)| (r, *n)).chain(pulls) {
            if let Some(old) = i.pulls.get(repo)
                && old != next
                && !i.merged.contains(repo)
                && !i.fork_pulls.contains(repo)
                && let Some(p) = w.projects.get(repo)
            {
                self.replaced.insert(PullId {
                    host: p.code_host.clone(),
                    repo: p.repo.clone(),
                    number: old.clone(),
                });
            }
        }
    }

    pub fn report(
        &mut self,
        world: &mut World,
        problems: &mut BTreeMap<String, String>,
        observations: impl Iterator<Item = Observation>,
    ) {
        let mut observations = observations.peekable();
        if observations.peek().is_none() && self.applied == Some(world.applied) {
            return;
        }
        self.applied = Some(world.applied);
        let mut new = BTreeSet::new();
        for seen in observations {
            match seen {
                Observation::Pull {
                    id,
                    branch: Some(branch),
                } => {
                    if !branch.is_empty() && self.pulls.get(&id) != Some(&branch) {
                        new.insert(id.clone());
                        self.pulls.insert(id, branch);
                    }
                }
                Observation::Pull { id, branch: None } => {
                    self.pulls.remove(&id);
                }
                Observation::Worktree {
                    project,
                    machine,
                    folder,
                    path,
                    dirty,
                } => {
                    let at = location(&project, &machine, &path);
                    if !dirty {
                        self.trees.remove(&at);
                    } else if !self.trees.contains_key(&at) {
                        let last = self
                            .trees
                            .iter()
                            .filter(|((_, m, _), (f, _))| *m == machine && *f == folder)
                            .map(|(_, (_, n))| *n)
                            .max()
                            .unwrap_or(0);
                        self.trees.insert(at, (folder, last + 1));
                    }
                }
            }
        }
        problems.retain(|key, _| !listed(key));
        world.unheld_paths.clear();
        if !self.replaced.is_empty() {
            self.replaced.retain(|id| {
                world
                    .projects
                    .values()
                    .any(|p| !p.leaving && p.code_host == id.host && p.repo == id.repo)
            });
        }
        if !self.pulls.is_empty() {
            self.report_pulls(world, problems, &new);
        }
        if !self.trees.is_empty() {
            self.report_trees(world, problems);
        }
    }

    fn report_pulls(
        &mut self,
        w: &World,
        problems: &mut BTreeMap<String, String>,
        new: &BTreeSet<PullId>,
    ) {
        let projects: BTreeMap<_, _> = w
            .projects
            .values()
            .filter(|p| !p.leaving)
            .map(|p| (&p.id, (&p.code_host, &p.repo)))
            .collect();
        let mut ready = BTreeSet::new();
        let mut held = BTreeSet::new();
        let mut merged = BTreeSet::new();
        for issue in w.issues.values() {
            for (repo, number) in &issue.pulls {
                let Some(&(host, name)) = projects.get(repo) else {
                    continue;
                };
                let key = (host, name, number);
                if issue.merged.contains(repo) {
                    merged.insert(key);
                } else if !issue.fork_pulls.contains(repo) {
                    ready.insert(key);
                    if issue.stage != Stage::Done {
                        held.insert(key);
                    }
                }
            }
        }
        let mut assigned = BTreeMap::new();
        for a in &self.assigned {
            let Some(i) = w.issues.get(&a.issue) else {
                continue;
            };
            if (i.stage == Stage::Done && new.is_empty())
                || i.pulls.contains_key(&a.project)
                || projects.get(&a.project) != Some(&(&a.host, &a.repo))
            {
                continue;
            }
            *assigned
                .entry((&a.host, &a.repo, &a.branch))
                .or_insert(false) |= i.stage != Stage::Done;
        }
        let configured: BTreeSet<_> = projects.into_values().collect();
        self.pulls.retain(|id, branch| {
            let key = (&id.host, &id.repo, &id.number);
            if !configured.contains(&(&id.host, &id.repo)) || merged.contains(&key) {
                return false;
            }
            let owner = assigned.get(&(&id.host, &id.repo, &*branch));
            if new.contains(id)
                && !ready.contains(&key)
                && !self.replaced.contains(id)
                && owner.is_none()
            {
                return false;
            }
            if !held.contains(&key) && owner != Some(&true) {
                problems.insert(
                    format!("{PULL}{} {}#{}", id.host, id.repo, id.number),
                    format!("branch {branch}"),
                );
            }
            true
        });
    }

    fn report_trees(&mut self, w: &mut World, problems: &mut BTreeMap<String, String>) {
        let in_use = w.in_use();
        let mut held = BTreeSet::new();
        for f in w.folders.values() {
            if (f.work.is_some() && f.holder.is_some()) || in_use.contains(&f.id) {
                held.insert(location(&f.project, &f.machine, f.work_path()));
            }
            if let Some(issue) = &f.holder {
                let pending = w.worktree_for(&f.id, issue);
                let path = pending.as_ref().map_or(f.work_path(), |(path, _)| path);
                held.insert(location(&f.project, &f.machine, path));
            }
        }
        self.trees
            .retain(|(project, _, _), _| w.projects.get(project).is_some_and(|p| !p.leaving));
        for (at, (folder, n)) in &self.trees {
            if held.contains(at) {
                continue;
            }
            let (_, machine, path) = at;
            let base = format!("{TREE}{folder} on {machine}");
            let key = if *n == 1 {
                base
            } else {
                format!("{base} ({n})")
            };
            w.unheld_paths.insert(key.clone(), path.clone());
            problems.insert(key, "uncommitted changes".into());
        }
    }
}
