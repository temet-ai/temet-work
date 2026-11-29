//! A rule between groups of a menu's items.

use gpui::{App, IntoElement, RenderOnce, Styled, Window, div};

use crate::theme::{colour, shape, size};

/// A rule between groups of items: `.bp6-menu-divider { border-top: 1px solid; margin:
/// var(--bp-surface-spacing) calc(var(--bp-surface-spacing) * -1) }`, in the panel edge.
#[derive(IntoElement)]
pub struct MenuDivider;

impl RenderOnce for MenuDivider {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let pad = size::menu_pad(cx);
        div()
            .border_t(shape::border(cx))
            .border_color(colour::edge(cx))
            .my(pad)
            .mx(-pad)
    }
}
