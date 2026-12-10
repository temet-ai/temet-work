//! ManagePage: the machine's projects, groups and agents as three tables, each value changed in place
//! and handed back as one [`MachineChange`].

use std::rc::Rc;

use gpui::{
    App, ElementId, Entity, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window,
    div, px,
};
use temet_work_core::machine::{MachineChange, MachineView};

use crate::components::controls::button::{Button, Size, Variant};
use crate::components::controls::input_group::{InputGroup, Size as FieldSize};
use crate::components::labels::icon::IconName;
use crate::components::labels::tag::Tag;
use crate::components::lists::html_table::HTMLTable;
use crate::components::lists::reveal::reveal_if;
use crate::components::lists::table_row::{TableRow, Td};
use crate::components::surfaces::cut_panel::CutPanel;
use crate::components::surfaces::section::{Section, SectionCard};
use crate::composites::manage::agent_table::AgentTable;
use crate::composites::manage::group_table::GroupTable;
use crate::composites::manage::project_table::ProjectTable;
use crate::composites::navigation::page_header::{PageFact, PageHeader};
use crate::theme::space;

/// Called with each change a person makes.
pub type OnChange = Rc<dyn Fn(MachineChange, &mut Window, &mut App)>;

/// Hands `change` to `on_change`, when there is one.
pub(super) fn send(
    on_change: &Option<OnChange>,
    change: MachineChange,
    window: &mut Window,
    cx: &mut App,
) {
    if let Some(handler) = on_change {
        handler(change, window, cx);
    }
}

/// The one value of a group a person changed.
pub(super) enum GroupEdit {
    Projects(Vec<String>),
    Milestones(Vec<String>),
    Does(Vec<String>),
    Agent(String),
}

/// The change that sets what `edit` holds on the group `id` and leaves the rest.
pub(super) fn group_set(id: &str, edit: GroupEdit) -> MachineChange {
    let mut change = MachineChange::GroupSet {
        id: id.to_string(),
        name: None,
        projects: None,
        milestones: None,
        does: None,
        agent: None,
    };
    if let MachineChange::GroupSet {
        projects,
        milestones,
        does,
        agent,
        ..
    } = &mut change
    {
        match edit {
            GroupEdit::Projects(v) => *projects = Some(v),
            GroupEdit::Milestones(v) => *milestones = Some(v),
            GroupEdit::Does(v) => *does = Some(v),
            GroupEdit::Agent(v) => *agent = Some(v),
        }
    }
    change
}

/// The one value of an agent a person changed.
pub(super) enum AgentEdit {
    Runtime(String),
    Model(String),
    Effort(String),
}

/// The change that sets what `edit` holds on the agent `id` and leaves the rest.
pub(super) fn agent_set(id: &str, edit: AgentEdit) -> MachineChange {
    let (mut runtime, mut model, mut effort) = (None, None, None);
    match edit {
        AgentEdit::Runtime(v) => runtime = Some(v),
        AgentEdit::Model(v) => model = Some(v),
        AgentEdit::Effort(v) => effort = Some(v),
    }
    MachineChange::AgentSet {
        id: id.to_string(),
        runtime,
        model,
        effort,
    }
}

/// `list` with `value` taken out when it is in, else put in, in the order of `all`.
pub fn toggled(all: &[SharedString], list: &[String], value: &str) -> Vec<String> {
    all.iter()
        .map(SharedString::as_ref)
        .filter(|item| (*item == value) != list.iter().any(|l| l == item))
        .map(str::to_string)
        .collect()
}

/// A table's panel: its title, then the table.
pub(super) fn panel(title: &'static str, table: HTMLTable) -> CutPanel {
    CutPanel::new().child(
        Section::new()
            .compact(true)
            .heading_level(2)
            .title(title)
            .child(SectionCard::new().padded(false).child(table)),
    )
}

/// A row saying the table has nothing in it.
pub(super) fn none_row(id: &'static str, text: &'static str) -> TableRow {
    TableRow::new(id).child(Td::new(text).col_span(true))
}

