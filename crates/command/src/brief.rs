//! What an agent is told when it starts. Each role gets its task in full: what to
//! do, what done means, and the one command that reports it done. Agents use the
//! same `temet-work` commands a person does.

pub use temet_work_model::brief::closed_issue;
#[cfg(test)]
#[cfg(test)]
#[cfg(test)]
#[cfg(test)]
pub use temet_work_model::brief::issue_notes_part;
pub use temet_work_model::brief::{
    Analysing, Covered, Held, Investigating, MARKER, Pulled, RULING, Rules, STOP, Workplace,
    analyse, asks_answer, before_author_stop, called, fixes, fixes_hearing, investigate,
    investigation_nudge, moved, next_round, next_round_hearing, nudge, nudge_before_stop,
    request_verdict, resume_after_end, resume_message, resumed_by_person, review_hearing,
    revision_hearing, told, told_on, write, written,
};
pub(crate) use temet_work_model::brief::{MOST_POINTS, numbered, reply_flags};
#[cfg(test)]
#[cfg(test)]
pub use temet_work_world::fixture::brief::before_stop;

#[cfg(test)]
pub(crate) mod tests {}
