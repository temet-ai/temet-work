//! One fact about a page's subject on one line: an optional icon and the label, muted, then the
//! value, such as "Issues ankh-morpork/watch".

use gpui::{
    AnyElement, App, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window, div,
};

use crate::components::labels::icon::{Icon, IconName};
use crate::components::look::type_of;
use crate::theme::look::{self, State};
use crate::theme::space;

#[derive(IntoElement)]
pub struct Fact {
    icon: Option<IconName>,
    label: SharedString,
    value: AnyElement,
}

impl Fact {
    pub fn new(label: impl Into<SharedString>, value: impl IntoElement) -> Self {
        Self {
            icon: None,
            label: label.into(),
            value: value.into_any_element(),
        }
    }

    /// The icon before the label, in the label's colour.
    pub fn icon(mut self, icon: Option<IconName>) -> Self {
        self.icon = icon;
        self
    }
}

impl RenderOnce for Fact {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let label = look::get(
            cx,
            "PageHeader",
            "tm-pagehead-fact tm-pagehead-muted",
            State::Rest,
        );
        div()
            .flex()
            .items_center()
            .gap(space::s3(cx))
            .min_w_0()
            .children(
                self.icon
                    .map(|icon| div().flex().text_color(label.text).child(Icon::new(icon))),
            )
            .child(type_of(div(), &label).child(self.label))
            .child(div().child(self.value))
    }
}
