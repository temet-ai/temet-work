//! Moving through an effective flow and replaying previous moves.

pub(crate) use temet_work_command::fixture::world_moves::{
    agent, arbitration, assert_loaded, done, ended, fixing, guild_half_merged, in_review, merging,
    move_to, pid, ready, refining, started, synced, twelve, watch, working,
};

use crate::command::Commands as _;

use super::*;
use crate::event::Event;
use crate::ids::{IssueId, ProjectId};
use crate::model::{Role, Stage};
use crate::view::{StageWord, View};

#[path = "objects_tests.rs"]
mod objects;

#[path = "claims_tests.rs"]
mod claims;
