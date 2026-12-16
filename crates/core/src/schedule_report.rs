//! What a schedule's run reports, the comment that carries the report, and the
//! issues and pull requests the run made.

pub use temet_work_world::schedule_report::{Deliveries, Orders, SENT_MS, WINDOW_MS, WRITE_MS};

#[cfg(test)]
#[cfg(test)]
pub(crate) use temet_work_model::schedule_report::SKEW_MS;
pub use temet_work_model::schedule_report::{
    COMMENT_BYTES, Call, Comment, Conversation, Delivered, Delivery, Ended, FakeThreads, Fault,
    Finder, Item, Link, Look, Made, Order, PAGE, PAGES, Past, Place, Recent, ReportKey, Sent,
    Source, TextOf, has_line, made_marker,
};

#[cfg(test)]
#[cfg(test)]
use crate::ids::ProjectId;
#[cfg(test)]
#[cfg(test)]
use crate::schedule::{Change, ResultOfRun};
#[cfg(test)]
#[cfg(test)]
use crate::schedule_run::Execution;
#[cfg(test)]
#[cfg(test)]
use crate::{Due, Event, Outcome, Stream, World};
#[cfg(test)]
#[cfg(test)]
use std::collections::{BTreeMap, BTreeSet};
#[cfg(test)]
#[cfg(test)]
use std::sync::Arc;

pub mod fake;

#[cfg(test)]
#[path = "schedule_report_tests.rs"]
mod tests;
