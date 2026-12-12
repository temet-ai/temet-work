//! Queued stage edits, debounced typing and one outstanding write per issue.

use super::Project;
use crate::components::motion::{self, clock};
use crate::stage_edit::{self, EditorFacts};
use crate::stages::Read;
use gpui::{Context, SharedString, Task};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};
use temet_work_core::{
    Command, Reply,
    settings::Target,
    version::{Guard, Version},
};

/// One field waiting to be written.
#[derive(Clone)]
pub(super) struct Edit {
    stage: String,
    field: String,
    value: String,
    expect: Option<Version>,
    workflow: Option<temet_work_core::model::IssueWorkflow>,
    due: Instant,
}

/// An issue's edits and its one write in flight.
#[derive(Default)]
pub(super) struct Edits {
    pending: BTreeMap<(String, String), Edit>,
    drafts: BTreeMap<(String, String), Edit>,
    pub(super) sending: Option<(Command, Vec<Edit>)>,
    timer: Option<Task<()>>,
    pub(super) refreshing: bool,
    texts: BTreeMap<String, Option<String>>,
}

impl Project {
    pub(super) fn editor_facts(&self, key: &SharedString, stage: &str) -> Option<EditorFacts> {
        let state = self.cards.get(key)?;
        let detail = self.view.details.get(key)?;
        let mut facts =
            stage_edit::facts(state.read.as_ref()?, stage, &detail.choices, &detail.offers)?;
        let sent = state.edits.sending.iter().flat_map(|(_, edits)| edits);
        for edit in state
            .edits
            .drafts
            .values()
            .chain(sent)
            .chain(state.edits.pending.values())
            .filter(|e| e.stage == stage)
        {
            facts.fields.insert(edit.field.clone(), edit.value.clone());
        }
        facts.previous_text = facts
            .previous
            .as_ref()
            .and_then(|(_, key)| state.edits.texts.get(key))
            .cloned()
            .flatten();
        Some(facts)
    }

    /// Reads a stage's last run brief once when its comparison is opened.
    pub fn read_stage_brief(&mut self, stage: &str, cx: &mut Context<Self>) {
        let Some(key) = self.selected.clone() else {
            return;
        };
        let Some(facts) = self.editor_facts(&key, stage) else {
            return;
        };
        let Some((_, text_key)) = facts.previous else {
            return;
        };
        let Some(reader) = self.reader.clone() else {
            return;
        };
        let Some(issue) = self.view.details.get(&key).and_then(|d| d.id.clone()) else {
            return;
        };
        let state = self.cards.get_mut(&key).expect("editor card");
        if state.edits.texts.contains_key(&text_key) {
            return;
        }
        state.edits.texts.insert(text_key.clone(), None);
        let read = reader(
            Command::Text {
                project: issue.project,
                key: text_key.clone(),
            },
            cx,
        );
        cx.spawn(async move |page, cx| {
            let reply = read.await;
            page.update(cx, |p, cx| {
                match reply {
                    Ok(temet_work_core::Reply::Text {
                        key: returned,
                        text: Some(text),
                        ..
                    }) if returned == text_key => {
                        if let Some(state) = p.cards.get_mut(&key) {
                            state.edits.texts.insert(text_key, Some(text));
                        }
                    }
                    other => {
                        if let Some(state) = p.cards.get_mut(&key) {
                            state.edits.texts.remove(&text_key);
                        }
                        p.sent(Err(other.err().unwrap_or_else(|| {
                            "the previous brief is not available".into()
                        })));
                    }
                }
                p.dirty = true;
                p.changed(cx);
            })
            .ok();
        })
        .detach();
    }

    /// Changes a field of the selected stage; typed changes wait for a 700 ms pause.
    pub fn edit_stage(
        &mut self,
        stage: &str,
        field: &str,
        value: &str,
        typed: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(key) = self.selected.clone() else {
            return;
        };
        let Some(facts) = self.editor_facts(&key, stage) else {
            return;
        };
        let identity = (stage.to_owned(), field.to_owned());
        if facts.fields.get(field).map(String::as_str) == Some(value)
            && !self
                .cards
                .get(&key)
                .is_some_and(|state| state.edits.drafts.contains_key(&identity))
        {
            return;
        }
        let expected = self
            .view
            .details
            .get(&key)
            .and_then(|d| {
                d.choices
                    .iter()
                    .find(|c| Some(c.role) == stage_edit::role(stage))
            })
            .and_then(|c| c.set.get(field))
            .and_then(|s| s.version.clone());
        let state = self.cards.get_mut(&key).expect("editor has a card");
        state.edits.drafts.remove(&identity);
        let queued = state.edits.pending.get(&identity);
        let expect = queued.map_or(expected, |edit| edit.expect.clone());
        let workflow = queued.map_or_else(
            || match &state.read {
                Some(Read::Workflow { workflow, .. }) => Some(workflow.as_ref().clone()),
                _ => None,
            },
            |edit| edit.workflow.clone(),
        );
        state.edits.pending.insert(
            identity,
            Edit {
                stage: stage.into(),
                field: field.into(),
                value: value.into(),
                expect,
                workflow,
                due: motion::now(cx)
                    + if typed {
                        Duration::from_millis(700)
                    } else {
                        Duration::ZERO
                    },
            },
        );
        self.dirty = true;
        self.flush_edits(key, cx);
        self.changed(cx);
    }

