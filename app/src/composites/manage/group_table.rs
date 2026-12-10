//! GroupTable: the machine's groups, each with the projects it takes, its milestones, its stages
//! and its agent, changed in place.

use gpui::{App, IntoElement, ParentElement, RenderOnce, SharedString, Window, div};
use temet_work_core::machine::{MachineChange, MachineGroup};
use temet_work_core::model::Step;

use crate::components::controls::toggle_group::ToggleGroup;
use crate::components::labels::text::{Text, TextRole};
use crate::components::lists::html_table::HTMLTable;
use crate::components::lists::table_row::{TableRow, Td, Th};
use crate::composites::manage::manage_page::{
    GroupEdit, OnChange, group_set, none_row, panel, remove_cell, send, text_field, toggled,
};
use crate::theme::size;

/// The milestones as a field holds them, comma separated.
fn milestone_words(list: &[String]) -> String {
    list.join(", ")
}

/// The milestones a field's text names.
pub fn milestone_list(text: &str) -> Vec<String> {
    text.split(',')
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(str::to_string)
        .collect()
}

#[derive(IntoElement)]
pub struct GroupTable {
    groups: Vec<MachineGroup>,
    projects: Vec<SharedString>,
    agents: Vec<SharedString>,
    focus: Option<SharedString>,
    revealed: Option<SharedString>,
    on_change: Option<OnChange>,
}

impl GroupTable {
    /// The groups, with the ids of the projects and agents a group can take.
    pub fn new(
        groups: Vec<MachineGroup>,
        projects: Vec<SharedString>,
        agents: Vec<SharedString>,
    ) -> Self {
        Self {
            groups,
            projects,
            agents,
            focus: None,
            revealed: None,
            on_change: None,
        }
    }

    /// The project whose groups are drawn selected.
    pub fn focus(mut self, project: Option<SharedString>) -> Self {
        self.focus = project;
        self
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

impl RenderOnce for GroupTable {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let cols = size::manage_columns(cx);
        let stages: Vec<SharedString> = Step::ALL.map(|s| SharedString::from(s.name())).to_vec();
        let rows: Vec<TableRow> = self
            .groups
            .iter()
            .map(|g| {
                let id = g.id.clone();
                let on = self.on_change.clone();
                let projects =
                    ToggleGroup::new(format!("manage-group-{id}-projects"), self.projects.clone())
                        .chosen(g.projects.iter().cloned().map(Into::into).collect())
                        .empty("No projects")
                        .on_toggle({
                            let (all, list, id, on) = (
                                self.projects.clone(),
                                g.projects.clone(),
                                id.clone(),
                                on.clone(),
                            );
                            move |value, window, cx| {
                                let change = group_set(
                                    &id,
                                    GroupEdit::Projects(toggled(&all, &list, value)),
                                );
                                send(&on, change, window, cx);
                            }
                        });
                let milestones = text_field(
                    format!("manage-group-{id}-milestones"),
                    &milestone_words(&g.milestones),
                    window,
                    cx,
                    {
                        let (list, id, on) = (g.milestones.clone(), id.clone(), on.clone());
                        move |text, window, cx| {
                            let now = milestone_list(text);
                            if now != list {
                                let change = group_set(&id, GroupEdit::Milestones(now));
                                send(&on, change, window, cx);
                            }
                        }
                    },
                )
                .placeholder("Every milestone");
                let does = ToggleGroup::new(format!("manage-group-{id}-does"), stages.clone())
                    .chosen(g.does.iter().cloned().map(Into::into).collect())
                    .on_toggle({
                        let (all, list, id, on) =
                            (stages.clone(), g.does.clone(), id.clone(), on.clone());
                        move |value, window, cx| {
                            let change =
                                group_set(&id, GroupEdit::Does(toggled(&all, &list, value)));
                            send(&on, change, window, cx);
                        }
                    });
                let agent =
                    ToggleGroup::new(format!("manage-group-{id}-agent"), self.agents.clone())
                        .chosen(vec![g.agent.clone().into()])
                        .empty("No agents")
                        .on_toggle({
                            let (current, id, on) = (g.agent.clone(), id.clone(), on.clone());
                            move |value, window, cx| {
                                if value.as_ref() != current {
                                    let change =
                                        group_set(&id, GroupEdit::Agent(value.to_string()));
                                    send(&on, change, window, cx);
                                }
                            }
                        });
                let name =
                    (g.name != g.id).then(|| Text::new(TextRole::Note).child(g.name.clone()));
                let selected = self
                    .focus
                    .as_ref()
                    .is_some_and(|p| g.projects.iter().any(|q| q == p.as_ref()));
                TableRow::new(format!("manage-group-{}", g.id))
                    .centered(true)
                    .selected(selected)
                    .child(Td::lines(
                        div()
                            .child(Text::new(TextRole::Code).child(g.id.clone()))
                            .children(name),
                    ))
                    .child(Td::element(projects))
                    .child(Td::element(milestones))
                    .child(Td::element(does))
                    .child(Td::element(agent))
                    .child(remove_cell(
                        format!("manage-remove-group-{}", g.id),
                        self.revealed.as_deref() == Some(format!("group-{}", g.id).as_str()),
                        {
                            let (id, on) = (g.id.clone(), on);
                            move |window, cx| {
                                send(
                                    &on,
                                    MachineChange::GroupRemove { id: id.clone() },
                                    window,
                                    cx,
                                )
                            }
                        },
                    ))
            })
            .collect();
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
            .thead(["Group", "Projects", "Milestones", "Stages", "Agent", ""].map(Th::new));
        let table = if rows.is_empty() {
            table.tbody([none_row("manage-no-groups", "No groups")])
        } else {
            table.tbody(rows)
        };
        panel("Groups", table)
    }
}
