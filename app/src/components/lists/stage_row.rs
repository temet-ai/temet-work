//! StageRow: one stage of an issue on the Stages card, a 34 px row: its square, name, round,
//! runtime and detail, its actions under the pointer, and at the right, never cut, the agent's
//! StateMark, a finished review's verdict as a square, or a problem in the attention colour.

use std::rc::Rc;

use gpui::{
    App, ElementId, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};

use crate::components::labels::stage_square::{SquareLook, SquareSize, StageSquare};
use crate::components::labels::state_mark::{AgentState, StateMark};
use crate::components::look::code;
use crate::components::overlays::tooltip::Tooltip;
use crate::theme::values::Rgba;
use crate::theme::{Intent, colour, text};

/// How tall a stage row is, in pixels.
pub const STAGE_ROW_HEIGHT: f32 = 34.;

/// What the right end of a stage row shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum RowEnd {
    #[default]
    Nothing,
    /// An agent at work on the stage, as its StateMark.
    Working {
        state: AgentState,
        since: Option<SharedString>,
    },
    /// A finished review's verdict: PASS or APPROVE (`passed`), REVISE or FIX otherwise.
    Verdict { passed: bool },
    /// What went wrong, such as `checks failed` or `stopped by you`.
    Problem(SharedString),
}

/// A pull request a row offers to open.
#[derive(Clone, Debug, PartialEq)]
pub struct RowPull {
    pub number: SharedString,
    pub url: Option<SharedString>,
}

/// What a stage row says.
#[derive(Clone, Debug, PartialEq)]
pub struct StageRowFacts {
    /// The stage's key, unique on its card.
    pub key: SharedString,
    pub name: SharedString,
    /// The stage name its colour and icon are taken by: a daemon stage or a workflow stage.
    pub stage: SharedString,
    pub look: SquareLook,
    pub color: Option<Rgba>,
    /// Whether it waits and cannot start yet: its name is muted.
    pub waiting: bool,
    /// Its round, from 2, and the round's reason for the tooltip.
    pub round: Option<(u8, SharedString)>,
    /// The runtime of its last run; none on a stage no run has reached.
    pub runtime: Option<SharedString>,
    pub detail: Option<SharedString>,
    pub end: RowEnd,
    /// The agent at work on it, which Stop stops.
    pub stop: Option<SharedString>,
    /// The pull request, on the merging row.
    pub pull: Option<RowPull>,
}

type OnClick = Rc<dyn Fn(&mut Window, &mut App)>;
type OnAgent = Rc<dyn Fn(&SharedString, &mut Window, &mut App)>;
type OnPull = Rc<dyn Fn(&RowPull, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct StageRow {
    facts: StageRowFacts,
    open: bool,
    on_click: Option<OnClick>,
    on_stop: Option<OnAgent>,
    on_pull: Option<OnPull>,
}

impl StageRow {
    pub fn new(facts: StageRowFacts) -> Self {
        Self {
            facts,
            open: false,
            on_click: None,
            on_stop: None,
            on_pull: None,
        }
    }

    /// Whether its stage is open under it: its runs then carry the detail, which the row leaves
    /// out.
    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    /// Opens or shuts the stage.
    pub fn on_click(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }

    /// Stops the agent at work: with it the row has Stop under the pointer.
    pub fn on_stop(
        mut self,
        handler: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_stop = Some(Rc::new(handler));
        self
    }

    /// Opens the pull request: with it the merging row has its number under the pointer.
    pub fn on_pull(mut self, handler: impl Fn(&RowPull, &mut Window, &mut App) + 'static) -> Self {
        self.on_pull = Some(Rc::new(handler));
        self
    }
}

/// An action on a row: a word in the accent, one line high, that takes its click itself.
fn action(
    id: String,
    word: String,
    cx: &App,
    act: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let selector = id.clone();
    div()
        .id(ElementId::Name(id.into()))
        .debug_selector(move || selector)
        .flex_none()
        .h(px(20.))
        .flex()
        .items_center()
        .text_size(text::small(cx))
        .text_color(colour::intent_text(cx, Intent::Primary))
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            act(window, cx);
        })
        .child(word)
}