    pub(super) fn flush_edits(&mut self, key: SharedString, cx: &mut Context<Self>) {
        let now = motion::now(cx);
        let Some(state) = self.cards.get_mut(&key) else {
            return;
        };
        state.edits.timer = None;
        if state.edits.sending.is_some() || state.edits.refreshing || state.switching.is_some() {
            return;
        }
        let Some(due) = state.edits.pending.values().map(|e| e.due).min() else {
            return;
        };
        if due > now {
            state.edits.timer = Some(cx.spawn(async move |page, cx| {
                cx.background_executor()
                    .timer(due.saturating_duration_since(now))
                    .await;
                page.update(cx, |p, cx| p.flush_edits(key, cx)).ok();
            }));
            return;
        }
        let Some(issue) = self.view.details.get(&key).and_then(|d| d.id.clone()) else {
            return;
        };
        let mut due = state.edits.pending.values().filter(|edit| edit.due <= now);
        let Some(first) = due.next() else {
            return;
        };
        let workflow = first.workflow.as_ref();
        let mut edits = vec![first.clone()];
        if let Some(workflow) = workflow {
            edits.extend(
                due.filter(|edit| {
                    edit.workflow
                        .as_ref()
                        .is_some_and(|base| base.at_ms == workflow.at_ms)
                })
                .cloned(),
            );
        }
        let command = match workflow {
            Some(workflow) => {
                let mut stages = workflow
                    .stages
                    .as_ref()
                    .map(|s| s.to_values())
                    .unwrap_or_default();
                for edit in &edits {
                    let result = stages
                        .iter_mut()
                        .find(|s| stage_edit::key(s) == Some(&edit.stage))
                        .ok_or_else(|| "the stage is no longer in this workflow".to_string())
                        .and_then(|s| stage_edit::patch(s, &edit.field, &edit.value));
                    if let Err(why) = result {
                        state
                            .edits
                            .pending
                            .remove(&(edit.stage.clone(), edit.field.clone()));
                        self.sent(Err(why));
                        self.changed(cx);
                        return;
                    }
                }
                Command::SetWorkflow {
                    force: false,
                    issue,
                    stages: Some(stages),
                    planned: workflow.planned,
                    runs: workflow.runs,
                    until: workflow.until.clone(),
                    at_ms: clock::epoch_ms(cx).max(workflow.at_ms + 1),
                    expect: Some(workflow.at_ms),
                }
            }
            None if matches!(state.read, Some(Read::Loop(_))) => {
                let edit = &edits[0];
                let role = stage_edit::role(&edit.stage);
                let guard = Guard {
                    expect: edit.expect.clone(),
                    force: false,
                };
                if edit.value.is_empty() {
                    Command::Unset {
                        guard,
                        target: Target::parse(&issue.to_string()),
                        role,
                        key: edit.field.clone(),
                    }
                } else {
                    Command::Set {
                        target: Target::parse(&issue.to_string()),
                        role,
                        key: edit.field.clone(),
                        value: edit.value.clone(),
                        guard,
                    }
                }
            }
            None => return,
        };
        for edit in &edits {
            state
                .edits
                .pending
                .remove(&(edit.stage.clone(), edit.field.clone()));
        }
        state.edits.sending = Some((command.clone(), edits));
        let task = self
            .sender
            .as_ref()
            .map(|send| send(command, cx))
            .unwrap_or_else(|| Task::ready(Err(super::SAMPLE_DATA.into())));
        cx.spawn(async move |page, cx| {
            let answer = task.await;
            page.update(cx, |p, cx| {
                p.edits_answered(&key, answer, cx);
                p.flush_edits(key, cx);
                p.changed(cx);
            })
            .ok();
        })
        .detach();
    }

    fn edits_answered(
        &mut self,
        key: &SharedString,
        answer: Result<String, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.cards.get_mut(key) else {
            return;
        };
        let Some((command, edits)) = state.edits.sending.take() else {
            return;
        };
        self.dirty = true;
        let accepted = match answer {
            Ok(text) => match serde_json::from_str::<Reply>(&text) {
                Ok(Reply::Applied { version, .. }) => Some(version),
                _ => None,
            },
            Err(why) => {
                state.edits.drafts.extend(
                    edits
                        .into_iter()
                        .map(|edit| ((edit.stage.clone(), edit.field.clone()), edit)),
                );
                state.edits.drafts.append(&mut state.edits.pending);
                state.edits.refreshing = true;
                self.sent(Err(why));
                self.read_card(key.clone(), cx);
                return;
            }
        };
        if let (
            Command::SetWorkflow {
                stages,
                at_ms,
                expect,
                ..
            },
            Some(Read::Workflow { workflow, .. }),
        ) = (&command, &mut state.read)
        {
            workflow.stages = stages
                .clone()
                .map(temet_work_core::model::WorkflowStages::from_values);
            workflow.at_ms = match &accepted {
                Some(Version::Revision(revision)) => *revision,
                _ => *at_ms,
            };
            for queued in state.edits.pending.values_mut() {
                if queued.workflow.as_ref().map(|base| base.at_ms) == *expect {
                    queued.workflow = Some(workflow.as_ref().clone());
                }
            }
            return;
        }
        if let Some(detail) = self.view.details.get_mut(key) {
            for edit in edits {
                if let Some(chosen) = detail
                    .choices
                    .iter_mut()
                    .find(|c| Some(c.role) == stage_edit::role(&edit.stage))
                {
                    let value = (!edit.value.is_empty()).then(|| edit.value.clone());
                    match edit.field.as_str() {
                        "runtime" => chosen.runtime = value,
                        "model" => chosen.model = value,
                        "effort" => chosen.effort = value,
                        "brief" => chosen.brief = value,
                        _ => {}
                    }
                    if let Some(set) = chosen.set.get_mut(&edit.field) {
                        set.version.clone_from(&accepted);
                        set.source = "task, set by person".into();
                    }
                }
                if let Some(queued) = state.edits.pending.get_mut(&(edit.stage, edit.field)) {
                    queued.expect.clone_from(&accepted);
                }
            }
        }
    }
}
