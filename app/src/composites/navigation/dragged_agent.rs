//! An agent's row as it follows the pointer while dragged: its role as a tag.

use gpui::{Context, IntoElement, Render, SharedString, Window};

use crate::components::labels::Tag;

/// An agent row as it follows the pointer while dragged: the agent's role as a tag.
pub(crate) struct DraggedAgent {
    pub(crate) role: SharedString,
}

impl Render for DraggedAgent {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        Tag::new(self.role.clone())
    }
}
