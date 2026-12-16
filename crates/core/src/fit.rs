//! Holding a brief, and a message to a running agent, to [`LIMIT`] bytes. The
//! parts of a text share the room by [`Rank`], and a line counts what is left
//! out and names the command that prints it.

#[cfg(test)]
pub(crate) use temet_work_model::fit::ITEM_CHARS;
pub(crate) use temet_work_model::fit::{Entry, LIMIT, Part, Rank, layout};
