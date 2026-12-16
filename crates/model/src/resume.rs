//! Resuming an ended session at a person's request.

use crate::ids::IssueId;
use crate::model::{Agent, Role};

use std::collections::{BTreeMap, BTreeSet};

/// The agents that decide whether an ended session may be resumed.
pub struct Roster<'a> {
    pub roles: BTreeMap<(&'a IssueId, Role), Candidates<'a>>,
    pub discussed: BTreeSet<&'a IssueId>,
}

#[derive(Default)]
pub struct Candidates<'a> {
    pub last: Option<&'a Agent>,
    pub live: Vec<&'a Agent>,
}
