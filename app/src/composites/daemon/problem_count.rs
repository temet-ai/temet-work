//! ProblemCount: how many problems the page lists, as a small button after the page title that
//! opens and closes ProblemList. It draws nothing when there is no problem.

use std::rc::Rc;

use gpui::{App, IntoElement, RenderOnce, Window, div};

use crate::components::controls::button::{Button, Size, Variant};
use crate::components::labels::icon::IconName;
use crate::composites::daemon::problem_list::count;
use crate::theme::Intent;

type OnToggle = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct ProblemCount {
    count: usize,
    open: bool,
    on_toggle: Option<OnToggle>,
}

impl ProblemCount {
    pub fn new(count: usize) -> Self {
        Self {
            count,
            open: false,
            on_toggle: None,
        }
    }

    /// Whether the list is on show.
    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    pub fn on_toggle(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for ProblemCount {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        if self.count == 0 {
            return div().into_any_element();
        }
        let (icon, tip) = if self.open {
            (IconName::Minus, "Hide problems")
        } else {
            (IconName::Plus, "Show problems")
        };
        let mut button = Button::new("problems-count")
            .variant(Variant::Outlined)
            .size(Size::Small)
            .intent(Intent::Danger)
            .icon(icon)
            .text(count(self.count))
            .tooltip(tip);
        if let Some(handler) = self.on_toggle {
            button = button.on_click(move |_, window, cx| handler(window, cx));
        }
        button.into_any_element()
    }
}
