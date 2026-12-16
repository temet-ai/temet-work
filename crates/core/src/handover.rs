//! What an author that takes another's place is told the old one pushed and
//! posted: read from the code host once per replacement, kept as an event, and
//! printed in the new author's first prompt.

pub use temet_work_model::handover::{
    COMMENT_CHARS, Handover, HandoverAsk, HandoverComment, HandoverCommit, MOST_COMMENTS,
    MOST_COMMITS, RepoHandover, cut, not_read, text, unrecorded,
};

/// Answers the read of what a replaced author left, with nothing pushed or
/// posted, when `w` asks for one.
#[cfg(test)]
pub(crate) fn answer_empty(w: &mut crate::world::World) {
    let asked = w
        .missing()
        .start
        .into_iter()
        .find(|e| matches!(e, crate::effect::Effect::ReadHandover { .. }));
    if let Some(crate::effect::Effect::ReadHandover { issue, from, .. }) = asked {
        w.apply(&crate::event::Event::HandoverRead {
            issue,
            from,
            repos: Vec::new(),
            unread: None,
        });
    }
}
