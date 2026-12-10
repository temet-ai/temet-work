//! CheckRow: one line of a filter panel: a 14 px checkbox in the colour of what it filters, its
//! name and its count. Under the pointer the count gives way to "only", which keeps this one
//! alone, or to "all" when it is the last one left.

use std::rc::Rc;

use gpui::{
    App, ClickEvent, ElementId, InteractiveElement, IntoElement, ParentElement, RenderOnce,
    SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};

use crate::components::labels::icon::{Icon, IconName};
use crate::components::look::code;
use crate::theme::{Hue, colour, text};

/// The colour of a checkbox.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tint {
    /// The colour that asks for a person.
    Attention,
    /// A stage's colour.
    Hue(Hue),
    /// No colour of its own.
    Muted,
}

type OnPress = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct CheckRow {
    id: SharedString,
    label: SharedString,
    count: usize,
    checked: bool,
    tint: Tint,
    only: &'static str,
    on_toggle: Option<OnPress>,
    on_only: Option<OnPress>,
}

impl CheckRow {
    /// A row named `label`, under `id`, with `count` things behind it.
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>, count: usize) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            count,
            checked: true,
            tint: Tint::Muted,
            only: "only",
            on_toggle: None,
            on_only: None,
        }
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    pub fn tint(mut self, tint: Tint) -> Self {
        self.tint = tint;
        self
    }

    /// What the pointer shows in place of the count: "only", or "all" on the last one shown.
    pub fn only_word(mut self, word: &'static str) -> Self {
        self.only = word;
        self
    }

    pub fn on_toggle(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_toggle = Some(Rc::new(handler));
        self
    }

    pub fn on_only(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_only = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for CheckRow {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let tint = match self.tint {
            Tint::Attention => colour::attention(cx),
            Tint::Hue(hue) => colour::hue(cx, hue),
            Tint::Muted => colour::muted(cx),
        };
        let group = SharedString::from(format!("check-{}", self.id));
        let mut boxed = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(14.))
            .rounded(px(2.))
            .border(px(1.5))
            .border_color(tint);
        if self.checked {
            boxed = boxed
                .bg(tint)
                .child(Icon::new(IconName::Tick).color(colour::on_fill(tint)));
        }
        let mut only = code(div(), cx)
            .flex_none()
            .text_size(text::small(cx))
            .text_color(colour::muted(cx))
            .hidden()
            .group_hover(group.clone(), |s| s.flex())
            .id(ElementId::Name(format!("only-{}", self.id).into()))
            .debug_selector({
                let id = self.id.clone();
                move || format!("only-{id}")
            })
            .child(self.only);
        if let Some(handler) = self.on_only {
            only = only.on_click(move |event, window, cx| {
                cx.stop_propagation();
                handler(event, window, cx)
            });
        }
        let count = code(div(), cx)
            .flex_none()
            .text_size(text::small(cx))
            .text_color(colour::muted(cx))
            .group_hover(group.clone(), |s| s.hidden())
            .child(self.count.to_string());
        let hover = colour::hover(cx);
        let mut row = div()
            .id(ElementId::Name(format!("check-{}", self.id).into()))
            .debug_selector({
                let id = self.id.clone();
                move || format!("check-{id}")
            })
            .group(group)
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(8.))
            .h(px(28.))
            .w_full()
            .text_size(text::body(cx))
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .child(boxed)
            .child(div().flex_1().min_w_0().child(self.label))
            .child(count)
            .child(only);
        if let Some(handler) = self.on_toggle {
            row = row.on_click(move |event, window, cx| handler(event, window, cx));
        }
        row
    }
}
