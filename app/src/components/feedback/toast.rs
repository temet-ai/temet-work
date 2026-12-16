//! Toast: a short message at the window's bottom right, with an icon in its intent's colour and
//! a close button, such as "Overturned on WATCH-51: ...". It stays until that or Escape closes it.

use std::rc::Rc;

use gpui::{
    App, FontWeight, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window, div,
};

use crate::components::controls::button::{Button, Variant};
use crate::components::labels::icon::{Icon, IconName};
use crate::components::look::{box_of, type_of};
use crate::components::overlays::stack::{self, Layer};
use crate::theme::look::{self, State};
use crate::theme::{Intent, colour, size};

type OnDismiss = Rc<dyn Fn(&mut Window, &mut App)>;

/// One toast: its message, icon and close button.
#[derive(IntoElement)]
pub struct Toast {
    title: Option<SharedString>,
    message: SharedString,
    icon: Option<IconName>,
    intent: Intent,
    on_dismiss: Option<OnDismiss>,
}

impl Toast {
    pub fn new(message: impl Into<SharedString>) -> Self {
        Self {
            title: None,
            message: message.into(),
            icon: None,
            intent: Intent::None,
            on_dismiss: None,
        }
    }

    /// A line in the heading weight above the message, such as what was not done.
    pub fn title(mut self, title: Option<SharedString>) -> Self {
        self.title = title;
        self
    }

    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    /// The icon's colour.
    pub fn intent(mut self, intent: Intent) -> Self {
        self.intent = intent;
        self
    }

    /// Called by the close button and Escape.
    pub fn on_dismiss(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_dismiss = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Toast {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let toast = match self.intent {
            Intent::Success => look::get(cx, "Toast", "intent-success", State::Rest),
            Intent::Warning => look::get(cx, "Toast", "intent-warning", State::Rest),
            Intent::Danger => look::get(cx, "Toast", "intent-danger", State::Rest),
            Intent::Primary => look::get(cx, "Toast", "intent-primary", State::Rest),
            Intent::None => {
                let mut plain = look::get(cx, "Toast", "intent-primary", State::Rest);
                plain.shadow = look::get(cx, "Dialog", "dialog: default", State::Rest).shadow;
                plain
            }
        };
        stack::hold("toast", Layer::Toast, self.on_dismiss.clone(), window, cx);
        let (narrowest, widest) = size::toast_width(cx);
        let mut close = Button::new("toast-close")
            .variant(Variant::Minimal)
            .icon(IconName::X);
        if let Some(handler) = self.on_dismiss {
            close = close.on_click(move |_, window, cx| handler(window, cx));
        }
        let ring = look::get(cx, "Button", "default", State::Rest);
        let close = div().rounded(ring.radius).shadow(ring.shadow).child(close);
        let tint = match self.intent {
            Intent::None => colour::muted(cx),
            intent => colour::intent_text(cx, intent),
        };
        let icon = self.icon.map(|icon| {
            div()
                .flex()
                .m(size::alert_footer_gap(cx))
                .mr(gpui::Pixels::ZERO)
                .child(Icon::new(icon).color(tint))
        });
        box_of(type_of(div(), &toast), &toast)
            .flex()
            .items_start()
            .min_h(toast.height)
            .min_w(narrowest)
            .max_w(widest)
            .children(icon)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .p(size::toast_message_pad(cx))
                    .children(
                        self.title
                            .map(|title| div().font_weight(FontWeight::SEMIBOLD).child(title)),
                    )
                    .child(self.message),
            )
            .child(
                div()
                    .flex_none()
                    .p(size::toast_button_pad(cx))
                    .pl(gpui::Pixels::ZERO)
                    .child(close),
            )
    }
}
