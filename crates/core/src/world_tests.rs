use super::*;
use crate::command::Command;
use crate::command::Commands as _;
use crate::event::{Event, Verdict};
use crate::ids::MilestoneId;
use crate::model::Role;
pub(crate) use temet_work_command::fixture::world::{
    named, observed, prepared_watch, review_submission, stopped_after_plan,
};
pub(crate) use temet_work_view::fixture::world::{
    failure, review_flow, review_vote, seat_ack, waiting_fix,
};
pub(crate) use temet_work_world::fixture::world::{folder, group, issue, planned, started, sync};

#[path = "world_milestone_tests.rs"]
mod milestone;
