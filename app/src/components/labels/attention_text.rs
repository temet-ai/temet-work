//! AttentionText: text in the attention colour, such as "Overturn before merge". Colour on the
//! text only, never a fill behind it. The user sets only its layout.

use gpui::{
    AnyElement, App, Div, IntoElement, ParentElement, RenderOnce, StyleRefinement, Styled, Window,
    div,
};

use crate::components::class::{Class, apply};
use crate::components::look::under;
use crate::theme::colour;

#[derive(IntoElement)]
pub struct AttentionText {
    class_name: Option<Class>,
    base: Div,
}

impl AttentionText {
    pub fn new() -> Self {
        Self {
            class_name: None,
            base: div(),
        }
    }

    /// A class SideNav puts on its own markup, such as `SidenavWaiting`.
    pub fn class_name(mut self, class: Class) -> Self {
        self.class_name = Some(class);
        self
    }
}

impl Default for AttentionText {
    fn default() -> Self {
        Self::new()
    }
}

impl ParentElement for AttentionText {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.base.extend(elements);
    }
}

impl Styled for AttentionText {
    fn style(&mut self) -> &mut StyleRefinement {
        self.base.style()
    }
}

impl RenderOnce for AttentionText {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let class = self.class_name;
        under(self.base, |el| {
            // The theme's attention role.
            let el = el.text_color(colour::attention(cx));
            match class {
                Some(class) => apply(el, class, cx),
                None => el,
            }
        })
    }
}
