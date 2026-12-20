//! IssueLine: an issue as one 30 px row of the milestone list: its number, its title and a
//! StageSquare per stage. A click or Enter opens it; it drags, and takes a drop of another row.

use std::rc::Rc;

use gpui::{
    App, ClickEvent, ElementId, FontWeight, InteractiveElement, IntoElement, MouseButton,
    ParentElement, RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};

use crate::components::labels::stage_square::{SquareLook, SquareSize, StageSquare};
use crate::components::labels::stage_tag::Stage;
use crate::components::look::code;
use crate::components::nav::drag::{DropHook, DropLook, Hook, bounds_probe};
use crate::components::overlays::tooltip::Tooltip;
use crate::list_state::IssueStatus;
use crate::theme::values::Rgba;
use crate::theme::{Hue, Intent, colour, space, text};

/// How tall a row is, in pixels.
pub const ROW_HEIGHT: f32 = 30.;

/// The stages a row draws a square for, from refining to merging.
pub const SQUARED: [Stage; 7] = [
    Stage::Refining,
    Stage::Ready,
    Stage::Working,
    Stage::InReview,
    Stage::Fixing,
    Stage::WithArbiter,
    Stage::Merging,
];

/// What became of a move of the row's issue to another milestone.
#[derive(Clone, Debug, PartialEq)]
pub enum Moving {
    /// The daemon has the write and the view does not show the move yet.
    Pending,
    /// The write failed, for this reason.
    Failed(SharedString),
}

/// The look of each stage's square for an issue at `stage` that is listed under `status`: done
/// before its stage, at work (or needing a person) at it, next after it, then waiting.
pub fn square_looks(stage: Stage, status: IssueStatus) -> Vec<(Stage, SquareLook)> {
    let at = Stage::ALL.iter().position(|s| *s == stage).unwrap_or(0);
    SQUARED
        .iter()
        .enumerate()
        .map(|(n, square)| {
            let place = Stage::ALL.iter().position(|s| s == square).unwrap_or(0);
            let look = if stage == Stage::Done || place < at {
                SquareLook::Done
            } else if place == at {
                match status {
                    IssueStatus::NeedsYou => SquareLook::Needs { sent_back: false },
                    IssueStatus::Busy => SquareLook::AtWork { idle: false },
                    _ => SquareLook::Next(n as u32 + 1),
                }
            } else if place == at + 1 {
                SquareLook::Next(n as u32 + 1)
            } else {
                SquareLook::Waiting(n as u32 + 1)
            };
            (*square, look)
        })
        .collect()
}

/// One flow stage square on an issue line.
#[derive(Clone, Debug, PartialEq)]
pub struct LineSquare {
    pub name: SharedString,
    pub look: SquareLook,
    pub color: Option<Rgba>,
}

/// The squares of the loop's own stages, for an issue of a project with no flow.
pub fn loop_squares(stage: Stage, status: IssueStatus) -> Vec<LineSquare> {
    square_looks(stage, status)
        .into_iter()
        .map(|(stage, look)| LineSquare {
            name: stage.name().into(),
            look,
            color: None,
        })
        .collect()
}

type OnOpen = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct IssueLine {
    key: SharedString,
    number: SharedString,
    title: SharedString,
    squares: Vec<LineSquare>,
    selected: bool,
    done: bool,
    dimmed: bool,
    moving: Option<Moving>,
    failed: Option<SharedString>,
    on_open: Option<OnOpen>,
    drag: Option<Hook>,
    drops: Vec<DropHook>,
}

impl IssueLine {
    /// The row of the issue `key`, whose number reads `number`.
    pub fn new(
        key: impl Into<SharedString>,
        number: impl Into<SharedString>,
        title: impl Into<SharedString>,
    ) -> Self {
        Self {
            key: key.into(),
            number: number.into(),
            title: title.into(),
            squares: Vec::new(),
            selected: false,
            done: false,
            dimmed: false,
            moving: None,
            failed: None,
            on_open: None,
            drag: None,
            drops: Vec::new(),
        }
    }

    /// Draws a square per stage, in order; none while the issue's stages are not known.
    pub fn squares(mut self, squares: Vec<LineSquare>) -> Self {
        self.squares = squares;
        self
    }

