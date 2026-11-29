//! ProjectsBar: "Projects" over the navigation column's list, small and muted.

use gpui::{App, IntoElement, ParentElement, RenderOnce, Styled, Window, div};

use crate::theme::{colour, size, space, text};

#[derive(IntoElement, Default)]
pub struct ProjectsBar;

impl ProjectsBar {
    pub fn new() -> Self {
        Self
    }
}

impl RenderOnce for ProjectsBar {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .justify_between()
            .min_h(size::nav_line(cx))
            .pl(space::s4(cx))
            .pr(space::s2(cx))
            .text_color(colour::muted(cx))
            .text_size(text::tiny(cx))
            .child("Projects")
    }
}
