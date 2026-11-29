//! SideNav (`temet-sidenav`): temet-work's left column, and only that: the projects in their
//! areas, and under each project the groups working on it with their agents, laid out as Herdr's
//! sidebar is. It takes no children: the daemon's hold has its place in the StatusBar, and what a
//! person does to an agent is in its issue's menu.
//!
//! Each area is a CutPanel whose name folds it with plus and minus; the area holding the project
//! on screen has the moving hue edge unless `here` is off. A project's row has a tile in the
//! project's colour with letters no other project's tile has ([`tile_text`]), its name in capitals
//! in the code face, a rule in its colour to the fold column (full on the project on screen, whose
//! row takes the selected wash) and, when something waits on the person, the Notifications icon
//! and the count; a click shows the project. Projects in no area follow the areas, outside any
//! panel. Under a project, each group's name and milestones, and its agents joined by a bracket in
//! the project's colour: the agent's name, what it is on, and its state only when it is not the
//! usual one, or what became of the person's stop of it. A folded area or project says what it
//! holds. With `collapsed` the column is the rail: the project tiles in a column, the one on
//! screen selected, the Notifications icon on one that waits. It goes in AppShell's `nav`.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext, IntoElement, ParentElement, RenderOnce, SharedString,
    StatefulInteractiveElement, Styled, Window, div,
};

use crate::components::attention_text::AttentionText;
use crate::components::button::{Button, Size, Variant};
use crate::components::cut_panel::CutPanel;
use crate::components::icon::{Icon, IconName};
use crate::components::status_tag::{Status, StatusTag};
use crate::components::tooltip::{Placement, Tooltip};
use crate::components::{Class, DragGhost, ProjectColour, classed, pressable};
use crate::composites::group_list::AgentDrag;
use crate::theme::{size, space};

/// An agent under its group.
#[derive(Clone, Debug, PartialEq)]
pub struct SideNavAgent {
    /// The agent's id, as `selected_agent` and `on_select_agent` take it.
    pub id: SharedString,
    /// The agent's name, such as author-71.
    pub name: SharedString,
    /// What it works on, such as an issue key, in the code face after the name.
    pub on: Option<SharedString>,
    /// The text shown on hover over the row, such as "omit · opus".
    pub detail: Option<SharedString>,
    /// Its state, shown as a StatusTag unless it is the nav's `usual` state.
    pub status: Status,
    /// A stop the person sent is on its way: "Stopping" in place of the state.
    pub stopping: bool,
    /// Why the person's stop failed: the Error icon and "Not stopped" in place of the state, and
    /// the reason under the row, in the danger colour.
    pub stop_error: Option<SharedString>,
    /// The person stopped the agent: the Stop icon and "Stopped by you" in place of the state, in
    /// the attention colour.
    pub stopped: bool,
}

impl SideNavAgent {
    /// A running agent with nothing else to say.
    pub fn new(id: impl Into<SharedString>, status: Status) -> Self {
        let id = id.into();
        Self {
            name: id.clone(),
            id,
            on: None,
            detail: None,
            status,
            stopping: false,
            stop_error: None,
            stopped: false,
        }
    }
}

/// A group working on a project, with its agents.
#[derive(Clone, Debug, PartialEq)]
pub struct SideNavGroup {
    pub id: SharedString,
    pub name: SharedString,
    /// Muted text after the name, such as the milestones the group takes.
    pub note: Option<SharedString>,
    /// The group's agents, in order. A group with none shows its name alone.
    pub agents: Vec<SideNavAgent>,
}

/// A project in an area, or in none.
#[derive(Clone, Debug, PartialEq)]
pub struct SideNavProject {
    /// The project's id, as `selected` and `on_select` take it.
    pub id: SharedString,
    pub name: SharedString,
    /// The project's own logo for its tile; without one the tile shows [`tile_text`] of its name.
    pub icon: Option<IconName>,
    /// The project's colour; without one the nth project down the column takes colour
    /// n mod 4 + 1.
    pub colour: Option<ProjectColour>,
    /// How many things in the project wait on the person; shown with the Notifications icon when
    /// above 0.
    pub waiting: usize,
    /// The groups working on the project, each with its agents, under the project's row.
    pub groups: Vec<SideNavGroup>,
}

