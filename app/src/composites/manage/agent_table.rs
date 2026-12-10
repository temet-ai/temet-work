//! AgentTable: the machine's agents, each with its runtime, model and effort and the groups that
//! use it, changed in place, and a row that adds one.

use gpui::{
    App, Entity, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window, div,
};
use temet_work_core::machine::{MachineAgent, MachineChange};

use crate::components::controls::button::{Button, Size as ButtonSize, Variant};
use crate::components::controls::input_group::{InputGroup, Size};
use crate::components::labels::icon::IconName;
use crate::components::labels::text::{Text, TextRole};
use crate::components::lists::html_table::HTMLTable;
use crate::components::lists::table_row::{TableRow, Td, Th};
use crate::composites::manage::manage_page::{
    AgentEdit, OnChange, agent_set, none_row, panel, remove_cell, send, tags, text_field,
};
use crate::theme::{Intent, size, space};

/// What the new agent's row holds while it is typed.
#[derive(Clone, Default)]
struct NewAgent {
    id: SharedString,
    runtime: SharedString,
    model: SharedString,
    effort: SharedString,
}

impl NewAgent {
    /// The agent to add, once it has an id, a runtime and a model.
    fn change(&self) -> Option<MachineChange> {
        let (id, runtime, model) = (self.id.trim(), self.runtime.trim(), self.model.trim());
        if id.is_empty() || runtime.is_empty() || model.is_empty() {
            return None;
        }
        let effort = self.effort.trim();
        Some(MachineChange::AgentAdd {
            id: id.to_string(),
            runtime: runtime.to_string(),
            model: model.to_string(),
            effort: (!effort.is_empty()).then(|| effort.to_string()),
        })
    }
}

/// An agent's field that sends `change` with the text typed when it differs from `current`; an
/// empty text is sent only when `keep_empty`.
fn field(
    id: String,
    current: String,
    window: &mut Window,
    cx: &mut App,
    on_change: Option<OnChange>,
    change: impl Fn(String) -> MachineChange + 'static,
    keep_empty: bool,
) -> InputGroup {
    let was = current.clone();
    text_field(id, &current, window, cx, move |text, window, cx| {
        if text != was && (keep_empty || !text.is_empty()) {
            send(&on_change, change(text.to_string()), window, cx);
        }
    })
}

#[derive(IntoElement)]
pub struct AgentTable {
    agents: Vec<MachineAgent>,
    revealed: Option<SharedString>,
    on_change: Option<OnChange>,
}

impl AgentTable {
    pub fn new(agents: Vec<MachineAgent>) -> Self {
        Self {
            agents,
            revealed: None,
            on_change: None,
        }
    }

    /// The row whose Remove shows without the pointer on it.
    pub fn revealed(mut self, row: Option<SharedString>) -> Self {
        self.revealed = row;
        self
    }

    pub fn on_change(mut self, on_change: Option<OnChange>) -> Self {
        self.on_change = on_change;
        self
    }
}

