//! Queued stage edits, debounced typing and one outstanding write per issue.

use super::Project;
use crate::components::motion::{self, clock};
use crate::stage_edit::{self, EditorFacts};
use crate::stages::Read;
use gpui::{Context, SharedString, Task};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::{Duration, Instant};
use temet_work_view::{
    Command, Reply,
    follow::{Change, Followed, Item},
    model::{IssueWorkflow, WorkflowStages},
    version::Version,
    workflow::EditableWorkflow,
};

/// One field waiting to be written.
#[derive(Clone)]
pub(super) struct Edit {
    stage: String,
    field: String,
    value: String,
    base: Rc<EditableWorkflow>,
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
    saved: Option<Rc<EditableWorkflow>>,
    texts: BTreeMap<String, Option<String>>,
}

impl Edits {
    /// Whether a field's change is not at the daemon.
    pub(super) fn unsent(&self) -> bool {
        !self.pending.is_empty() || !self.drafts.is_empty() || self.sending.is_some()
    }

    /// Keeps what waits to be sent as a draft, which only a person sends, and lets go of what was
    /// read and saved.
    pub(super) fn hold_back(&mut self) {
        self.timer = None;
        self.refreshing = false;
        self.saved = None;
        self.texts.clear();
        self.drafts.append(&mut self.pending);
    }

    pub(super) fn baseline<'a>(
        &'a self,
        followed: Option<&'a EditableWorkflow>,
    ) -> Option<&'a EditableWorkflow> {
        match (&self.saved, followed) {
            (Some(kept), Some(detail)) if detail.workflow.at_ms < kept.workflow.at_ms => Some(kept),
            (_, Some(detail)) => Some(detail),
            (saved, None) => saved.as_deref(),
        }
    }

    pub(super) fn accepted(
        &mut self,
        before: &IssueWorkflow,
        saved: EditableWorkflow,
        followed: Option<&EditableWorkflow>,
    ) {
        let next = match self.baseline(followed) {
            Some(current) if current.workflow.at_ms > saved.workflow.at_ms => return,
            Some(current) if current.workflow.at_ms == saved.workflow.at_ms => current.clone(),
            _ => saved,
        };
        let next = Rc::new(next);
        for edit in self
            .pending
            .values_mut()
            .filter(|e| &e.base.workflow == before)
        {
            edit.base = Rc::clone(&next);
        }
        self.saved = Some(next);
    }
}

