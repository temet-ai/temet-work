//! Snapshots of merged pulls from the issue and repository streams.

use crate::{
    ids::{IssueId, ProjectId},
    model::Plan,
    redact,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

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
    pub issue: IssueId,
    pub repo: ProjectId,
    pub pull: String,
    pub landed: bool,
}

pub fn names(values: impl Iterator<Item = String>) -> Vec<String> {
    values
        .filter(|s| redact::text(s) == *s)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

pub fn clean(s: &str) -> String {
    crate::text::clean(&redact::text(s))
}

pub fn plan(mut p: Plan) -> Plan {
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
    pub fn stream(&self) -> crate::Stream {
        if self.landed {
            crate::Stream::Project(self.repo.clone())
        } else {
            crate::Stream::Issue(self.issue.clone())
        }
    }
}

pub struct Combined<'a> {
    pub record: &'a Record,
    pub files: Option<&'a Vec<String>>,
    pub at_ms: u64,
    pub commit: Option<&'a String>,
}
