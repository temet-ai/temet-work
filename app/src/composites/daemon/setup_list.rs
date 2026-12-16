//! SetupList: what this machine has of a local daemon's setup, a row each, with the command that
//! puts a missing part right and Copy, and Check again and Close in its head.

use std::rc::Rc;

use gpui::{App, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window, div};

use crate::components::controls::button::{Button, Size, Variant};
use crate::components::labels::icon::{Icon, IconName};
use crate::components::labels::text::{Text, TextRole};
use crate::components::lists::list_row::ListRow;
use crate::components::surfaces::cut_panel::CutPanel;
use crate::components::surfaces::section::{Section, SectionCard};
use crate::daemon::Action;
use crate::setup::{Setup, State, Step};
use crate::theme::{Intent, space};

type OnAction = Rc<dyn Fn(Action, &mut App)>;

#[derive(IntoElement)]
pub struct SetupList {
    setup: Setup,
    copied: Option<SharedString>,
    on_action: Option<OnAction>,
}

impl SetupList {
    pub fn new(setup: Setup) -> Self {
        Self {
            setup,
            copied: None,
            on_action: None,
        }
    }

    /// The command copied last, whose button says so.
    pub fn copied(mut self, command: Option<SharedString>) -> Self {
        self.copied = command;
        self
    }

    /// Takes Check again, Close and the copy of a command.
    pub fn on_action(mut self, handler: impl Fn(Action, &mut App) + 'static) -> Self {
        self.on_action = Some(Rc::new(handler));
        self
    }
}

/// The head's words, such as "Setup: 3 of 5 ready".
fn standing(setup: &Setup) -> String {
    match setup.ready() {
        _ if setup.checking => "Setup: checking".into(),
        (ready, parts) => format!("Setup: {ready} of {parts} ready"),
    }
}

impl RenderOnce for SetupList {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let press = |action: Action| {
            let handler = self.on_action.clone();
            move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
                if let Some(handler) = &handler {
                    handler(action.clone(), cx);
                }
            }
        };
        let buttons = div()
            .flex()
            .gap(space::s3(cx))
            .child(
                Button::new("setup-again")
                    .text("Check again")
                    .size(Size::Small)
                    .variant(Variant::Outlined)
                    .loading(self.setup.checking)
                    .on_click(press(Action::Setup)),
            )
            .child(
                Button::new("setup-close")
                    .text("Close")
                    .size(Size::Small)
                    .variant(Variant::Minimal)
                    .on_click(press(Action::CloseSetup)),
            );
        let rows: Vec<ListRow> = self
            .setup
            .steps
            .iter()
            .map(|step: &Step| {
                let (icon, intent) = match step.state {
                    State::Ready => (IconName::Tick, Intent::Success),
                    State::Missing => (IconName::WarningSign, Intent::Warning),
                    State::Differs | State::Told => (IconName::InfoSign, Intent::None),
                };
                let title = div()
                    .flex()
                    .items_center()
                    .gap(space::s3(cx))
                    .child(Icon::new(icon).intent(intent))
                    .child(step.name);
                let row = ListRow::new(title)
                    .meta(SharedString::from(step.found.clone()))
                    .inset(true);
                let Some(command) = &step.command else {
                    return row;
                };
                let copied = self.copied.as_ref().is_some_and(|c| c.as_ref() == command);
                row.child(Text::new(TextRole::Code).child(SharedString::from(command.clone())))
                    .end(
                        Button::new(SharedString::from(format!("setup-copy-{}", step.name)))
                            .text(if copied { "Copied" } else { "Copy" })
                            .size(Size::Small)
                            .variant(Variant::Outlined)
                            .on_click(press(Action::Copy(command.clone()))),
                    )
            })
            .collect();
        CutPanel::new().child(
            Section::new()
                .compact(true)
                .heading_level(2)
                .title(standing(&self.setup))
                .right_element(buttons)
                .child(SectionCard::new().padded(false).children(rows)),
        )
    }
}
