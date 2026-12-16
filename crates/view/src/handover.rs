//! What an author that takes another's place is told the old one pushed and
//! posted: read from the code host once per replacement, kept as an event, and
//! printed in the new author's first prompt.

#[cfg(test)]
pub(crate) use temet_work_command::fixture::handover::answer_empty;

pub use temet_work_model::handover::{
    COMMENT_CHARS, Handover, HandoverAsk, HandoverComment, HandoverCommit, MOST_COMMENTS,
    MOST_COMMITS, RepoHandover, cut, not_read, text, unrecorded,
};
