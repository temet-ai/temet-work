//! RunSquares: the stages a milestone's run goes through as 11 px squares, filled in each
//! stage's colour up to where the run stops and outlined at 30% opacity after it.

use gpui::{
    App, InteractiveElement, IntoElement, ParentElement, RenderOnce, Styled, Window, div, px,
};

use crate::components::labels::stage_tag::Stage;
use crate::theme::{self, Hue, colour, shape};

#[derive(IntoElement)]
pub struct RunSquares {
    squares: Vec<(Stage, bool)>,
}

impl RunSquares {
    /// One square per stage, each with whether the run reaches it.
    pub fn new(squares: Vec<(Stage, bool)>) -> Self {
        Self { squares }
    }
}

impl RenderOnce for RunSquares {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let radius = shape::radius(cx);
        div()
            .debug_selector(|| "run-squares".to_string())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(3.))
            .children(self.squares.into_iter().map(|(stage, filled)| {
                let look = theme::stage_look(stage.name(), None);
                let tint =
                    colour::stage(cx, look.colour).unwrap_or_else(|| colour::hue(cx, Hue::Done));
                let square = div().flex_none().size(px(11.)).rounded(radius);
                if filled {
                    square.bg(tint)
                } else {
                    square.border(px(1.5)).border_color(tint.opacity(0.3))
                }
            }))
    }
}
