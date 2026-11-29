//! The head of a board's lane, across every column: its plus or minus and title, then its note,
//! muted, kept `offset` from the board's left edge while the board scrolls sideways.

use std::rc::Rc;

use gpui::{
    App, ClickEvent, Div, ElementId, IntoElement, ParentElement, Pixels, RenderOnce, SharedString,
    StyleRefinement, Styled, Window, div,
};

use crate::components::controls::button::{Button, Size, Variant};
use crate::components::labels::icon::IconName;
use crate::components::labels::text::{TextRole, in_role};
use crate::components::look::{box_of, type_of, under};
use crate::theme::look::{self, State};
use crate::theme::space;

type OnToggle = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct LaneHead {
    base: Div,
    id: ElementId,
    title: SharedString,
    open: bool,
    note: SharedString,
    offset: Pixels,
    on_toggle: Option<OnToggle>,
}

impl LaneHead {
    /// The head of a lane titled `title`, open or closed; `id` is its button's identity.
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>, open: bool) -> Self {
        Self {
            base: div(),
            id: id.into(),
            title: title.into(),
            open,
            note: SharedString::default(),
            offset: Pixels::ZERO,
            on_toggle: None,
        }
    }

    /// The note after the title, such as "5 issues · no group takes it".
    pub fn note(mut self, note: impl Into<SharedString>) -> Self {
        self.note = note.into();
        self
    }

    /// How far the title and note sit from the head's left edge.
    pub fn offset(mut self, offset: Pixels) -> Self {
        self.offset = offset;
        self
    }

    /// What a press on the plus or minus does.
    pub fn on_toggle(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_toggle = Some(Rc::new(handler));
        self
    }
}

impl Styled for LaneHead {
    fn style(&mut self) -> &mut StyleRefinement {
        self.base.style()
    }
}

impl RenderOnce for LaneHead {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let rest = State::Rest;
        let mut button = Button::new(self.id)
            .variant(Variant::Minimal)
            .size(Size::Small)
            .icon(if self.open {
                IconName::Minus
            } else {
                IconName::Plus
            })
            .text(self.title)
            .disclosure(true);
        if let Some(handler) = self.on_toggle {
            button = button.on_click(move |event, window, cx| handler(event, window, cx));
        }
        let label = look::get(cx, "StageBoard", "tm-board-lane tm-board-lane-label", rest);
        let label = type_of(div(), &label)
            .flex()
            .items_center()
            .gap(space::s3(cx))
            .h(label.height)
            .relative()
            .left(self.offset)
            .child(button)
            .child(
                in_role(div(), TextRole::Quiet, cx)
                    .whitespace_nowrap()
                    .child(self.note),
            );
        under(self.base, |el| {
            let lane = look::get(cx, "StageBoard", "tm-board tm-board-lane", rest);
            box_of(type_of(el, &lane), &lane)
                .flex()
                .items_center()
                .gap(space::s3(cx))
                .mt(space::s4(cx))
        })
        .child(label)
    }
}
