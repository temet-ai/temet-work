//! ProblemCount: how many problems the page lists, as a small button after the page title that
//! opens and closes ProblemList. With every one cleared it is a quiet count of those, and with no
//! problem at all it draws nothing.

use std::rc::Rc;

use gpui::{App, FocusHandle, IntoElement, RenderOnce, Window, div};

use crate::components::controls::button::{Button, Size, Variant};
use crate::components::labels::icon::IconName;
use crate::composites::daemon::problem_list::count;
use crate::theme::Intent;

type OnToggle = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct ProblemCount {
    count: usize,
    cleared: usize,
    open: bool,
    focus: Option<FocusHandle>,
    on_toggle: Option<OnToggle>,
}

impl ProblemCount {
    pub fn new(count: usize) -> Self {
        Self {
            count,
            cleared: 0,
            open: false,
            focus: None,
            on_toggle: None,
        }
    }

    /// How many more are cleared and still reported.
    pub fn cleared(mut self, cleared: usize) -> Self {
        self.cleared = cleared;
        self
    }

    /// Whether the list is on show.
    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    /// The focus the button holds, so the keyboard reaches it and comes back to it from the list.
    pub fn focus(mut self, focus: &FocusHandle) -> Self {
        self.focus = Some(focus.clone());
        self
    }

    pub fn on_toggle(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for ProblemCount {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        if self.count == 0 && self.cleared == 0 {
            return div().into_any_element();
        }
        let (icon, tip) = if self.open {
            (IconName::Minus, "Hide problems")
        } else {
            (IconName::Plus, "Show problems")
        };
        let (variant, intent, text) = if self.count == 0 {
            let text = format!("{} cleared", count(self.cleared));
            (Variant::Minimal, Intent::None, text)
        } else {
            (Variant::Outlined, Intent::Danger, count(self.count))
        };
        let mut button = Button::new("problems-count")
            .variant(variant)
            .size(Size::Small)
            .intent(intent)
            .icon(icon)
            .text(text)
            .tooltip(tip);
        if let Some(focus) = &self.focus {
            button = button.track_focus(focus);
        }
        if let Some(handler) = self.on_toggle {
            button = button.on_click(move |_, window, cx| handler(window, cx));
        }
        button.into_any_element()
    }
}
