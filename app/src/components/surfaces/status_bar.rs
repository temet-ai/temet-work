//! StatusBar (`temet-statusbar`): a bar across the bottom of the window, as Herdr's status bar
//! is, for what holds for the whole window rather than for one project: the daemon's state and
//! its hold, and how many agents run. One line in the small size; items at the left (`start`)
//! and at the right (`end`). It goes in AppShell's `status`.

use gpui::{
    AnyElement, App, InteractiveElement, IntoElement, ParentElement, RenderOnce, Styled, Window,
    div,
};

use crate::components::look::{box_of, type_of};
use crate::theme::look::{self, State};
use crate::theme::{size, space};

#[derive(IntoElement, Default)]
pub struct StatusBar {
    start: Vec<AnyElement>,
    end: Vec<AnyElement>,
}

impl StatusBar {
    pub fn new() -> Self {
        Self::default()
    }

    /// What goes at the left, in order, such as the daemon's HoldControl `inline` and how many
    /// agents run.
    pub fn start(mut self, items: impl IntoIterator<Item = AnyElement>) -> Self {
        self.start.extend(items);
        self
    }

    /// What goes at the right, in order.
    pub fn end(mut self, items: impl IntoIterator<Item = AnyElement>) -> Self {
        self.end.extend(items);
        self
    }
}

impl RenderOnce for StatusBar {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let bar = look::get(cx, "StatusBar", "tm-statusbar", State::Rest);
        // `.tm-statusbar-side > * { flex: none; white-space: nowrap }`.
        let side = |items: Vec<AnyElement>| {
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_x(space::s6(cx))
                .gap_y(space::s1(cx))
                .min_w_0()
                .children(
                    items
                        .into_iter()
                        .map(|item| div().flex().flex_none().whitespace_nowrap().child(item)),
                )
        };
        box_of(type_of(div(), &bar), &bar)
            .debug_selector(|| "status-bar".to_string())
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap(space::s6(cx))
            .w_full()
            .min_h(size::row_side(cx))
            .child(side(self.start))
            .child(side(self.end))
    }
}
