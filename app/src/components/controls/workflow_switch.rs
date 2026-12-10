//! WorkflowSwitch: an issue's kept workflow as an 18 px button: play in its next stage's colour
//! while it runs by itself, pause in the muted colour while it waits for a person, and a ring in
//! its stop stage's colour with an arrow inside once it has stopped at its stop.

use std::rc::Rc;

use gpui::{
    App, ElementId, InteractiveElement, IntoElement, MouseButton, ParentElement, RenderOnce,
    SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};

use crate::components::labels::icon::{Icon, IconName};
use crate::components::overlays::tooltip::Tooltip;
use crate::theme::{self, Hue, colour, shape};

type OnClick = Rc<dyn Fn(&mut Window, &mut App)>;

/// How big the switch is, in pixels.
pub const SWITCH_SIDE: f32 = 18.;

/// What the switch shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwitchLook {
    /// The workflow runs by itself.
    Runs,
    /// It waits for a person to start each stage.
    Waits,
    /// It has stopped after the stage it stops at.
    Stopped,
}

#[derive(IntoElement)]
pub struct WorkflowSwitch {
    id: SharedString,
    look: SwitchLook,
    stage: SharedString,
    tip: SharedString,
    on_click: Option<OnClick>,
}

impl WorkflowSwitch {
    /// The switch `id`, showing `look` in the colour of the stage named `stage`: the next stage
    /// while it runs, the stop stage once it has stopped.
    pub fn new(
        id: impl Into<SharedString>,
        look: SwitchLook,
        stage: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            look,
            stage: stage.into(),
            tip: SharedString::default(),
            on_click: None,
        }
    }

    /// What the tooltip says: which it is, and what a click does.
    pub fn tooltip(mut self, tip: impl Into<SharedString>) -> Self {
        self.tip = tip.into();
        self
    }

    pub fn on_click(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for WorkflowSwitch {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let muted = colour::muted(cx);
        let stage = colour::stage(cx, theme::stage_look(&self.stage, None).colour)
            .unwrap_or_else(|| colour::hue(cx, Hue::Accent));
        let side = px(SWITCH_SIDE);
        let face = match self.look {
            SwitchLook::Runs => div()
                .size(side)
                .flex()
                .items_center()
                .justify_center()
                .child(Icon::new(IconName::Play).standard_at(px(12.)).color(stage)),
            SwitchLook::Waits => div()
                .size(side)
                .flex()
                .items_center()
                .justify_center()
                .child(Icon::new(IconName::Pause).standard_at(px(12.)).color(muted)),
            SwitchLook::Stopped => div()
                .size(side)
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .border(px(1.5))
                .border_color(stage)
                .child(
                    Icon::new(IconName::ArrowRight)
                        .standard_at(px(10.))
                        .color(stage),
                ),
        };
        let selector = format!("switch-{}", self.id);
        let hover = colour::hover(cx);
        let mut button = div()
            .id(ElementId::Name(selector.clone().into()))
            .debug_selector(|| selector)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(side)
            .rounded(shape::radius(cx))
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(face);
        if let Some(handler) = self.on_click {
            button = button.on_click(move |_, window, cx| {
                cx.stop_propagation();
                handler(window, cx);
            });
        }
        Tooltip::new(
            ElementId::Name(format!("switch-tip-{}", self.id).into()),
            self.tip,
        )
        .compact(true)
        .child(button)
    }
}
