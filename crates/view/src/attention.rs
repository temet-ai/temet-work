//! What a project says needs a person, and the issue it can start next.

use serde::{Deserialize, Serialize};

use crate::follow::project_of;
use crate::ids::{AgentId, MilestoneId, ProjectId};
use crate::view::{Issue, StageRow, StateWord, StatusWord, View, WaitKind};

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
    /// Its workflow or its pull request waits for a person.
    Waits,
    /// Nothing holds it back, and its stage can start.
    Next,
    #[serde(other)]
    Unknown,
}

/// An open issue that needs a person, or the one to start next.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attention {
    pub kind: AttentionKind,
    /// The revision of the issue shown here, which a start of its stage names.
    #[serde(default)]
    pub version: u64,
    /// `project#key`.
    pub issue: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub milestone: Option<MilestoneId>,
    /// The name of the stage a person can start, else of the one it is in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    /// Why that stage can't start now; none when it can.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refusal: Option<String>,
    /// What it waits for a person to do, in the daemon's words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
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
    let line = |issue: &Issue, kind, agent| {
        let (stage, refusal) = start(issue, view.held);
        Attention {
            kind,
            version: issue.version,
            issue: issue.id.clone(),
            title: issue.title.clone(),
            milestone: issue.milestone.clone(),
            stage,
            refusal,
            why: issue
                .waits
                .iter()
                .find(|w| persons(w.kind))
                .map(|w| w.words.clone()),
            agent,
            holds: holds(view, &issue.id),
        }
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
            let waits = only(issue, |kind| persons(kind) || room(kind))
                && issue.waits.iter().any(|w| persons(w.kind));
            if waits {
                return Some(line(issue, AttentionKind::Waits, None));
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
        && only(issue, room)
}

/// The stage of `issue` a person can start, or the one it is in and why that one can't.
pub fn start(issue: &Issue, held: bool) -> (Option<String>, Option<String>) {
    if let Some(row) = issue.stages.iter().find(|row| row.can_start) {
        return (Some(row.stage.clone()), None);
    }
    let own = |row: &&StageRow| Some(&row.stage) == issue.column.as_ref();
    let refusal = match issue.stages.iter().find(own) {
        _ if held => Some("the daemon is held".to_string()),
        Some(row) => row.start_refusal.clone(),
        None => None,
    };
    (issue.column.clone(), refusal)
}

/// Whether every wait of `issue` is of a kind `of` takes.
fn only(issue: &Issue, of: fn(WaitKind) -> bool) -> bool {
    issue.waits.iter().all(|w| of(w.kind))
}

/// A wait for a person to start, merge or take in the issue, or to start a failed stage again.
fn persons(kind: WaitKind) -> bool {
    use WaitKind as K;
    matches!(
        kind,
        K::WorkflowManual | K::WorkflowStop | K::PersonMerge | K::PersonIntake | K::StageFailed
    )
}

/// A wait for the daemon or the project to run again or for room on a machine.
fn room(kind: WaitKind) -> bool {
    matches!(
        kind,
        WaitKind::Held | WaitKind::ProjectPaused | WaitKind::Slot | WaitKind::Disk
    )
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
