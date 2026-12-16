//! FoldToggle: the minus at the right of a section's head that folds the section to its head,
//! and the plus that opens it again. FoldBody: what is under that head, which shrinks shut and
//! grows open on its height.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, IntoElement, ParentElement, Pixels, RenderOnce, SharedString, Styled, Window,
    canvas, div,
};

use crate::components::controls::button::{Button, Size, Variant};
use crate::components::labels::icon::IconName;
use crate::components::motion::{clock, grow};

type OnToggle = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(Clone, IntoElement)]
pub struct FoldToggle {
    section: SharedString,
    folded: bool,
    on_toggle: OnToggle,
}

impl FoldToggle {
    /// The toggle of `section`, drawn as `fold-{section}`, and whether it is folded now.
    pub fn new(
        section: impl Into<SharedString>,
        folded: bool,
        on_toggle: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            section: section.into(),
            folded,
            on_toggle: Rc::new(on_toggle),
        }
    }

    pub fn folded(&self) -> bool {
        self.folded
    }
}

impl RenderOnce for FoldToggle {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = format!("fold-{}", self.section);
        let focus = window.use_keyed_state(format!("{id}-focus"), cx, |_, cx| {
            cx.focus_handle().tab_stop(true)
        });
        let (icon, verb) = if self.folded {
            (IconName::Plus, "Open")
        } else {
            (IconName::Minus, "Fold")
        };
        let on_toggle = self.on_toggle;
        Button::new(SharedString::from(id))
            .variant(Variant::Minimal)
            .size(Size::Small)
            .icon(icon)
            .tooltip(format!("{verb} {}", self.section))
            .track_focus(focus.read(cx))
            .on_click(move |_, window, cx| on_toggle(window, cx))
    }
}

#[derive(IntoElement)]
pub struct FoldBody {
    section: SharedString,
    folded: bool,
    gap: Pixels,
    child: AnyElement,
}

impl FoldBody {
    pub fn new(section: impl Into<SharedString>, folded: bool, child: impl IntoElement) -> Self {
        Self {
            section: section.into(),
            folded,
            gap: Pixels::ZERO,
            child: child.into_any_element(),
        }
    }

    /// The room between the head and the body, which folds with it.
    pub fn gap(mut self, gap: Pixels) -> Self {
        self.gap = gap;
        self
    }
}

/// How a body stands: folded or open, how much of it showed when it last changed and when that
/// was, and the whole height it drew at last.
#[derive(Clone)]
struct Stands {
    folded: bool,
    from: f32,
    since_ms: Option<u64>,
    height: Rc<Cell<Pixels>>,
}

impl Stands {
    /// How much of the body shows now, from 0 to 1.
    fn share(&self, window: &Window, cx: &App) -> f32 {
        let end = if self.folded { 0. } else { 1. };
        self.since_ms.map_or(end, |since| {
            self.from + (end - self.from) * grow::revealed(since, !self.folded, window, cx)
        })
    }
}

impl RenderOnce for FoldBody {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let key = format!("fold-{}-body", self.section);
        let state = window.use_keyed_state(key, cx, |_, _| Stands {
            folded: self.folded,
            from: 0.,
            since_ms: None,
            height: Rc::default(),
        });
        if state.read(cx).folded != self.folded {
            let from = state.read(cx).share(window, cx);
            let now = clock::epoch_ms(cx);
            state.update(cx, |s, _| {
                (s.folded, s.from, s.since_ms) = (self.folded, from, Some(now));
            });
        }
        let stands = state.read(cx).clone();
        let share = stands.share(window, cx);
        if self.folded && share <= 0. {
            return div();
        }
        let height = stands.height.clone();
        let body = div()
            .relative()
            .w_full()
            .flex_none()
            .pt(self.gap)
            .child(self.child)
            .child(
                canvas(
                    move |bounds, _, _| height.set(bounds.size.height),
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            );
        if share >= 1. {
            return body;
        }
        div()
            .w_full()
            .flex_none()
            .h(stands.height.get() * share)
            .overflow_hidden()
            .child(body)
    }
}
