//! DaemonsDialog: the daemons this app knows, the one its window follows and the others to open,
//! and the fields that add one by name and socket.

use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    App, InteractiveElement, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window,
    div,
};

use crate::components::controls::button::{Button, Size, Variant};
use crate::components::controls::form_group::FormGroup;
use crate::components::controls::input_group::InputGroup;
use crate::components::labels::icon::IconName;
use crate::components::labels::text::{Text, TextRole};
use crate::components::overlays::dialog::Dialog;
use crate::theme::{Intent, colour, shape, space};

/// A daemon as the dialog lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DaemonEntry {
    pub name: SharedString,
    pub socket: PathBuf,
    /// The window the dialog is in follows it.
    pub here: bool,
    /// Another window follows it.
    pub open: bool,
    /// A person added it, and may take it off the list.
    pub added: bool,
}

/// What the dialog shows while it is open.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DaemonsDraft {
    pub entries: Vec<DaemonEntry>,
    pub name: SharedString,
    pub socket: SharedString,
    /// Why the last add, removal or opening was not done.
    pub problem: Option<SharedString>,
}

/// What a person does in the dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DaemonsEvent {
    /// Show the dialog, with the daemons there are now.
    List,
    Name(SharedString),
    Socket(SharedString),
    /// Open the daemon at this socket in a window of its own, or go to the window it has.
    Open(PathBuf),
    /// Keep the daemon at `socket` as `name`.
    Add {
        name: SharedString,
        socket: SharedString,
    },
    Remove(SharedString),
    Close,
}

type OnEvent = Rc<dyn Fn(&DaemonsEvent, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct DaemonsDialog {
    draft: DaemonsDraft,
    on_event: OnEvent,
}

impl DaemonsDialog {
    pub fn new(
        draft: DaemonsDraft,
        on_event: impl Fn(&DaemonsEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            draft,
            on_event: Rc::new(on_event),
        }
    }
}

impl RenderOnce for DaemonsDialog {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let on = self.on_event;
        let press = |event: DaemonsEvent| {
            let on = on.clone();
            move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut App| on(&event, window, cx)
        };
        let typed = |event: fn(SharedString) -> DaemonsEvent| {
            let on = on.clone();
            move |text: &SharedString, window: &mut Window, cx: &mut App| {
                on(&event(text.clone()), window, cx)
            }
        };
        let rows = self.draft.entries.into_iter().map(|entry| {
            let id = |what: &str| SharedString::from(format!("daemon-{what}-{}", entry.name));
            let selector = id("row");
            let end = if entry.here {
                Text::new(TextRole::Note)
                    .child("This window")
                    .into_any_element()
            } else {
                Button::new(id("open"))
                    .text(if entry.open { "Show window" } else { "Open" })
                    .size(Size::Small)
                    .variant(Variant::Outlined)
                    .on_click(press(DaemonsEvent::Open(entry.socket.clone())))
                    .into_any_element()
            };
            let remove = entry.added.then(|| {
                Button::new(id("remove"))
                    .icon(IconName::Trash)
                    .size(Size::Small)
                    .variant(Variant::Minimal)
                    .tooltip("Take off this list")
                    .on_click(press(DaemonsEvent::Remove(entry.name.clone())))
            });
            div()
                .debug_selector(move || selector.to_string())
                .flex()
                .items_center()
                .gap(space::s4(cx))
                .py(space::s3(cx))
                .border_b(shape::border(cx))
                .border_color(colour::edge_quiet(cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().truncate().child(entry.name.clone()))
                        .child(Text::new(TextRole::Note).min_w_0().child(
                            Text::new(TextRole::Code).child(entry.socket.display().to_string()),
                        )),
                )
                .child(div().flex_none().child(end))
                .children(remove.map(|button| div().flex_none().child(button)))
        });
        let filled = !self.draft.name.trim().is_empty() && !self.draft.socket.trim().is_empty();
        let add = DaemonsEvent::Add {
            name: self.draft.name.clone(),
            socket: self.draft.socket.clone(),
        };
        let (enter, entered) = (on.clone(), add.clone());
        let close = on.clone();
        let name = InputGroup::new("daemons-name")
            .fill(true)
            .value(self.draft.name)
            .on_change(typed(DaemonsEvent::Name));
        let socket = InputGroup::new("daemons-socket")
            .fill(true)
            .value(self.draft.socket)
            .on_change(typed(DaemonsEvent::Socket))
            .on_enter(move |_, window, cx| enter(&entered, window, cx));
        let fields = div()
            .child(FormGroup::new().label("Name").child(name))
            .child(
                FormGroup::new()
                    .label("Socket")
                    .help("temet-workd prints it when it starts, after “listening at”.")
                    .error(self.draft.problem)
                    .child(socket),
            );
        Dialog::new("daemons")
            .is_open(true)
            .title("Daemons")
            .on_close(move |window, cx| close(&DaemonsEvent::Close, window, cx))
            .actions(vec![
                Button::new("daemons-add")
                    .text("Add")
                    .intent(Intent::Primary)
                    .disabled(!filled)
                    .on_click(press(add))
                    .into_any_element(),
            ])
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(space::s5(cx))
                    .child(div().flex().flex_col().children(rows))
                    .child(fields),
            )
    }
}
