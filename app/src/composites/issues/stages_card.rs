//! StagesCard: the first part of an issue's pane: a StageRow for each stage of its workflow or of
//! the loop, the open stage's runs as RunRows under it, or every run in the order it started. Its
//! head holds the workflow's switch, the count of done stages and the link between the two views.

use std::rc::Rc;

use gpui::{
    AnyElement, App, ElementId, InteractiveElement, IntoElement, ParentElement, RenderOnce,
    SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};

use crate::components::controls::button::{Button, Size, Variant};
use crate::components::controls::fold_toggle::{FoldBody, FoldToggle};
use crate::components::controls::workflow_switch::{SwitchLook, WorkflowSwitch};
use crate::components::labels::copy_text::copy_text;
use crate::components::labels::heading::Heading;
use crate::components::labels::text::{Text, TextRole};
use crate::components::lists::run_row::{RunRow, RunRowFacts};
use crate::components::lists::stage_row::{RowPull, STAGE_ROW_HEIGHT, StageRow, StageRowFacts};
use crate::components::motion::clock;
use crate::components::motion::grow;
use crate::components::surfaces::cut_panel::CutPanel;

/// A stage on the card: its row, and its runs, oldest first.
#[derive(Clone, Debug, PartialEq)]
pub struct CardStage {
    pub row: StageRowFacts,
    pub runs: Vec<RunRowFacts>,
}

impl CardStage {
    /// The height of its runs and their lines, which it grows to when it opens.
    pub fn body_height(&self) -> f32 {
        self.runs.iter().map(RunRowFacts::height).sum()
    }
}

/// The workflow's switch: what it shows, the stage its colour is taken by, and its tooltip.
#[derive(Clone, Debug, PartialEq)]
pub struct SwitchFacts {
    pub look: SwitchLook,
    pub stage: SharedString,
    pub tip: SharedString,
}

/// What the card lists: a row per stage, or every run in the order it started.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StagesView {
    #[default]
    Stages,
    StartOrder,
}

/// What the card shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StagesCardFacts {
    /// The switch of a kept workflow; none for an issue the loop works.
    pub switch: Option<SwitchFacts>,
    pub done: usize,
    pub total: usize,
    /// Why the issue waits, as the daemon says it.
    pub waits: Option<SharedString>,
    /// Why the last read failed; the rows stay as they were read before.
    pub problem: Option<SharedString>,
    pub stages: Vec<CardStage>,
    /// The key of the stage at work, which opens by itself.
    pub at_work: Option<SharedString>,
}

impl StagesCardFacts {
    /// Every run, in the order it started.
    pub fn in_order(&self) -> Vec<RunRowFacts> {
        let mut runs: Vec<RunRowFacts> = self
            .stages
            .iter()
            .flat_map(|s| s.runs.iter().cloned())
            .map(|r| RunRowFacts {
                rule_above: false,
                ..r
            })
            .collect();
        runs.sort_by_key(|r| r.started_ms);
        runs
    }
}

type OnKey = Rc<dyn Fn(&SharedString, &mut Window, &mut App)>;
type OnView = Rc<dyn Fn(StagesView, &mut Window, &mut App)>;
type OnClick = Rc<dyn Fn(&mut Window, &mut App)>;
type OnPull = Rc<dyn Fn(&RowPull, &mut Window, &mut App)>;
type OnNote = Rc<dyn Fn(Option<&SharedString>, &mut Window, &mut App)>;

/// What starts the issue's stage: why it can't now, whether it is on its way, and what it calls.
#[derive(Clone)]
pub struct StartStage {
    pub barred: Option<SharedString>,
    pub pending: bool,
    pub on_start: OnClick,
}

#[derive(IntoElement)]
pub struct StagesCard {
    start: Option<StartStage>,
    id: SharedString,
    facts: StagesCardFacts,
    view: StagesView,
    open: Option<SharedString>,
    wide: bool,
    fold: Option<FoldToggle>,
    on_row: Option<OnKey>,
    on_view: Option<OnView>,
    on_switch: Option<OnClick>,
    on_stop: Option<OnKey>,
    on_pull: Option<OnPull>,
    on_note: Option<OnNote>,
    on_session: Option<OnKey>,
    editor: Option<(SharedString, AnyElement)>,
}

impl StagesCard {
    pub fn on_session(
        mut self,
        handler: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_session = Some(Rc::new(handler));
        self
    }
    /// The card of the issue `id`.
    pub fn new(id: impl Into<SharedString>, facts: StagesCardFacts) -> Self {
        Self {
            id: id.into(),
            start: None,
            facts,
            view: StagesView::Stages,
            open: None,
            wide: false,
            fold: None,
            on_row: None,
            on_view: None,
            on_switch: None,
            on_stop: None,
            on_pull: None,
            on_note: None,
            on_session: None,
            editor: None,
        }
    }

    /// Draws Start in the head.
    pub fn start(mut self, start: Option<StartStage>) -> Self {
        self.start = start;
        self
    }