impl RenderOnce for StageRow {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let f = self.facts;
        let muted = colour::muted(cx);
        let small = text::small(cx);
        let key = f.key.clone();
        let selector = format!("stage-row-{key}");
        let group = SharedString::from(format!("stage-group-{key}"));
        let hover = colour::hover(cx);
        let square = StageSquare::new(
            format!("stage-square-{key}"),
            f.stage.clone(),
            SquareSize::Stage,
            f.look,
        )
        .colour(f.color);
        let name = div()
            .flex_none()
            .text_size(text::body(cx))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(if f.waiting { muted } else { colour::text(cx) })
            .child(f.name.clone());
        let round = f.round.clone().map(|(round, why)| {
            Tooltip::new(ElementId::Name(format!("stage-round-{key}").into()), why)
                .compact(true)
                .child(
                    code(div(), cx)
                        .flex_none()
                        .text_size(small)
                        .text_color(muted)
                        .child(format!("round {round}")),
                )
        });
        let runtime = f.runtime.clone().map(|runtime| {
            code(div(), cx)
                .flex_shrink(1.)
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_size(small)
                .child(runtime)
        });
        let detail = div()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_size(small)
            .text_color(muted)
            .children(f.detail.clone().filter(|_| !self.open));
        let mut actions = Vec::new();
        if let (Some(agent), Some(stop)) = (f.stop.clone(), self.on_stop) {
            actions.push(
                action(
                    format!("stage-stop-{key}"),
                    "Stop".into(),
                    cx,
                    move |w, cx| stop(&agent, w, cx),
                )
                .into_any_element(),
            );
        }
        if let (Some(pull), Some(open)) = (f.pull.clone().filter(|p| p.url.is_some()), self.on_pull)
        {
            let word = format!("Open #{}", pull.number);
            actions.push(
                action(format!("stage-pull-{key}"), word, cx, move |w, cx| {
                    open(&pull, w, cx)
                })
                .into_any_element(),
            );
        }
        let actions = (!actions.is_empty()).then(|| {
            div()
                .flex()
                .flex_shrink(1.)
                .min_w_0()
                .h(px(20.))
                .overflow_hidden()
                .flex_wrap()
                .justify_end()
                .gap(px(12.))
                .items_center()
                .hidden()
                .group_hover(group.clone(), |s| s.flex())
                .children(actions)
        });
        let end = match f.end.clone() {
            RowEnd::Nothing => None,
            RowEnd::Working { state, since } => Some(
                StateMark::new(format!("stage-mark-{key}"), state)
                    .flow_stage(Some((f.stage.clone(), f.color)))
                    .since(since)
                    .into_any_element(),
            ),
            RowEnd::Verdict { passed } => Some(
                StageSquare::new(
                    format!("stage-verdict-{key}"),
                    f.stage.clone(),
                    SquareSize::Run,
                    if passed {
                        SquareLook::Done
                    } else {
                        SquareLook::Needs { sent_back: true }
                    },
                )
                .colour(f.color)
                .into_any_element(),
            ),
            RowEnd::Problem(word) => Some(
                code(div(), cx)
                    .flex_none()
                    .text_size(small)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(colour::attention(cx))
                    .child(word)
                    .into_any_element(),
            ),
        };
        let mut row = div()
            .id(ElementId::Name(selector.clone().into()))
            .debug_selector(|| selector)
            .group(group)
            .flex()
            .flex_none()
            .items_center()
            .h(px(STAGE_ROW_HEIGHT))
            .px(px(10.))
            .gap(px(10.))
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .child(square)
            .child(name)
            .children(round)
            .children(runtime)
            .child(detail)
            .children(actions)
            .children(end.map(|end| div().flex_none().flex().items_center().child(end)));
        if let Some(handler) = self.on_click {
            row = row.on_click(move |_, window, cx| handler(window, cx));
        }
        row
    }
}
