//! ListRow: one row of a list, with a quiet rule above it. The title says what the row is,
//! `meta` adds muted detail, `end` holds its status or its actions, and `on_press` makes the row
//! itself one.

use std::rc::Rc;

use gpui::{
    AnyElement, App, ElementId, FocusHandle, InteractiveElement, IntoElement, ParentElement,
    Pixels, RenderOnce, StatefulInteractiveElement, Styled, Window, div, px,
};

use crate::components::lists::reveal::ROW_GROUP;
use crate::components::look::{baseline, box_of, focus_line, padded, to_baseline, type_of};
use crate::theme::look::{self, State};
use crate::theme::{colour, space};

type OnPress = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct ListRow {
    title: AnyElement,
    strong: bool,
    meta: Option<AnyElement>,
    meta_first: bool,
    end: Option<AnyElement>,
    compact: bool,
    inset: bool,
    wraps: bool,
    untitled: bool,
    head: bool,
    press: Option<(ElementId, FocusHandle, OnPress)>,
    children: Vec<AnyElement>,
}

impl ListRow {
    /// A row. The title is text, or an element such as a check's clamped done-when.
    pub fn new(title: impl IntoElement) -> Self {
        Self {
            title: title.into_any_element(),
            strong: false,
            meta: None,
            meta_first: false,
            end: None,
            compact: false,
            inset: false,
            wraps: false,
            untitled: false,
            head: false,
            press: None,
            children: Vec::new(),
        }
    }

    /// Sets the title in the heading weight.
    pub fn strong(mut self, strong: bool) -> Self {
        self.strong = strong;
        self
    }

    /// Muted small text: beside the title in a compact row, cut with an ellipsis; otherwise a
    /// line of its own under the title, whose items wrap as a row.
    pub fn meta(mut self, meta: impl IntoElement) -> Self {
        self.meta = Some(meta.into_any_element());
        self
    }

    /// Puts the meta line above the title.
    pub fn meta_first(mut self, meta_first: bool) -> Self {
        self.meta_first = meta_first;
        self
    }

    /// What sits at the right end. It never shrinks.
    pub fn end(mut self, end: impl IntoElement) -> Self {
        self.end = Some(end.into_any_element());
        self
    }

    /// One line at the side column's row height.
    pub fn compact(mut self, compact: bool) -> Self {
        self.compact = compact;
        self
    }

    /// Pads the sides to line up with a padded panel's content.
    pub fn inset(mut self, inset: bool) -> Self {
        self.inset = inset;
        self
    }

    /// In a compact row, the meta moves under the title when the two do not fit on one line,
    /// and is cut with an ellipsis only when longer than the line, as an agent's row in a group.
    pub fn wraps(mut self, wraps: bool) -> Self {
        self.wraps = wraps;
        self
    }

    /// The row has no title, so its meta starts the line, such as a group's "No agents".
    pub fn untitled(mut self, untitled: bool) -> Self {
        self.untitled = untitled;
        self
    }

    /// The head of a group of rows, such as a review round's: its text starts where the text of
    /// the rows under it does.
    pub fn head(mut self, head: bool) -> Self {
        self.head = head;
        self
    }

    /// Calls `handler` on a click on the row, or on Enter or Space while it holds `focus`. A press
    /// counts for the row `id` alone, whatever row has taken its place by the time it ends.
    pub fn on_press(
        mut self,
        id: impl Into<ElementId>,
        focus: &FocusHandle,
        handler: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.press = Some((id.into(), focus.clone(), Rc::new(handler)));
        self
    }
}

impl ParentElement for ListRow {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for ListRow {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let rest = State::Rest;
        let compact = self.compact;
        let wraps = compact && self.wraps;
        let title_look = if self.strong {
            look::get(
                cx,
                "ListRow",
                "tm-row-main tm-row-strong tm-row-title",
                rest,
            )
        } else {
            look::get(cx, "ListRow", "tm-row-main tm-row-title", rest)
        };
        let meta_look = look::get(cx, "ListRow", "tm-row-main tm-row-meta", rest);
        let drop = to_baseline(cx, &title_look, &meta_look);
        let meta = self.meta.map(|meta| {
            let line = type_of(div(), &meta_look);
            if wraps {
                line.flex_grow(1.)
                    .flex_shrink_0()
                    .max_w_full()
                    .relative()
                    .top(drop)
                    .line_height(meta_look.height)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(meta)
            } else if compact {
                line.flex_1()
                    .min_w_0()
                    .mt(drop)
                    .line_height(meta_look.height)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(meta)
            } else {
                line.child(meta)
            }
        });
        let untitled = self.untitled;
        let title = (!untitled).then(|| {
            let title = type_of(div(), &title_look).child(self.title);
            if compact {
                title.flex_none().line_height(title_look.height)
            } else {
                title
            }
        });
        let mut main = div().flex_1().min_w_0();
        if wraps {
            main = main
                .flex()
                .flex_wrap()
                .items_start()
                .gap_x(space::s3(cx))
                .gap_y(Pixels::ZERO);
        } else if compact {
            main = main.flex().items_start().gap(space::s3(cx));
        }
        let (before, after) = if self.meta_first {
            (meta, None)
        } else {
            (None, meta)
        };
        main = main.children(before).children(title).children(after);
        if !self.children.is_empty() {
            main = main.child(div().mt(space::s3(cx)).children(self.children));
        }

        let look = if compact {
            look::get(cx, "ListRow", "tm-row tm-row-compact", rest)
        } else if self.inset {
            look::get(cx, "ListRow", "tm-cut-body tm-row tm-row-inset", rest)
        } else {
            look::get(cx, "ListRow", "tm-row", rest)
        };
        let mut row = box_of(div(), &look)
            .group(ROW_GROUP)
            .flex()
            .gap(space::s4(cx));
        if self.head {
            row = padded(
                row,
                &look::get(
                    cx,
                    "ReviewRounds",
                    "tm-round-head tm-rounds tm-row tm-row-compact",
                    rest,
                ),
            );
        }
        row = if compact {
            row.items_center().min_h(look.height)
        } else {
            row.items_start()
        };
        if compact && self.end.is_some() {
            let tag = look::get(cx, "StatusTag", "minimal", rest);
            let word = tag.height - tag.padding.top - tag.padding.bottom;
            let inside = look.height - look.border.top - look.padding.top - look.padding.bottom;
            let centred = |height: Pixels| px((f32::from((inside - height) / 2.) - 0.5).ceil());
            let tag_word =
                centred(tag.height) + tag.padding.top + baseline(cx, tag.font_size, word).round();
            let title_word = centred(title_look.height.round())
                + baseline(cx, title_look.font_size, title_look.height).round();
            main = main.relative().top(tag_word - title_word);
        }
        let row = row.child(main).children(self.end.map(|end| {
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(space::s5(cx))
                .child(end)
        }));
        let Some((id, focus, handler)) = self.press else {
            return row.into_any_element();
        };
        let (hover, line) = (colour::hover(cx), focus_line(cx, true));
        row.id(id)
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .track_focus(&focus)
            .focus_visible(move |style| style.shadow(line))
            .on_click(move |_, window, cx| handler(window, cx))
            .into_any_element()
    }
}
