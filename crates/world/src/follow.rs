//! The state as keyed items for a front end that follows a summary: a line per project and no
//! issue. A followed project adds its issues without their heavy fields, and a followed issue
//! adds those. [`Snapshot::diff`] names what changed; [`Following`] says which items are heard.

pub use temet_work_model::follow::Followed;

use serde::{Deserialize, Serialize};

/// A command transition, correlated with the sender's id.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandProgress {
    pub id: String,
    #[serde(flatten)]
    pub state: CommandState,
}

/// The progress all followers may see. Refusal details contain no command arguments.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum CommandState {
    Pending,
    Done,
    Refused {
        why: String,
        #[serde(flatten, default, skip_serializing_if = "Option::is_none")]
        conflict: Option<crate::reply::Conflict>,
    },
}

impl CommandProgress {
    /// Begins a command.
    pub fn pending(id: String) -> Self {
        Self {
            id,
            state: CommandState::Pending,
        }
    }

    /// Closes a command whose batch could not be committed.
    pub fn discarded(id: String) -> Self {
        Self::refused(id, "the store did not keep the command")
    }

    /// Closes a mirror write at the service result.
    pub fn mirror(event: &crate::Event) -> Option<Self> {
        match event {
            crate::Event::WriteDone { id, .. } => Some(Self {
                id: id.clone(),
                state: CommandState::Done,
            }),
            crate::Event::WriteFailed { id, .. } => Some(Self::refused(
                id.clone(),
                "the repository service failed the write",
            )),
            _ => None,
        }
    }

    fn refused(id: String, why: &str) -> Self {
        Self {
            id,
            state: CommandState::Refused {
                why: why.into(),
                conflict: None,
            },
        }
    }
}
