//! One cell of the board: a lane's cards at one stage, in a column. `empty_column` is a cell of a
//! stage with no card in any lane, its content in the middle; `ready` a cell a dragged card can
//! be dropped on, a quiet line round it; `over` the one under the pointer that takes it, the
//! selected wash and line.

use gpui::{
    AnyElement, App, Div, IntoElement, ParentElement, RenderOnce, StyleRefinement, Styled, Window,
    div,
};

use crate::components::look::{box_of, under};
use crate::components::surfaces::card::edge_in;
use crate::theme::look::{self, State};
use crate::theme::{colour, size, space};

#[derive(IntoElement)]
pub struct BoardCell {
    base: Div,
    empty_column: bool,
    ready: bool,
    over: bool,
}

impl BoardCell {
    pub fn new() -> Self {
        Self {
            base: div(),
            empty_column: false,
            ready: false,
            over: false,
        }
    }

    pub fn empty_column(mut self, empty: bool) -> Self {
        self.empty_column = empty;
        self
    }

    pub fn ready(mut self, ready: bool) -> Self {
        self.ready = ready;
        self
    }

    pub fn over(mut self, over: bool) -> Self {
        self.over = over;
        self
    }
}

impl Default for BoardCell {
    fn default() -> Self {
        Self::new()
    }
}

impl ParentElement for BoardCell {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.base.extend(elements);
    }
}

impl Styled for BoardCell {
    fn style(&mut self) -> &mut StyleRefinement {
        self.base.style()
    }
}

impl RenderOnce for BoardCell {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (empty, ready, over) = (self.empty_column, self.ready, self.over);
        under(self.base, |el| {
            let cell = look::get(cx, "StageBoard", "tm-board tm-board-cell", State::Rest);
            let mut el = box_of(el, &cell)
                .flex()
                .flex_col()
                .gap(space::s3(cx))
                .min_w_0()
                .min_h(size::row_side(cx));
            if empty {
                el = el.items_center();
            }
            if ready {
                el = edge_in(el, colour::edge_quiet(cx), cx);
            }
            if over {
                el = edge_in(el, colour::selected_line(cx), cx).bg(colour::selected_fill(cx));
            }
            el
        })
    }
}
