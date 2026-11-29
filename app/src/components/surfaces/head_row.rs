//! The head row of a panel, a pane or a set of columns: the space around what heads them, and
//! for a pane the quiet rule under it. The user lays out what is in it.

use gpui::{
    AnyElement, App, Div, InteractiveElement, Interactivity, IntoElement, ParentElement,
    RenderOnce, StyleRefinement, Styled, Window, div,
};

use crate::components::look::{box_of, padded, type_of, under};
use crate::theme::look::{self, State};

/// Where the head row sits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeadRowKind {
    /// Over a panel's rows, such as NeedsYou's heading or ProblemList's.
    Panel,
    /// At the top of a side pane, with a quiet rule under it: the issue's title, key and buttons.
    Pane,
    /// Over columns of fields, with their names muted and small, such as "Done when" and "Proven
    /// by" over RefineDialog's checks.
    Columns,
}

#[derive(IntoElement)]
pub struct HeadRow {
    kind: HeadRowKind,
    base: Div,
}

impl HeadRow {
    pub fn new(kind: HeadRowKind) -> Self {
        Self { kind, base: div() }
    }
}

impl ParentElement for HeadRow {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.base.extend(elements);
    }
}

impl Styled for HeadRow {
    fn style(&mut self) -> &mut StyleRefinement {
        self.base.style()
    }
}

impl InteractiveElement for HeadRow {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.base.interactivity()
    }
}

impl RenderOnce for HeadRow {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let rest = State::Rest;
        let kind = self.kind;
        under(self.base, |el| match kind {
            HeadRowKind::Panel => padded(
                el,
                &look::get(cx, "NeedsYou", "tm-cut-body tm-needs-head", rest),
            ),
            HeadRowKind::Pane => box_of(
                el,
                &look::get(cx, "IssuePane", "tm-issue-head tm-issue-pane", rest),
            ),
            HeadRowKind::Columns => {
                let head = look::get(
                    cx,
                    "RefineDialog",
                    ".tm-refine [class*='tm-']: tm-refine-checks tm-refine-head",
                    rest,
                );
                padded(type_of(el, &head), &head)
            }
        })
    }
}
