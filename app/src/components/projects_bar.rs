//! ProjectsBar (`.tm-sidenav-bar`, SideNav): "Projects" over the list, small and muted, where
//! Herdr's Raster has "Spaces".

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
