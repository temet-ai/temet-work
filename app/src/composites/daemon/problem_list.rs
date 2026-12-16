//! ProblemList: what is wrong now, as the daemon reports it, in a panel under the page head: one
//! row each with what it is about and what is wrong. The rows scroll in an area of their own. A
//! row or the head clears them, and the head shows the cleared ones or every project's.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Div, ElementId, InteractiveElement, IntoElement, ParentElement, RenderOnce,
    SharedString, StatefulInteractiveElement, Styled, Window, div,
};

use crate::components::controls::button::{Button, Size, Variant};
use crate::components::labels::heading::Heading;
use crate::components::labels::heading_title::HeadingTitle;
use crate::components::labels::icon::{Icon, IconName};
use crate::components::labels::text::{Text, TextRole};
use crate::components::lists::list_row::ListRow;
use crate::components::lists::reveal::reveal;
use crate::components::surfaces::cut_panel::CutPanel;
use crate::components::surfaces::head_row::{HeadRow, HeadRowKind};
use crate::theme::{Intent, size, space};

/// What a problem is about, which says whose pages list it.
#[derive(Clone, Debug, PartialEq)]
pub enum Scope {
    /// One project, or one area, by its id.
    Project(SharedString),
    /// The daemon, a machine or an account: every project.
    Machine,
    /// One thing whose project the daemon does not say, such as a worktree.
    Unplaced,
}

/// One thing that is wrong now, as the daemon reports it.
#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    /// What it is about, such as "errored: author-4".
    pub name: SharedString,
    /// What is wrong, such as "author-4 stopped on an error: usage limit reached".
    pub text: SharedString,
    pub scope: Scope,
    /// Which report of it this is, as the page counts them: one that went away and came back, or
    /// whose text changed, has another.
    pub report: u64,
}

type OnPress = Rc<dyn Fn(&mut Window, &mut App)>;
type OnClear = Rc<dyn Fn(&[u64], &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct ProblemList {
    problems: Vec<Problem>,
    cleared: Vec<Problem>,
    cleared_open: bool,
    of: Option<SharedString>,
    all: usize,
    on_clear: Option<OnClear>,
    on_cleared: Option<OnPress>,
    on_all: Option<OnPress>,
    on_close: Option<OnPress>,
}

impl ProblemList {
    /// The problems, in the daemon's order.
    pub fn new(problems: Vec<Problem>) -> Self {
        Self {
            problems,
            cleared: Vec::new(),
            cleared_open: false,
            of: None,
            all: 0,
            on_clear: None,
            on_cleared: None,
            on_all: None,
            on_close: None,
        }
    }

    /// Whose problems these are, beside the title; without it, every project's.
    pub fn of(mut self, of: Option<SharedString>) -> Self {
        self.of = of;
        self
    }

    /// What clears problems, called with the reports drawn: one from its row, shown under the
    /// pointer, or each of `problems` from the head.
    pub fn on_clear(mut self, clear: impl Fn(&[u64], &mut Window, &mut App) + 'static) -> Self {
        self.on_clear = Some(Rc::new(clear));
        self
    }

    /// The problems cleared and still reported, whether their rows are `open` under the others,
    /// and what shows or hides them.
    pub fn cleared(
        mut self,
        cleared: Vec<Problem>,
        open: bool,
        toggle: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.cleared = cleared;
        self.cleared_open = open;
        self.on_cleared = Some(Rc::new(toggle));
        self
    }

    /// How many problems every project has together, and what shows them. The button is drawn
    /// only when that is more than this list has.
    pub fn all(mut self, all: usize, show: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.all = all;
        self.on_all = Some(Rc::new(show));
        self
    }

    pub fn on_close(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(handler));
        self
    }
}

/// "1 problem" or "3 problems".
pub fn count(n: usize) -> String {
    if n == 1 {
        "1 problem".into()
    } else {
        format!("{n} problems")
    }
}

