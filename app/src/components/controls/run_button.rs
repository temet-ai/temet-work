//! RunButton: the play, pause or stop mark before a milestone's title. At rest it shows the
//! milestone's state, under the pointer what a click does. A press on it starts no drag and a
//! click does not reach the element under it.

use std::rc::Rc;

use gpui::{
    App, ElementId, InteractiveElement, IntoElement, MouseButton, ParentElement, RenderOnce,
    SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};

use crate::components::labels::icon::{Icon, IconName};
use crate::components::overlays::tooltip::Tooltip;
use crate::theme::{Hue, colour, shape};

type OnClick = Rc<dyn Fn(&mut Window, &mut App)>;

/// What the mark shows at rest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunLook {
    /// Running, or taken by its group: play in the accent; a click pauses.
    Running,
    /// Paused: pause, muted; a click resumes.
    Paused,
    /// Stopped: stop, muted; a click runs it.
    Stopped,
}

/// How big the button is: 16 px on a card, 22 px on the milestone's page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunSize {
    Card,
    Page,
}

impl RunSize {
    pub fn pixels(self) -> f32 {
        match self {
            Self::Card => 16.,
            Self::Page => 22.,
        }
    }
}

#[derive(IntoElement)]
pub struct RunButton {
    id: SharedString,
    look: RunLook,
    size: RunSize,
    tip: SharedString,
    on_click: Option<OnClick>,
}

impl RunButton {
    /// The button of the milestone `name`.
    pub fn new(name: impl Into<SharedString>, look: RunLook, size: RunSize) -> Self {
        Self {
            id: name.into(),
            look,
            size,
            tip: SharedString::default(),
            on_click: None,
        }
    }

    /// The sentence the tooltip says: what a click does, and any time set.
    pub fn tooltip(mut self, tip: impl Into<SharedString>) -> Self {
        self.tip = tip.into();
        self
    }

    pub fn on_click(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for RunButton {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (rest, rest_colour, over, over_colour) = match self.look {
            RunLook::Running => (
                IconName::Play,
                colour::hue(cx, Hue::Accent),
                IconName::Pause,
                colour::text(cx),
            ),
            RunLook::Paused => (
                IconName::Pause,
                colour::muted(cx),
                IconName::Play,
                colour::text(cx),
            ),
            RunLook::Stopped => (
                IconName::Stop,
                colour::muted(cx),
                IconName::Play,
                colour::text(cx),
            ),
        };
        let side = self.size.pixels();
        let icon_side = px(side * 0.6);
        let group = SharedString::from(format!("run-group-{}", self.id));
        let hover = colour::hover(cx);
        let selector = format!("run-{}", self.id);
        let mark = |icon: IconName, colour| {
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .child(Icon::new(icon).standard_at(icon_side).color(colour))
        };
        let face = div()
            .relative()
            .size(px(side))
            .child(mark(rest, rest_colour).group_hover(group.clone(), |s| s.opacity(0.)))
            .child(
                mark(over, over_colour)
                    .opacity(0.)
                    .group_hover(group.clone(), |s| s.opacity(1.)),
            );
        let face = if self.tip.is_empty() {
            face.into_any_element()
        } else {
            Tooltip::new(
                ElementId::Name(format!("run-tip-{}", self.id).into()),
                self.tip,
            )
            .compact(true)
            .child(face)
            .into_any_element()
        };
        let mut button = div()
            .id(ElementId::Name(selector.clone().into()))
            .debug_selector(|| selector)
            .group(group)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(side))
            .rounded(shape::radius(cx))
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(face);
        if let Some(handler) = self.on_click {
            button = button.on_click(move |_, window, cx| {
                cx.stop_propagation();
                handler(window, cx)
            });
        }
        button
    }
}
