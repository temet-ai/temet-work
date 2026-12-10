//! ToggleGroup: a wrapping row of small buttons, each one choice that is on or off, such as the
//! projects a group takes. The chosen ones are filled in the accent.

use std::rc::Rc;

use gpui::{
    App, ElementId, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window, div,
};

use crate::components::controls::button::{Button, Size, Variant};
use crate::components::labels::text::{Text, TextRole};
use crate::theme::{Intent, space};

type OnToggle = Rc<dyn Fn(&SharedString, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct ToggleGroup {
    id: SharedString,
    options: Vec<SharedString>,
    chosen: Vec<SharedString>,
    empty: Option<SharedString>,
    on_toggle: Option<OnToggle>,
}

impl ToggleGroup {
    /// A group named `id` of the choices in `options`; each button's id is `id-OPTION`.
    pub fn new(id: impl Into<SharedString>, options: Vec<SharedString>) -> Self {
        Self {
            id: id.into(),
            options,
            chosen: Vec::new(),
            empty: None,
            on_toggle: None,
        }
    }

    /// The choices that are on.
    pub fn chosen(mut self, chosen: Vec<SharedString>) -> Self {
        self.chosen = chosen;
        self
    }

    /// The muted text in place of the buttons when there is no option.
    pub fn empty(mut self, empty: impl Into<SharedString>) -> Self {
        self.empty = Some(empty.into());
        self
    }

    /// Called with an option's value when its button is pressed.
    pub fn on_toggle(
        mut self,
        handler: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_toggle = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for ToggleGroup {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        if self.options.is_empty() {
            return div()
                .children(self.empty.map(|e| Text::new(TextRole::Muted).child(e)))
                .into_any_element();
        }
        let buttons = self.options.into_iter().map(|option| {
            let on = self.chosen.contains(&option);
            let mut button = Button::new(ElementId::Name(format!("{}-{option}", self.id).into()))
                .size(Size::Small)
                .text(option.clone());
            button = if on {
                button.variant(Variant::Solid).intent(Intent::Primary)
            } else {
                button.variant(Variant::Outlined).quiet_edge(true)
            };
            if let Some(handler) = self.on_toggle.clone() {
                button = button.on_click(move |_, window, cx| handler(&option, window, cx));
            }
            button
        });
        div()
            .flex()
            .flex_wrap()
            .gap(space::s1(cx))
            .children(buttons)
            .into_any_element()
    }
}
