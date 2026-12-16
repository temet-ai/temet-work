//! The settings and runtime offers for an issue's next agents.

use crate::model::Role;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The effective settings for one role on an issue.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoleChoice {
    pub role: Role,
    pub runtime: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub brief: Option<String>,
    pub set: BTreeMap<String, SetBy>,
}

/// Where the effective value came from and the revision of the local setting.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetBy {
    pub source: String,
    #[serde(default)]
    pub version: Option<crate::version::Version>,
}

/// One runtime offered by this build.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offer {
    pub runtime: String,
    pub models: Vec<String>,
    pub efforts: Vec<String>,
}
