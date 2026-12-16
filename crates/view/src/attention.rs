//! What a project says needs a person, and the issue it can start next.

use serde::{Deserialize, Serialize};

use crate::follow::project_of;
use crate::ids::{AgentId, MilestoneId, ProjectId};
use crate::view::{Issue, StateWord, StatusWord, View, WaitKind};

/// Why an issue is listed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttentionKind {
    /// A person stopped its agent, and nothing starts on it until a person starts it again.
    Stopped,
    /// Its agent waits for a person.
    Blocked,
    /// Its agent ended on an error.
    Errored,
    /// Nothing holds it back, and its stage can start.
    Next,
    #[serde(other)]
    Unknown,
}

/// An open issue that needs a person, or the one to start next.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attention {
    pub kind: AttentionKind,
    /// `project#key`.
    pub issue: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub milestone: Option<MilestoneId>,
    /// The name of the stage it is in or starts with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    /// The agent that is stopped, blocked or in error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentId>,
    /// How many open issues wait for it, directly or through another.
    #[serde(default)]
    pub holds: usize,
}

/// What `project` lists: each issue that needs a person, the one holding most others up first,
/// then the one issue to start next.
pub fn of(view: &View, project: &ProjectId) -> Vec<Attention> {
    let line = |issue: &Issue, kind, agent| Attention {
        kind,
        issue: issue.id.clone(),
        title: issue.title.clone(),
        milestone: issue.milestone.clone(),
        stage: issue.column.clone(),
        agent,
        holds: holds(view, &issue.id),
    };
    let own = || {
        view.issues
            .iter()
            .filter(|i| project_of(&i.id) == project.0)
    };
    let mut listed: Vec<Attention> = own()
        .filter_map(|issue| {
            if let Some(agent) = &issue.stopped {
                return Some(line(issue, AttentionKind::Stopped, Some(agent.clone())));
            }
            view.agents
                .iter()
                .filter(|a| a.issue.as_deref() == Some(&issue.id))
                .find_map(|a| match a.state {
                    StateWord::Blocked => Some((AttentionKind::Blocked, a.id.clone())),
                    StateWord::Errored => Some((AttentionKind::Errored, a.id.clone())),
                    _ => None,
                })
                .map(|(kind, agent)| line(issue, kind, Some(agent)))
        })
        .collect();
    listed.sort_by_key(|a| std::cmp::Reverse(a.holds));
    let next = own()
        .filter(|i| startable(i))
        .map(|i| line(i, AttentionKind::Next, None))
        .min_by_key(|a| {
            let begun = own().any(|i| i.id == a.issue && i.status == StatusWord::Waiting);
            (std::cmp::Reverse(a.holds), !begun)
        });
    listed.extend(next);
    listed
}

/// Whether nothing but a hold of the daemon or the room on a machine keeps `issue` from starting.
fn startable(issue: &Issue) -> bool {
    matches!(issue.status, StatusWord::New | StatusWord::Waiting)
        && issue.stopped.is_none()
        && issue
            .waits
            .iter()
            .all(|w| matches!(w.kind, WaitKind::Held | WaitKind::Slot | WaitKind::Disk))
}

/// How many open issues wait for `id`, directly or through another.
fn holds(view: &View, id: &str) -> usize {
    let mut reached = vec![id];
    let mut at = 0;
    while let Some(on) = reached.get(at).copied() {
        at += 1;
        for issue in &view.issues {
            if issue.depends_on.iter().any(|d| d == on) && !reached.contains(&issue.id.as_str()) {
                reached.push(&issue.id);
            }
        }
    }
    reached.len() - 1
}
