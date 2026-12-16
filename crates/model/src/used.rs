//! What an issue's agents used. A live agent's reading is not logged; the last one is logged as
//! [`Event::AgentUsed`] just before the agent ends, kept on it ([`crate::model::Agent::used`])
//! and added up by role, runtime and model ([`by_role`]).

use serde::{Deserialize, Serialize};

/// What the ended agents of one role on an issue used, with one runtime and
/// model.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoleUse {
    /// The role, in the one lower-case word agent ids use.
    pub role: String,
    /// The runtime the agents were started with; none for an agent from an
    /// older log.
    pub runtime: Option<String>,
    /// The model their brief named; none when it named none.
    pub model: Option<String>,
    /// How many agents of this group reported a reading.
    pub agents: u64,
    /// The tokens they added, cached input included: a resumed agent counts
    /// only what it used after its predecessor's last reading.
    pub tokens: u64,
    /// The cost they added, in cents of a US dollar; none when no agent in the
    /// group reported one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_cents: Option<u64>,
}
