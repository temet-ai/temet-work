//! Data read for an open issue pane.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::Event;
use crate::ids::{AgentId, MachineId, ProjectId};
use crate::model::AgentState;

/// The event kinds an issue's Activity shows a person; [`shown`] narrows `AgentChanged`.
pub const SHOWN: &[&str] = &[
    "AgentChanged",
    "AgentStarted",
    "AgentNotStarted",
    "AgentStoppedByPerson",
    "StoppedAfterReminders",
    "AgentResumeAsked",
    "SessionResumed",
    "SessionNotResumed",
    "NoteWritten",
    "MessageSent",
    "MessageNotHeard",
    "QuestionAsked",
    "PlanWritten",
    "Refined",
    "PullRequestReady",
    "StageRunFinished",
    "BugTestRan",
    "ReviewFinished",
    "SeatReviewRecorded",
    "AuthorRenewed",
    "ReviewWorkFinished",
    "ChecksFinished",
    "MergeCheckRan",
    "MergeRefused",
    "Merged",
    "PullConflicts",
    "PullClosed",
    "DecisionMade",
    "DecisionOverturned",
    "IssueStartedByPerson",
    "StageStartRequested",
    "StageMoved",
    "Moved",
    "Assigned",
    "Unassigned",
    "IssueFiled",
    "DependencyLinked",
    "FindingClosed",
    "WorkflowSet",
    "WorkflowRenamed",
    "InitialWorkflowRefused",
    "StepStarted",
    "StepEnded",
    "StepLost",
];

/// Whether a person sees `event` in an issue's Activity: of a kind in [`SHOWN`], and an
/// agent change only where it ended, lost its program, stopped on an error or is blocked.
pub fn shown(event: &Event) -> bool {
    match event {
        Event::AgentChanged { state, lost, .. } => {
            *lost
                || matches!(
                    state,
                    AgentState::Ended | AgentState::Errored { .. } | AgentState::Blocked { .. }
                )
        }
        other => SHOWN.contains(&other.kind()),
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Label {
    pub name: String,
    pub colour: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct IssueMeta {
    #[serde(default)]
    pub labels: Vec<Label>,
    #[serde(default)]
    pub assignees: Vec<String>,
    pub author: Option<String>,
    pub opened_ms: Option<u64>,
    pub closed_ms: Option<u64>,
    pub comments: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullChecks {
    pub project: ProjectId,
    pub number: String,
    pub title: Option<String>,
    pub state: String,
    pub base: Option<String>,
    pub url: Option<String>,
    pub checks: Vec<Check>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    pub name: String,
    pub state: String,
    pub link: Option<String>,
    pub output: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesRead {
    pub pulls: Vec<PullFiles>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullFiles {
    pub project: ProjectId,
    pub number: String,
    pub files: Vec<ChangedFile>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangedFile {
    pub path: String,
    pub added: Option<u64>,
    pub removed: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimelineRead {
    pub entries: Vec<Entry>,
    pub earlier: usize,
    pub before: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub at_ms: u64,
    pub kind: String,
    pub words: String,
    pub agent: Option<AgentId>,
    pub machine: Option<MachineId>,
    pub about: Option<String>,
}

impl Entry {
    pub fn of(at_ms: u64, event: &Event) -> Self {
        let (agent, machine, about) = match event {
            Event::AgentStarted { agent, machine, .. } => (
                Some(agent.clone()),
                Some(machine.clone()),
                Some(format!("agent:{agent}")),
            ),
            Event::AgentChanged { agent, .. }
            | Event::AgentNotStarted { agent, .. }
            | Event::AgentStoppedByPerson { agent }
            | Event::StoppedAfterReminders { agent }
            | Event::AgentResumeAsked { agent, .. }
            | Event::SessionFound { agent, .. }
            | Event::SessionResumed { agent, .. }
            | Event::SessionNotResumed { agent, .. }
            | Event::SessionForked { agent, .. }
            | Event::SessionNotForked { agent, .. }
            | Event::Continued { agent, .. }
            | Event::QuotaTurnRan { agent }
            | Event::MessageHeard { agent, .. } => {
                (Some(agent.clone()), None, Some(format!("agent:{agent}")))
            }
            Event::NoteWritten { note } => {
                (note.by.clone(), None, Some(format!("note:{}", note.id)))
            }
            Event::MessageSent { message } => (
                Some(message.from.clone()),
                None,
                Some(format!("message:{}", message.n)),
            ),
            Event::StepStarted { step }
            | Event::StepChanged { step }
            | Event::StepEnded { step }
            | Event::StepLost { step } => (
                None,
                Some(step.machine.clone()),
                Some(format!("step:{}", step.step)),
            ),
            _ => (None, None, None),
        };
        let detail = crate::text::event_detail(event);
        Self {
            at_ms,
            kind: event.kind().into(),
            words: if detail.is_empty() {
                event.kind().into()
            } else {
                detail
            },
            agent,
            machine,
            about,
        }
    }
}