    pub fn editor(mut self, stage: SharedString, editor: impl IntoElement) -> Self {
        self.editor = Some((stage, editor.into_any_element()));
        self
    }

    pub fn view(mut self, view: StagesView) -> Self {
        self.view = view;
        self
    }

    /// Whether the pane it is in has room for the wide rows of runs.
    pub fn wide(mut self, wide: bool) -> Self {
        self.wide = wide;
        self
    }

    /// What folds the card to its head, at the right of it.
    pub fn fold(mut self, fold: FoldToggle) -> Self {
        self.fold = Some(fold);
        self
    }

    /// The stage open under its row.
    pub fn open(mut self, open: Option<SharedString>) -> Self {
        self.open = open;
        self
    }

    /// Called with a stage's key when its row is clicked.
    pub fn on_row(
        mut self,
        handler: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_row = Some(Rc::new(handler));
        self
    }

    /// Called with the view the head's link switches to.
    pub fn on_view(
        mut self,
        handler: impl Fn(StagesView, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_view = Some(Rc::new(handler));
        self
    }

    /// Called when the workflow's switch is clicked.
    pub fn on_switch(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_switch = Some(Rc::new(handler));
        self
    }

    /// Called with the agent a row's Stop stops.
    pub fn on_stop(
        mut self,
        handler: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_stop = Some(Rc::new(handler));
        self
    }

    /// Called with the pull request the merging row opens.
    pub fn on_pull(mut self, handler: impl Fn(&RowPull, &mut Window, &mut App) + 'static) -> Self {
        self.on_pull = Some(Rc::new(handler));
        self
    }

    /// Called with a note's stage when the note is clicked.
    pub fn on_note(
        mut self,
        handler: impl Fn(Option<&SharedString>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_note = Some(Rc::new(handler));
        self
    }
}

/// What the card has drawn: when its rows began to build up, the view they built up in, the
/// stage open and the one shutting, how much of each showed when it began, and since when.
#[derive(Clone, Debug, Default)]
struct Shown {
    built_ms: Option<u64>,
    view: StagesView,
    open: Option<SharedString>,
    open_from: f32,
    shut: Option<(SharedString, f32)>,
    since_ms: u64,
}

impl Shown {
    fn open_share(&self, window: &Window, cx: &App) -> f32 {
        self.open_from + (1. - self.open_from) * grow::revealed(self.since_ms, true, window, cx)
    }

    fn shut_share(&self, window: &Window, cx: &App) -> Option<(SharedString, f32)> {
        self.shut.clone().map(|(key, from)| {
            let gone = grow::revealed(self.since_ms, false, window, cx);
            (key, from * (1. - gone))
        })
    }
}

/// `child` at `share` of its height `height`, clipped, while it grows or shrinks.
fn at_height(child: impl IntoElement, height: f32, share: f32) -> AnyElement {
    if share >= 1. {
        return child.into_any_element();
    }
    div()
        .flex_none()
        .h(px(height * share))
        .overflow_hidden()
        .child(child)
        .into_any_element()
}

impl RenderOnce for StagesCard {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let now = clock::epoch_ms(cx);
        let id = self.id.clone();
        let has_rows = !self.facts.stages.is_empty();
        let state = window.use_keyed_state(
            ElementId::Name(format!("stages-shown-{id}").into()),
            cx,
            |_, _| Shown {
                view: self.view,
                open: self.open.clone(),
                since_ms: now,
                ..Shown::default()
            },
        );
        let before = state.read(cx).clone();
        let open_was = before
            .open
            .as_ref()
            .map(|key| (key.clone(), before.open_share(window, cx)));
        let shut_was = before.shut_share(window, cx);
        let wanted = self.open.clone();
        let view = self.view;
        state.update(cx, |s, _| {
            if has_rows && s.built_ms.is_none() {
                s.built_ms = Some(now);
                s.since_ms = now;
            }
            if s.view != view {
                s.view = view;
                s.built_ms = has_rows.then_some(now);
            }
            if s.open != wanted {
                s.open_from = match (&wanted, &shut_was) {
                    (Some(key), Some((shut, share))) if key == shut => *share,
                    _ => 0.,
                };
                s.shut = open_was
                    .clone()
                    .filter(|(key, _)| Some(key) != wanted.as_ref());
                s.open = wanted.clone();
                s.since_ms = now;
            }
        });
        let shown = state.read(cx).clone();
        let open_share = shown.open_share(window, cx);
        let shut = shown.shut_share(window, cx);

        let wide = self.wide;
        let folded = self.fold.as_ref().is_some_and(FoldToggle::folded);
        let facts = self.facts;
        let any_runs = facts.stages.iter().any(|s| !s.runs.is_empty());

        let switch = facts.switch.clone().map(|s| {
            let mut switch = WorkflowSwitch::new(id.clone(), s.look, s.stage).tooltip(s.tip);
            if let Some(handler) = self.on_switch.clone() {
                switch = switch.on_click(move |window, cx| handler(window, cx));
            }
            switch
        });
        let link = any_runs.then(|| {
            let (word, to) = match view {
                StagesView::Stages => ("Start order", StagesView::StartOrder),
                StagesView::StartOrder => ("Stages", StagesView::Stages),
            };
            let mut link = div()
                .id("stages-view")
                .debug_selector(|| "stages-view".to_string())
                .flex_none()
                .cursor_pointer()
                .child(Text::new(TextRole::Link).child(word));
            if let Some(handler) = self.on_view.clone() {
                link = link.on_click(move |_, window, cx| handler(to, window, cx));
            }
            link
        });
        let refused = self.start.as_ref().and_then(|start| start.barred.clone());
        let start = self.start.map(|start| {
            let mut button = Button::new("stages-start")
                .size(Size::Small)
                .variant(Variant::Outlined)
                .text("Start")
                .disabled(start.barred.is_some())
                .loading(start.pending);
            if let Some(why) = start.barred {
                button = button.tooltip(why);
            }
            let on_start = start.on_start;
            button.on_click(move |_, window, cx| on_start(window, cx))
        });
        let head =
            div()
                .flex()
                .flex_none()
                .flex_wrap()
                .items_center()
                .min_h(px(32.))
                .px(px(10.))
                .gap(px(8.))
                .children(switch)
                .child(Heading::new("Stages"))
                .child(Text::new(TextRole::Code).child(
                    Text::new(TextRole::Link).child(format!("{}/{}", facts.done, facts.total)),
                ))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .ml_auto()
                        .gap(px(8.))
                        .children(link.filter(|_| !folded))
                        .children(start)
                        .children(self.fold),
                );
        let selector = format!("stages-card-{id}");
        let card = div()
            .debug_selector(move || selector)
            .flex()
            .flex_col()
            .py(px(4.))
            .child(head);
        let line = |text: SharedString, selector: &'static str| {
            div()
                .debug_selector(move || selector.to_string())
                .px(px(10.))
                .pb(px(6.))
                .child(Text::new(TextRole::Note).child(copy_text(selector, text)))
        };
        let waits = (facts.waits.clone())
            .or(refused.filter(|_| facts.problem.is_none()))
            .map(|w| line(w, "stages-waits"));
        let problem = facts.problem.clone().map(|p| line(p, "stages-problem"));

