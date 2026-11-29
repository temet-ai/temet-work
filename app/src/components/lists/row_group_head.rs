//! The head of a group of rows: the group's name, cut short with an ellipsis, and a small note at
//! the line's end on the name's baseline, such as the milestone a group takes.

use gpui::{App, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window, div};

use crate::components::look::{box_of, to_baseline, type_of};
use crate::theme::look::{self, State};
use crate::theme::space;

#[derive(IntoElement)]
pub struct RowGroupHead {
    name: SharedString,
    note: Option<SharedString>,
}

impl RowGroupHead {
    pub fn new(name: impl Into<SharedString>) -> Self {
        Self {
            name: name.into(),
            note: None,
        }
    }

    pub fn note(mut self, note: Option<SharedString>) -> Self {
        self.note = note;
        self
    }
}

impl RenderOnce for RowGroupHead {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let rest = State::Rest;
        let head = look::get(cx, "GroupList", "tm-groups-group tm-groups-head", rest);
        let name = look::get(cx, "GroupList", "tm-groups-head tm-groups-name", rest);
        let note = look::get(cx, "GroupList", "tm-groups-head tm-groups-note", rest);
        let drop = to_baseline(cx, &name, &note);
        box_of(type_of(div(), &head), &head)
            .flex()
            .justify_between()
            .items_start()
            .gap(space::s4(cx))
            .child(
                type_of(div(), &name)
                    .line_height(name.height)
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(self.name),
            )
            .children(self.note.map(|text| {
                type_of(div(), &note)
                    .flex_none()
                    .line_height(note.height)
                    .mt(drop)
                    .child(text)
            }))
    }
}
