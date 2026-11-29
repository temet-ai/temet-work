//! GroupHead (`.tm-sidenav-group-head`, SideNav): a group's name in capitals in its project's
//! colour, in the code face, and its note, such as the milestones it takes; with agents under
//! it, the top of the bracket that joins them.

use gpui::{App, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window, div};

use crate::components::nav::bracket::{Bracket, Piece};
use crate::components::nav::nav_note::NavNote;
use crate::components::nav::project_colour::ProjectColour;
use crate::theme::{colour, size, space, text};

/// `.tm-sidenav-group-name`: `color-mix(in srgb, var(--tm-project) 70%,
/// var(--bp-typography-color-default-rest))`.
const NAME_SHARE: f32 = 70.;

#[derive(IntoElement)]
pub struct GroupHead {
    name: SharedString,
    note: Option<SharedString>,
    colour: ProjectColour,
    linked: bool,
}

impl GroupHead {
    pub fn new(name: impl Into<SharedString>, colour: ProjectColour) -> Self {
        Self {
            name: name.into(),
            note: None,
            colour,
            linked: false,
        }
    }

    pub fn note(mut self, note: Option<SharedString>) -> Self {
        self.note = note;
        self
    }

    /// The group has agents under it: the bracket starts here.
    pub fn linked(mut self, linked: bool) -> Self {
        self.linked = linked;
        self
    }
}

impl RenderOnce for GroupHead {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        div()
            .relative()
            .flex()
            .flex_wrap()
            .items_baseline()
            .gap_x(space::s3(cx))
            .min_w_0()
            .pt(space::s1(cx))
            .pr(space::s4(cx))
            .pl(size::nav_indent(cx))
            .line_height(size::nav_line(cx))
            .child(
                div()
                    .min_w_0()
                    .text_color(colour::project_on_text(
                        cx,
                        self.colour.number(),
                        NAME_SHARE,
                    ))
                    .font_family(text::code_family(cx))
                    .text_size(text::tiny(cx))
                    .child(self.name.to_uppercase()),
            )
            .children(self.note.map(|n| NavNote::new(n).tiny(true)))
            .children(self.linked.then(|| Bracket::new(Piece::First, self.colour)))
    }
}