impl SideNavProject {
    /// A project named by its id, with no groups and nothing waiting.
    pub fn new(id: impl Into<SharedString>) -> Self {
        let id = id.into();
        Self {
            name: id.clone(),
            id,
            icon: None,
            colour: None,
            waiting: 0,
            groups: Vec::new(),
        }
    }
}

/// An area and its projects, in order.
#[derive(Clone, Debug, PartialEq)]
pub struct SideNavArea {
    pub id: SharedString,
    pub name: SharedString,
    pub projects: Vec<SideNavProject>,
}

/// The letters a name's tile may show: its first letter, the first letters of its first two
/// words, and its first two letters, in capitals.
fn forms(name: &str) -> [String; 3] {
    let words: Vec<&str> = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let letters: Vec<char> = words.iter().flat_map(|w| w.chars()).collect();
    let first: String = letters.iter().take(1).collect();
    let initials: String = words
        .iter()
        .take(2)
        .filter_map(|w| w.chars().next())
        .collect();
    let two: String = letters.iter().take(2).collect();
    [first, initials, two].map(|f| f.to_uppercase())
}

/// The text on each project's tile, by id: the shortest of the name's first letter, the first
/// letters of its first two words, and its first two letters that no other project in the list
/// shares, in capitals. So guild-ui, guild-api and guild-base read GU, GA and GB, and the tiles
/// differ without their colour. Each project is `(id, name)`.
pub fn tile_text(projects: &[(SharedString, SharedString)]) -> HashMap<SharedString, String> {
    let all: Vec<(&SharedString, [String; 3])> = projects
        .iter()
        .map(|(id, name)| (id, forms(name)))
        .collect();
    all.iter()
        .map(|(id, own)| {
            let unique = (0..3).find(|&k| {
                !own[k].is_empty()
                    && all
                        .iter()
                        .all(|(other, theirs)| other == id || theirs[k] != own[k])
            });
            let text = unique.map_or_else(|| own[2].clone(), |k| own[k].clone());
            ((*id).clone(), text)
        })
        .collect()
}

