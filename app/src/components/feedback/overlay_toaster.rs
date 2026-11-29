//! The place at the window's bottom right where toasts show, newest last.

use gpui::{
    App, IntoElement, ParentElement, Point, RenderOnce, Styled, Window, anchored, deferred, div,
};

use crate::theme::size;

use crate::components::feedback::toast::Toast;

/// Where toasts show: the window's bottom right (`position: bottom-right`), the newest at the
/// bottom.
#[derive(IntoElement, Default)]
pub struct OverlayToaster {
    toasts: Vec<Toast>,
}

impl OverlayToaster {
    pub fn new() -> Self {
        Self::default()
    }

    /// A toast on show.
    pub fn child(mut self, toast: Toast) -> Self {
        self.toasts.push(toast);
        self
    }
}

impl RenderOnce for OverlayToaster {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        if self.toasts.is_empty() {
            return div().hidden().into_any_element();
        }
        let screen = window.viewport_size();
        let pad = size::overlay_pad(cx);
        deferred(
            anchored().position(Point::default()).child(
                div()
                    .w(screen.width)
                    .h(screen.height)
                    .flex()
                    .flex_col()
                    .justify_end()
                    .items_end()
                    .gap(pad)
                    .px(pad)
                    .pb(pad)
                    .children(self.toasts),
            ),
        )
        .with_priority(2)
        .into_any_element()
    }
}
