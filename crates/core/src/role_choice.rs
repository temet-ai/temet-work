//! The settings and runtime offers for an issue's next agents.

pub use temet_work_model::role_choice::{Offer, RoleChoice, SetBy};

use crate::World;
use crate::ids::IssueId;
use crate::model::Role;
use crate::settings::Scope;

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
