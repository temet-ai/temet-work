//! An issue's card as it follows the pointer while dragged: its key and title.

use gpui::{Context, IntoElement, ParentElement, Render, SharedString, Styled, Window, div};

use crate::composites::issues::issue_card::IssueCard;
use crate::theme::size;

/// The card as it follows the pointer while dragged: its key and title.
pub(crate) struct DraggedCard {
    pub(crate) key: SharedString,
    pub(crate) title: SharedString,
}

impl Render for DraggedCard {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .w(size::board_col_min(cx))
            .child(IssueCard::new(self.key.clone(), self.title.clone()))
    }
}
