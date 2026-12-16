//! One issue at a time checks its change and merges in each repository.

pub use temet_work_model::merge_check::MergeCheck;

use crate::ids::{IssueId, ProjectId};
use crate::model::{Issue, Stage};
use crate::{Effect, World};
use std::collections::BTreeMap;

impl World {
    pub fn next_merge(&self, i: &Issue) -> Option<ProjectId> {
        self.repos_of(i)
            .into_iter()
            .find(|r| i.pulls.contains_key(r) && !i.merged.contains(r))
    }

    pub(crate) fn index_merge_command(&mut self, repo: &ProjectId) {
        if let Some(run) = self.flow_of(repo).0.merge_check() {
            self.merge_commands.insert(repo.clone(), run);
        } else {
            self.merge_commands.remove(repo);
            if !self.issue_flows_enabled()
                && let Some(p) = self.projects.get_mut(repo)
            {
                p.merge_check = None;
            }
        }
    }

    pub(crate) fn merge_check_runs(&self, issue: &IssueId, repo: &ProjectId) -> bool {
        self.slot_for(&Effect::RunMergeCheck {
            issue: issue.clone(),
            repo: repo.clone(),
        })
        .is_some_and(|s| self.active_slots.contains(&s))
    }

    /// The release of each unfinished check that does not run and whose issue's merge waits for a
    /// person.
    pub fn idle_merge_checks(&self) -> Vec<crate::Event> {
        let mut pass = crate::workflow::Pass::default();
        self.projects
            .iter()
            .filter_map(|(repo, p)| {
                let check = p.merge_check.as_ref().filter(|c| c.main.is_none())?;
                let i = self.issues.get(&check.issue)?;
                (self.decides(&crate::Stream::Issue(i.id.clone()))
                    && pass.blocked(self, i)
                    && !self.merge_check_runs(&i.id, repo))
                .then(|| crate::Event::MergeCheckReleased {
                    issue: i.id.clone(),
                    repo: repo.clone(),
                    execution: check.execution,
                    attempt: check.attempt,
                })
            })
            .collect()
    }

    /// The work still owed on a daemon merge, including after a restart.
    pub fn merge_action(&self, i: &Issue) -> Option<Effect> {
        self.merge_action_in(i, &mut Default::default())
    }

    pub(crate) fn merge_action_in(
        &self,
        i: &Issue,
        pass: &mut crate::workflow::Pass,
    ) -> Option<Effect> {
        if i.finding().is_some() || pass.blocked(self, i) || self.move_blocked(i) {
            return None;
        }
        let issue = i.id.clone();
        if let Some(repo) = self.next_merge(i)
            && self.merge_command(&i.id, &repo).is_some()
        {
            let check = self.projects.get(&repo)?.merge_check.as_ref()?;
            if check.issue != issue || i.heads.get(&repo).map_or("", String::as_str) != check.head {
                return None;
            }
            if check.main.is_none() {
                return Some(Effect::RunMergeCheck { issue, repo });
            }
        }
        Some(Effect::Merge { issue })
    }

    pub(crate) fn settle_merge_checks(&mut self, out: &mut Vec<Effect>) {
        self.settle_merge_checks_in(out, &mut crate::workflow::Pass::default());
    }

    pub(crate) fn settle_merge_checks_in(
        &mut self,
        out: &mut Vec<Effect>,
        pass: &mut crate::workflow::Pass,
    ) {
        if !self.issue_flows_enabled() && self.merge_commands.is_empty() {
            return;
        }
        let mut waiting: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for i in self.issues.values().filter(|i| i.stage == Stage::Merging) {
            if let Some(repo) = self.next_merge(i)
                && self.merge_command(&i.id, &repo).is_some()
                && !self.person_merges(&i.id)
                && !pass.blocked(self, i)
                && !self.move_blocked(i)
                && !self.paused(i)
            {
                waiting.entry(repo).or_default().push(i);
            }
        }
        for (repo, p) in &self.projects {
            if p.merge_check.is_some() {
                waiting.entry(repo.clone()).or_default();
            }
        }
        for (ref repo, candidates) in waiting {
            let Some(p) = self.projects.get(repo) else {
                continue;
            };
            if let Some(check) = &p.merge_check
                && let Some(i) = self.issues.get(&check.issue)
                && i.stage == Stage::Merging
                && check.execution == i.selection.merge_execution
                && self.next_merge(i).as_ref() == Some(repo)
                && i.heads.get(repo).map_or("", String::as_str) == check.head
                && pass.blocked(self, i)
                && (check.main.is_none() || candidates.is_empty())
            {
                continue;
            }
            if let Some(check) = &p.merge_check
                && candidates.iter().any(|i| {
                    check.issue == i.id
                        && check.execution == i.selection.merge_execution
                        && i.heads.get(repo).map_or("", String::as_str) == check.head
                })
            {
                continue;
            }
            let next = candidates.into_iter().min_by_key(|i| {
                i.group
                    .as_ref()
                    .and_then(|g| self.groups.get(g))
                    .map(|g| self.rank(g, i))
                    .unwrap_or_else(|| (usize::MAX, usize::MAX, i.order, i.id.key.clone()))
            });
            self.projects.get_mut(repo).expect("project").merge_check = next.map(|i| {
                out.push(Effect::RunMergeCheck {
                    issue: i.id.clone(),
                    repo: repo.clone(),
                });
                MergeCheck {
                    issue: i.id.clone(),
                    head: i.heads.get(repo).cloned().unwrap_or_default(),
                    main: None,
                    execution: i.selection.merge_execution,
                    attempt: 0,
                }
            });
        }
        out.retain(|e| match e {
            Effect::Merge { issue } => {
                self.merge_action_in(&self.issues[issue], pass).as_ref() == Some(e)
            }
            _ => true,
        });
    }
}
