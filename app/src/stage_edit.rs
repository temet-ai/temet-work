//! Stage editor data and changes to the workflow fields it owns.

use crate::stages::Read;
use serde_json::Value;
use std::collections::BTreeMap;
use temet_work_core::model::Role;
use temet_work_core::role_choice::{Offer, RoleChoice};

/// The fields of an opened stage and the choices offered for them.
#[derive(Clone, Debug, PartialEq)]
pub struct EditorFacts {
    pub stage: String,
    pub fields: BTreeMap<String, String>,
    pub sources: BTreeMap<String, String>,
    pub offers: Vec<Offer>,
    pub targets: Vec<String>,
    pub previous: Option<(usize, String)>,
    pub previous_text: Option<String>,
    pub workflow: bool,
}

/// The loop role that works a stage.
pub fn role(stage: &str) -> Option<Role> {
    Some(match stage {
        "refining" => Role::Refiner,
        "working" | "fixing" => Role::Author,
        "in_review" => Role::Reviewer,
        "arbitration" => Role::Arbiter,
        _ => return None,
    })
}

/// A workflow stage's stable key.
pub fn key(stage: &Value) -> Option<&str> {
    stage
        .get("key")
        .or_else(|| stage.get("name"))
        .and_then(Value::as_str)
        .or_else(|| stage.as_str())
}

/// A field in the form it is edited in.
pub fn text(value: &Value) -> String {
    match value {
        Value::String(t) => t.clone(),
        Value::Array(items) => items
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(", "),
        Value::Null => String::new(),
        v => v.to_string(),
    }
}

/// Changes one owned field, retaining the other fields and their JSON types.
pub fn patch(stage: &mut Value, field: &str, text: &str) -> Result<(), String> {
    let value = match field {
        "rounds" => Value::from(
            text.parse::<u64>()
                .map_err(|_| "rounds needs a whole number")?,
        ),
        "reviewers" => Value::Array(
            text.split(',')
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(|v| Value::String(v.into()))
                .collect(),
        ),
        _ => Value::String(text.into()),
    };
    let object = stage
        .as_object_mut()
        .ok_or("this stage has no editable fields")?;
    if text.is_empty() && field != "brief" {
        object.remove(field);
    } else {
        object.insert(field.into(), value);
    }
    Ok(())
}

/// The editor's current values, before pending edits are applied.
pub fn facts(
    read: &Read,
    stage: &str,
    choices: &[RoleChoice],
    offers: &[Offer],
) -> Option<EditorFacts> {
    let mut fields = BTreeMap::new();
    let mut sources = BTreeMap::new();
    let mut targets = Vec::new();
    let mut previous = None;
    let mut offered = offers.to_vec();
    let workflow = match read {
        Read::Workflow { workflow, steps } => {
            let stages = workflow.stages.as_ref()?.to_values();
            let object = stages.iter().find(|s| key(s) == Some(stage))?.as_object()?;
            if object.contains_key("merge") || object.contains_key("command") || stage == "merge" {
                return None;
            }
            for field in [
                "program",
                "agent",
                "reviewers",
                "model",
                "effort",
                "waits_for",
                "on_revise",
                "rounds",
                "brief",
            ] {
                if let Some(v) = object.get(field) {
                    fields.insert(field.into(), text(v));
                }
            }
            for field in ["program", "model", "effort", "brief"] {
                fields.entry(field.into()).or_default();
            }
            if !fields.contains_key("reviewers") {
                fields.entry("agent".into()).or_default();
            }
            targets = stages.iter().filter_map(key).map(String::from).collect();
            if let Some(runtimes) = object.get("runtimes").and_then(Value::as_array) {
                offered = runtimes
                    .iter()
                    .filter_map(Value::as_str)
                    .map(|r| {
                        offers
                            .iter()
                            .find(|o| o.runtime == r)
                            .cloned()
                            .unwrap_or(Offer {
                                runtime: r.into(),
                                models: vec![],
                                efforts: vec![],
                            })
                    })
                    .collect();
            }
            let rounds = crate::stages::stage_rounds(steps);
            if let Some((index, last)) = steps
                .iter()
                .enumerate()
                .filter(|(_, s)| s.stage == stage)
                .max_by_key(|(_, s)| (s.started_ms, s.step))
                && let Some(brief) = &last.brief
            {
                previous = Some((rounds[index] as usize, brief.clone()));
            }
            true
        }
        Read::Loop(_) => {
            let chosen = choices.iter().find(|c| Some(c.role) == role(stage))?;
            for (key, value) in [
                ("runtime", &chosen.runtime),
                ("model", &chosen.model),
                ("effort", &chosen.effort),
                ("brief", &chosen.brief),
            ] {
                fields.insert(key.into(), value.clone().unwrap_or_default());
                if let Some(set) = chosen.set.get(key) {
                    sources.insert(key.into(), set.source.clone());
                }
            }
            false
        }
    };
    Some(EditorFacts {
        stage: stage.into(),
        fields,
        sources,
        offers: offered,
        targets,
        previous,
        previous_text: None,
        workflow,
    })
}
