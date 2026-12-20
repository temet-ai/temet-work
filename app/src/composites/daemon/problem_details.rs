//! ProblemDetails: one problem whole, over the page: what it is about and what is wrong as the
//! daemon wrote them, Copy, and a button that opens the issue or project it is about, if any.

use std::rc::Rc;

use gpui::{
    App, InteractiveElement, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window,
    div,
};

use crate::components::controls::button::{Button, Variant};
use crate::components::labels::copy_text::copy_text;
use crate::components::labels::text::{Text, TextRole};
use crate::components::overlays::dialog::Dialog;
use crate::composites::daemon::problem_list::{OnPress, Problem, Target, stop};
use crate::theme::{Intent, space};

#[derive(IntoElement)]
pub struct ProblemDetails {
    problem: Problem,
    gone: Option<SharedString>,
    copied: bool,
    open: Option<(&'static str, OnPress)>,
    on_copy: Option<OnPress>,
    on_close: Option<OnPress>,
}

impl ProblemDetails {
    pub fn new(problem: Problem) -> Self {
        Self {
            problem,
            gone: None,
            copied: false,
            open: None,
            on_copy: None,
            on_close: None,
        }
    }

    /// The issue it is about, when no project lists that issue any more.
    pub fn gone(mut self, issue: Option<SharedString>) -> Self {
        self.gone = issue;
        self
    }

    /// Whether Copy has copied it.
    pub fn copied(mut self, copied: bool) -> Self {
        self.copied = copied;
        self
    }

    /// What opens `target`. Without a target there is no such button.
    pub fn on_open(
        mut self,
        target: Option<&Target>,
        handler: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.open = target.map(|target| {
            let text = match target {
                Target::Issue { .. } => "Open issue",
                Target::Project(_) => "Open project",
            };
            (text, Rc::new(handler) as OnPress)
        });
        self
    }

    pub fn on_copy(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_copy = Some(Rc::new(handler));
        self
    }

    pub fn on_close(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for ProblemDetails {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let mut button = |id: &'static str, text: &'static str, press: OnPress| {
            Button::new(id)
                .text(text)
                .track_focus(&stop(id, window, cx))
                .on_click(move |_, window, cx| press(window, cx))
        };
        let copy = self.on_copy.map(|press| {
            let text = if self.copied { "Copied" } else { "Copy" };
            button("problem-copy", text, press).variant(Variant::Outlined)
        });
        let open = self
            .open
            .map(|(text, press)| button("problem-open", text, press).intent(Intent::Primary));
        let mut dialog = Dialog::new("problem-details")
            .is_open(true)
            .title("Problem")
            .wide(true)
            .actions(
                copy.into_iter()
                    .chain(open)
                    .map(IntoElement::into_any_element)
                    .collect(),
            )
            .child(
                div()
                    .debug_selector(|| "problem-diagnostic".into())
                    .flex()
                    .flex_col()
                    .gap(space::s4(cx))
                    .child(
                        Text::new(TextRole::Code)
                            .child(copy_text("problem-text", self.problem.diagnostic())),
                    )
                    .children(self.gone.map(|issue| {
                        Text::new(TextRole::Muted).child(format!("{issue} is closed or not listed"))
                    })),
            );
        if let Some(close) = self.on_close {
            dialog = dialog.on_close(move |window, cx| close(window, cx));
        }
        dialog
    }
}
