//! WaitingCount (`.tm-sidenav-waiting`, SideNav): the Notifications icon and how many things wait
//! on the person, in the attention colour, with "N waiting on you" on hover.

use gpui::{App, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window, div};

use crate::components::labels::icon::{Icon, IconName};
use crate::components::overlays::tooltip::{Placement, Tooltip};
use crate::theme::{colour, size, space, text};

#[derive(IntoElement)]
pub struct WaitingCount {
    id: SharedString,
    count: usize,
}

impl WaitingCount {
    /// `count` things waiting, under the tooltip named `id` in the window.
    pub fn new(id: impl Into<SharedString>, count: usize) -> Self {
        Self {
            id: id.into(),
            count,
        }
    }
}

/// "2 waiting on you".
pub fn waiting_label(n: usize) -> String {
    format!("{n} waiting on you")
}

impl RenderOnce for WaitingCount {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        Tooltip::new(self.id, waiting_label(self.count))
            .compact(true)
            .placement(Placement::Right)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(space::s1(cx))
                    .text_color(colour::attention(cx))
                    .text_size(text::small(cx))
                    .child(Icon::new(IconName::Notifications).standard_at(size::small_icon(cx)))
                    .child(self.count.to_string()),
            )
    }
}
