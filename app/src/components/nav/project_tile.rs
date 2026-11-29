//! ProjectTile (`.tm-sidenav-tile`, SideNav): a project's square tile in its colour, with its
//! logo or its letters in white, on its heading and on the rail.

use gpui::{App, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window, div};

use crate::components::labels::icon::{Icon, IconName};
use crate::components::nav::project_colour::ProjectColour;
use crate::theme::{colour, shape, size, text};

#[derive(IntoElement)]
pub struct ProjectTile {
    colour: ProjectColour,
    icon: Option<IconName>,
    text: SharedString,
}

impl ProjectTile {
    /// A tile in `colour` showing `text`, the letters no other project's tile has.
    pub fn new(colour: ProjectColour, text: impl Into<SharedString>) -> Self {
        Self {
            colour,
            icon: None,
            text: text.into(),
        }
    }

    /// The project's own logo, in place of its letters.
    pub fn icon(mut self, icon: Option<IconName>) -> Self {
        self.icon = icon;
        self
    }
}

impl RenderOnce for ProjectTile {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let ink = colour::project_ink(cx);
        let tiny = text::tiny(cx);
        // `line-height: 1`: one line as tall as the letters' size.
        let tile = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(size::project_tile(cx))
            .overflow_hidden()
            .rounded(shape::nav_radii(cx).2)
            .bg(colour::project(cx, self.colour.number()))
            .text_color(ink)
            .text_size(tiny)
            .font_weight(text::bold_weight(cx))
            .line_height(tiny);
        match self.icon {
            Some(icon) => tile.child(Icon::new(icon).color(ink).standard_at(size::small_icon(cx))),
            None => tile.child(self.text),
        }
    }
}
