//! HoldControl (`temet-holdcontrol`): whether temet-work's daemon is running or held, and the one
//! control that holds or resumes it. Holding stops new work in every project (agents at work
//! finish their turn), so it sits with what spans the window, in a StatusBar.
//!
//! The window draws the `inline` form, the one the radar page uses: one line with no heading,
//! "Daemon", the state and the button. Running shows its status and Hold. Held, it says for how
//! long, with since when on hover, and Resume in the attention colour. With no daemon answering
//! it says so and there is nothing to press. While a hold or resume is sent its button is busy; a
//! failure shows after the button as the Error icon and "Not held" or "Not resumed" in the danger
//! colour, with its reason on hover. The form with a heading, for a side column, is not built:
//! the window does not use it. The state and the button's word change at once; the tick that
//! moves them is not built.

use std::rc::Rc;

use gpui::{App, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window, div};

use crate::components::controls::button::{Button, Size, Variant};
use crate::components::labels::attention_text::AttentionText;
use crate::components::labels::icon::{Icon, IconName};
use crate::components::labels::status_tag::{Status, StatusTag};
use crate::components::labels::text::{Text, TextRole};
use crate::components::overlays::tooltip::Tooltip;
use crate::theme::space;

/// A command HoldControl sends: Hold or Resume.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoldCommand {
    Hold,
    Resume,
}

type OnPress = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct HoldControl {
    held: bool,
    held_since: Option<SharedString>,
    held_for: Option<SharedString>,
    answering: bool,
    pending: Option<HoldCommand>,
    failed: Option<HoldCommand>,
    error: Option<SharedString>,
    on_hold: Option<OnPress>,
    on_resume: Option<OnPress>,
    title: SharedString,
}

impl HoldControl {
    /// The inline control for a daemon that is `held` or not, as the view says.
    pub fn new(held: bool) -> Self {
        Self {
            held,
            held_since: None,
            held_for: None,
            answering: true,
            pending: None,
            failed: None,
            error: None,
            on_hold: None,
            on_resume: None,
            title: "Daemon".into(),
        }
    }

    /// When the hold began, such as 14:52.
    pub fn held_since(mut self, since: Option<SharedString>) -> Self {
        self.held_since = since;
        self
    }

    /// How long it has held, such as "38 min" or "under a minute".
    pub fn held_for(mut self, held_for: Option<SharedString>) -> Self {
        self.held_for = held_for;
        self
    }

    /// False while no daemon answers on its socket: the control says so and there is nothing to
    /// press.
    pub fn answering(mut self, answering: bool) -> Self {
        self.answering = answering;
        self
    }

    /// A hold or resume the window is sending: its button is busy.
    pub fn pending(mut self, pending: Option<HoldCommand>) -> Self {
        self.pending = pending;
        self
    }

    /// Which command failed, for the note: "Not held" or "Not resumed".
    pub fn failed(mut self, failed: Option<HoldCommand>) -> Self {
        self.failed = failed;
        self
    }

    /// Why the last hold or resume failed, shown on hover over the note, with the button left as
    /// it was, so pressing it sends again.
    pub fn error(mut self, error: Option<SharedString>) -> Self {
        self.error = error;
        self
    }

    /// Holds the daemon (`temet-work hold`).
    pub fn on_hold(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_hold = Some(Rc::new(handler));
        self
    }

    /// Resumes it (`temet-work resume`).
    pub fn on_resume(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_resume = Some(Rc::new(handler));
        self
    }

    /// The word before the state; "Daemon" when left out.
    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = title.into();
        self
    }
}

impl RenderOnce for HoldControl {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = if !self.answering {
            StatusTag::new(Status::Failed)
                .children("Not answering")
                .into_any_element()
        } else if self.held {
            // One fact once: how long it has held, with since when on hover.
            let words = match (&self.held_for, &self.held_since) {
                (Some(held_for), _) => format!("Held for {held_for}"),
                (None, Some(since)) => format!("Held since {since}"),
                (None, None) => "Held".to_string(),
            };
            let hover = match &self.held_since {
                Some(since) => format!("Since {since}"),
                None => "Held".to_string(),
            };
            Tooltip::new("hold-held", hover)
                .compact(true)
                .child(
                    div().flex().child(
                        AttentionText::new()
                            .flex()
                            .items_center()
                            .gap(space::s2(cx))
                            .child(Icon::new(IconName::Pause))
                            .child(words),
                    ),
                )
                .into_any_element()
        } else {
            StatusTag::new(Status::Running).into_any_element()
        };
        let button = self.answering.then(|| {
            let (command, icon, words, handler) = if self.held {
                (
                    HoldCommand::Resume,
                    IconName::Play,
                    "Resume",
                    self.on_resume,
                )
            } else {
                (HoldCommand::Hold, IconName::Pause, "Hold", self.on_hold)
            };
            let mut button = Button::new("hold-button")
                .size(Size::Small)
                .variant(Variant::Outlined)
                .icon(icon)
                .text(words)
                .loading(self.pending == Some(command));
            if self.held {
                button = button.attention(true);
            }
            if let Some(handler) = handler {
                button = button.on_click(move |_, window, cx| handler(window, cx));
            }
            button
        });
        let failure = self.error.map(|why| {
            let title = match self.failed {
                Some(HoldCommand::Resume) => "Not resumed",
                _ => "Not held",
            };
            Tooltip::new("hold-failed", why).compact(true).child(
                div().flex().child(
                    Text::new(TextRole::Danger)
                        .flex()
                        .items_center()
                        .gap(space::s2(cx))
                        .child(Icon::new(IconName::Error))
                        .child(title),
                ),
            )
        });
        div()
            .flex()
            .items_center()
            .gap(space::s3(cx))
            .min_w_0()
            .whitespace_nowrap()
            .child(Text::new(TextRole::Muted).child(self.title))
            .child(state)
            .children(button)
            .children(failure)
    }
}
