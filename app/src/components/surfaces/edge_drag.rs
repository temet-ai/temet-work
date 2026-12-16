//! EdgeDrag: the edge of a column or a panel, which a person drags, or moves with the arrow keys
//! once Tab is on it, to give what it bounds more room or less.

use std::rc::Rc;

use gpui::{
    App, AppContext, ClickEvent, Context, CursorStyle, Empty, EntityId, InteractiveElement,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, ParentElement, Pixels, Render,
    RenderOnce, StatefulInteractiveElement, Styled, Window, div,
};

use crate::theme::{colour, size, space};

type SizeNow = Rc<dyn Fn() -> Pixels>;
type OnDrag = Rc<dyn Fn(Pixels, &mut Window, &mut App)>;
type OnStep = Rc<dyn Fn(bool, &mut Window, &mut App)>;
type OnReset = Rc<dyn Fn(&mut Window, &mut App)>;

/// The way the edge moves as what it bounds grows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grows {
    Right,
    Left,
    Down,
}

impl Grows {
    /// Whether an arrow key on the edge grows what it bounds, or `None` for any other key.
    fn step(self, key: &str) -> Option<bool> {
        match (self, key) {
            (Self::Right, "right") | (Self::Left, "left") | (Self::Down, "down") => Some(true),
            (Self::Right, "left") | (Self::Left, "right") | (Self::Down, "up") => Some(false),
            _ => None,
        }
    }
}

/// Where a press on the edge started: the pointer's place along the drag and the size then.
#[derive(Clone, Copy, Default)]
struct Press {
    at: Pixels,
    size: Pixels,
}

/// What a drag of an edge carries, by the edge it began on, and draws while it moves: nothing.
#[derive(Clone)]
struct Dragged(EntityId);

impl Render for Dragged {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

#[derive(IntoElement)]
pub struct EdgeDrag {
    id: &'static str,
    grows: Grows,
    at: Pixels,
    size: SizeNow,
    on_drag: Option<OnDrag>,
    on_step: Option<OnStep>,
    on_reset: Option<OnReset>,
}

impl EdgeDrag {
    /// The edge of something as large as `size` says at a press, laid over its parent: `at` from
    /// the parent's left, or from its bottom for an edge that grows down.
    pub fn new(
        id: &'static str,
        grows: Grows,
        at: Pixels,
        size: impl Fn() -> Pixels + 'static,
    ) -> Self {
        Self {
            id,
            grows,
            at,
            size: Rc::new(size),
            on_drag: None,
            on_step: None,
            on_reset: None,
        }
    }

    /// Called with the size the pointer asks for as the edge is dragged.
    pub fn on_drag(mut self, handler: impl Fn(Pixels, &mut Window, &mut App) + 'static) -> Self {
        self.on_drag = Some(Rc::new(handler));
        self
    }

    /// Called for an arrow key on the edge: true for more room.
    pub fn on_step(mut self, handler: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_step = Some(Rc::new(handler));
        self
    }

    /// Called by a double click on the edge.
    pub fn on_reset(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_reset = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for EdgeDrag {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (id, grows, size_now) = (self.id, self.grows, self.size);
        let along = move |p: gpui::Point<Pixels>| match grows {
            Grows::Down => p.y,
            _ => p.x,
        };
        let press = window.use_keyed_state(format!("{id}-press"), cx, |_, _| Press::default());
        let focus = window.use_keyed_state(format!("{id}-focus"), cx, |_, cx| {
            cx.focus_handle().tab_stop(true)
        });
        let focus = focus.read(cx).clone();
        let grip = size::edge_grip(cx);
        let line = space::s1(cx);
        let inset = (grip - line) / 2.;
        let lit = colour::focus(cx);
        let mut mark = div().absolute().group_hover(id, move |style| style.bg(lit));
        if focus.is_focused(window) {
            mark = mark.bg(lit);
        }
        let length = space::s6(cx) * 2.;
        let hold = div().flex_none().bg(colour::muted(cx)).rounded(line / 2.);
        let hold = match grows {
            Grows::Down => hold.w(length).h(line),
            _ => hold.w(line).h(length),
        };
        let mut edge = div()
            .id(id)
            .debug_selector(|| id.to_string())
            .group(id)
            .absolute()
            .flex()
            .items_center()
            .justify_center()
            .occlude()
            .track_focus(&focus);
        (edge, mark) = match grows {
            Grows::Down => (
                edge.left_0()
                    .right_0()
                    .bottom(self.at - grip / 2.)
                    .h(grip)
                    .cursor(CursorStyle::ResizeUpDown),
                mark.left_0().right_0().top(inset).h(line),
            ),
            _ => (
                edge.top_0()
                    .bottom_0()
                    .left(self.at - grip / 2.)
                    .w(grip)
                    .cursor(CursorStyle::ResizeLeftRight),
                mark.top_0().bottom_0().left(inset).w(line),
            ),
        };
        let which = press.entity_id();
        let pressed = press.clone();
        edge = edge
            .child(hold)
            .child(mark)
            .on_mouse_down(MouseButton::Left, move |e: &MouseDownEvent, _, cx| {
                let (at, size) = (along(e.position), size_now());
                pressed.update(cx, |p, _| *p = Press { at, size });
            })
            .on_drag(Dragged(which), |drag, _, _, cx| cx.new(|_| drag.clone()));
        if let Some(handler) = self.on_drag {
            edge = edge.on_drag_move::<Dragged>(move |e, window, cx| {
                if e.drag(cx).0 != which {
                    return;
                }
                let from = *press.read(cx);
                let moved = along(e.event.position) - from.at;
                let moved = if grows == Grows::Left { -moved } else { moved };
                handler(from.size + moved, window, cx);
            });
        }
        if let Some(handler) = self.on_step {
            edge = edge.on_key_down(move |e: &KeyDownEvent, window, cx| {
                if let Some(more) = grows.step(&e.keystroke.key) {
                    cx.stop_propagation();
                    handler(more, window, cx);
                }
            });
        }
        if let Some(handler) = self.on_reset {
            edge = edge.on_click(move |e: &ClickEvent, window, cx| {
                if e.click_count() == 2 {
                    handler(window, cx);
                }
            });
        }
        edge
    }
}
