//! ProjectsBar: "Projects" over the navigation column's list, small and muted, and at its end what
//! it holds, such as the Add project button.

use gpui::{AnyElement, App, IntoElement, ParentElement, RenderOnce, Styled, Window, div};

use crate::theme::{colour, size, space, text};

#[derive(IntoElement, Default)]
pub struct ProjectsBar {
    children: Vec<AnyElement>,
}

impl ProjectsBar {
    pub fn new() -> Self {
        Self::default()
    }
}

impl ParentElement for ProjectsBar {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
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
            .children(self.children)
    }
}
