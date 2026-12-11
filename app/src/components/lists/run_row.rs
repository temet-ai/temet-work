//! RunRow: one run of a stage on the Stages card, a 28 px line indented under its stage: its
//! outcome as a 16 px square or `run N`, its runtime, who ran it, the model and effort where they
//! differ, and when; then its review points, the author's replies and its notes on 17 px lines.

use std::rc::Rc;

use gpui::{
    App, ElementId, InteractiveElement, IntoElement, MouseButton, ParentElement, RenderOnce,
    SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};

use crate::components::labels::stage_square::{SquareLook, SquareSize, StageSquare};
use crate::components::look::code;
use crate::components::overlays::tooltip::Tooltip;
use crate::theme::{colour, text};

/// How tall a run's line is, in pixels.
pub const RUN_HEIGHT: f32 = 28.;
/// How tall each line under a run is, in pixels.
pub const RUN_LINE_HEIGHT: f32 = 17.;

/// What a run's line starts with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunLead {
    /// Its outcome, as a square.
    Square(SquareLook),
    /// Its number, while it has no outcome.
    Number(u32),
}

/// A line under a run.
#[derive(Clone, Debug, PartialEq)]
pub enum RunLine {
    /// A point its review raised.
    Point(SharedString),
    /// The author's reply to the point above.
    Reply(SharedString),
    /// One of its notes: its kind, its first line, and the stage whose notes a click reads.
    Note {
        id: SharedString,
        kind: SharedString,
        text: SharedString,
        stage: Option<SharedString>,
    },
}

/// What a run's line says.
#[derive(Clone, Debug, PartialEq)]
pub struct RunRowFacts {
    /// The live agent whose screen this run can open.
    pub agent: Option<SharedString>,
    /// Unique on its card.
    pub id: SharedString,
    /// The stage name its colour is taken by.
    pub stage: SharedString,
    /// Its stage's name, shown in the order runs started.
    pub stage_name: SharedString,
    pub lead: RunLead,
    pub runtime: Option<SharedString>,
    /// The reviewer, `arbiter · NAME`, or the agent.
    pub who: Option<SharedString>,
    /// The model and effort, where they differ from the stage's.
    pub differs: Option<SharedString>,
    /// The machine, model, effort and timing, including values the compact row omits.
    pub details: SharedString,
    /// When it started: `10:02` once done, `started 4 min ago` while it runs.
    pub time: SharedString,
    /// How long it took, once done.
    pub took: Option<SharedString>,
    /// When it started, in milliseconds since 1970, for the order runs started in.
    pub started_ms: u64,
    /// A 1 px rule above it: the first run of a later review round.
    pub rule_above: bool,
    pub lines: Vec<RunLine>,
}

impl RunRowFacts {
    /// Its height with every line under it.
    pub fn height(&self) -> f32 {
        RUN_HEIGHT
            + RUN_LINE_HEIGHT * self.lines.len() as f32
            + if self.rule_above { 1. } else { 0. }
    }
}

