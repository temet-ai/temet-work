//! RailCell (`.tm-sidenav-cell`, SideNav's rail): a project's tile in a cell of the rail, with the
//! selected wash on the project on screen and the Notifications mark at the top right of one
//! that waits; its name, and what waits, on hover.

use std::rc::Rc;

use gpui::{
    App, ElementId, InteractiveElement, IntoElement, ParentElement, RenderOnce, SharedString,
    StatefulInteractiveElement, Styled, Window, div,
};

use crate::components::labels::attention_text::AttentionText;
use crate::components::labels::icon::{Icon, IconName};
use crate::components::nav::project_tile::ProjectTile;
use crate::components::nav::waiting_count::waiting_label;
use crate::components::overlays::tooltip::{Placement, Tooltip};
use crate::theme::{colour, shape, size};

type OnClick = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct RailCell {
    id: SharedString,
    name: SharedString,
    tile: ProjectTile,
    selected: bool,
    waiting: usize,
    on_click: Option<OnClick>,
}

impl RailCell {
    /// The cell of project `id`, named `name`, showing `tile`.
    pub fn new(
        id: impl Into<SharedString>,
        name: impl Into<SharedString>,
        tile: ProjectTile,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            tile,
            selected: false,
            waiting: 0,
            on_click: None,
        }
    }

    /// The project on screen.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// How many things in the project wait on the person.
    pub fn waiting(mut self, waiting: usize) -> Self {
        self.waiting = waiting;
        self
    }

    pub fn on_click(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for RailCell {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let label = if self.waiting > 0 {
            format!("{} \u{b7} {}", self.name, waiting_label(self.waiting))
        } else {
            self.name.to_string()
        };
        let selector = format!("rail-{}", self.id);
        let hover = colour::hover(cx);
        let mut cell = div()
            .id(ElementId::Name(selector.clone().into()))
            .debug_selector(|| selector)
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .w(size::rail_cell(cx))
            .h(size::row_side(cx))
            .rounded(shape::nav_radii(cx).2)
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .child(self.tile)
            .children((self.waiting > 0).then(|| {
                div().absolute().top_0().right_0().flex().child(
                    AttentionText::new()
                        .child(Icon::new(IconName::Notifications).standard_at(size::rail_mark(cx))),
                )
            }));
        if self.selected {
            cell = cell.bg(colour::selected_fill(cx));
        }
        if let Some(handler) = self.on_click {
            cell = cell.on_click(move |_, window, cx| handler(window, cx));
        }
        Tooltip::new(SharedString::from(format!("rail-tip-{}", self.id)), label)
            .compact(true)
            .placement(Placement::Right)
            .child(cell)
    }
}