impl RenderOnce for AgentTable {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let cols = size::manage_columns(cx);
        let mut rows: Vec<TableRow> = self
            .agents
            .iter()
            .map(|a| {
                let on = self.on_change.clone();
                let runtime = field(
                    format!("manage-agent-{}-runtime", a.id),
                    a.runtime.clone(),
                    window,
                    cx,
                    on.clone(),
                    {
                        let id = a.id.clone();
                        move |text| agent_set(&id, AgentEdit::Runtime(text))
                    },
                    false,
                );
                let model = field(
                    format!("manage-agent-{}-model", a.id),
                    a.model.clone(),
                    window,
                    cx,
                    on.clone(),
                    {
                        let id = a.id.clone();
                        move |text| agent_set(&id, AgentEdit::Model(text))
                    },
                    false,
                );
                let effort = field(
                    format!("manage-agent-{}-effort", a.id),
                    a.effort.clone().unwrap_or_default(),
                    window,
                    cx,
                    on.clone(),
                    {
                        let id = a.id.clone();
                        move |text| agent_set(&id, AgentEdit::Effort(text))
                    },
                    true,
                )
                .placeholder("None");
                let end = if a.used_by.is_empty() {
                    let (id, on) = (a.id.clone(), on);
                    remove_cell(
                        format!("manage-remove-agent-{}", a.id),
                        self.revealed.as_deref() == Some(format!("agent-{}", a.id).as_str()),
                        move |window, cx| {
                            send(
                                &on,
                                MachineChange::AgentRemove { id: id.clone() },
                                window,
                                cx,
                            )
                        },
                    )
                } else {
                    Td::new("")
                };
                TableRow::new(format!("manage-agent-{}", a.id))
                    .centered(true)
                    .child(Td::element(Text::new(TextRole::Code).child(a.id.clone())))
                    .child(Td::element(runtime))
                    .child(Td::element(model))
                    .child(Td::element(div().max_w(cols.milestones).child(effort)))
                    .child(tags(&a.used_by, cx))
                    .child(end)
            })
            .collect();
        if rows.is_empty() {
            rows.push(none_row("manage-no-agents", "No agents"));
        }

        let draft: Entity<NewAgent> =
            window.use_keyed_state("manage-new-agent", cx, |_, _| NewAgent::default());
        let now = draft.read(cx).clone();
        let typed = |id: &'static str,
                     text: SharedString,
                     hint: &'static str,
                     set: fn(&mut NewAgent, SharedString)| {
            let draft = draft.clone();
            let field = InputGroup::new(id)
                .size(Size::Small)
                .fill(true)
                .placeholder(hint)
                .value(text)
                .on_change(move |text, _, cx| {
                    draft.update(cx, |d, cx| {
                        set(d, text.clone());
                        cx.notify();
                    });
                });
            div().max_w(cols.milestones).child(field)
        };
        let add = {
            let (draft, on, change) = (draft.clone(), self.on_change.clone(), now.change());
            Button::new("manage-add-agent")
                .variant(Variant::Solid)
                .intent(Intent::Primary)
                .size(ButtonSize::Small)
                .icon(IconName::Add)
                .tooltip("Add agent")
                .disabled(change.is_none())
                .on_click(move |_, window, cx| {
                    if let Some(change) = change.clone() {
                        send(&on, change, window, cx);
                        draft.update(cx, |d, cx| {
                            *d = NewAgent::default();
                            cx.notify();
                        });
                    }
                })
        };
        let new_row = TableRow::new("manage-new-agent-row")
            .centered(true)
            .child(Td::element(typed(
                "manage-new-agent-id",
                now.id.clone(),
                "New agent",
                |d, t| d.id = t,
            )))
            .child(Td::element(typed(
                "manage-new-agent-runtime",
                now.runtime.clone(),
                "Runtime",
                |d, t| d.runtime = t,
            )))
            .child(Td::element(typed(
                "manage-new-agent-model",
                now.model.clone(),
                "Model",
                |d, t| d.model = t,
            )))
            .child(Td::element(
                div()
                    .flex()
                    .items_center()
                    .gap(space::s2(cx))
                    .child(
                        typed(
                            "manage-new-agent-effort",
                            now.effort.clone(),
                            "Effort",
                            |d, t| d.effort = t,
                        )
                        .w(cols.milestones),
                    )
                    .child(add),
            ))
            .child(Td::new(""))
            .child(Td::new(""));
        rows.push(new_row);
        let table = HTMLTable::new()
            .compact(true)
            .colgroup([
                Some(cols.id),
                None,
                Some(cols.milestones),
                Some(cols.stages),
                Some(cols.agent),
                Some(cols.end),
            ])
            .thead(["Agent", "Runtime", "Model", "Effort", "Used by", ""].map(Th::new));
        panel("Agents", table.tbody(rows))
    }
}
