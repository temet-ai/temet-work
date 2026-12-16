//! ConnectionNotice: what is wrong between the window and the daemon, the action to take first,
//! the others beside it, the facts under Details, and SetupList while the setup is checked.

use std::rc::Rc;

use gpui::{App, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window, div};

use crate::components::controls::button::{Button, Variant};
use crate::components::feedback::callout::Callout;
use crate::components::lists::property_list::{LabelWidth, PropertyItem, PropertyList};
use crate::components::surfaces::cut_panel::CutPanel;
use crate::composites::daemon::setup_list::SetupList;
use crate::daemon::Action;
use crate::setup::Setup;
use crate::theme::{Intent, space};

/// What the window tells the person above the page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Notice {
    pub intent: Intent,
    pub title: SharedString,
    /// The lines under the title.
    pub lines: Vec<SharedString>,
    /// What the person can do, the first the one to take.
    pub actions: Vec<NoticeAction>,
    /// Labels and values shown under Details.
    pub details: Vec<(SharedString, SharedString)>,
    /// The setup, while it is open.
    pub setup: Option<Setup>,
}

/// A button of a [`Notice`].
#[derive(Clone, Debug, PartialEq)]
pub struct NoticeAction {
    pub action: Action,
    pub text: SharedString,
    /// Whether it is the one to take first.
    pub primary: bool,
    /// Whether what it started is under way.
    pub busy: bool,
}

/// Takes the action a person pressed.
pub type OnAction = Rc<dyn Fn(Action, &mut App)>;
type OnDetails = Rc<dyn Fn(&mut App)>;

#[derive(IntoElement)]
pub struct ConnectionNotice {
    id: SharedString,
    notice: Notice,
    open: bool,
    copied: Option<SharedString>,
    on_action: Option<OnAction>,
    on_details: Option<OnDetails>,
    on_close: Option<OnDetails>,
}

impl ConnectionNotice {
    /// A notice. `id` starts the ids of its buttons.
    pub fn new(id: impl Into<SharedString>, notice: Notice) -> Self {
        Self {
            id: id.into(),
            notice,
            open: false,
            copied: None,
            on_action: None,
            on_details: None,
            on_close: None,
        }
    }

    /// Shows the details.
    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    /// The command copied last, whose button says so.
    pub fn copied(mut self, command: Option<SharedString>) -> Self {
        self.copied = command;
        self
    }

    pub fn on_action(mut self, handler: Option<OnAction>) -> Self {
        self.on_action = handler;
        self
    }

    /// Called when the person opens or closes the details.
    pub fn on_details(mut self, handler: impl Fn(&mut App) + 'static) -> Self {
        self.on_details = Some(Rc::new(handler));
        self
    }

    /// Puts Dismiss on a notice of something that needs nothing from the person.
    pub fn on_close(mut self, handler: impl Fn(&mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(handler));
        self
    }
}

/// A button's id for `action`, such as `notice-retry`.
fn name(action: &Action) -> &'static str {
    match action {
        Action::Retry => "retry",
        Action::Start => "start",
        Action::OpenApp => "open-app",
        Action::Setup => "setup",
        Action::CloseSetup => "close-setup",
        Action::AddProject => "add-project",
        Action::Copy(_) => "copy",
    }
}

impl RenderOnce for ConnectionNotice {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.id;
        let mut callout = Callout::new()
            .intent(self.notice.intent)
            .title(self.notice.title);
        for line in self.notice.lines {
            callout = callout.child(line);
        }
        let busy = self.notice.actions.iter().any(|a| a.busy);
        let mut buttons: Vec<Button> = Vec::new();
        if let Some(on_action) = &self.on_action {
            for a in self.notice.actions {
                let on_action = on_action.clone();
                let copied = matches!(&a.action, Action::Copy(text)
                    if self.copied.as_ref().is_some_and(|c| c.as_ref() == text));
                let action = a.action;
                let button = Button::new(SharedString::from(format!("{id}-{}", name(&action))))
                    .text(if copied { "Copied".into() } else { a.text })
                    .loading(a.busy)
                    .disabled(busy && !a.busy)
                    .on_click(move |_, _, cx| on_action(action.clone(), cx));
                buttons.push(if a.primary {
                    button.intent(Intent::Primary)
                } else {
                    button.variant(Variant::Outlined)
                });
            }
        }
        if let (false, Some(on_details)) = (self.notice.details.is_empty(), self.on_details) {
            buttons.push(
                Button::new(SharedString::from(format!("{id}-details")))
                    .text(if self.open { "Hide details" } else { "Details" })
                    .variant(Variant::Minimal)
                    .on_click(move |_, _, cx| on_details(cx)),
            );
        }
        if let Some(on_close) = self.on_close {
            buttons.push(
                Button::new(SharedString::from(format!("{id}-dismiss")))
                    .text("Dismiss")
                    .variant(Variant::Minimal)
                    .on_click(move |_, _, cx| on_close(cx)),
            );
        }
        if !buttons.is_empty() {
            callout = callout.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(space::s3(cx))
                    .mt(space::s4(cx))
                    .children(buttons),
            );
        }
        let details = (self.open && !self.notice.details.is_empty()).then(|| {
            let items = self.notice.details.into_iter();
            CutPanel::new().padded(true).child(
                PropertyList::new(
                    items
                        .map(|(label, value)| PropertyItem::new(label, value).mono(true))
                        .collect(),
                )
                .label_width(LabelWidth::Narrow),
            )
        });
        let setup = self.notice.setup.zip(self.on_action).map(|(setup, act)| {
            SetupList::new(setup)
                .copied(self.copied)
                .on_action(move |action, cx| act(action, cx))
        });
        div()
            .flex()
            .flex_col()
            .gap(space::s5(cx))
            .child(callout)
            .children(details)
            .children(setup)
    }
}