impl Project {
    pub(super) fn editor_facts(&self, key: &SharedString, stage: &str) -> Option<EditorFacts> {
        let state = self.cards.get(key)?;
        let detail = self.view.details.get(key)?;
        let read = state.read.as_ref()?;
        let editor = state.edits.baseline(detail.editor.as_ref())?;
        let history = detail
            .card
            .stages
            .iter()
            .find(|row| row.stage == stage)
            .and_then(|row| row.history)
            .map_or(stage, |word| word.name());
        let runtime = detail
            .choices
            .iter()
            .find(|choice| Some(choice.role) == stage_edit::role(history))
            .and_then(|choice| choice.runtime.clone());
        let mut facts = stage_edit::facts(
            read,
            stage,
            editor,
            matches!(read, Read::Loop(_)) && detail.card.stages.is_empty(),
            runtime,
            &detail.offers,
        )?;
        let sent = state.edits.sending.iter().flat_map(|(_, edits)| edits);
        for edit in state
            .edits
            .drafts
            .values()
            .chain(sent)
            .chain(state.edits.pending.values())
            .filter(|e| e.stage == facts.identity)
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
        let command = Command::Text {
            project: issue.project,
            key: text_key.clone(),
        };
        let to = self.sent_to(&command);
        let read = reader(command, cx);
        cx.spawn(async move |page, cx| {
            let reply = read.await;
            page.update(cx, |p, cx| {
                if p.drop_late(&to, &reply, cx) {
                    return;
                }
                match reply {
                    Ok(temet_work_view::Reply::Text {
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
        let identity = (facts.identity.clone(), field.to_owned());
        if facts.fields.get(field).map(String::as_str) == Some(value)
            && !self
                .cards
                .get(&key)
                .is_some_and(|state| state.edits.drafts.contains_key(&identity))
        {
            return;
        }
        let detail = &self.view.details[&key];
        let state = self.cards.get_mut(&key).expect("editor has a card");
        let Some(editor) = state.edits.baseline(detail.editor.as_ref()) else {
            return;
        };
        if Some(&editor.workflow.issue) != detail.id.as_ref() || !facts.fields.contains_key(field) {
            return;
        }
        let base = state
            .edits
            .pending
            .get(&identity)
            .map_or_else(|| Rc::new(editor.clone()), |edit| Rc::clone(&edit.base));
        state.edits.drafts.remove(&identity);
        state.edits.pending.insert(
            identity,
            Edit {
                stage: facts.identity,
                field: field.into(),
                value: value.into(),
                base,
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
        let mut due = state.edits.pending.values().filter(|edit| edit.due <= now);
        let Some(first) = due.next() else {
            return;
        };
        let workflow = &first.base.workflow;
        let mut edits = vec![first.clone()];
        edits.extend(due.filter(|edit| edit.base.workflow == *workflow).cloned());
        let Some(saved) = workflow.stages.as_ref() else {
            return;
        };
        let mut stages = saved.to_values();
        for edit in &edits {
            let result = stages
                .iter_mut()
                .find(|s| stage_edit::key(s) == Some(&edit.stage))
                .ok_or_else(|| "the stage is no longer in this workflow".to_string())
                .and_then(|s| stage_edit::patch(s, &edit.field, &edit.value));
            if let Err(why) = result {
                let id = (edit.stage.clone(), edit.field.clone());
                state.edits.pending.remove(&id);
                state.edits.drafts.insert(id, edit.clone());
                self.sent(Err(why));
                self.changed(cx);
                return;
            }
        }
        let command = Command::SetWorkflow {
            force: false,
            issue: workflow.issue.clone(),
            stages: Some(stages),
            planned: false,
            runs: workflow.runs,
            until: workflow.until.clone(),
            at_ms: clock::epoch_ms(cx).max(workflow.at_ms.saturating_add(1)),
            expect: Some(workflow.at_ms),
        };
        for edit in &edits {
            state
                .edits
                .pending
                .remove(&(edit.stage.clone(), edit.field.clone()));
        }
        state.edits.sending = Some((command.clone(), edits));
        let to = self.sent_to(&command);
        let task = self
            .sender
            .as_ref()
            .map(|send| send(command, cx))
            .unwrap_or_else(|| Task::ready(Err(super::SAMPLE_DATA.into())));
        cx.spawn(async move |page, cx| {
            let answer = task.await;
            page.update(cx, |p, cx| {
                let answer = p.late(&to, &answer).map_or(answer, Err);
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
        let Command::SetWorkflow {
            issue,
            stages: Some(stages),
            at_ms,
            ..
        } = command
        else {
            return;
        };
        let accepted = match answer {
            Ok(text) => match serde_json::from_str::<Reply>(&text) {
                Ok(Reply::Applied {
                    version: Version::Revision(version),
                    ..
                }) => version,
                _ => at_ms,
            },
            Err(why) => {
                state.edits.drafts.extend(
                    edits
                        .into_iter()
                        .map(|e| ((e.stage.clone(), e.field.clone()), e)),
                );
                state.edits.drafts.append(&mut state.edits.pending);
                self.sent(Err(why));
                self.refresh_editor(key, issue, cx);
                return;
            }
        };
        let followed = self.view.details.get(key).and_then(|d| d.editor.as_ref());
        let before = &edits[0].base;
        let mut saved = before.as_ref().clone();
        saved.workflow.stages = Some(WorkflowStages::from_values(stages));
        saved.workflow.at_ms = accepted;
        saved.workflow.planned = false;
        saved.inherited = false;
        if let Some(Read::Workflow { workflow, .. }) = &mut state.read
            && workflow.at_ms < accepted
        {
            **workflow = saved.workflow.clone();
        }
        state.edits.accepted(&before.workflow, saved, followed);
    }

    fn refresh_editor(
        &mut self,
        key: &SharedString,
        issue: temet_work_view::ids::IssueId,
        cx: &mut Context<Self>,
    ) {
        let Some(reader) = self.reader.clone() else {
            return;
        };
        let key = key.clone();
        let state = self.cards.get_mut(&key).expect("editor card");
        state.edits.refreshing = true;
        let command = Command::Follow {
            what: Followed::Issue(issue.clone()),
        };
        let to = self.sent_to(&command);
        let task = reader(command, cx);
        cx.spawn(async move |page, cx| {
            let answer = task.await.and_then(|reply| {
                if let Reply::Changed { changes, .. } = reply {
                    for change in changes {
                        if let Change::Put(Item::Detail(detail)) = change
                            && detail.id == issue.to_string()
                            && let Some(editor) = detail.editor
                            && editor.workflow.issue == issue
                        {
                            return Ok(editor);
                        }
                    }
                }
                Err("No current workflow in the issue detail".into())
            });
            page.update(cx, |p, cx| {
                if p.drop_late(&to, &answer, cx) {
                    return;
                }
                let Some(state) = p.cards.get_mut(&key) else {
                    return;
                };
                state.edits.refreshing = false;
                match answer {
                    Ok(fresh) => {
                        if let Some(detail) = p.view.details.get_mut(&key)
                            && state
                                .edits
                                .baseline(detail.editor.as_ref())
                                .is_none_or(|base| base.workflow.at_ms <= fresh.workflow.at_ms)
                        {
                            state.edits.saved = Some(Rc::new(fresh.clone()));
                            detail.editor = Some(fresh);
                        }
                        state.problem = None;
                    }
                    Err(why) => state.problem = Some(why),
                }
                p.dirty = true;
                p.flush_edits(key, cx);
                p.changed(cx);
            })
            .ok();
        })
        .detach();
    }
}
