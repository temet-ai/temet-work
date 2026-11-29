//! AttentionText: text in the attention colour, such as "Overturn before merge". Colour on the
//! text only, never a fill behind it. The user sets only its layout.

use gpui::{
    AnyElement, App, Div, IntoElement, ParentElement, RenderOnce, StyleRefinement, Styled, Window,
    div,
};

use crate::components::look::under;
use crate::theme::colour;

#[derive(IntoElement)]
pub struct AttentionText {
    base: Div,
}

impl AttentionText {
    pub fn new() -> Self {
        Self { base: div() }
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
        // The theme's attention role.
        under(self.base, |el| el.text_color(colour::attention(cx)))
    }
}