/// The row of `problem`, with `end` at its right.
fn row(problem: Problem, cleared: bool, end: Option<AnyElement>) -> Div {
    let selector = format!("problem-{}", problem.name);
    let name = Text::new(TextRole::Code).child(problem.name);
    let mut row = if cleared {
        ListRow::new(Text::new(TextRole::Muted).child(name))
    } else {
        ListRow::new(name)
    }
    .meta(problem.text)
    .inset(true);
    if let Some(end) = end {
        row = row.end(end);
    }
    div().debug_selector(|| selector).child(row)
}

impl RenderOnce for ProblemList {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let shown = self.problems.len();
        let cleared = self.cleared.len();
        if shown == 0 && (cleared == 0 || !self.cleared_open) {
            return div().hidden().into_any_element();
        }
        let title = if shown == 0 {
            HeadingTitle::new().child("Cleared problems")
        } else {
            HeadingTitle::new()
                .child(Icon::new(IconName::CrossCircle).intent(Intent::Danger))
                .child("Problems")
        };
        let whose = self.of.clone().unwrap_or_else(|| "every project".into());
        let mut heading = Heading::new(title);
        if let Some(of) = self.of {
            heading = heading.note(of);
        }
        let small = |id: ElementId| Button::new(id).variant(Variant::Minimal).size(Size::Small);
        let button = |id: &'static str, press: OnPress| {
            small(id.into()).on_click(move |_, window, cx| press(window, cx))
        };
        let reports: Vec<u64> = self.problems.iter().map(|p| p.report).collect();
        let clear_all = self.on_clear.clone().filter(|_| shown > 1).map(|clear| {
            let newest = reports.iter().copied().max().unwrap_or_default();
            div().debug_selector(|| "problems-clear-all".into()).child(
                small(("problems-clear-all", newest).into())
                    .text(format!("Clear all {shown}"))
                    .tooltip(format!("Clear the {shown} problems of {whose}"))
                    .on_click(move |_, window, cx| clear(&reports, window, cx)),
            )
        });
        let toggle = self
            .on_cleared
            .filter(|_| shown > 0 && cleared > 0)
            .map(|press| {
                let verb = if self.cleared_open { "Hide" } else { "Show" };
                button("problems-cleared", press).text(format!("{verb} {cleared} cleared"))
            });
        let all = self
            .on_all
            .filter(|_| self.all > shown)
            .map(|press| button("problems-all", press).text(format!("Show all {}", self.all)));
        let close = self.on_close.map(|press| {
            button("problems-close", press)
                .icon(IconName::Cross)
                .tooltip("Close")
        });
        let on_clear = self.on_clear;
        let rows = self.problems.into_iter().map(|p| {
            let clear = on_clear.clone().map(|clear| {
                let report = p.report;
                let selector = format!("clear-{}", p.name);
                reveal(
                    small(("problem-clear", report).into())
                        .text("Clear")
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            clear(&[report], window, cx);
                        }),
                )
                .debug_selector(|| selector)
                .into_any_element()
            });
            row(p, false, clear)
        });
        let cleared_rows = self
            .cleared_open
            .then_some(self.cleared)
            .into_iter()
            .flatten()
            .map(|p| row(p, true, None));
        CutPanel::new()
            .child(
                HeadRow::new(HeadRowKind::Panel).child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_start()
                        .justify_between()
                        .gap(space::s4(cx))
                        .child(heading)
                        .child(
                            div()
                                .flex()
                                .flex_none()
                                .mt(-space::s1(cx))
                                .items_center()
                                .gap(space::s2(cx))
                                .children(clear_all)
                                .children(toggle)
                                .children(all)
                                .children(close),
                        ),
                ),
            )
            .child(
                div()
                    .id("problems-list")
                    .debug_selector(|| "problems-list".into())
                    .max_h(size::problem_rows_max(cx))
                    .overflow_y_scroll()
                    .children(rows)
                    .children((self.cleared_open && shown > 0 && cleared > 0).then(|| {
                        ListRow::new(Text::new(TextRole::Label).child("Cleared")).inset(true)
                    }))
                    .children(cleared_rows),
            )
            .into_any_element()
    }
}
