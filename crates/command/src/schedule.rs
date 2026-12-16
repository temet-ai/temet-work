//! Schedules read from a project's flow and from a person's machine file.

pub use temet_work_model::schedule::placement_key;
pub use temet_work_model::schedule::{
    Action, Activation, Alarm, Book, Catalog, Cause, Change, Definitions, Diagnostic, Draft,
    DraftMilestone, Entry, Handover, Kind, Last, Limit, MATCH_PAGE, Missed, Overlap, Payload,
    Personal, Plan, Problem, Queue, Reached, Resolved, ResultOfRun, Run, Schedule, Selector,
    Source, Start, State, Summary, Switch, Template, Tick, Timing, Trigger, USAGE, Verb, Waiting,
    Waits, Work, ZoneRequest, match_text, personal, project, with_log,
};

pub mod allow;
#[cfg(test)]
mod trigger;

pub mod control;
pub use temet_work_model::schedule::gallery;
mod plan;
pub mod summary;
pub(crate) use allow::scheduled_may;
pub use control::schedule_addition;
pub(crate) use control::{schedule_event, schedule_version};
pub use summary::{schedule_holder_refusal, schedule_run_of};
