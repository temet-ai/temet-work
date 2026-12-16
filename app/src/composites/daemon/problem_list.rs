//! ProblemList: what is wrong now, as the daemon reports it, in a panel under the page head: one
//! row each with what it is about and what is wrong. The rows scroll in an area of their own,
//! and the head closes the list or shows the problems of every project.

use std::rc::Rc;

use gpui::{
    App, InteractiveElement, IntoElement, ParentElement, RenderOnce, SharedString,
    StatefulInteractiveElement, Styled, Window, div,
};

use crate::components::controls::button::{Button, Size, Variant};
use crate::components::labels::heading::Heading;
use crate::components::labels::heading_title::HeadingTitle;
use crate::components::labels::icon::{Icon, IconName};
use crate::components::labels::text::{Text, TextRole};
use crate::components::lists::list_row::ListRow;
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
}

type OnPress = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct ProblemList {
    problems: Vec<Problem>,
    of: Option<SharedString>,
    all: usize,
    on_all: Option<OnPress>,
    on_close: Option<OnPress>,
}

impl ProblemList {
    /// The problems, in the daemon's order.
    pub fn new(problems: Vec<Problem>) -> Self {
        Self {
            problems,
            of: None,
            all: 0,
            on_all: None,
            on_close: None,
        }
    }

    /// Whose problems these are, beside the title; without it, every project's.
    pub fn of(mut self, of: Option<SharedString>) -> Self {
        self.of = of;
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

impl RenderOnce for ProblemList {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        if self.problems.is_empty() {
            return div().hidden().into_any_element();
        }
        let title = HeadingTitle::new()
            .child(Icon::new(IconName::CrossCircle).intent(Intent::Danger))
            .child("Problems");
        let mut heading = Heading::new(title);
        if let Some(of) = self.of {
            heading = heading.note(of);
        }
        let shown = self.problems.len();
        let button = |id: &'static str, press: OnPress| {
            Button::new(id)
                .variant(Variant::Minimal)
                .size(Size::Small)
                .on_click(move |_, window, cx| press(window, cx))
        };
        let all = self
            .on_all
            .filter(|_| self.all > shown)
            .map(|press| button("problems-all", press).text(format!("Show all {}", self.all)));
        let close = self.on_close.map(|press| {
            button("problems-close", press)
                .icon(IconName::Cross)
                .tooltip("Close")
        });
        let rows = self.problems.into_iter().map(|p| {
            let selector = format!("problem-{}", p.name);
            div().debug_selector(|| selector).child(
                ListRow::new(Text::new(TextRole::Code).child(p.name))
                    .meta(p.text)
                    .inset(true),
            )
        });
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
                    .children(rows),
            )
            .into_any_element()
    }
}
