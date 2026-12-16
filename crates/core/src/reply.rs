//! What the daemon answers a [`Request`](crate::Request) with.

use serde::{Deserialize, Serialize};

use crate::follow::{CommandProgress, CommandState};
use crate::version::Version;
use crate::view::View;

/// The current revision on a changed refusal.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conflict {
    pub code: ConflictCode,
    pub current: Version,
}

/// The reason a precondition failed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictCode {
    Changed,
}

/// The daemon's answer to one request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reply", rename_all = "snake_case")]
pub enum Reply {
    StepSession {
        rows: Vec<crate::transcript::Row>,
    },
    /// One committed change in a followed project.
    RepositoryChange {
        change: Box<crate::repository_change::Change>,
    },
    /// Done; the text says what changed, holds the state for `status`, or is
    /// the build the daemon was asked for.
    Done {
        /// What to show.
        text: String,
    },
    /// Refused, and why.
    Refused {
        /// Why, in a line.
        why: String,
        /// Version conflict details.
        #[serde(flatten, default, skip_serializing_if = "Option::is_none")]
        conflict: Option<Conflict>,
    },
    /// The version of the record read.
    Version {
        version: Version,
    },
    /// A guarded change committed, with the version it produced.
    Applied {
        text: String,
        version: Version,
    },
    /// A command transition sent to followers.
    Progress {
        #[serde(flatten)]
        progress: crate::follow::CommandProgress,
    },
    /// The state as data, for the `view` command.
    View {
        /// The state.
        view: View,
    },
    /// What changed in the summary of the state ([`crate::follow`]), for `watch_summary`
    /// (every item, as the first answer), `follow` and `unfollow`, and each time the state
    /// changes after that.
    Changed {
        /// Which build of the state this is; larger for a later one.
        version: u64,
        /// The changes, in key order.
        changes: Vec<crate::follow::Change>,
    },
    /// A repository's state, for the `repo` command: JSON the part that holds
    /// repositories made.
    Repo {
        /// The state.
        state: serde_json::Value,
    },
    /// A pull request's page at one head commit, for the `pull` command: JSON
    /// the part that holds repositories made.
    Pull {
        /// The page.
        pull: serde_json::Value,
    },
    /// Where a write is, for the `write` command.
    Write {
        /// The client's id.
        id: String,
        /// Where it is.
        #[serde(flatten)]
        progress: crate::write::Progress,
    },
    /// The workflow kept for an issue or for each of a project's issues, for
    /// the `workflow` command; a client that follows the view is sent one,
    /// with the set alone, for each set kept ([`news`]).
    Workflow {
        /// Each issue's, by issue; empty when there are none.
        workflows: Vec<crate::model::IssueWorkflow>,
    },
    /// Steps, for `start_step`, `change_step`, `end_step`, `import_steps`
    /// and `steps`; a client that follows the view is sent one for each step
    /// that changes ([`news`]).
    Steps {
        /// The steps, by issue and number; empty when there are none.
        steps: Vec<crate::model::IssueStep>,
    },
    /// Notes: a client that follows the view is sent one, with the note
    /// alone, for each note written ([`news`]). The `notes` command itself
    /// answers in text.
    Notes {
        /// The notes.
        notes: Vec<crate::model::Note>,
    },
    /// An issue's runs by stage, for the `runs` command ([`crate::runs`]).
    Runs {
        /// The issue.
        issue: crate::ids::IssueId,
        /// Its stages with runs, from refining to merging.
        stages: Vec<crate::runs::StageRuns>,
    },
    /// Records, for `set_record` (the record set) and `records` (one kind,
    /// newest write first); a client that follows the view is sent one for
    /// each set and removal kept ([`news`]).
    Records {
        /// The records; empty when there are none.
        records: Vec<crate::records::Record>,
        /// The version to pass as `after` for the next page; none on the last.
        next: Option<u64>,
    },
    /// A text, for `keep_text` and `text`; a client that follows the view is
    /// sent one, with no text, for each text kept ([`news`]).
    Text {
        /// The project; `""` for the machine's own.
        project: crate::ids::ProjectId,
        /// The text's key.
        key: String,
        /// Its version; 0 when there is none.
        version: u64,
        /// When the daemon kept it, in milliseconds since 1970; 0 when there
        /// is none.
        at_ms: u64,
        /// The text; none when there is none, and in the news of a keep.
        text: Option<String>,
    },
    /// Leases, for `take_lease`, `renew_lease` and `leases`; a client that
    /// follows the view is sent one, with the lease alone, for each lease
    /// taken, given or lapsed, the last two with no holder ([`news`]).
    Leases {
        /// The leases, by kind and key; empty when there are none.
        leases: Vec<crate::model::ClientLease>,
    },
    /// What `hear` hands an agent: the text of its waiting messages and their numbers,
    /// which the agent sends back with `heard` once it has printed the text.
    Heard {
        /// The messages' text, as it is shown to the agent; empty when none waits.
        text: String,
        /// The messages' numbers, oldest first.
        messages: Vec<u32>,
    },
    /// The daemon's health readings against their budgets, and every problem it lists.
    Health {
        /// The readings, by measure, the highest first.
        readings: Vec<crate::health::Reading>,
        /// Work measurements by issue, absent from older replies.
        #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
        work: std::collections::BTreeMap<String, crate::work_health::WorkHealth>,
        /// The problems, by key.
        problems: std::collections::BTreeMap<String, String>,
    },
}

