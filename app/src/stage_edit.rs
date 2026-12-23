//! Stage editor data and changes to the workflow fields it owns.

use crate::stages::Read;
use serde_json::Value;
use std::collections::BTreeMap;
use temet_work_view::model::Role;
use temet_work_view::role_choice::Offer;
use temet_work_view::workflow::EditableWorkflow;

/// The fields of an opened stage and the choices offered for them.
#[derive(Clone, Debug, PartialEq)]
pub struct EditorFacts {
    pub stage: String,
    pub identity: String,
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
            .filter_map(|entry| entry.as_str().or_else(|| entry.get("agent")?.as_str()))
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
                .map(|v| {
                    stage
                        .get("reviewers")
                        .and_then(Value::as_array)
                        .and_then(|entries| {
                            entries
                                .iter()
                                .find(|entry| entry.get("agent").and_then(Value::as_str) == Some(v))
                        })
                        .cloned()
                        .unwrap_or_else(|| Value::String(v.into()))
                })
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

/// Resolves a card's row to one editable stage, keeping the list's stable key.
fn definition<'a>(
    stages: &'a [Value],
    row: &str,
    editor: &EditableWorkflow,
    alias: bool,
) -> Option<&'a Value> {
    let id = alias
        .then(|| editor.aliases.get(row))
        .flatten()
        .map_or(row, String::as_str);
    stages.iter().find(|s| key(s) == Some(id)).or_else(|| {
        stages
            .iter()
            .find(|s| s.get("name").and_then(Value::as_str) == Some(row))
    })
}

/// The editor's current values, before pending edits are applied.
pub fn facts(
    read: &Read,
    row: &str,
    editor: &EditableWorkflow,
    loop_row: bool,
    runtime: Option<String>,
    offers: &[Offer],
) -> Option<EditorFacts> {
    let stages = editor.workflow.stages.as_ref()?.to_values();
    let stage = definition(&stages, row, editor, loop_row)?;
    let identity = key(stage)?.to_owned();
    let object = stage.as_object()?;
    if object.contains_key("merge")
        || object.contains_key("run")
        || object.contains_key("command")
        || matches!(
            object.get("kind").and_then(Value::as_str),
            Some("merge" | "run")
        )
        || (identity == "merge" && !object.contains_key("name"))
    {
        return None;
    }
    let mut fields = BTreeMap::new();
    for field in [
        "program",
        "agent",
        "reviewers",
        "model",
        "effort",
        "on_revise",
        "continues",
        "rounds",
        "brief",
    ] {
        if let Some(v) = object.get(field) {
            fields.insert(field.into(), text(v));
        }
    }
    fields
        .entry("program".into())
        .or_insert_with(|| runtime.unwrap_or_default());
    for field in ["model", "effort", "brief"] {
        fields.entry(field.into()).or_default();
    }
    if !fields.contains_key("reviewers") {
        fields.entry("agent".into()).or_default();
    }
    let targets = stages
        .iter()
        .filter_map(|s| s.get("name").and_then(Value::as_str).or_else(|| key(s)))
        .map(String::from)
        .collect();
    let mut offered = offers.to_vec();
    if let Some(runtimes) = object.get("runtimes").and_then(Value::as_array) {
        offered.retain(|offer| runtimes.iter().any(|v| v.as_str() == Some(&offer.runtime)));
    }
    let mut previous = None;
    if let Read::Workflow { steps, .. } = read {
        let rounds = crate::stages::stage_rounds(steps);
        if let Some((index, last)) = steps
            .iter()
            .enumerate()
            .filter(|(_, s)| s.stage == identity || s.stage == row)
            .max_by_key(|(_, s)| (s.started_ms, s.step))
            && let Some(brief) = &last.brief
        {
            previous = Some((rounds[index] as usize, brief.clone()));
        }
    }
    Some(EditorFacts {
        stage: row.into(),
        identity,
        fields,
        sources: BTreeMap::new(),
        offers: offered,
        targets,
        previous,
        previous_text: None,
        workflow: true,
    })
}
