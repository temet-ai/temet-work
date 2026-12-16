//! The Project page's Stages card: what each issue's card holds (what it read, the stage open,
//! its view, its switch while its change is on the way), when it reads through the page's reader,
//! and what its switch and notes send.

use std::rc::Rc;

use gpui::{App, Context, SharedString, Task};
use temet_work_view::ids::IssueId;
use temet_work_view::workflow::EditableWorkflow;
use temet_work_view::{Command, Reply};

use super::{Project, SAMPLE_DATA, Toasted};
use crate::components::Intent;
use crate::components::motion::{self, clock};
use crate::composites::issues::stages_card::{StagesCardFacts, StagesView};
use crate::stages::{self, Next, Read, Reads};

/// Reads from the daemon as a person's request: its reply as it came, or why there is none.
pub type Reader = Rc<dyn Fn(Command, &mut App) -> Task<Result<Reply, String>>>;

/// What one issue's card holds across its pane's openings.
#[derive(Default)]
pub(super) struct CardState {
    pub(super) read: Option<Read>,
    pub(super) edits: super::editor::Edits,
    pub(super) problem: Option<String>,
    /// The stage the person opened or shut last; none until they chose, when the one at work
    /// is open.
    chosen: Option<Option<SharedString>>,
    view: StagesView,
    reads: Reads,
    /// The issue's `updated_ms` when the card last looked.
    seen: Option<Option<u64>>,
    /// The workflow as it was before the switch's change, until the daemon answers it.
    pub(super) switching: Option<Box<EditableWorkflow>>,
}

impl CardState {
    /// Lets go of what the card read, so that it reads again.
    pub(super) fn forget_reads(&mut self) {
        self.read = None;
        self.problem = None;
        self.reads = Reads::default();
        self.seen = None;
        self.switching = None;
    }
}

/// What the pane's card draws: its facts, its view and the stage open.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct PaneCard {
    pub facts: StagesCardFacts,
    pub view: StagesView,
    pub open: Option<SharedString>,
    pub editor: Option<crate::stage_edit::EditorFacts>,
}

impl Project {
    /// Reads the Stages card's data from the daemon with `reader`.
    pub fn set_reader(
        &mut self,
        reader: impl Fn(Command, &mut App) -> Task<Result<Reply, String>> + 'static,
    ) {
        self.reader = Some(Rc::new(reader));
    }

    /// The card of the issue `key` at `now_ms`, once it has read something or failed to.
    pub(super) fn pane_card(&self, key: &SharedString, now_ms: u64) -> Option<PaneCard> {
        let state = self.cards.get(key)?;
        let detail = self.view.details.get(key)?;
        if detail.card.stages.is_empty() && state.read.is_none() && state.problem.is_none() {
            return None;
        }
        let facts = stages::card(
            &detail.card,
            state.read.as_ref(),
            state.problem.as_deref(),
            now_ms,
        );
        let open = match &state.chosen {
            Some(open) => open.clone(),
            None => facts.at_work.clone(),
        };
        Some(PaneCard {
            editor: self.editor(key),
            facts,
            view: state.view,
            open,
        })
    }

    /// The editor of the stage the person opened on the card of the issue `key`.
    fn editor(&self, key: &SharedString) -> Option<crate::stage_edit::EditorFacts> {
        let chosen = self.cards.get(key)?.chosen.as_ref()?;
        self.editor_facts(key, chosen.as_ref()?)
    }

    /// Whether the pane edits a stage, for which it is wider.
    pub(super) fn editing(&self) -> bool {
        let key = self.selected.as_ref();
        key.is_some_and(|key| self.editor(key).is_some())
    }

    /// What the selected issue's card shows now, once it has read something or failed to.
    pub fn stages_facts(&self) -> Option<StagesCardFacts> {
        let key = self.selected.as_ref()?;
        self.pane_card(key, 0).map(|c| c.facts)
    }

    /// The stage open on the selected issue's card.
    pub fn stage_open(&self) -> Option<SharedString> {
        let key = self.selected.as_ref()?;
        self.pane_card(key, 0).and_then(|c| c.open)
    }

    /// Opens the stage `stage` of the selected issue's card under its row, or shuts it when it is
    /// open. It reads nothing.
    pub fn toggle_stage(&mut self, stage: &SharedString) {
        let Some(key) = self.selected.clone() else {
            return;
        };
        let open = self.stage_open();
        let state = self.cards.entry(key).or_default();
        state.chosen =
            Some((state.chosen.is_none() || open.as_ref() != Some(stage)).then(|| stage.clone()));
        self.dirty = true;
    }

    /// Shows the selected issue's card as a row per stage or as every run in the order it
    /// started.
    pub fn set_stages_view(&mut self, view: StagesView) {
        if let Some(key) = self.selected.clone() {
            self.cards.entry(key).or_default().view = view;
            self.dirty = true;
        }
    }