type OnNote = Rc<dyn Fn(Option<&SharedString>, &mut Window, &mut App)>;
type OnSession = Rc<dyn Fn(&SharedString, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct RunRow {
    facts: RunRowFacts,
    wide: bool,
    named: bool,
    on_note: Option<OnNote>,
    on_session: Option<OnSession>,
}

impl RunRow {
    pub fn on_session(
        mut self,
        handler: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_session = Some(Rc::new(handler));
        self
    }
    pub fn new(facts: RunRowFacts) -> Self {
        Self {
            facts,
            wide: false,
            named: false,
            on_note: None,
            on_session: None,
        }
    }

    /// Adds how long a done run took, on a card 600 px wide or more.
    pub fn wide(mut self, wide: bool) -> Self {
        self.wide = wide;
        self
    }

    /// Shows the run's stage name, in the order runs started.
    pub fn named(mut self, named: bool) -> Self {
        self.named = named;
        self
    }

    /// Reads the whole notes of a note's stage, on a click on the note.
    pub fn on_note(
        mut self,
        handler: impl Fn(Option<&SharedString>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_note = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for RunRow {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let f = self.facts;
        let muted = colour::muted(cx);
        let small = text::small(cx);
        let hover = colour::hover(cx);
        let selector = format!("run-row-{}", f.id);
        let lead = match f.lead {
            RunLead::Square(look) => StageSquare::new(
                format!("run-square-{}", f.id),
                f.stage.clone(),
                SquareSize::Run,
                look,
            )
            .into_any_element(),
            RunLead::Number(n) => code(div(), cx)
                .flex_none()
                .text_size(small)
                .text_color(muted)
                .child(format!("run {n}"))
                .into_any_element(),
        };
        let words = |content: SharedString| div().flex_none().text_size(small).child(content);
        let when = match (&f.took, self.wide) {
            (Some(took), true) => format!("{} \u{b7} {took}", f.time),
            _ => f.time.to_string(),
        };
        let session = self
            .on_session
            .zip(f.agent.clone())
            .map(|(handler, agent)| {
                crate::components::controls::button::Button::new(SharedString::from(format!(
                    "run-session-{}",
                    f.id
                )))
                .text("Go to session")
                .variant(crate::components::controls::button::Variant::Minimal)
                .size(crate::components::controls::button::Size::Small)
                .on_click(move |_, window, cx| handler(&agent, window, cx))
            });
        let line = div()
            .id(ElementId::Name(selector.clone().into()))
            .debug_selector(|| selector)
            .flex()
            .flex_none()
            .items_center()
            .h(px(RUN_HEIGHT))
            .pl(px(38.))
            .pr(px(10.))
            .gap(px(10.))
            .hover(move |s| s.bg(hover))
            .group("session-run")
            .child(lead)
            .children(self.named.then(|| words(f.stage_name.clone())))
            .children(
                f.runtime
                    .clone()
                    .map(|r| code(div(), cx).flex_none().text_size(small).child(r)),
            )
            .children(
                f.who
                    .clone()
                    .map(|who| div().flex_none().text_size(text::body(cx)).child(who)),
            )
            .children(f.differs.clone().map(words))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(small)
                    .text_color(muted)
                    .child(when),
            );
        let line = line.children(session.map(|button| {
            div()
                .opacity(0.)
                .group_hover("session-run", |s| s.opacity(1.))
                .child(button)
        }));
        let under = f.lines.iter().enumerate().map(|(i, l)| {
            let base = div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.))
                .h(px(RUN_LINE_HEIGHT))
                .pl(px(52.))
                .pr(px(10.))
                .text_size(small)
                .whitespace_nowrap()
                .overflow_hidden();
            let cut = |t: SharedString| div().min_w_0().overflow_hidden().text_ellipsis().child(t);
            match l {
                RunLine::Point(t) => base.child(cut(t.clone())).into_any_element(),
                RunLine::Reply(t) => base
                    .text_color(muted)
                    .child(div().flex_none().child("reply"))
                    .child(cut(t.clone()))
                    .into_any_element(),
                RunLine::Note {
                    id,
                    kind,
                    text,
                    stage,
                } => {
                    let selector = format!("run-note-{}-{i}", f.id);
                    let mut note = base
                        .id(ElementId::Name(format!("{selector}-{id}").into()))
                        .debug_selector(|| selector)
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .child(div().flex_none().text_color(muted).child(kind.clone()))
                        .child(cut(text.clone()));
                    if let Some(handler) = self.on_note.clone() {
                        let stage = stage.clone();
                        note = note
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(move |_, window, cx| {
                                cx.stop_propagation();
                                handler(stage.as_ref(), window, cx);
                            });
                    }
                    note.into_any_element()
                }
            }
        });
        let rule = f
            .rule_above
            .then(|| div().ml(px(38.)).h(px(1.)).bg(colour::edge_quiet(cx)));
        div()
            .flex()
            .flex_col()
            .flex_none()
            .children(rule)
            .child(
                Tooltip::new(
                    ElementId::Name(format!("run-details-{}", f.id).into()),
                    f.details.clone(),
                )
                .compact(true)
                .child(line),
            )
            .children(under.collect::<Vec<_>>())
    }
}
