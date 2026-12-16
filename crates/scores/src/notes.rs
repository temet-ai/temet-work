//! Notes: what an agent, a person or an outside client learned on an issue,
//! kept on it for the agents that come after. `temet-work note` records one;
//! the same id again records nothing.

pub use temet_work_command::notes::{note, producer_result_note};

pub use temet_work_model::notes::is_uuid;

#[cfg(test)]
#[path = "notes_tests.rs"]
mod tests;
