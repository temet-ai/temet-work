//! Dialog: a modal window over the page, with a header, the body and a footer of actions, over
//! the backdrop. It closes through `on_close` on its close button, Escape or a click on the
//! backdrop, Tab stays in it, and a body taller than 70% of the window scrolls.

use std::rc::Rc;

use gpui::{
    AnyElement, App, FocusHandle, InteractiveElement, IntoElement, ParentElement, Pixels, Point,
    RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window, anchored, deferred, div,
};
use gpui_base::FocusTrapElement;

use crate::components::controls::button::{Button, Variant};
use crate::components::labels::icon::{Icon, IconName};
use crate::components::labels::text::{Text, TextRole};
use crate::components::look::{box_of, type_of};
use crate::components::overlays::stack::{self, Layer};
use crate::theme::look::{self, State};
use crate::theme::{colour, size, space, text};

type OnClose = Rc<dyn Fn(&mut Window, &mut App)>;

/// Whether the dialog was open when last drawn, the focus it takes on opening, which keeps the
/// keyboard in it, and whether a press that would drop unsaved changes left it open.
struct Opened {
    open: bool,
    focus: FocusHandle,
    kept: bool,
}

#[derive(IntoElement)]
pub struct Dialog {
    id: SharedString,
    is_open: bool,
    title: Option<SharedString>,
    icon: Option<IconName>,
    wide: bool,
    widest: bool,
    unsaved: bool,
    on_close: Option<OnClose>,
    actions: Vec<AnyElement>,
    children: Vec<AnyElement>,
}

impl Dialog {
    /// A dialog. `id` names it in the window; its close button is drawn as `{id}-close`.
    pub fn new(id: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            is_open: false,
            title: None,
            icon: None,
            wide: false,
            widest: false,
            unsaved: false,
            on_close: None,
            actions: Vec::new(),
            children: Vec::new(),
        }
    }

    pub fn is_open(mut self, open: bool) -> Self {
        self.is_open = open;
        self
    }

    /// The title, in the header.
    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// An icon before the title.
    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    /// The wide dialog, as RefineDialog's, as wide as the window allows up to its limit.
    pub fn wide(mut self, wide: bool) -> Self {
        self.wide = wide;
        self
    }

    /// The widest dialog, as AddProjectDialog's, which shows a configuration file's lines
    /// whole: the wide dialog's look at `--tm-dialog-widest`, as wide as the window allows.
    pub fn widest(mut self, widest: bool) -> Self {
        self.widest = widest;
        self
    }

    /// Whether it holds changes that closing it drops. Escape and a click on the backdrop then
    /// leave it open and say so; the close button still closes it.
    pub fn unsaved(mut self, unsaved: bool) -> Self {
        self.unsaved = unsaved;
        self
    }

    /// Called by the close button, Escape and a click on the backdrop.
    pub fn on_close(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(handler));
        self
    }

    /// The footer's buttons, at its right, as Blueprint's `DialogFooter` takes `actions`.
    /// Without them there is no footer.
    pub fn actions(mut self, actions: Vec<AnyElement>) -> Self {
        self.actions = actions;
        self
    }
}

impl ParentElement for Dialog {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Dialog {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let opened = window.use_keyed_state(
            SharedString::from(format!("{}-opened", self.id)),
            cx,
            |_, cx| Opened {
                open: false,
                focus: cx.focus_handle(),
                kept: false,
            },
        );
        let was_open = opened.read(cx).open;
        let focus = opened.read(cx).focus.clone();
        if was_open != self.is_open {
            opened.update(cx, |o, _| o.open = self.is_open);
        }
        if !self.is_open {
            return div().hidden().into_any_element();
        }
        if opened.read(cx).kept && !self.unsaved {
            opened.update(cx, |o, _| o.kept = false);
        }
        let kept = opened.read(cx).kept;
        let home = focus.clone();
        window.defer(cx, move |window, cx| {
            let lost = || {
                let focused = window.focused(cx);
                focused.is_none_or(|f| !f.is_rendered(window))
            };
            if !was_open || lost() {
                window.focus(&home, cx);
            }
        });
        let rest = State::Rest;
        let refine = self.wide || self.widest;
        let card = if refine {
            look::get(cx, "RefineDialog", "tm-refine: tm-refine", rest)
        } else {
            look::get(cx, "Dialog", "dialog: default", rest)
        };
        let header = look::get(cx, "Dialog", "dialog-header: default", rest);
        let footer = look::get(cx, "Dialog", "dialog-footer: default", rest);
        let screen = window.viewport_size();
        let width = if self.widest {
            size::dialog_widest(cx).min(screen.width - space::s6(cx) * 2.)
        } else if refine {
            size::dialog_wide(cx).min(screen.width - space::s6(cx) * 2.)
        } else {
            size::dialog(cx)
        };

