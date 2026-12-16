//! Data read for an open issue pane.

pub use temet_work_model::pane::{
    ChangedFile, Check, Entry, FilesRead, IssueMeta, Label, PullChecks, PullFiles, TimelineRead,
};

use serde::{Deserialize, Serialize};

#[cfg(test)]
#[cfg(test)]
#[cfg(test)]
#[cfg(test)]
use crate::Event;
#[cfg(test)]
#[cfg(test)]
#[cfg(test)]
#[cfg(test)]
use crate::ids::AgentId;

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
