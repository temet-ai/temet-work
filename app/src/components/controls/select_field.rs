//! SelectField: a text field with a menu of offered values.

use super::button::{Button, Size as ButtonSize, Variant};
use super::input_group::{InputGroup, Size};
use crate::components::labels::icon::IconName;
use crate::components::overlays::{menu::Menu, menu_item::MenuItem, popover::Popover};
use gpui::{App, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window, div};
use std::rc::Rc;

type Change = Rc<dyn Fn(&str, bool, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct SelectField {
    id: SharedString,
    value: String,
    options: Vec<String>,
    change: Change,
}

impl SelectField {
    pub fn new(
        id: impl Into<SharedString>,
        value: String,
        options: Vec<String>,
        change: impl Fn(&str, bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            value,
            options,
            change: Rc::new(change),
        }
    }
}

impl RenderOnce for SelectField {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(
            SharedString::from(format!("{}-open", self.id)),
            cx,
            |_, _| false,
        );
        let open = *state.read(cx);
        let toggle = state.clone();
        let change = self.change.clone();
        let input = InputGroup::new(self.id.clone())
            .value(self.value.clone())
            .size(Size::Small)
            .fill(true)
            .on_change(move |v, window, cx| change(v, true, window, cx));
        let menu = Menu::new().children(self.options.iter().enumerate().map(|(n, value)| {
            let change = self.change.clone();
            let state = state.clone();
            let value = value.clone();
            MenuItem::new(
                format!("{}-choice-{n}", self.id),
                if value.is_empty() {
                    "default".into()
                } else {
                    value.clone()
                },
            )
            .active(value == self.value)
            .on_click(move |_, window, cx| {
                state.update(cx, |s, cx| {
                    *s = false;
                    cx.notify();
                });
                change(&value, false, window, cx);
            })
        }));
        div()
            .flex()
            .w_full()
            .min_w_0()
            .child(div().flex_1().min_w_0().child(input))
            .children((!self.options.is_empty()).then(|| {
                Popover::new(SharedString::from(format!("{}-choices", self.id)))
                    .is_open(open)
                    .child(
                        Button::new(SharedString::from(format!("{}-pick", self.id)))
                            .icon(IconName::CaretRight)
                            .size(ButtonSize::Small)
                            .variant(Variant::Minimal)
                            .tooltip("Choose"),
                    )
                    .content(menu)
                    .on_interaction(move |open, _, cx| {
                        toggle.update(cx, |s, cx| {
                            *s = open;
                            cx.notify();
                        })
                    })
            }))
    }
}
