//! What follows the pointer while an agent's row is dragged onto a card: the agent's name on the
//! raised surface.

use gpui::{Context, IntoElement, ParentElement, Render, SharedString, Styled, Window, div};

use crate::components::look::{box_of, type_of};
use crate::theme::colour;
use crate::theme::look::{self, State};

/// What follows the pointer while an agent's row is dragged onto a card: the agent's name in its
/// row's look on the raised surface, as a browser draws the dragged row.
pub struct DragGhost {
    text: SharedString,
}

impl DragGhost {
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self { text: text.into() }
    }
}

impl Render for DragGhost {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let row = look::get(
            cx,
            "SideNav",
            "tm-sidenav-agent tm-sidenav-group",
            State::Rest,
        );
        box_of(type_of(div(), &row), &row)
            .bg(colour::raised(cx))
            .child(self.text.clone())
    }
}
