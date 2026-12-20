//! A read-only terminal screen with its lines and columns preserved.

use crate::components::labels::copy_text::copy_text;
use crate::components::labels::text::{Text, TextRole};
use gpui::{
    App, InteractiveElement, IntoElement, ParentElement, RenderOnce, SharedString,
    StatefulInteractiveElement, Styled, Window, div,
};

#[derive(IntoElement)]
pub struct TerminalView {
    text: SharedString,
}

impl TerminalView {
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self { text: text.into() }
    }
}

impl RenderOnce for TerminalView {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        div()
            .id("terminal-screen")
            .debug_selector(|| "terminal-screen".into())
            .min_h_0()
            .w_full()
            .overflow_x_scroll()
            .overflow_y_scroll()
            .child(Text::new(TextRole::Code).whitespace_nowrap().children(
                self.text.split('\n').enumerate().map(|(n, line)| {
                    let line = if line.is_empty() { " " } else { line };
                    div().child(
                        copy_text(("terminal-line", n), line.to_string()).document_order(n as u64),
                    )
                }),
            ))
    }
}
