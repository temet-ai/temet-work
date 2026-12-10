//! StageSquare: one stage of one issue as a small square, in the stage's colour. Its look says
//! where the stage stands: done, needs a person, at work (a mark moves inside it while an agent
//! works), next, or waiting.

use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, AppContext, Div, ElementId, Entity, FontWeight, Hsla, IntoElement,
    ParentElement, RenderOnce, SharedString, Styled, Window, div, px, relative,
};

use crate::components::labels::icon::{Icon, IconName};
use crate::components::motion;
use crate::components::motion::marks::{self, MarkView};
use crate::theme::motion as token;
use crate::theme::values::Rgba;
use crate::theme::{self, FillFrom, Hue, colour, shape, text};

/// The sizes a square is drawn at, in pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SquareSize {
    /// On rows.
    Row,
    /// On board cards.
    Card,
    /// For a run's outcome.
    Run,
    /// On the Stages card's stage rows.
    Stage,
}

impl SquareSize {
    pub fn pixels(self) -> f32 {
        match self {
            Self::Row => 11.,
            Self::Card => 13.,
            Self::Run => 16.,
            Self::Stage => 18.,
        }
    }
}

/// Where a stage stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SquareLook {
    /// Filled in the stage's colour, with a tick, or the stage's icon at the largest size.
    Done,
    /// Filled in the attention colour, with "!", or a back arrow when a review sent the issue back.
    Needs { sent_back: bool },
    /// Outlined, with the stage's mark moving inside while its agent works; still while it is idle.
    AtWork { idle: bool },
    /// Outlined, with its number.
    Next(u32),
    /// A dashed muted outline, with its number.
    Waiting(u32),
}

