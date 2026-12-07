//! A panel heading's title with an icon before its words, on one line as tall as the heading's,
//! such as NeedsYou's bell and "Needs you" or ProblemList's "Problems". With `attention` it is
//! in the attention colour.

use gpui::{AnyElement, App, IntoElement, ParentElement, RenderOnce, Styled, Window, div};

use crate::components::look::{browser_line, type_of};
use crate::theme::look::{self, State};
use crate::theme::{colour, space};

#[derive(IntoElement, Default)]
pub struct HeadingTitle {
    attention: bool,
    children: Vec<AnyElement>,
}

impl HeadingTitle {
    /// A title: its icon and its words are its children.
    pub fn new() -> Self {
        Self::default()
    }

    /// The title of the one panel that asks for the person, in the attention colour.
    pub fn attention(mut self, attention: bool) -> Self {
        self.attention = attention;
        self
    }
}

impl ParentElement for HeadingTitle {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for HeadingTitle {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let rest = State::Rest;
        let (el, title) = if self.attention {
            (
                div().text_color(colour::attention(cx)),
                look::get(
                    cx,
                    "NeedsYou",
                    "tm-attention-text tm-heading-text tm-needs-title",
                    rest,
                ),
            )
        } else {
            (
                div(),
                look::get(cx, "ProblemList", "tm-heading-text tm-problems-title", rest),
            )
        };
        type_of(el, &title)
            .flex()
            .items_center()
            .gap(space::s3(cx))
            .h(title.height)
            .line_height(browser_line(cx, title.font_size, title.height))
            .children(self.children)
    }
}
