//! The loop's state as plain text, for the command line, for agents and for
//! tests: one section per kind of object, one line per object.

#[cfg(test)]
pub(crate) use temet_work_view::text::issue_stage;
pub use temet_work_view::text::{
    agent_stopped, closed, decisions_page, escalation, experiments_page, functions, held, issue,
    issue_notes_page, issue_stopped, message_line, moved, note_summary, note_whole, notes_command,
    notes_page, placed, questions, refined, sent, settings, text, timeline_page,
};

pub use temet_work_model::text::{agent_state, stage};

#[cfg(test)]
pub(crate) mod stages {
    pub(crate) use temet_work_view::fixture::text_stages::split;
}
