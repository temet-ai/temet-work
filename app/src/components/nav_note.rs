//! NavNote (`.tm-sidenav-note`, SideNav): small muted text after a name, such as what a folded
//! area or project holds, or a group's milestones (`tiny` in a group's head).

use gpui::{App, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window, div};

use crate::theme::{colour, text};

#[derive(IntoElement)]
pub struct NavNote {
    text: SharedString,
    tiny: bool,
}

impl NavNote {
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self {
            text: text.into(),
            tiny: false,
        }
    }

    /// At the tiny size, as in a group's head (`.tm-sidenav-group-head > .tm-sidenav-note`).
    pub fn tiny(mut self, tiny: bool) -> Self {
        self.tiny = tiny;
        self
    }
}

impl RenderOnce for NavNote {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let size = if self.tiny {
            text::tiny(cx)
        } else {
            text::small(cx)
        };
        div()
            .flex_none()
            .text_color(colour::muted(cx))
            .text_size(size)
            .child(self.text)
    }
}
