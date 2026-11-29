//! FoldButton (`.tm-sidenav-fold`, SideNav): the minus that folds an area or a project, or the
//! plus that opens it again, in a square a SideNav line tall.

use std::rc::Rc;

use gpui::{
    App, ElementId, InteractiveElement, IntoElement, ParentElement, RenderOnce, SharedString,
    StatefulInteractiveElement, Styled, Window, div,
};

use crate::components::labels::icon::{Icon, IconName};
use crate::theme::{colour, shape, size};

type OnClick = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct FoldButton {
    id: SharedString,
    open: bool,
    on_click: Option<OnClick>,
}

impl FoldButton {
    /// The fold of what is open now (`open`), named `id` in the window.
    pub fn new(id: impl Into<SharedString>, open: bool) -> Self {
        Self {
            id: id.into(),
            open,
            on_click: None,
        }
    }

    pub fn on_click(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for FoldButton {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let selector = self.id.to_string();
        let (hover, text) = (colour::hover(cx), colour::text(cx));
        let mut el = div()
            .id(ElementId::Name(self.id))
            .debug_selector(|| selector)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(size::nav_line(cx))
            .rounded(shape::nav_radii(cx).2)
            .text_color(colour::muted(cx))
            .cursor_pointer()
            .hover(move |s| s.bg(hover).text_color(text))
            .child(
                Icon::new(if self.open {
                    IconName::Minus
                } else {
                    IconName::Plus
                })
                .standard_at(size::small_icon(cx)),
            );
        if let Some(handler) = self.on_click {
            el = el.on_click(move |_, window, cx| {
                cx.stop_propagation();
                handler(window, cx)
            });
        }
        el
    }
}