/// A field that keeps what is typed until Escape, and hands the text to `enter` on Enter; it
/// shows `current` while nothing is typed.
pub(super) fn text_field(
    id: String,
    current: &str,
    window: &mut Window,
    cx: &mut App,
    enter: impl Fn(&str, &mut Window, &mut App) + 'static,
) -> InputGroup {
    let draft: Entity<Option<SharedString>> =
        window.use_keyed_state(ElementId::Name(format!("{id}-draft").into()), cx, |_, _| {
            None
        });
    let shown = draft
        .read(cx)
        .clone()
        .unwrap_or_else(|| current.to_string().into());
    let (typed, cleared) = (draft.clone(), draft);
    InputGroup::new(ElementId::Name(id.into()))
        .size(FieldSize::Small)
        .fill(true)
        .value(shown)
        .on_change(move |text, _, cx| {
            typed.update(cx, |d, cx| {
                *d = Some(text.clone());
                cx.notify();
            });
        })
        .on_enter(move |text, window, cx| enter(text.trim(), window, cx))
        .on_escape(move |_, cx| {
            cleared.update(cx, |d, cx| {
                *d = None;
                cx.notify();
            });
        })
}

/// The cell of a row's Remove, shown on the row under the pointer.
pub(super) fn remove_cell(
    id: String,
    shown: bool,
    handler: impl Fn(&mut Window, &mut App) + 'static,
) -> Td {
    Td::element(reveal_if(
        Button::new(id)
            .variant(Variant::Minimal)
            .size(Size::Small)
            .icon(IconName::Trash)
            .tooltip("Remove")
            .on_click(move |_, window, cx| handler(window, cx)),
        shown,
    ))
}

/// The groups or agents named in a cell, as tags; "None" when there are none.
pub(super) fn tags(names: &[String], cx: &App) -> Td {
    Td::element(
        div()
            .flex()
            .flex_wrap()
            .gap(space::s1(cx))
            .children(names.iter().map(|n| Tag::new(n.clone()))),
    )
}

#[derive(IntoElement)]
pub struct ManagePage {
    machine: MachineView,
    focus: Option<SharedString>,
    revealed: Option<SharedString>,
    on_change: Option<OnChange>,
}

impl ManagePage {
    /// ManagePage showing what the machine file lists.
    pub fn new(machine: MachineView) -> Self {
        Self {
            machine,
            focus: None,
            revealed: None,
            on_change: None,
        }
    }

    /// The project the person came to Manage for: its row and the rows of the groups that take it
    /// are drawn selected.
    pub fn focus(mut self, project: Option<SharedString>) -> Self {
        self.focus = project;
        self
    }

    /// The row, such as `group-night-watch`, whose Remove shows without the pointer on it.
    pub fn revealed(mut self, row: Option<SharedString>) -> Self {
        self.revealed = row;
        self
    }

    /// Called with each change a person makes.
    pub fn on_change(
        mut self,
        handler: impl Fn(MachineChange, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for ManagePage {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let m = self.machine;
        let fact = |label: &'static str, n: usize| PageFact {
            label: label.into(),
            value: n.to_string().into(),
            icon: None,
        };
        let facts = vec![
            fact("Projects", m.projects.len()),
            fact("Groups", m.groups.len()),
            fact("Agents", m.agents.len()),
        ];
        let projects: Vec<SharedString> = m.projects.iter().map(|p| p.id.clone().into()).collect();
        let agents: Vec<SharedString> = m.agents.iter().map(|a| a.id.clone().into()).collect();
        div()
            .flex()
            .flex_col()
            .gap(space::s5(cx))
            .min_w(px(0.))
            .child(PageHeader::new("Manage").facts(facts))
            .child(
                ProjectTable::new(m.projects)
                    .focus(self.focus.clone())
                    .revealed(self.revealed.clone())
                    .on_change(self.on_change.clone()),
            )
            .child(
                GroupTable::new(m.groups, projects, agents)
                    .focus(self.focus)
                    .revealed(self.revealed.clone())
                    .on_change(self.on_change.clone()),
            )
            .child(
                AgentTable::new(m.agents)
                    .revealed(self.revealed)
                    .on_change(self.on_change),
            )
    }
}
