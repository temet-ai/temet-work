//! What an issue's agents used. A live agent's reading is not logged; the last one is logged as
//! [`Event::AgentUsed`] just before the agent ends, kept on it ([`crate::model::Agent::used`])
//! and added up by role, runtime and model ([`by_role`]).

pub use temet_work_view::used::by_role;

pub use temet_work_model::used::RoleUse;

#[cfg(test)]
#[path = "used_tests.rs"]
pub(crate) mod tests;
