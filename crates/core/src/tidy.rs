//! Evidence for explicit cleanup, kept independently of released work slots.

pub use temet_work_model::tidy::{
    Action, Answers, Book, Branch, Checked, Checks, Item, Ledger, Machine, Permit, Proof, Report,
    Request, Reservation, Retire, Source, Terminal, Write, describe, full_oid, proof, render,
    stream,
};
pub(crate) use temet_work_model::tidy::{Watch, failures, preview};
