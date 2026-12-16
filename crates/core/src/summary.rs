//! Tracker input, pending issue summaries and the shared rolling allowance.

#[cfg(test)]
pub(crate) use temet_work_view::fixture::summary::example;

pub(crate) use temet_work_model::summary::problem;
pub use temet_work_model::summary::{
    Body, Budget, Failed, Failure, History, Input, Request, Reservation, START_WINDOW_MS,
    Summaries, Summary,
};
