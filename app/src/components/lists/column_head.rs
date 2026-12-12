//! The head of a board's column: its stage's tag and how many cards it holds; a stage with no
//! card shows only its icon, muted, in the middle, with its name and "no issues" on hover.

use gpui::{
    AnyElement, App, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window, div,
};

use crate::components::labels::icon::{Icon, IconName};
use crate::components::labels::stage_tag::{Stage, StageTag};
use crate::components::look::{box_of, type_of};
use crate::components::overlays::tooltip::{Placement, Tooltip};
use crate::theme::look::{self, State};
use crate::theme::space;

#[derive(IntoElement)]
pub struct ColumnHead {
    name: SharedString,
    icon: IconName,
    count: Option<AnyElement>,
    empty: Option<(SharedString, SharedString)>,
}

impl ColumnHead {
    pub fn new(stage: Stage) -> Self {
        Self::named(stage.name(), stage.icon())
    }

    pub fn named(name: impl Into<SharedString>, icon: IconName) -> Self {
        Self {
            name: name.into(),
            icon,
            count: None,
            empty: None,
        }
    }

    /// How many cards the column holds, after its tag.
    pub fn count(mut self, count: impl IntoElement) -> Self {
        self.count = Some(count.into_any_element());
        self
    }

    /// A column with no card: its icon alone, with `label` on hover; `id` is the tooltip's.
    pub fn empty(mut self, id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        self.empty = Some((id.into(), label.into()));
        self
    }
}

impl RenderOnce for ColumnHead {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let rest = State::Rest;
        let look = look::get(cx, "StageBoard", "tm-board tm-board-head", rest);
        let head = box_of(type_of(div(), &look), &look)
            .flex()
            .items_center()
            .gap(space::s3(cx))
            .min_w_0();
        match self.empty {
            Some((id, label)) => {
                let icon = look::get(
                    cx,
                    "StageBoard",
                    "tm-board-head tm-board-head-empty tm-board-icon",
                    rest,
                );
                head.justify_center().child(
                    Tooltip::new(id, label)
                        .compact(true)
                        .placement(Placement::Bottom)
                        .child(
                            div()
                                .flex()
                                .text_color(icon.text)
                                .child(Icon::new(self.icon)),
                        ),
                )
            }
            None => {
                let count = look::get(cx, "StageBoard", "tm-board-head tm-issue-count", rest);
                head.child(StageTag::named(self.name, self.icon)).children(
                    self.count
                        .map(|n| type_of(div(), &count).line_height(count.height).child(n)),
                )
            }
        }
    }
}
