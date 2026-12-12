//! The settings and runtime offers for an issue's next agents.

use crate::World;
use crate::ids::IssueId;
use crate::model::Role;
use crate::settings::Scope;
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

impl World {
    /// Each stage role's effective settings and their sources.
    pub fn role_choices(&self, issue: &IssueId) -> Vec<RoleChoice> {
        [Role::Refiner, Role::Author, Role::Reviewer, Role::Arbiter]
            .into_iter()
            .map(|role| {
                let scope = Scope::Task(issue.clone());
                let effective: Vec<_> = ["runtime", "model", "effort", "brief"]
                    .into_iter()
                    .filter_map(|key| {
                        let resolved = if key == "brief" {
                            self.resolve(&scope, Some(role), key)
                        } else {
                            self.agents_value(&scope, Some(role), key)
                        };
                        resolved.map(|value| (key, value))
                    })
                    .collect();
                let value = |key: &str| {
                    effective
                        .iter()
                        .find(|(k, _)| *k == key)
                        .map(|(_, r)| r.value.to_string())
                };
                let runtime = value("runtime");
                let brief = self
                    .task_setting(issue, role, "brief")
                    .filter(|(_, person)| *person)
                    .map(|(t, _)| t);
                let set = ["runtime", "model", "effort", "brief"]
                    .into_iter()
                    .map(|key| {
                        let bound = self.setting_binding(&scope, Some(role), key);
                        let version = Some(self.setting_version(&scope, Some(role), &bound));
                        let source = effective
                            .iter()
                            .find(|(k, _)| *k == key && (key != "brief" || brief.is_some()))
                            .map(|(_, r)| r.source())
                            .unwrap_or_else(|| "default".into());
                        (key.into(), SetBy { source, version })
                    })
                    .collect();
                RoleChoice {
                    role,
                    runtime,
                    model: value("model"),
                    effort: value("effort"),
                    brief,
                    set,
                }
            })
            .collect()
    }

    /// The runtimes in this build and the models and efforts each takes.
    pub fn runtime_offers(&self) -> Vec<Offer> {
        self.catalog
            .get("runtime")
            .into_iter()
            .flat_map(|c| {
                c.allowed.iter().map(|runtime| {
                    let takes = c.takes.get(runtime).cloned().unwrap_or_default();
                    Offer {
                        runtime: runtime.clone(),
                        models: takes.models,
                        efforts: takes.efforts,
                    }
                })
            })
            .collect()
    }
}