/// "1 project" or "3 projects".
fn count(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

/// "2 waiting on you".
fn waiting_label(n: usize) -> String {
    format!("{n} waiting on you")
}

type OnId = Rc<dyn Fn(&SharedString, &mut Window, &mut App)>;
type OnCollapsed = Rc<dyn Fn(bool, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct SideNav {
    product: Option<SharedString>,
    areas: Vec<SideNavArea>,
    projects: Vec<SideNavProject>,
    selected: Option<SharedString>,
    here: bool,
    on_select: Option<OnId>,
    selected_agent: Option<SharedString>,
    on_select_agent: Option<OnId>,
    draggable_agents: bool,
    usual: Status,
    default_closed: Vec<SharedString>,
    collapsed: bool,
    on_collapsed_change: Option<OnCollapsed>,
}

impl SideNav {
    pub fn new(areas: Vec<SideNavArea>) -> Self {
        Self {
            product: None,
            areas,
            projects: Vec::new(),
            selected: None,
            here: true,
            on_select: None,
            selected_agent: None,
            on_select_agent: None,
            draggable_agents: false,
            usual: Status::Running,
            default_closed: Vec::new(),
            collapsed: false,
            on_collapsed_change: None,
        }
    }

    /// The app's name, at the top of the column beside the collapse button.
    pub fn product(mut self, product: impl Into<SharedString>) -> Self {
        self.product = Some(product.into());
        self
    }

    /// Projects in no area, after the areas, outside any panel.
    pub fn projects(mut self, projects: Vec<SideNavProject>) -> Self {
        self.projects = projects;
        self
    }

    /// The id of the project on screen.
    pub fn selected(mut self, id: impl Into<SharedString>) -> Self {
        self.selected = Some(id.into());
        self
    }

    /// Gives the area holding the selected project the moving hue edge; on by default. Set it off
    /// while another panel on screen has the edge, such as an open IssuePane's.
    pub fn here(mut self, here: bool) -> Self {
        self.here = here;
        self
    }

    /// Called with a project's id when its row or its tile on the rail is clicked.
    pub fn on_select(
        mut self,
        handler: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }

    /// The id of the agent the person switched to: its row takes the selected wash.
    pub fn selected_agent(mut self, id: impl Into<SharedString>) -> Self {
        self.selected_agent = Some(id.into());
        self
    }

    /// Called with an agent's id when its row is clicked.
    pub fn on_select_agent(
        mut self,
        handler: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select_agent = Some(Rc::new(handler));
        self
    }

    /// Lets each agent row but a stopped one be dragged onto an IssueCard to assign the agent;
    /// the drag carries an [`AgentDrag`].
    pub fn draggable_agents(mut self, draggable: bool) -> Self {
        self.draggable_agents = draggable;
        self
    }

    /// The state most agents are in, which their rows leave unsaid; running by default.
    pub fn usual(mut self, status: Status) -> Self {
        self.usual = status;
        self
    }

    /// The ids of the areas and projects that start folded. Every other one starts open; the nav
    /// holds which are folded after that.
    pub fn default_closed(mut self, ids: impl IntoIterator<Item = SharedString>) -> Self {
        self.default_closed = ids.into_iter().collect();
        self
    }

    /// Draws the column as the rail: one tile per project, in the same order, and the button that
    /// opens the column again.
    pub fn collapsed(mut self, collapsed: bool) -> Self {
        self.collapsed = collapsed;
        self
    }

    /// Called when the person presses Collapse or Expand. Without it there is no button.
    pub fn on_collapsed_change(
        mut self,
        handler: impl Fn(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_collapsed_change = Some(Rc::new(handler));
        self
    }
}

/// What every row of the column needs to draw itself.
struct Drawing {
    texts: HashMap<SharedString, String>,
    order: HashMap<SharedString, usize>,
    selected: Option<SharedString>,
    on_select: Option<OnId>,
}

impl Drawing {
    fn colour(&self, p: &SideNavProject) -> ProjectColour {
        p.colour.unwrap_or_else(|| {
            ProjectColour::nth(self.order.get(&p.id).copied().unwrap_or_default())
        })
    }

    fn is_selected(&self, p: &SideNavProject) -> bool {
        self.selected.as_ref() == Some(&p.id)
    }

    /// A project's tile: its icon, or its letters.
    fn tile(&self, p: &SideNavProject, cx: &App) -> gpui::Div {
        let tile = classed(Class::SidenavTile(self.colour(p)), cx);
        match p.icon {
            Some(icon) => tile.child(Icon::new(icon)),
            None => tile.child(self.texts.get(&p.id).cloned().unwrap_or_default()),
        }
    }
}

/// The Notifications icon and how many wait, with "N waiting on you" on hover.
fn waiting(id: &str, n: usize, cx: &App) -> impl IntoElement {
    Tooltip::new(
        SharedString::from(format!("waiting-{id}")),
        waiting_label(n),
    )
    .compact(true)
    .child(
        div().flex().child(
            AttentionText::new()
                .class_name(Class::SidenavWaiting)
                .child(Icon::new(IconName::Notifications).standard_at(waiting_icon(cx)))
                .child(n.to_string()),
        ),
    )
}

/// SideNav's small icons, `size={12}`: plus, minus, the stop's and the waiting count's icon, at
/// the side row's small text size.
fn waiting_icon(cx: &App) -> gpui::Pixels {
    size::small_icon(cx)
}

/// The plus or minus that folds `id`, which `closed` holds.
fn fold(
    id: &SharedString,
    open: bool,
    closed: &gpui::Entity<HashSet<SharedString>>,
    cx: &App,
) -> impl IntoElement {
    let closed = closed.clone();
    let key = id.clone();
    pressable(Class::SidenavFold, format!("fold-{id}"), cx)
        .child(
            Icon::new(if open {
                IconName::Minus
            } else {
                IconName::Plus
            })
            .standard_at(waiting_icon(cx)),
        )
        .on_click(move |_, _, cx| {
            closed.update(cx, |closed, cx| {
                if !closed.remove(&key) {
                    closed.insert(key.clone());
                }
                cx.notify();
            });
        })
}

impl RenderOnce for SideNav {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let initial = self.default_closed.clone();
        let closed = window.use_keyed_state("side-nav-closed", cx, move |_, _| {
            initial.into_iter().collect::<HashSet<SharedString>>()
        });
        let all: Vec<&SideNavProject> = self
            .areas
            .iter()
            .flat_map(|a| a.projects.iter())
            .chain(self.projects.iter())
            .collect();
        let names: Vec<(SharedString, SharedString)> =
            all.iter().map(|p| (p.id.clone(), p.name.clone())).collect();
        let drawing = Drawing {
            texts: tile_text(&names),
            order: all
                .iter()
                .enumerate()
                .map(|(n, p)| (p.id.clone(), n))
                .collect(),
            selected: self.selected.clone(),
            on_select: self.on_select.clone(),
        };

        let toggle = self.on_collapsed_change.clone().map(|handler| {
            let collapsed = self.collapsed;
            let words = if collapsed { "Expand" } else { "Collapse" };
            Button::new("sidenav-toggle")
                .variant(Variant::Minimal)
                .size(Size::Small)
                .icon(if collapsed {
                    IconName::MenuOpen
                } else {
                    IconName::MenuClosed
                })
                .tooltip(words)
                .on_click(move |_, window, cx| handler(!collapsed, window, cx))
        });

        if self.collapsed {
            return self.rail(&drawing, toggle, cx).into_any_element();
        }

        let head = (self.product.is_some() || toggle.is_some()).then(|| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(space::s4(cx))
                .min_h(size::row_side(cx))
                .pl(space::s2(cx))
                .children(
                    self.product
                        .clone()
                        .map(|p| classed(Class::SidenavProduct, cx).child(p)),
                )
                .children(toggle)
        });
        let rows = Rows {
            drawing: &drawing,
            closed: &closed,
            selected_agent: self.selected_agent.clone(),
            on_select_agent: self.on_select_agent.clone(),
            draggable: self.draggable_agents,
            usual: self.usual,
        };
        let open_now = |id: &SharedString, cx: &App| !closed.read(cx).contains(id);
        let areas: Vec<AnyElement> = self
            .areas
            .iter()
            .map(|area| {
                let open = open_now(&area.id, cx);
                let waiting_here: usize = area.projects.iter().map(|p| p.waiting).sum();
                let holds = area.projects.iter().any(|p| drawing.is_selected(p));
                let head = div()
                    .flex()
                    .items_center()
                    .gap(space::s3(cx))
                    .min_h(size::row_side(cx))
                    .pl(space::s2(cx))
                    .child(classed(Class::SidenavAreaName, cx).child(area.name.clone()))
                    .children((!open).then(|| {
                        classed(Class::SidenavNote, cx).child(count(
                            area.projects.len(),
                            "project",
                            "projects",
                        ))
                    }))
                    .children(
                        (!open && waiting_here > 0)
                            .then(|| waiting(&area.id, waiting_here, cx).into_any_element()),
                    )
                    .child(fold(&area.id, open, &closed, cx));
                let projects = open.then(|| {
                    div()
                        .flex()
                        .flex_col()
                        .gap(space::s1(cx))
                        .children(area.projects.iter().map(|p| rows.project(p, cx)))
                });
                CutPanel::new()
                    .class_name(Class::SidenavArea)
                    .here(self.here && holds)
                    .child(head)
                    .children(projects)
                    .into_any_element()
            })
            .collect();
        let loose = (!self.projects.is_empty()).then(|| {
            div()
                .flex()
                .flex_col()
                .gap(space::s1(cx))
                .children(self.projects.iter().map(|p| rows.project(p, cx)))
        });
        div()
            .flex()
            .flex_col()
            .gap(space::s4(cx))
            .min_w_0()
            .children(head)
            .children(areas)
            .children(loose)
            .into_any_element()
    }
}

/// What a project's rows need beyond [`Drawing`].
struct Rows<'a> {
    drawing: &'a Drawing,
    closed: &'a gpui::Entity<HashSet<SharedString>>,
    selected_agent: Option<SharedString>,
    on_select_agent: Option<OnId>,
    draggable: bool,
    usual: Status,
}

