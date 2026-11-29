//! The body of a side pane under its head: padded, the area the user scrolls.

use gpui::{
    AnyElement, App, Div, ElementId, InteractiveElement, Interactivity, IntoElement, ParentElement,
    RenderOnce, Stateful, StatefulInteractiveElement, StyleRefinement, Styled, Window, div,
};

use crate::components::look::{padded, under};
use crate::theme::look::{self, State};

#[derive(IntoElement)]
pub struct PaneBody {
    base: Stateful<Div>,
}

impl PaneBody {
    /// `id` is its identity in the window, which keeps its scroll.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self { base: div().id(id) }
    }
}

impl ParentElement for PaneBody {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.base.extend(elements);
    }
}

impl Styled for PaneBody {
    fn style(&mut self) -> &mut StyleRefinement {
        self.base.style()
    }
}

impl InteractiveElement for PaneBody {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.base.interactivity()
    }
}

impl StatefulInteractiveElement for PaneBody {}

impl RenderOnce for PaneBody {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let body = look::get(
            cx,
            "IssuePane",
            "tm-issue-pane tm-issue-scroll tm-issue-stack",
            State::Rest,
        );
        under(self.base, |el| padded(el, &body))
    }
}
