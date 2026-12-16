//! The analyst and the changes it offers: when an analysis starts, what an offering may
//! name, the gates every offering goes through by one function ([`crate::offering::offering_events`]),
//! and what an analyst may not read (`docs/commands.md`, `docs/objects.md`).

use temet_work_command::offering::analyst_agent;
pub use temet_work_command::offering::{
    hidden_from, hidden_paths, holdout_issue, next_offering, offer_offering, overturn_offering,
    role_in_flight, stage_in_flight, text_for_analyst,
};

use crate::ids::AgentId;
use crate::world::World;
pub use temet_work_model::offering::{
    Analyses, Analysis, AnalysisEnd, CHECK_TRIES, CaseResult, Change, CheckRun, Fall, Gate,
    InstructionRules, LESSON_KINDS, NO_COST_MS, NewLesson, Offer, Offering, OfferingState,
    OfferingStep, Overturned, ReplayChange, ReplayReport, ReplayRun, SCORER_PATHS, TRENDS_RETRY_MS,
    Trigger, WORKING_TRIES, is_hidden, issue_score, judge, piece_text_refused, replay_event,
};

/// Whether `by` names an analyst: its `cases` reads list the working set
/// alone and print a case without its hidden tests.
pub fn is_analyst(world: &World, by: Option<&AgentId>) -> bool {
    analyst_agent(world, by).is_some()
}

#[cfg(test)]
#[path = "offering_tests.rs"]
mod tests;