impl Rows<'_> {
    /// A project's row, and under it its groups and their agents when it is open.
    fn project(&self, p: &SideNavProject, cx: &App) -> AnyElement {
        let d = self.drawing;
        let open = !self.closed.read(cx).contains(&p.id);
        let selected = d.is_selected(p);
        let colour = d.colour(p);
        let agents: usize = p.groups.iter().map(|g| g.agents.len()).sum();
        let mut row = pressable(
            Class::SidenavProjectRow(selected),
            format!("project-{}", p.id),
            cx,
        )
        .child(d.tile(p, cx))
        .child(classed(Class::SidenavName, cx).child(p.name.to_uppercase()))
        .child(classed(Class::SidenavRule(colour, selected), cx))
        .children(
            (!open && agents > 0)
                .then(|| classed(Class::SidenavNote, cx).child(count(agents, "agent", "agents"))),
        )
        .children((p.waiting > 0).then(|| waiting(&p.id, p.waiting, cx)));
        if let Some(handler) = d.on_select.clone() {
            let id = p.id.clone();
            row = row.on_click(move |_, window, cx| handler(&id, window, cx));
        }
        // Every project keeps the fold's column, so the rules end in one line.
        let fold_column = if p.groups.is_empty() {
            classed(Class::SidenavFold, cx).into_any_element()
        } else {
            fold(&p.id, open, self.closed, cx).into_any_element()
        };
        let head = classed(Class::SidenavProjectHead(selected), cx)
            .child(row)
            .child(fold_column);
        let groups = open.then(|| {
            p.groups.iter().map(move |g| {
                let bracket =
                    (!g.agents.is_empty()).then(|| classed(Class::SidenavBracket(colour), cx));
                classed(Class::SidenavGroup, cx)
                    .children(bracket)
                    .child(
                        classed(Class::SidenavGroupHead, cx)
                            .child(
                                classed(Class::SidenavGroupName(colour), cx).child(g.name.clone()),
                            )
                            .children(
                                g.note
                                    .clone()
                                    .map(|n| classed(Class::SidenavNote, cx).child(n)),
                            ),
                    )
                    .children(g.agents.iter().map(|a| self.agent(a, cx)))
            })
        });
        div()
            .flex()
            .flex_col()
            .child(head)
            .children(groups.into_iter().flatten())
            .into_any_element()
    }

    /// An agent's row: its name and what it is on, its state when it is not the usual one, or what
    /// became of the person's stop of it; a failed stop's reason under it.
    fn agent(&self, a: &SideNavAgent, cx: &App) -> AnyElement {
        let state: Option<AnyElement> = if a.stopped {
            Some(
                AttentionText::new()
                    .class_name(Class::SidenavAgentState)
                    .child(Icon::new(IconName::Stop).standard_at(waiting_icon(cx)))
                    .child("Stopped by you")
                    .into_any_element(),
            )
        } else if a.stop_error.is_some() {
            Some(
                classed(Class::SidenavAgentState, cx)
                    .child(
                        classed(Class::SidenavFailed, cx)
                            .flex()
                            .items_center()
                            .gap(space::s1(cx))
                            .child(Icon::new(IconName::Error).standard_at(waiting_icon(cx)))
                            .child("Not stopped"),
                    )
                    .into_any_element(),
            )
        } else if a.stopping {
            Some(
                classed(Class::SidenavAgentState, cx)
                    .child(classed(Class::SidenavNote, cx).child("Stopping"))
                    .into_any_element(),
            )
        } else {
            (a.status != self.usual).then(|| {
                div()
                    .flex_none()
                    .child(StatusTag::new(a.status))
                    .into_any_element()
            })
        };
        let main = classed(Class::SidenavAgentMain, cx)
            .child(div().child(a.name.clone()))
            .children(
                a.on.clone()
                    .map(|on| classed(Class::SidenavAgentOn, cx).child(on)),
            );
        let selected = self.selected_agent.as_ref() == Some(&a.id);
        let mut row = pressable(Class::SidenavAgent(selected), format!("agent-{}", a.id), cx)
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(space::s3(cx))
                    .child(main)
                    .children(state),
            )
            .children(
                a.stop_error
                    .clone()
                    .filter(|_| !a.stopped)
                    .map(|why| classed(Class::SidenavAgentError, cx).child(why)),
            );
        if let Some(handler) = self.on_select_agent.clone() {
            let id = a.id.clone();
            row = row.on_click(move |_, window, cx| handler(&id, window, cx));
        }
        if self.draggable && !a.stopped {
            let name = a.name.clone();
            row = row.on_drag(AgentDrag { id: a.id.clone() }, move |_, _, _, cx| {
                let name = name.clone();
                cx.new(|_| DragGhost::new(name))
            });
        }
        match a.detail.clone() {
            Some(detail) => Tooltip::new(SharedString::from(format!("agent-tip-{}", a.id)), detail)
                .compact(true)
                .child(row)
                .into_any_element(),
            None => row.into_any_element(),
        }
    }
}