impl SquareLook {
    fn filled(self) -> bool {
        matches!(self, Self::Done | Self::Needs { .. })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Shown {
    look: SquareLook,
    since: Option<Instant>,
}

#[derive(IntoElement)]
pub struct StageSquare {
    id: SharedString,
    stage: SharedString,
    own: Option<Rgba>,
    size: SquareSize,
    look: SquareLook,
    at_phase: Option<f32>,
}

impl StageSquare {
    /// The square of the stage named `stage` (a daemon stage or a workflow stage), under `id`,
    /// its identity in the window, which keeps its look between frames.
    pub fn new(
        id: impl Into<SharedString>,
        stage: impl Into<SharedString>,
        size: SquareSize,
        look: SquareLook,
    ) -> Self {
        Self {
            id: id.into(),
            stage: stage.into(),
            own: None,
            size,
            look,
            at_phase: None,
        }
    }

    /// The colour the stage's workflow gives it, which wins over its name's.
    pub fn colour(mut self, own: Option<Rgba>) -> Self {
        self.own = own;
        self
    }

    /// Draws a square at work as it stands a share `phase` of its mark's cycle in, without
    /// moving: for a screenshot.
    pub fn at_phase(mut self, phase: f32) -> Self {
        self.at_phase = Some(phase);
        self
    }
}

const FILL: &str = "fill";
const BURST: &str = "burst";
const MARK_IN: &str = "mark-in";

struct Playing {
    filled: f32,
    scale: f32,
    mark: f32,
}

fn playing(since: Instant, window: &Window, cx: &App) -> Option<Playing> {
    let gone = motion::now(cx).saturating_duration_since(since);
    let fill = &token::movement(FILL).open[0];
    let burst = token::movement(BURST).open;
    let mark_in = &token::movement(MARK_IN).open[0];
    let over = motion::ends(&burst[1]);
    if gone >= over {
        return None;
    }
    window.request_animation_frame();
    let share = |from: Duration, length: Duration| {
        (gone.saturating_sub(from).as_secs_f32() / length.as_secs_f32()).clamp(0., 1.)
    };
    let scale = if gone < motion::ends(&burst[0]) {
        1. + 0.5
            * motion::paced(
                &burst[0],
                share(burst[0].delay.unwrap_or_default(), burst[0].duration),
            )
    } else {
        1.5 - 0.5
            * motion::paced(
                &burst[1],
                share(burst[1].delay.unwrap_or_default(), burst[1].duration),
            )
    };
    Some(Playing {
        filled: motion::paced(fill, share(Duration::ZERO, fill.duration)),
        scale,
        mark: motion::paced(
            mark_in,
            share(mark_in.delay.unwrap_or_default(), mark_in.duration),
        ),
    })
}

fn strips(from: FillFrom, filled: f32, colour: Hsla) -> Vec<Div> {
    let part = || div().absolute().bg(colour);
    match from {
        FillFrom::Left => vec![part().left_0().top_0().h_full().w(relative(filled))],
        FillFrom::Bottom => vec![part().left_0().bottom_0().w_full().h(relative(filled))],
        FillFrom::Top => vec![part().left_0().top_0().w_full().h(relative(filled))],
        FillFrom::Middle => vec![
            part().left_0().top_0().h_full().w(relative(filled / 2.)),
            part().right_0().top_0().h_full().w(relative(filled / 2.)),
        ],
        FillFrom::Edges => vec![
            part().left_0().top_0().w_full().h(relative(filled / 2.)),
            part().left_0().bottom_0().w_full().h(relative(filled / 2.)),
            part().left_0().top_0().h_full().w(relative(filled / 2.)),
            part().right_0().top_0().h_full().w(relative(filled / 2.)),
        ],
    }
}

fn moving_mark(
    id: &SharedString,
    kind: theme::MarkKind,
    colour: Hsla,
    window: &mut Window,
    cx: &mut App,
) -> Entity<MarkView> {
    window.with_global_id(
        ElementId::Name(format!("{id}-mark").into()),
        |global, window| {
            window.with_element_state::<Entity<MarkView>, _>(global, |state, _| {
                let view = state.unwrap_or_else(|| cx.new(|_| MarkView { kind, colour }));
                view.update(cx, |mark, _| {
                    mark.kind = kind;
                    mark.colour = colour;
                });
                (view.clone(), view)
            })
        },
    )
}

impl RenderOnce for StageSquare {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let look = theme::stage_look(&self.stage, self.own);
        let stage_colour = colour::stage(cx, look.colour);
        let side = self.size.pixels();
        let muted = colour::muted(cx);
        let anim = if self.at_phase.is_none() && !cx.reduce_motion() {
            let state = window.use_keyed_state(
                ElementId::Name(format!("{}-shown", self.id).into()),
                cx,
                |_, _| Shown {
                    look: self.look,
                    since: None,
                },
            );
            let now = motion::now(cx);
            let current = self.look;
            state.update(cx, |shown, _| {
                if shown.look != current {
                    shown.since = (current.filled() && !shown.look.filled()).then_some(now);
                    shown.look = current;
                }
            });
            state
                .read(cx)
                .since
                .and_then(|since| playing(since, window, cx))
        } else {
            None
        };
        let done_fill = stage_colour.unwrap_or_else(|| colour::hue(cx, Hue::Done));
        let fill = match self.look {
            SquareLook::Done => Some(done_fill),
            SquareLook::Needs { .. } => Some(colour::attention(cx)),
            _ => None,
        };
        let outline = match self.look {
            SquareLook::AtWork { .. } | SquareLook::Next(_) => stage_colour.unwrap_or(muted),
            SquareLook::Waiting(_) => muted.opacity(0.5),
            _ => fill.unwrap_or(muted),
        };
        let filling = anim.as_ref().is_some_and(|a| a.filled < 1.);
        let solid = fill.filter(|_| !filling);
        let on = fill.map_or(outline, colour::on_fill);
        let mark_alpha = anim.as_ref().map_or(1., |a| a.mark);
        let scale = anim.as_ref().map_or(1., |a| a.scale);
        let grow = side * (scale - 1.) / 2.;
        let content: AnyElement = match self.look {
            SquareLook::Done => {
                let name = theme::stage(&self.stage)
                    .or_else(|| theme::workflow_stage(&self.stage))
                    .and_then(|view| IconName::from_name(view.icon));
                let icon = match (self.size, name) {
                    (SquareSize::Stage, Some(icon)) => icon,
                    _ => IconName::Tick,
                };
                let icon_side = if self.size == SquareSize::Stage {
                    12.
                } else {
                    side * 0.75
                };
                Icon::new(icon)
                    .standard_at(px(icon_side))
                    .color(on.opacity(mark_alpha))
                    .into_any_element()
            }
            SquareLook::Needs { sent_back: true } => Icon::new(IconName::ArrowRight)
                .turned()
                .standard_at(px(side * 0.75))
                .color(on.opacity(mark_alpha))
                .into_any_element(),
            SquareLook::Needs { sent_back: false } => div()
                .font_family(text::code_family(cx))
                .text_size(px(10.))
                .font_weight(FontWeight::BOLD)
                .line_height(relative(1.))
                .text_color(on.opacity(mark_alpha))
                .child("!")
                .into_any_element(),
            SquareLook::AtWork { idle } => match (look.mark, self.at_phase) {
                (Some(kind), Some(phase)) => marks::draw(
                    marks::frame(kind, phase * marks::cycle_ms(kind) as f32),
                    outline,
                )
                .into_any_element(),
                (Some(kind), None) if !idle => {
                    moving_mark(&self.id, kind, outline, window, cx).into_any_element()
                }
                (Some(kind), None) => marks::draw(marks::held(kind), outline).into_any_element(),
                (None, _) => div().into_any_element(),
            },
            SquareLook::Next(n) | SquareLook::Waiting(n) => div()
                .font_family(text::code_family(cx))
                .text_size(px(10.))
                .font_weight(FontWeight::SEMIBOLD)
                .line_height(relative(1.))
                .text_color(if matches!(self.look, SquareLook::Next(_)) {
                    outline
                } else {
                    muted
                })
                .child(n.to_string())
                .into_any_element(),
        };
        let mut inner = div()
            .absolute()
            .left(px(-grow))
            .top(px(-grow))
            .size(px(side * scale))
            .rounded(shape::radius(cx))
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center();
        inner = match (solid, self.look) {
            (Some(fill), _) => inner.bg(fill),
            (None, SquareLook::Waiting(_)) => {
                inner.border(px(1.5)).border_dashed().border_color(outline)
            }
            (None, _) => inner.border(px(1.5)).border_color(outline),
        };
        if filling && let Some(fill) = fill {
            let filled = anim.as_ref().map_or(1., |a| a.filled);
            inner = inner.children(strips(look.fill, filled, fill));
        }
        div()
            .relative()
            .flex_none()
            .size(px(side))
            .child(inner.child(content))
    }
}