    /// Reads the open issue's card when its pane opens, and again when the issue changed, at
    /// most once a second ([`Reads`]). Call it after the page's view or selection changed.
    pub(super) fn card_reads(&mut self, cx: &mut Context<Self>) {
        if self.reader.is_none() {
            return;
        }
        let now = motion::now(cx);
        let selected = self.selected.clone();
        let updated = selected
            .as_ref()
            .and_then(|k| self.view.details.get(k))
            .map(|d| d.card.updated_ms);
        if selected != self.card_for {
            if let Some(old) = self.card_for.take()
                && let Some(state) = self.cards.get_mut(&old)
            {
                state.reads.shut();
            }
            self.card_timer = None;
            self.card_for = selected.clone();
            let Some(key) = selected else {
                return;
            };
            let state = self.cards.entry(key.clone()).or_default();
            state.seen = updated;
            let next = state.reads.open(now);
            self.card_next(key, next, cx);
            return;
        }
        let Some(key) = selected else {
            return;
        };
        let state = self.cards.entry(key.clone()).or_default();
        if state.seen != updated {
            state.seen = updated;
            let next = state.reads.changed(now);
            self.card_next(key, next, cx);
        }
    }

    /// The daemon says the workflow or steps of `issues` changed: the open card reads again if
    /// its issue is among them.
    pub fn stages_news(&mut self, issues: &[IssueId], cx: &mut Context<Self>) {
        let Some(key) = self.card_for.clone() else {
            return;
        };
        let ours = self
            .view
            .details
            .get(&key)
            .and_then(|d| d.id.as_ref())
            .is_some_and(|id| issues.contains(id));
        if !ours {
            return;
        }
        let now = motion::now(cx);
        let next = self
            .cards
            .entry(key.clone())
            .or_default()
            .reads
            .changed(now);
        self.card_next(key, next, cx);
    }

    fn card_next(&mut self, key: SharedString, next: Next, cx: &mut Context<Self>) {
        match next {
            Next::Send => self.read_card(key, cx),
            Next::Wait(wait) => {
                self.card_timer = Some(cx.spawn(async move |page, cx| {
                    cx.background_executor().timer(wait).await;
                    page.update(cx, |page, cx| {
                        if page.card_for.as_ref() != Some(&key) {
                            return;
                        }
                        let now = motion::now(cx);
                        let next = page.cards.entry(key.clone()).or_default().reads.due(now);
                        page.card_next(key, next, cx);
                    })
                    .ok();
                }));
            }
            Next::Nothing => {}
        }
    }

    /// Reads the card of the issue `key`: its kept workflow, then its steps when it has one,
    /// else its runs.
    pub(super) fn read_card(&mut self, key: SharedString, cx: &mut Context<Self>) {
        let (Some(reader), Some(issue)) = (
            self.reader.clone(),
            self.view.details.get(&key).and_then(|d| d.id.clone()),
        ) else {
            return;
        };
        let command = Command::Workflow {
            issue: Some(issue.clone()),
            project: None,
        };
        let to = self.sent_to(&command);
        let first = reader(command, cx);
        cx.spawn(async move |page, cx| {
            let other = |_| Err("the daemon sent another kind of reply".to_string());
            let answer = match first.await {
                Err(why) => Err(why),
                Ok(Reply::Workflow { workflows }) => {
                    let kept = stages::workflow_of(workflows, &issue);
                    let command = match &kept {
                        Some(_) => Command::Steps {
                            before: None,
                            issue: Some(issue.clone()),
                            project: None,
                            open: false,
                        },
                        None => Command::Runs {
                            issue: issue.clone(),
                        },
                    };
                    let Ok(then) = page.update(cx, |_, cx| reader(command, cx)) else {
                        return;
                    };
                    match (then.await, kept) {
                        (Err(why), _) => Err(why),
                        (Ok(Reply::Steps { steps }), Some(workflow)) => Ok(Read::Workflow {
                            workflow: Box::new(workflow),
                            steps: steps.into_iter().filter(|s| s.issue == issue).collect(),
                        }),
                        (Ok(Reply::Runs { issue: of, stages }), None) if of == issue => {
                            Ok(Read::Loop(stages))
                        }
                        (Ok(reply), _) => other(reply),
                    }
                }
                Ok(reply) => other(reply),
            };
            page.update(cx, |page, cx| {
                if page.drop_late(&to, &answer, cx) {
                    return;
                }
                page.card_read(&key, answer);
                page.flush_edits(key.clone(), cx);
                page.apply(cx);
            })
            .ok();
        })
        .detach();
    }

    /// What a read of the card of `key` gave: its data, or why it failed, which keeps the data
    /// read before. While the switch's change is on the way its workflow stays as the switch set
    /// it.
    fn card_read(&mut self, key: &SharedString, answer: Result<Read, String>) {
        self.dirty = true;
        let state = self.cards.entry(key.clone()).or_default();
        match answer {
            Ok(mut read) => {
                if let (
                    Some(Read::Workflow { workflow: mine, .. }),
                    Read::Workflow { workflow, .. },
                ) = (&state.read, &mut read)
                    && (state.switching.is_some()
                        || state.edits.sending.is_some()
                        || mine.at_ms > workflow.at_ms)
                {
                    *workflow = mine.clone();
                }
                state.read = Some(read);
                state.problem = None;
            }
            Err(why) => state.problem = Some(why),
        }
    }