impl Reply {
    /// Closes a command after its result is committed.
    pub fn finished(&self, id: String) -> Option<CommandProgress> {
        let state = match self {
            Self::Refused { conflict, .. } => CommandState::Refused {
                why: if conflict.is_some() {
                    "the record changed since it was read"
                } else {
                    "the command was refused"
                }
                .into(),
                conflict: conflict.clone(),
            },
            Self::Write {
                progress: crate::write::Progress::Pending,
                ..
            } => return None,
            _ => CommandState::Done,
        };
        Some(CommandProgress { id, state })
    }

    /// The refusal of a versioned edit.
    pub fn version_refused(refusal: crate::version::Refusal) -> Self {
        Self::Refused {
            why: refusal.why,
            conflict: refusal.current.map(|current| Conflict {
                code: ConflictCode::Changed,
                current,
            }),
        }
    }
}

/// What a client that follows the view hears of `event` once it is kept,
/// besides the next view: an issue's workflow, as it was set; a step; a note
/// written; a record set or removed; a text kept, without its text.
pub fn news(event: &crate::Event) -> Option<Reply> {
    match event {
        crate::Event::RepositoryChanged { change } => Some(Reply::RepositoryChange {
            change: change.clone(),
        }),
        crate::Event::WorkflowSet { workflow } | crate::Event::WorkflowRenamed { workflow, .. } => {
            Some(Reply::Workflow {
                workflows: vec![workflow.clone()],
            })
        }
        crate::Event::NoteWritten { note } => Some(Reply::Notes {
            notes: vec![note.clone()],
        }),
        crate::Event::StepStarted { step }
        | crate::Event::StepChanged { step }
        | crate::Event::StepEnded { step }
        | crate::Event::StepLost { step } => Some(Reply::Steps {
            steps: vec![step.clone()],
        }),
        crate::Event::StepsImported { steps, .. } => Some(Reply::Steps {
            steps: steps.clone(),
        }),
        crate::Event::LeaseTaken { lease }
        | crate::Event::LeaseGiven { lease }
        | crate::Event::LeaseLapsed { lease } => Some(Reply::Leases {
            leases: vec![lease.clone()],
        }),
        _ => crate::records::news(event),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn done_and_refused_keep_their_lines() {
        for (reply, line) in [
            (
                Reply::Done {
                    text: "watch#1 is ready".into(),
                },
                r#"{"reply":"done","text":"watch#1 is ready"}"#,
            ),
            (
                Reply::Refused {
                    conflict: None,
                    why: "there is no issue watch#2".into(),
                },
                r#"{"reply":"refused","why":"there is no issue watch#2"}"#,
            ),
            (
                Reply::Changed {
                    version: 3,
                    changes: vec![
                        crate::follow::Change::Gone(crate::follow::Key::Daemon),
                        crate::follow::Change::Gone(crate::follow::Key::Agent(
                            crate::ids::AgentId::new("vimes"),
                        )),
                    ],
                },
                r#"{"reply":"changed","version":3,"changes":[{"gone":"daemon"},{"gone":{"agent":"vimes"}}]}"#,
            ),
        ] {
            assert_eq!(serde_json::to_string(&reply).expect("json"), line);
            assert_eq!(serde_json::from_str::<Reply>(line).expect("a reply"), reply);
        }
    }

    #[test]
    fn a_view_reply_reads_back() {
        let (world, _) = crate::World::replay(&[crate::Event::ProjectAdded {
            project: crate::ids::ProjectId::new("watch"),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: None,
            repo: None,
        }]);
        let problems = [("tracker".to_string(), "the clacks are down".to_string())].into();
        let reply = Reply::View {
            view: View::new(&world, &problems),
        };
        let line = serde_json::to_string(&reply).expect("json");
        assert!(
            line.starts_with(r#"{"reply":"view","view":{"projects":[{"id":"watch","#),
            "{line}"
        );
        assert_eq!(
            serde_json::from_str::<Reply>(&line).expect("a reply"),
            reply
        );
    }
}
