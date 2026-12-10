//! StageButton: a 40 by 32 px button with a stage's icon in the stage's colour, such as the strip
//! of stages in a milestone's run menu. Pointing at it says what a click does in a tooltip.

use std::rc::Rc;

use gpui::{
    App, ElementId, InteractiveElement, IntoElement, ParentElement, RenderOnce, SharedString,
    StatefulInteractiveElement, Styled, Window, div, px,
};

use crate::components::labels::icon::Icon;
use crate::components::labels::stage_tag::Stage;
use crate::components::overlays::tooltip::{Placement, Tooltip};
use crate::theme::{self, Hue, colour, shape};

type OnClick = Rc<dyn Fn(&mut Window, &mut App)>;
type OnHover = Rc<dyn Fn(bool, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct StageButton {
    id: SharedString,
    stage: Stage,
    tip: SharedString,
    active: bool,
    on_click: Option<OnClick>,
    on_hover: Option<OnHover>,
}

impl StageButton {
    /// A button for `stage` under `id`, its identity in the window.
    pub fn new(id: impl Into<SharedString>, stage: Stage) -> Self {
        Self {
            id: id.into(),
            stage,
            tip: SharedString::default(),
            active: false,
            on_click: None,
            on_hover: None,
        }
    }

    pub fn tooltip(mut self, tip: impl Into<SharedString>) -> Self {
        self.tip = tip.into();
        self
    }

    /// Draws the hover ground, as the keyboard's choice has it.
    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    pub fn on_click(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }

    /// Called with true when the pointer comes onto the button and false when it leaves.
    pub fn on_hover(mut self, handler: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_hover = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for StageButton {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let look = theme::stage_look(self.stage.name(), None);
        let tint = colour::stage(cx, look.colour).unwrap_or_else(|| colour::hue(cx, Hue::Done));
        let hover = colour::hover(cx);
        let selector = self.id.to_string();
        let face = div()
            .flex()
            .items_center()
            .justify_center()
            .size_full()
            .child(Icon::new(self.stage.icon()).color(tint));
        let face = if self.tip.is_empty() {
            face.into_any_element()
        } else {
            Tooltip::new(ElementId::Name(format!("{}-tip", self.id).into()), self.tip)
                .placement(Placement::Bottom)
                .compact(true)
                .child(div().w(px(40.)).h(px(32.)).child(face))
                .into_any_element()
        };
        let mut button = div()
            .id(ElementId::Name(self.id.clone()))
            .debug_selector(|| selector)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .w(px(40.))
            .h(px(32.))
            .rounded(shape::radius(cx))
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .child(face);
        if self.active {
            button = button.bg(hover);
        }
        if let Some(handler) = self.on_hover {
            button = button.on_hover(move |on, window, cx| handler(*on, window, cx));
        }
        if let Some(handler) = self.on_click {
            button = button.on_click(move |_, window, cx| handler(window, cx));
        }
        button
    }
}