        let built = |index: usize, window: &Window, cx: &App| {
            shown
                .built_ms
                .map_or(1., |since| grow::built(since, index, window, cx))
        };
        let run_row = |r: RunRowFacts, named: bool| {
            let mut row = RunRow::new(r).wide(wide).named(named);
            if let Some(handler) = self.on_session.clone() {
                row = row.on_session(move |id, window, cx| handler(id, window, cx));
            }
            if let Some(handler) = self.on_note.clone() {
                row = row.on_note(move |stage, window, cx| handler(stage, window, cx));
            }
            row
        };
        let mut editor = self.editor;
        let mut body: Vec<AnyElement> = Vec::new();
        match view {
            StagesView::StartOrder => {
                for (i, r) in facts.in_order().into_iter().enumerate() {
                    let height = r.height();
                    let share = built(i, window, cx);
                    body.push(at_height(run_row(r, true), height, share));
                }
            }
            StagesView::Stages => {
                for (i, stage) in facts.stages.iter().enumerate() {
                    let key = stage.row.key.clone();
                    let has_body = !stage.runs.is_empty()
                        || editor.as_ref().is_some_and(|(stage, _)| stage == &key);
                    let mut row = StageRow::new(stage.row.clone())
                        .open(has_body && shown.open.as_ref() == Some(&key));
                    if let Some(handler) = self.on_row.clone() {
                        let key = key.clone();
                        row = row.on_click(move |window, cx| handler(&key, window, cx));
                    }
                    if let Some(handler) = self.on_stop.clone() {
                        row = row.on_stop(move |agent, window, cx| handler(agent, window, cx));
                    }
                    if let Some(handler) = self.on_pull.clone() {
                        row = row.on_pull(move |pull, window, cx| handler(pull, window, cx));
                    }
                    let share = built(i, window, cx);
                    body.push(at_height(row, STAGE_ROW_HEIGHT, share));
                    if editor.as_ref().is_some_and(|(stage, _)| stage == &key) {
                        body.push(editor.take().expect("editor of this stage").1);
                    }
                    let reveal = if shown.open.as_ref() == Some(&key) {
                        Some(open_share)
                    } else {
                        shut.as_ref()
                            .filter(|(shut, share)| shut == &key && *share > 0.)
                            .map(|(_, share)| *share)
                    };
                    if let Some(reveal) = reveal.filter(|_| !stage.runs.is_empty()) {
                        let runs = div()
                            .flex()
                            .flex_col()
                            .flex_none()
                            .children(stage.runs.iter().cloned().map(|r| run_row(r, false)));
                        body.push(at_height(runs, stage.body_height(), reveal.min(share)));
                    }
                }
            }
        }
        let body = div()
            .flex()
            .flex_col()
            .children(waits)
            .children(problem)
            .children(body);
        CutPanel::new().child(card.child(FoldBody::new("Stages", folded, body)))
    }
}
