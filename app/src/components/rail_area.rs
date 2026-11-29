//! RailArea (`.tm-sidenav-rail-area`, SideNav's rail): one area's project tiles in a column; after
//! the first, apart from the one above by a quiet rule.

use gpui::{AnyElement, App, IntoElement, ParentElement, RenderOnce, Styled, Window, div};

use crate::theme::{colour, shape, space};

#[derive(IntoElement, Default)]
pub struct RailArea {
    first: bool,
    children: Vec<AnyElement>,
}

impl RailArea {
    pub fn new() -> Self {
        Self::default()
    }

    /// The first area on the rail, with no rule above it.
    pub fn first(mut self, first: bool) -> Self {
        self.first = first;
        self
    }
}

impl ParentElement for RailArea {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for RailArea {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let el = div()
            .flex()
            .flex_col()
            .items_center()
            .gap(space::s1(cx))
            .children(self.children);
        if self.first {
            el
        } else {
            el.pt(space::s4(cx))
                .border_t(shape::border(cx))
                .border_color(colour::edge_quiet(cx))
        }
    }
}
