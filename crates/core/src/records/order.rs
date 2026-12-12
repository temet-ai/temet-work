//! Numbered moves within the saved display order of a project.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{ORDER_ISSUES, ORDER_KIND};
use crate::World;
use crate::ids::{AgentId, ProjectId};
use crate::version::Version;

/// Where to insert the item after removing it from the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Position {
    /// Immediately before this member.
    Before(u64),
    /// Immediately after this member.
    After(u64),
    /// At the end.
    End,
}

/// A move in the milestone list or in one milestone's issue list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Order {
    /// The numbered milestone to move, or the one containing the issue.
    pub milestone: u64,
    /// The numbered issue to move within the milestone.
    pub issue: Option<u64>,
    /// Where it goes.
    pub position: Position,
    /// Members in the order the repository snapshot gave them.
    pub members: Vec<u64>,
}

fn key(list: Option<u64>) -> String {
    list.map_or_else(|| "milestones".to_owned(), |n| format!("{ORDER_ISSUES}{n}"))
}

impl Order {
    pub(crate) fn list(&self) -> Option<u64> {
        self.issue.map(|_| self.milestone)
    }

    pub(super) fn key(&self) -> String {
        key(self.list())
    }

    fn moved(&self) -> u64 {
        self.issue.unwrap_or(self.milestone)
    }

    fn anchor(&self) -> Option<u64> {
        match self.position {
            Position::Before(n) | Position::After(n) => Some(n),
            Position::End => None,
        }
    }

    /// Checks the numbers before a client makes a read.
    pub fn validate(&self) -> Result<(), String> {
        if self.milestone == 0 || self.moved() == 0 || self.anchor() == Some(0) {
            return Err("order needs positive numbers".into());
        }
        if self.anchor() == Some(self.moved()) {
            return Err("an item cannot be its own anchor".into());
        }
        Ok(())
    }

    fn check_members(&self) -> Result<(), String> {
        self.validate()?;
        if self.members.contains(&0) || !self.members.contains(&self.moved()) {
            return Err(format!("{} is not in the selected list", self.moved()));
        }
        if let Some(anchor) = self.anchor()
            && !self.members.contains(&anchor)
        {
            return Err(format!("anchor {anchor} is not in the selected list"));
        }
        Ok(())
    }

    /// Uses the numbered repository snapshot, including recently closed issues.
    pub fn observe(&mut self, repo: &str, state: &Value) -> Result<(), String> {
        const BAD: &str = "order needs a numbered repository snapshot";
        if let Some(name) = state.get("repo")
            && !name
                .as_str()
                .is_some_and(|name| crate::version::same_repository(name, repo))
        {
            return Err("the snapshot belongs to another repository".into());
        }
        let number = |row: &Value| row["number"].as_u64().filter(|n| *n > 0).ok_or(BAD);
        let milestones = state["milestones"]
            .as_array()
            .ok_or(BAD)?
            .iter()
            .map(number)
            .collect::<Result<Vec<_>, _>>()?;
        if !milestones.contains(&self.milestone) {
            return Err(format!(
                "no milestone numbered {} in {repo}",
                self.milestone
            ));
        }
        self.members = if self.issue.is_some() {
            let open = state["issues"].as_array().ok_or(BAD)?;
            let closed = state
                .get("closed")
                .map(|rows| rows.as_array().ok_or(BAD))
                .transpose()?;
            let mut members = Vec::new();
            for row in open.iter().chain(closed.into_iter().flatten()) {
                let milestone = row.get("milestone").ok_or(BAD)?;
                if !milestone.is_null() && milestone.as_u64().ok_or(BAD)? == self.milestone {
                    members.push(number(row)?);
                }
            }
            members
        } else {
            milestones
        };
        self.check_members()
    }

    pub(super) fn body(&self, saved: Option<&Value>) -> Result<Value, String> {
        self.check_members()?;
        let invalid = || format!("order/{} has a malformed saved list", self.key());
        let mut seen = HashSet::new();
        let mut list = Vec::new();
        let moved = Value::from(self.moved());
        let mut add = |item: Value| {
            if item != moved && seen.insert(item.clone()) {
                list.push(item);
            }
        };
        if let Some(saved) = saved {
            for item in saved.as_array().ok_or_else(invalid)? {
                let n = match item {
                    Value::String(s) if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) => {
                        s.parse::<u64>().ok()
                    }
                    Value::String(s) if self.issue.is_none() && !s.trim().is_empty() => {
                        add(item.clone());
                        continue;
                    }
                    _ => item.as_u64(),
                };
                add(Value::from(n.filter(|n| *n > 0).ok_or_else(invalid)?));
            }
        }
        for n in &self.members {
            add(Value::from(*n));
        }
        let at = match self.position {
            Position::End => list.len(),
            Position::Before(n) | Position::After(n) => {
                list.iter()
                    .position(|v| v.as_u64() == Some(n))
                    .ok_or_else(invalid)?
                    + usize::from(matches!(self.position, Position::After(_)))
            }
        };
        list.insert(at, moved);
        Ok(Value::Array(list))
    }
}

impl World {
    pub(crate) fn order_version(
        &self,
        by: Option<&AgentId>,
        project: &ProjectId,
        list: Option<u64>,
    ) -> Result<Version, String> {
        if project.0.trim().is_empty() {
            return Err("order needs a named project".into());
        }
        self.record_write_refusal("order", by, project)?;
        let p = self
            .projects
            .get(project)
            .ok_or("order needs a named project")?;
        if p.tracker.is_empty() || p.leaving {
            return Err(format!("{project} has no active tracker repository"));
        }
        let repo = format!("{}:{}", p.tracker, p.name);
        if let Some(why) = crate::write::repo_refusal(&repo) {
            return Err(why);
        }
        let revision = self
            .record(project, ORDER_KIND, &key(list))
            .map_or(0, |r| r.version);
        Ok(Version::Order { revision, repo })
    }
}
