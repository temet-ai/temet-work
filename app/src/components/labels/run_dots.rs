//! RunDots: one dot per open issue of a milestone, 8 px (6 px from 13 issues), showing how far a
//! run reaches each: filled where it stops, outlined on its way, muted past it.

use gpui::{
    App, Hsla, InteractiveElement, IntoElement, ParentElement, RenderOnce, Styled, Window, div, px,
};

use crate::components::labels::stage_tag::Stage;
use crate::theme::{self, Hue, colour};

/// Where a run leaves an issue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dot {
    /// The run stops at the issue's stage.
    AtStop,
    /// The issue is before the stop and goes on to it.
    OnItsWay,
    /// The issue is past the stop and no run takes it on.
    Past,
}

/// How many issues a card has before its dots shrink to 6 px.
pub const SMALL_FROM: usize = 13;

#[derive(IntoElement)]
pub struct RunDots {
    stage: Option<Stage>,
    dots: Vec<Dot>,
}

impl RunDots {
    /// The dots, drawn in the colour of the stage the run stops at, or the accent for a run to the
    /// end.
    pub fn new(stage: Option<Stage>, dots: Vec<Dot>) -> Self {
        Self { stage, dots }
    }
}

impl RenderOnce for RunDots {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let tint: Hsla = match self.stage {
            Some(stage) => {
                let look = theme::stage_look(stage.name(), None);
                colour::stage(cx, look.colour).unwrap_or_else(|| colour::hue(cx, Hue::Done))
            }
            None => colour::hue(cx, Hue::Accent),
        };
        let muted = colour::muted(cx).opacity(0.5);
        let side = if self.dots.len() >= SMALL_FROM {
            6.
        } else {
            8.
        };
        div()
            .debug_selector(|| "run-dots".to_string())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(3.))
            .children(self.dots.into_iter().map(|dot| {
                let el = div().flex_none().size(px(side)).rounded_full();
                match dot {
                    Dot::AtStop => el.bg(tint),
                    Dot::OnItsWay => el.border(px(1.)).border_color(tint),
                    Dot::Past => el.bg(muted),
                }
            }))
    }
}
