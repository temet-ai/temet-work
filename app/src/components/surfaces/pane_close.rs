//! PaneClose: the close button in a side pane's head. While it is drawn, q closes the pane too,
//! except in a text field or under a dialog or a menu.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{App, IntoElement, RenderOnce, SharedString, Subscription, Window};

use crate::components::controls::button::{Button, Size, Variant};
use crate::components::labels::icon::IconName;
use crate::components::overlays::stack;

type OnClose = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct PaneClose {
    id: SharedString,
    on_close: OnClose,
}

impl PaneClose {
    pub fn new(
        id: impl Into<SharedString>,
        on_close: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            on_close: Rc::new(on_close),
        }
    }
}

/// What closes the pane on q: the latest `on_close`, read by an observer of every keystroke the
/// app takes, which lives as long as the button is drawn.
struct CloseOnQ {
    on_close: Rc<RefCell<OnClose>>,
    _keys: Subscription,
}

/// Whether a keystroke closes the pane: a q with no modifier but shift, typed outside a text
/// field (an `Input` key context on the focused path).
pub fn closes(key: &str, command: bool, in_field: bool) -> bool {
    key == "q" && !command && !in_field
}

impl RenderOnce for PaneClose {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let latest = self.on_close.clone();
        let state = window.use_keyed_state(format!("{}-q", self.id), cx, |window, cx| {
            let here = window.window_handle().window_id();
            CloseOnQ {
                on_close: Rc::new(RefCell::new(latest)),
                _keys: cx.observe_keystrokes(move |this: &mut CloseOnQ, event, window, cx| {
                    let m = &event.keystroke.modifiers;
                    let in_field = event.context_stack.iter().any(|c| c.contains("Input"));
                    let command = m.control || m.alt || m.platform;
                    if window.window_handle().window_id() != here
                        || !closes(&event.keystroke.key, command, in_field)
                        || stack::covered(window, cx)
                    {
                        return;
                    }
                    let handler = this.on_close.borrow().clone();
                    handler(window, cx);
                }),
            }
        });
        *state.read(cx).on_close.borrow_mut() = self.on_close.clone();
        let focus = window.use_keyed_state(format!("{}-focus", self.id), cx, |_, cx| {
            cx.focus_handle().tab_stop(true)
        });
        let on_close = self.on_close;
        Button::new(self.id)
            .variant(Variant::Minimal)
            .size(Size::Small)
            .icon(IconName::Cross)
            .tooltip("Close (q)")
            .track_focus(focus.read(cx))
            .on_click(move |_, window, cx| on_close(window, cx))
    }
}
