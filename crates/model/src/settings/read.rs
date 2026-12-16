//! The ordered, typed settings read for a single target.

use super::{Level, Resolved, Value};
use crate::ids::ProjectId;

/// A setting together with its intrinsic default, before scoped overrides.
#[derive(Debug, serde::Serialize)]
pub struct SettingRow {
    /// Its public key.
    pub key: &'static str,
    /// What applies to this target, if anything.
    pub value: Option<Value>,
    /// The build's default or the default flow fact.
    pub default: Option<Value>,
    /// What supplied the effective value.
    pub source: Option<Source>,
}

/// The winner of the resolution, with only the relevant identifiers.
#[derive(Default, Debug, serde::Serialize)]
pub struct Source {
    /// The winning level or source kind.
    pub level: &'static str,
    /// The target that supplied the value.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    /// Who set a scoped value.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// The selected agent spec.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// The group supplying that spec.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// The route supplying that spec.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub route: Option<String>,
    /// The experiment supplying the variant.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub experiment: Option<String>,
    /// The escalation round.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub round: Option<u8>,
    /// The applied repository file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<&'static str>,
    /// The stage that supplied an agent choice.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
}

impl Source {
    pub fn builtin() -> Self {
        Self {
            level: "built_in",
            ..Default::default()
        }
    }

    pub fn flow(project: &ProjectId, stage: Option<String>) -> Self {
        Self {
            level: "flow",
            file: Some(crate::flow::FILE),
            scope: Some(project.to_string()),
            stage,
            ..Default::default()
        }
    }

    pub fn resolved(r: Resolved) -> (Value, Self) {
        let source = match r.level {
            Level::BuiltIn => Self::builtin(),
            Level::Experiment => Self {
                level: "experiment",
                experiment: r.by.map(|s| s.trim_start_matches("experiment ").to_owned()),
                scope: r.scope.map(|s| s.to_string()),
                ..Default::default()
            },
            level => Self {
                level: level.name(),
                scope: r.scope.map(|s| s.to_string()),
                by: r.by,
                ..Default::default()
            },
        };
        (r.value, source)
    }
}

impl SettingRow {
    pub fn new(
        key: &'static str,
        default: Option<Value>,
        effective: Option<(Value, Source)>,
    ) -> Self {
        let (value, source) = effective.unzip();
        Self {
            key,
            value,
            default,
            source,
        }
    }
}
