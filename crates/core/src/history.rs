//! Snapshots of merged pulls from the issue and repository streams.

use crate::{
    World,
    ids::{IssueId, ProjectId},
    model::{Issue, NoteKind, Plan, Role},
    redact,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Paths {
    pub repo: ProjectId,
    pub pull: String,
    pub head: String,
    pub files: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResultOfReview {
    pub round: u8,
    pub approve: bool,
    pub points: Vec<String>,
    pub result: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub issue: IssueId,
    pub repo: ProjectId,
    pub pull: String,
    pub commit: Option<String>,
    pub at_ms: u64,
    pub title: String,
    pub labels: Option<Vec<String>>,
    pub files: Option<Vec<String>>,
    pub plan: Option<Plan>,
    pub review: Option<ResultOfReview>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Key {
    issue: IssueId,
    repo: ProjectId,
    pull: String,
    landed: bool,
}

pub fn names(values: impl Iterator<Item = String>) -> Vec<String> {
    values
        .filter(|s| redact::text(s) == *s)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn clean(s: &str) -> String {
    crate::text::clean(&redact::text(s))
}

fn plan(mut p: Plan) -> Plan {
    for check in &mut p.checks {
        check.done_when = clean(&check.done_when);
        check.proven_by = clean(&check.proven_by);
    }
    p.bug_test = p.bug_test.as_deref().map(clean);
    p.finding = p.finding.as_deref().map(clean);
    for value in p.settings.values_mut() {
        if let crate::settings::Value::Text(s) = value {
            *s = clean(s);
        }
    }
    p
}

impl Key {
    pub(crate) fn stream(&self) -> crate::Stream {
        if self.landed {
            crate::Stream::Project(self.repo.clone())
        } else {
            crate::Stream::Issue(self.issue.clone())
        }
    }
}

struct Combined<'a> {
    record: &'a Record,
    files: Option<&'a Vec<String>>,
    at_ms: u64,
    commit: Option<&'a String>,
}

impl World {
    fn confirmed<'a>(
        &'a self,
        project: &ProjectId,
        hidden: &BTreeSet<IssueId>,
    ) -> Vec<Combined<'a>> {
        let start = Key {
            issue: IssueId::new(&project.0, ""),
            repo: ProjectId::new(""),
            pull: String::new(),
            landed: false,
        };
        let mut source = self
            .history
            .range(start..)
            .take_while(|(k, _)| &k.issue.project == project)
            .peekable();
        let mut rows = Vec::new();
        while let Some((key, r)) = source.next() {
            let landing = source
                .next_if(|(k, _)| {
                    k.landed && k.issue == key.issue && k.repo == key.repo && k.pull == key.pull
                })
                .map_or(r, |(_, v)| v);
            if !hidden.contains(&r.issue) {
                rows.push(Combined {
                    record: r,
                    files: r.files.as_ref().or(landing.files.as_ref()),
                    at_ms: landing.at_ms,
                    commit: landing.commit.as_ref().or(r.commit.as_ref()),
                });
            }
        }
        rows.sort_by_key(|r| std::cmp::Reverse(r.at_ms));
        rows
    }

    pub fn snapshot_merge(
        &self,
        i: &Issue,
        repo: &ProjectId,
        pull: &str,
        head: &str,
        files: Option<Vec<String>>,
    ) -> Record {
        let files = files.or_else(|| {
            i.paths
                .iter()
                .find(|p| &p.repo == repo && p.pull == pull && !head.is_empty() && p.head == head)
                .map(|p| p.files.clone())
        });
        let review = i.reviews.last().map(|r| ResultOfReview {
            round: r.round,
            approve: r.approve,
            points: r.points.iter().map(|p| clean(p)).collect(),
            result: self
                .notes_on(&i.id)
                .into_iter()
                .rev()
                .find(|n| {
                    n.kind == NoteKind::Result
                        && n.round == Some(r.round)
                        && n.role() == Some(Role::Reviewer)
                })
                .map(|n| clean(&n.text)),
        });
        Record {
            issue: i.id.clone(),
            repo: repo.clone(),
            pull: pull.into(),
            commit: None,
            at_ms: 0,
            title: clean(&i.title),
            labels: i.labels.as_ref().map(|ls| names(ls.iter().cloned())),
            files: files.map(|f| names(f.into_iter())),
            plan: i.plan.clone().map(plan),
            review,
        }
    }

    pub fn landing_records(
        &self,
        repo: &ProjectId,
        c: &crate::model::LandedCommit,
        files: Option<Vec<String>>,
    ) -> Vec<Record> {
        let Some(pull) = c.pull.as_deref().filter(|_| c.landed) else {
            return vec![];
        };
        let same = self
            .projects
            .get(repo)
            .is_some_and(|p| !p.tracker.is_empty() && p.tracker == p.code_host && p.name == p.repo);
        self.issues
            .values()
            .filter(|i| {
                i.pulls.get(repo).is_some_and(|n| n == pull)
                    || (same
                        && &i.id.project == repo
                        && i.id.key.parse::<u64>().is_ok_and(|n| c.closes.contains(&n)))
            })
            .map(|i| {
                let mut record = self.snapshot_merge(i, repo, pull, "", files.clone());
                record.commit = Some(c.commit.clone());
                record.at_ms = c.at_ms;
                record
            })
            .collect()
    }

    pub(crate) fn remember(&mut self, record: Record, landed: bool) {
        self.history
            .entry(Key {
                issue: record.issue.clone(),
                repo: record.repo.clone(),
                pull: record.pull.clone(),
                landed,
            })
            .or_insert(record);
    }

    pub(crate) fn related(
        &self,
        i: &Issue,
        role: Role,
        changes: &[crate::prompt::Change],
    ) -> Vec<String> {
        let mut paths = BTreeMap::new();
        for p in &i.paths {
            if i.pulls.get(&p.repo) == Some(&p.pull)
                && !p.head.is_empty()
                && i.heads.get(&p.repo) == Some(&p.head)
            {
                paths.insert(&p.repo, &p.files);
            }
        }
        for change in changes {
            if let Some(files) = &change.files {
                paths.insert(&change.project, files);
            }
        }
        let labels = i.labels.as_deref().unwrap_or_default();
        if paths.is_empty() && labels.is_empty() {
            return vec![];
        }
        let hidden = if role == Role::Analyst {
            self.holdout_issues()
        } else {
            BTreeSet::new()
        };
        let rows = self.confirmed(&i.id.project, &hidden);
        let mut selected = Vec::new();
        for row in &rows {
            let r = row.record;
            if r.issue != i.id
                && !selected.iter().any(|(id, _)| *id == &r.issue)
                && (r.labels.iter().flatten().any(|l| labels.contains(l))
                    || paths.get(&r.repo).is_some_and(|current| {
                        row.files
                            .into_iter()
                            .flatten()
                            .any(|f| current.binary_search(f).is_ok())
                    }))
            {
                selected.push((&r.issue, &r.title));
                if selected.len() == 10 {
                    break;
                }
            }
        }
        let mut files = BTreeMap::<&IssueId, BTreeSet<String>>::new();
        for row in rows {
            let r = row.record;
            if selected.iter().any(|(id, _)| *id == &r.issue) {
                files.entry(&r.issue).or_default().extend(
                    row.files
                        .into_iter()
                        .flatten()
                        .map(|f| format!("{}:{}", r.repo, f.escape_debug())),
                );
            }
        }
        selected
            .into_iter()
            .map(|(id, title)| {
                let paths = files
                    .remove(id)
                    .unwrap_or_default()
                    .into_iter()
                    .collect::<Vec<_>>();
                let paths = if paths.is_empty() {
                    "files unavailable".into()
                } else {
                    paths.join(", ")
                };
                format!("{id} — {} ({paths})\n", title.replace('\n', " "))
            })
            .collect()
    }

    pub fn merged(
        &self,
        project: &ProjectId,
        hidden: &BTreeSet<IssueId>,
        label: Option<&str>,
        file: Option<&str>,
    ) -> Vec<Record> {
        self.confirmed(project, hidden)
            .into_iter()
            .filter(|row| {
                label.is_none_or(|l| row.record.labels.iter().flatten().any(|n| n == l))
                    && file.is_none_or(|f| row.files.into_iter().flatten().any(|p| p == f))
            })
            .map(|row| Record {
                at_ms: row.at_ms,
                commit: row.commit.cloned(),
                files: row.files.cloned(),
                ..row.record.clone()
            })
            .collect()
    }
}