impl SideNav {
    /// The rail: the project tiles in a column, areas apart, the one on screen selected, the
    /// Notifications icon on a tile that waits.
    fn rail(
        &self,
        drawing: &Drawing,
        toggle: Option<Button>,
        cx: &App,
    ) -> impl IntoElement + use<> {
        let cell = |p: &SideNavProject| {
            let label = if p.waiting > 0 {
                format!("{} \u{b7} {}", p.name, waiting_label(p.waiting))
            } else {
                p.name.to_string()
            };
            let mut cell = pressable(
                Class::SidenavCell(drawing.is_selected(p)),
                format!("rail-{}", p.id),
                cx,
            )
            .child(drawing.tile(p, cx))
            .children((p.waiting > 0).then(|| {
                AttentionText::new().child(
                    classed(Class::SidenavCellWaiting, cx)
                        .child(Icon::new(IconName::Notifications).standard_at(size::rail_mark(cx))),
                )
            }));
            if let Some(handler) = drawing.on_select.clone() {
                let id = p.id.clone();
                cell = cell.on_click(move |_, window, cx| handler(&id, window, cx));
            }
            Tooltip::new(SharedString::from(format!("rail-tip-{}", p.id)), label)
                .compact(true)
                .placement(Placement::Right)
                .child(cell)
        };
        let mut first = true;
        let mut column = |projects: &[SideNavProject]| {
            let area =
                classed(Class::SidenavRailArea(first), cx).children(projects.iter().map(cell));
            first = false;
            area
        };
        let mut areas: Vec<gpui::Div> = self.areas.iter().map(|a| column(&a.projects)).collect();
        if !self.projects.is_empty() {
            areas.push(column(&self.projects));
        }
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(space::s4(cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .min_h(size::row_side(cx))
                    .children(toggle),
            )
            .children(areas)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn projects(names: &[&str]) -> Vec<(SharedString, SharedString)> {
        names
            .iter()
            .map(|n| {
                (
                    SharedString::from(n.to_string()),
                    SharedString::from(n.to_string()),
                )
            })
            .collect()
    }

    #[test]
    fn tiles_read_the_shortest_letters_no_other_project_shares() {
        let texts = tile_text(&projects(&[
            "radar",
            "mike",
            "ask-kit",
            "tether",
            "guild-ui",
            "guild-api",
            "guild-base",
            "dotfiles",
        ]));
        let at = |id: &str| texts[&SharedString::from(id.to_string())].as_str();
        assert_eq!(at("guild-ui"), "GU");
        assert_eq!(at("guild-api"), "GA");
        assert_eq!(at("guild-base"), "GB");
        assert_eq!(at("radar"), "R");
        assert_eq!(at("ask-kit"), "A");
        assert_eq!(at("dotfiles"), "D");
    }

    #[test]
    fn a_name_whose_every_form_is_shared_falls_back_to_its_first_two_letters() {
        // Two projects named alike in different places: no form tells them apart.
        let texts = tile_text(&[
            (SharedString::from("watch-1"), SharedString::from("watch")),
            (SharedString::from("watch-2"), SharedString::from("watch")),
        ]);
        assert_eq!(texts.len(), 2);
        assert!(texts.values().all(|t| t == "WA"));
        // Separators are not letters; a project with one word takes its first two.
        assert_eq!(forms("semaphore-hub"), ["S", "SH", "SE"].map(String::from));
        assert_eq!(forms("clacks"), ["C", "C", "CL"].map(String::from));
    }
}
