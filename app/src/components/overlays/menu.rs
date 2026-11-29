//! Menu, MenuItem and MenuDivider (`blueprint-menu`): a list of actions on the raised surface,
//! each item with its icon, its text and an optional muted label at the right, and an item with items of its own opening them as a submenu
//! beside it, with a caret at its end, as Blueprint's `<MenuItem>` with children does. A divider
//! is a rule between groups of items.
//!
//! No look was measured for a menu, so it follows Blueprint's rules with the theme's roles: the
//! menu on the raised surface (`--tm-surface-raised`, which menus take) in the text colour, an
//! item's icon and caret muted, an item under the pointer on the hover surface. A submenu opens on
//! a click on its item, and to the item's left: IssueActions sits in the pane at the window's
//! right edge, where Blueprint's popover turns a submenu that has no room on the right to the
//! left. It stays open until its item is clicked again or the menu closes.

use gpui::{AnyElement, App, IntoElement, ParentElement, RenderOnce, Styled, Window, div};

use crate::components::overlays::menu_divider::MenuDivider;
use crate::components::overlays::menu_item::MenuItem;
use crate::theme::look::{self, State};
use crate::theme::{colour, shape, size, text};

/// A menu: its items and dividers, in order.
#[derive(IntoElement, Default)]
pub struct Menu {
    items: Vec<AnyElement>,
}

impl Menu {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn child(mut self, item: MenuItem) -> Self {
        self.items.push(item.into_any_element());
        self
    }

    pub fn children(mut self, items: impl IntoIterator<Item = MenuItem>) -> Self {
        self.items
            .extend(items.into_iter().map(IntoElement::into_any_element));
        self
    }

    /// A rule after the items so far, before the next group.
    pub fn divider(mut self) -> Self {
        self.items.push(MenuDivider.into_any_element());
        self
    }
}

/// The menu's box: the raised surface, padded, with the theme's overlay edge, as Blueprint draws
/// a menu in a popover; the edge is the one measured on the Dialog, as the Toast's is.
pub(crate) fn menu_box(cx: &App) -> gpui::Div {
    let edge = look::get(cx, "Dialog", "dialog: default", State::Rest).shadow;
    div()
        .flex()
        .flex_col()
        .min_w(size::menu_width(cx))
        .p(size::menu_pad(cx))
        .bg(colour::raised(cx))
        .text_color(colour::text(cx))
        .text_size(text::body(cx))
        .rounded(shape::radius(cx))
        .shadow(edge)
}

impl RenderOnce for Menu {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        menu_box(cx).children(self.items)
    }
}