    /// Draws the row as the selected one: the number in the accent, the title medium.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Draws the row as an issue done this week: muted, its number in the done colour.
    pub fn done(mut self, done: bool) -> Self {
        self.done = done;
        self
    }

    /// Draws the stage squares at 45% opacity, as the rows of a paused milestone are drawn.
    pub fn dimmed(mut self, dimmed: bool) -> Self {
        self.dimmed = dimmed;
        self
    }

    /// Says what became of its move to another milestone.
    pub fn moving(mut self, moving: Option<Moving>) -> Self {
        self.moving = moving;
        self
    }

    /// Says that its stage failed, with the reason in the tooltip.
    pub fn failed(mut self, why: Option<SharedString>) -> Self {
        self.failed = why;
        self
    }

    pub fn on_open(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open = Some(Rc::new(handler));
        self
    }

    /// Makes the row a drag source.
    pub fn drag(mut self, hook: Hook) -> Self {
        self.drag = Some(hook);
        self
    }

    /// Makes the row take a drop.
    pub(crate) fn drop(mut self, hook: DropHook) -> Self {
        self.drops.push(hook);
        self
    }
}

impl RenderOnce for IssueLine {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let selector = format!("issue-{}", self.key);
        let accent = colour::hue(cx, Hue::Accent);
        let number_colour = if self.selected {
            colour::intent_text(cx, Intent::Primary)
        } else if self.done {
            colour::hue(cx, Hue::Done)
        } else {
            colour::muted(cx)
        };
        let number = code(div(), cx)
            .flex_none()
            .w(px(36.))
            .text_color(number_colour)
            .child(self.number);
        let mut title = div()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .child(self.title);
        if self.selected {
            title = title.font_weight(FontWeight::MEDIUM);
        }
        if self.done {
            title = title.text_color(colour::muted(cx));
        }
        let mark = match self.moving {
            Some(Moving::Pending) => Some(("pending", None)),
            Some(Moving::Failed(why)) => Some(("failed", Some(why))),
            None => self.failed.map(|why| ("failed", Some(why))),
        };
        let mark = mark.map(|(word, tip)| {
            let word = code(div(), cx)
                .flex_none()
                .text_color(if tip.is_some() {
                    colour::attention(cx)
                } else {
                    colour::muted(cx)
                })
                .child(word);
            match tip {
                Some(why) => Tooltip::new(format!("mark-{selector}"), why)
                    .child(word)
                    .into_any_element(),
                None => word.into_any_element(),
            }
        });
        let squares = (!self.squares.is_empty()).then(|| {
            div()
                .opacity(if self.dimmed { 0.45 } else { 1. })
                .flex()
                .flex_none()
                .items_center()
                .gap(px(3.))
                .children(self.squares.into_iter().map(|square| {
                    StageSquare::new(
                        format!("{selector}-{}", square.name),
                        square.name,
                        SquareSize::Row,
                        square.look,
                    )
                    .colour(square.color)
                }))
        });
        let bounds = Rc::new(std::cell::Cell::new(None));
        let hover = colour::hover(cx);
        let wash = colour::selected_fill(cx);
        let mut row = div()
            .id(ElementId::Name(selector.clone().into()))
            .debug_selector({
                let selector = selector.clone();
                || selector
            })
            .relative()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(8.))
            .h(px(ROW_HEIGHT))
            .w_full()
            .text_size(text::body(cx))
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .child(bounds_probe(bounds.clone()))
            .child(number)
            .child(title)
            .children(mark)
            .children(squares);
        if self.selected {
            row = row.bg(wash);
        }
        if let Some(drag) = self.drag {
            row = drag(row);
        }
        let line = space::s1(cx).max(px(2.));
        for drop in self.drops {
            row = drop(
                row,
                DropLook {
                    over: Rc::new(move |s| s.border_t(line).border_color(accent)),
                    bounds: bounds.clone(),
                },
            );
        }
        if let Some(handler) = self.on_open {
            let focus = window.use_keyed_state(
                ElementId::Name(format!("{selector}-focus").into()),
                cx,
                |_, cx| cx.focus_handle().tab_stop(true),
            );
            let focus = focus.read(cx).clone();
            let on_press = focus.clone();
            row = row
                .track_focus(&focus)
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    on_press.focus(window, cx)
                })
                .on_click(move |event, window, cx| handler(event, window, cx));
        }
        row
    }
}
