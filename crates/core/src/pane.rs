//! Data read for an open issue pane.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::Event;
use crate::ids::{AgentId, MachineId, ProjectId};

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

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssueRead {
    #[serde(default)]
    pub version: u64,
    pub text: String,
    #[serde(flatten)]
    pub meta: IssueMeta,
}

impl From<crate::IssueText> for IssueRead {
    fn from(read: crate::IssueText) -> Self {
        Self {
            version: 0,
            text: read.text,
            meta: read.meta.unwrap_or_default(),
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pane_reads_round_trip_and_activity_shares_the_text_words() {
        let issue = crate::ids::IssueId::new("ankh-morpork/watch", "12");
        for name in ["issue", "ci", "change", "timeline"] {
            let value = serde_json::json!({"command": name, "issue": issue, "json": true});
            let command: crate::Command = serde_json::from_value(value).unwrap();
            assert_eq!(
                serde_json::to_value(command).unwrap()["json"],
                true,
                "{name}"
            );
        }
        let event = Event::AgentChanged {
            agent: AgentId::new("Vimes"),
            state: crate::model::AgentState::Working {
                doing: "Inspecting the watch".into(),
            },
            lost: false,
        };
        let entry = Entry::of(12, &event);
        let line = crate::text::timeline_page(&issue, &[(12, &event)], None);
        assert!(line.contains(&entry.words));
        assert_eq!(entry.agent, Some(AgentId::new("Vimes")));
        let data = serde_json::json!({
            "text": "The night watch", "version": 0, "labels": [{"name":"area: Watch", "colour":"339955"}],
            "assignees": ["Carrot"], "author": "Vimes", "opened_ms": 1, "closed_ms": null, "comments": 4,
        });
        let read: IssueRead = serde_json::from_value(data.clone()).unwrap();
        assert_eq!(serde_json::to_value(read).unwrap(), data);
        let files = FilesRead {
            pulls: vec![PullFiles {
                project: issue.project.clone(),
                number: "57".into(),
                files: vec![ChangedFile {
                    path: "watch.rs".into(),
                    added: Some(4),
                    removed: Some(1),
                }],
            }],
        };
        assert_eq!(
            serde_json::from_str::<FilesRead>(&serde_json::to_string(&files).unwrap()).unwrap(),
            files
        );
        let ci = PullChecks {
            project: issue.project,
            number: "57".into(),
            title: Some("Night watch".into()),
            state: "draft".into(),
            base: Some("main".into()),
            url: None,
            checks: vec![Check {
                name: "lanterns".into(),
                state: "failed".into(),
                link: None,
                output: Some("Empty".into()),
            }],
        };
        assert_eq!(
            serde_json::from_str::<PullChecks>(&serde_json::to_string(&ci).unwrap()).unwrap(),
            ci
        );
        let timeline = TimelineRead {
            entries: vec![entry],
            earlier: 3,
            before: Some("4".into()),
        };
        assert_eq!(
            serde_json::from_str::<TimelineRead>(&serde_json::to_string(&timeline).unwrap())
                .unwrap(),
            timeline
        );
    }
}