        let close = Button::new(SharedString::from(format!("{}-close", self.id)))
            .variant(Variant::Minimal)
            .icon(IconName::X);
        let close = match self.on_close.clone() {
            Some(handler) => close.on_click(move |_, window, cx| handler(window, cx)),
            None => close,
        };
        let icon = self.icon.map(|icon| {
            div()
                .flex()
                .flex_none()
                .ml(-size::label_gap(cx))
                .mr(size::label_gap(cx) * 2.)
                .child(Icon::new(icon).color(colour::muted(cx)))
        });
        let title = self.title.map(|title| {
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(text::section(cx))
                .font_weight(text::bold_weight(cx))
                .child(title)
        });
        let head = box_of(type_of(div(), &header), &header)
            .flex()
            .flex_none()
            .items_center()
            .min_h(header.height)
            .children(icon)
            .children(title)
            .child(close);
        let mut head = head;
        let corners = &mut head.style().corner_radii;
        corners.bottom_left = Some(Pixels::ZERO.into());
        corners.bottom_right = Some(Pixels::ZERO.into());
        let body = div()
            .id(SharedString::from(format!("{}-body", self.id)))
            .flex_1()
            .m(size::form_gap(cx))
            .max_h(size::dialog_body_max(screen.height))
            .overflow_y_scroll()
            .children(self.children);
        let note = kept.then(|| {
            div()
                .debug_selector(|| "dialog-unsaved".into())
                .mr_auto()
                .child(
                    Text::new(TextRole::Note)
                        .child("What you typed is not saved. The close button drops it."),
                )
        });
        let foot = (kept || !self.actions.is_empty()).then(|| {
            box_of(type_of(div(), &footer), &footer)
                .flex()
                .justify_end()
                .items_center()
                .gap(size::alert_button_gap(cx))
                .children(note)
                .children(self.actions)
        });
        let card = box_of(type_of(div().id(self.id.clone()), &card), &card)
            .occlude()
            .flex()
            .flex_col()
            .w(width)
            .line_height(text::line_height(cx))
            .child(head)
            .child(body)
            .children(foot)
            .focus_trap(SharedString::from(format!("{}-trap", self.id)), &focus);

        let unsaved = self.unsaved;
        let dismiss = self.on_close.map(|close| -> OnClose {
            Rc::new(move |window, cx| {
                if unsaved {
                    opened.update(cx, |o, cx| {
                        o.kept = true;
                        cx.notify();
                    });
                } else {
                    close(window, cx);
                }
            })
        });
        stack::hold(self.id.clone(), Layer::Dialog, dismiss.clone(), window, cx);
        let mut backdrop = div()
            .id(SharedString::from(format!("{}-backdrop", self.id)))
            .occlude()
            .w(screen.width)
            .h(screen.height)
            .flex()
            .items_center()
            .justify_center()
            .bg(colour::backdrop(cx))
            .child(card);
        if let Some(handler) = dismiss {
            backdrop = backdrop.on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
                handler(window, cx)
            });
        }
        deferred(anchored().position(Point::default()).child(backdrop))
            .with_priority(1)
            .into_any_element()
    }
}
