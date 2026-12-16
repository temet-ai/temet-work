//! What a schedule's run reports, the comment that carries the report, and the
//! issues and pull requests the run made.

pub use temet_work_world::schedule_report::{Deliveries, Orders, SENT_MS, WINDOW_MS, WRITE_MS};

#[cfg(test)]
#[cfg(test)]
pub use temet_work_model::schedule_report::SKEW_MS;
pub use temet_work_model::schedule_report::{
    COMMENT_BYTES, Call, Comment, Conversation, Delivered, Delivery, Ended, FakeThreads, Fault,
    Finder, Item, Link, Look, Made, Order, PAGE, PAGES, Past, Place, Recent, ReportKey, Sent,
    Source, TextOf, has_line, made_marker,
};

pub mod fake;
