//! NavHead (`.tm-sidenav-head`, SideNav): the app's name at the top of the column, and the
//! button that collapses it to the rail; on the rail, that button alone.

use gpui::{
    AnyElement, App, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window, div,
};

use crate::theme::{size, space, text};

#[derive(IntoElement, Default)]
pub struct NavHead {
    product: Option<SharedString>,
    rail: bool,
    children: Vec<AnyElement>,
}

impl NavHead {
    pub fn new() -> Self {
        Self::default()
    }

    /// The app's name, in the section size and the heading weight, cut with an ellipsis.
    pub fn product(mut self, product: Option<SharedString>) -> Self {
        self.product = product;
        self
    }

    /// The rail's head: no padding, its button centred.
    pub fn rail(mut self, rail: bool) -> Self {
        self.rail = rail;
        self
    }
}

impl ParentElement for NavHead {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for NavHead {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let head = div()
            .flex()
            .items_center()
            .gap(space::s4(cx))
            .min_h(size::row_side(cx));
        let head = if self.rail {
            head.justify_center()
        } else {
            head.justify_between().pl(space::s2(cx))
        };
        head.children(self.product.map(|p| {
            div()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(text::section(cx))
                .font_weight(text::heading_weight(cx))
                .child(p)
        }))
        .children(self.children)
    }
}
