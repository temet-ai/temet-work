//! Schedules read from a project's flow and from a person's machine file.

pub use temet_work_model::schedule::placement_key;
pub use temet_work_model::schedule::{
    Action, Activation, Alarm, Book, Catalog, Cause, Change, Definitions, Diagnostic, Draft,
    DraftMilestone, Entry, Handover, Kind, Last, Limit, MATCH_PAGE, Missed, Overlap, Payload,
    Personal, Plan, Problem, Queue, Reached, Resolved, ResultOfRun, Run, Schedule, Selector,
    Source, Start, State, Summary, Switch, Template, Tick, Timing, Trigger, USAGE, Verb, Waiting,
    Waits, Work, ZoneRequest, match_text, personal, project, with_log,
};
#[cfg(test)]
mod trigger;
pub use temet_work_model::schedule::gallery;
pub mod plan;
pub mod preview;
pub mod summary;