    /// Turns the selected issue's workflow over: it runs by itself or waits for a person, or at
    /// its stop runs on to the end. The card shows the change at once; a refusal puts it back
    /// and shows in a danger toast.
    pub fn flip_workflow(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.selected.clone() else {
            return;
        };
        let now = clock::epoch_ms(cx);
        let Some(state) = self.cards.get_mut(&key) else {
            return;
        };
        if state.switching.is_some() || state.edits.sending.is_some() || state.edits.refreshing {
            return;
        }
        let Some(Read::Workflow { workflow, steps }) = &mut state.read else {
            return;
        };
        let followed = self.view.details.get(&key).and_then(|d| d.editor.as_ref());
        let Some(editor) = state.edits.baseline(followed) else {
            return;
        };
        if editor.workflow.issue != workflow.issue {
            return;
        }
        let mut raw = editor.workflow.clone();
        if editor.inherited {
            raw.stages = None;
            raw.planned = false;
        }
        let command = stages::switch_command(&raw, stages::at_stop(&editor.workflow, steps), now);
        state.switching = Some(Box::new(editor.clone()));
        **workflow = stages::switched(&editor.workflow, &command);
        self.dirty = true;
        let Some(sender) = self.sender.clone() else {
            self.workflow_answered(&key, Err(SAMPLE_DATA.into()));
            return;
        };
        let to = self.sent_to(&command);
        let task = sender(command, cx);
        cx.spawn(async move |page, cx| {
            let answer = task.await;
            page.update(cx, |page, cx| {
                if page.drop_late(&to, &answer, cx) {
                    return;
                }
                page.workflow_answered(&key, answer);
                page.flush_edits(key, cx);
                page.changed(cx);
            })
            .ok();
        })
        .detach();
    }

    /// The daemon's answer to the switch's change on the card of `key`: a refusal puts the
    /// workflow back and shows why in a danger toast.
    fn workflow_answered(&mut self, key: &SharedString, answer: Result<String, String>) {
        self.dirty = true;
        let Some(state) = self.cards.get_mut(key) else {
            return;
        };
        let before = state.switching.take();
        if let Err(why) = answer {
            if let (Some(before), Some(Read::Workflow { workflow, .. })) = (before, &mut state.read)
            {
                **workflow = before.workflow;
            }
            self.sent(Err(why));
        } else if let (Some(before), Some(Read::Workflow { workflow, .. })) =
            (before, &mut state.read)
        {
            if let Ok(text) = answer
                && let Ok(Reply::Applied {
                    version: temet_work_view::version::Version::Revision(saved),
                    ..
                }) = serde_json::from_str(&text)
            {
                workflow.at_ms = saved;
            }
            let followed = self.view.details.get(key).and_then(|d| d.editor.as_ref());
            let saved = EditableWorkflow {
                workflow: workflow.as_ref().clone(),
                inherited: before.inherited,
                aliases: before.aliases.clone(),
            };
            state.edits.accepted(&before.workflow, saved, followed);
        }
    }

    /// Reads the whole notes the selected issue's stage `stage` wrote and shows them in the
    /// toast, or why they could not be read in a danger toast.
    pub fn read_notes(&mut self, stage: Option<&SharedString>, cx: &mut Context<Self>) {
        let (Some(reader), Some(issue)) = (
            self.reader.clone(),
            self.selected
                .as_ref()
                .and_then(|k| self.view.details.get(k))
                .and_then(|d| d.id.clone()),
        ) else {
            return;
        };
        let title = stage.map_or_else(
            || SharedString::from("Notes"),
            |s| SharedString::from(format!("Notes of {s}")),
        );
        let command = Command::Notes {
            issue: Some(issue),
            kind: None,
            stage: stage.map(|s| s.to_string()),
            search: None,
            project: None,
            after: None,
        };
        let to = self.sent_to(&command);
        let task = reader(command, cx);
        cx.spawn(async move |page, cx| {
            let answer = task.await;
            page.update(cx, |page, cx| {
                if page.drop_late(&to, &answer, cx) {
                    return;
                }
                page.toast = Some(match answer {
                    Ok(Reply::Done { text }) => Toasted {
                        title: Some(title),
                        message: text.into(),
                        intent: Intent::None,
                    },
                    Ok(_) => Toasted {
                        title: None,
                        message: "the daemon sent another kind of reply".into(),
                        intent: Intent::Danger,
                    },
                    Err(why) => Toasted {
                        title: None,
                        message: why.into(),
                        intent: Intent::Danger,
                    },
                });
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}
