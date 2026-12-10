//! ProjectTable: the machine's projects, each with its authors, its checkout and the groups that
//! take it, changed in place.

use gpui::{App, IntoElement, ParentElement, RenderOnce, SharedString, Window};
use temet_work_core::machine::{MachineChange, MachineProject};

use crate::components::controls::toggle_group::ToggleGroup;
use crate::components::labels::text::{Text, TextRole};
use crate::components::lists::html_table::HTMLTable;
use crate::components::lists::table_row::{TableRow, Td, Th};
use crate::composites::manage::manage_page::{
    OnChange, none_row, panel, remove_cell, send, tags, text_field,
};
use crate::theme::size;

/// The author counts offered besides the one a project has.
const AUTHORS: [&str; 5] = ["main", "1", "2", "3", "4"];

#[derive(IntoElement)]
pub struct ProjectTable {
    projects: Vec<MachineProject>,
    focus: Option<SharedString>,
    revealed: Option<SharedString>,
    on_change: Option<OnChange>,
}

impl ProjectTable {
    pub fn new(projects: Vec<MachineProject>) -> Self {
        Self {
            projects,
            focus: None,
            revealed: None,
            on_change: None,
        }
    }

    /// The project drawn selected.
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

impl RenderOnce for ProjectTable {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let cols = size::manage_columns(cx);
        let rows: Vec<TableRow> = self
            .projects
            .iter()
            .map(|p| {
                let mut options: Vec<SharedString> = AUTHORS.map(SharedString::from).to_vec();
                if !p.authors.is_empty() && !AUTHORS.contains(&p.authors.as_str()) {
                    options.push(p.authors.clone().into());
                }
                let (id, authors, path) = (p.id.clone(), p.authors.clone(), p.path.clone());
                let by_authors = self.on_change.clone();
                let by_path = self.on_change.clone();
                let by_remove = self.on_change.clone();
                let authors_group =
                    ToggleGroup::new(format!("manage-project-{id}-authors"), options)
                        .chosen(vec![authors.clone().into()])
                        .on_toggle({
                            let id = id.clone();
                            move |value, window, cx| {
                                if value.as_ref() != authors {
                                    send(
                                        &by_authors,
                                        MachineChange::ProjectSet {
                                            id: id.clone(),
                                            authors: Some(value.to_string()),
                                            path: None,
                                        },
                                        window,
                                        cx,
                                    );
                                }
                            }
                        });
                let path_field =
                    text_field(format!("manage-project-{id}-path"), &path, window, cx, {
                        let (id, was) = (id.clone(), path.clone());
                        move |text, window, cx| {
                            if text != was && !text.is_empty() {
                                send(
                                    &by_path,
                                    MachineChange::ProjectSet {
                                        id: id.clone(),
                                        authors: None,
                                        path: Some(text.to_string()),
                                    },
                                    window,
                                    cx,
                                );
                            }
                        }
                    })
                    .placeholder("No checkout on this machine");
                let selected = self.focus.as_deref() == Some(p.id.as_str());
                TableRow::new(format!("manage-project-{}", p.id))
                    .centered(true)
                    .selected(selected)
                    .child(Td::element(Text::new(TextRole::Code).child(p.id.clone())))
                    .child(Td::element(authors_group))
                    .child(Td::element(path_field))
                    .child(tags(&p.groups, cx))
                    .child(remove_cell(
                        format!("manage-remove-project-{}", p.id),
                        self.revealed.as_deref() == Some(format!("project-{}", p.id).as_str()),
                        {
                            let id = p.id.clone();
                            move |window, cx| {
                                send(
                                    &by_remove,
                                    MachineChange::ProjectRemove { id: id.clone() },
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
                Some(cols.milestones + cols.stages),
                Some(cols.agent),
                Some(cols.end),
            ])
            .thead(["Project", "Authors", "Checkout", "Groups", ""].map(Th::new));
        let table = if rows.is_empty() {
            table.tbody([none_row("manage-no-projects", "No projects")])
        } else {
            table.tbody(rows)
        };
        panel("Projects", table)
    }
}
