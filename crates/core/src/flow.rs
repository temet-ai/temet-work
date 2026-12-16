//! A project's stage file, `.temet/flow.toml`, and the role files it names: the
//! stages a project runs, what each session is told, and the project's facts.
//! A project with none runs on the default set in `stages/default/`.

#[cfg(test)]
#[cfg(test)]
#[cfg(test)]
#[cfg(test)]
pub(crate) use temet_work_model::flow::PARSES;
pub use temet_work_model::flow::{
    AGENT_SETTING, DEFAULT_AGENTS, DEFAULT_FLOW, FILE, FLOW_SETTING, Facts, Flow, Kind, ON_DEFAULT,
    Place, ReviewerChoice, Run, Stage, body, default_facts, default_set, parse, stage_settings,
    unnamed_role,
};

#[cfg(test)]
#[cfg(test)]
use std::collections::BTreeMap;

#[cfg(test)]
#[cfg(test)]
use crate::ids::{IssueId, ProjectId};
#[cfg(test)]
#[cfg(test)]
use crate::model::{Role, Step};
#[cfg(test)]
#[cfg(test)]
#[cfg(test)]
#[cfg(test)]
use crate::view::StageWord;
#[cfg(test)]
#[cfg(test)]
use crate::world::World;

#[cfg(test)]
#[path = "flow_tests.rs"]
pub(crate) mod tests;
