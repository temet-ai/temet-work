//! Investigations: when a group runs short of work, the loop starts one
//! investigator for it, which reads the group's projects and files the next
//! issues (`docs/configuration.md`, `docs/commands.md`).

#[cfg(test)]
#[cfg(test)]
use crate::ids::{AgentId, GroupId, IssueId, MilestoneId, ProjectId};
#[cfg(test)]
#[cfg(test)]
use crate::model::{Role, Stage};
#[cfg(test)]
#[cfg(test)]
use crate::world::World;
#[cfg(test)]
#[cfg(test)]
use std::collections::BTreeSet;
pub use temet_work_model::investigation::{QUEUE_LOW_WITHOUT_FOLDERS, utc};

#[cfg(test)]
#[path = "investigation_tests.rs"]
mod tests;
