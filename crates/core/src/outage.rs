//! Account failures inferred from completed turns. Recovery admits one named
//! issue and role, and no other daemon sharing the account starts a probe.

pub use temet_work_model::outage::{Health, Probe, of_outage};

#[cfg(test)]
#[cfg(test)]
use std::collections::BTreeMap;

#[cfg(test)]
#[cfg(test)]
#[cfg(test)]
#[cfg(test)]
use crate::ids::{AgentId, GroupId};
#[cfg(test)]
#[cfg(test)]
use crate::model::AgentState;
#[cfg(test)]
#[cfg(test)]
#[cfg(test)]
#[cfg(test)]
use crate::model::Role;
#[cfg(test)]
#[cfg(test)]
use crate::{Effect, Event, World};

#[cfg(test)]
#[path = "outage_tests.rs"]
mod tests;
