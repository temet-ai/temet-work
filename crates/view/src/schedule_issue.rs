//! The issue a schedule opens: what its tracker is asked next and what each answer leads to.
//! A schedule has one issue open at a time, and a create whose answer was lost is looked for
//! before another is sent.

pub use temet_work_model::schedule_issue::{
    Answer, Ask, Last, Opened, SETTLE_MS, Seen, Sent, Step,
};
