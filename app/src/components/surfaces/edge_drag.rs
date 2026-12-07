//! What a drag of the left column's edge carries and draws while it moves: nothing.

use gpui::{Context, Empty, IntoElement, Render, Window};

/// What a drag of the left column's edge carries, and draws while it moves: nothing; where the
/// press started is in AppShell's `EdgePress`.
#[derive(Clone)]
pub(crate) struct EdgeDrag;

impl Render for EdgeDrag {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}
