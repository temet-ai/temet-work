//! How a milestone is run: with its group, running, paused or stopped, the stage a run goes
//! up to, the times a run, pause or stop is set for, and the reading of such a time.

#[cfg(test)]
pub(crate) use temet_work_command::milestone_run::check_milestone_run;
pub use temet_work_command::milestone_run::has_milestone;
pub(crate) use temet_work_command::milestone_run::milestone_limit_named;

pub(crate) use temet_work_model::milestone_run::GraphPass;
#[cfg(test)]
#[cfg(test)]
#[cfg(test)]
#[cfg(test)]
pub(crate) use temet_work_model::milestone_run::TRAVERSALS;
pub use temet_work_model::milestone_run::{
    Action, MilestoneRun, Pending, RunState, UNTIL, parse_at, stage_rank, word_rank,
};
