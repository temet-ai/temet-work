//! SideNav: temet-work's left column: the projects in their areas ([`AreaCard`]), each project
//! ([`ProjectHeading`]) with its groups and their agents ([`AgentRow`]). Headings and cards drag
//! with `on_move_project` and `on_move_area`, and `collapsed` draws the rail of project tiles.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui::{
    AnyElement, App, Entity, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window,
    div,
};

use crate::components::controls::button::{Button, Size, Variant};
use crate::components::labels::icon::IconName;
use crate::components::labels::stage_tag::Stage;
use crate::components::labels::status_tag::Status;
use crate::components::nav::agent_row::AgentRow;
use crate::components::nav::area_card::AreaCard;
use crate::components::nav::bracket::Piece;
use crate::components::nav::drag::Half;
use crate::components::nav::group_head::GroupHead;
use crate::components::nav::loose_projects::LooseProjects;
use crate::components::nav::nav_head::NavHead;
use crate::components::nav::project_colour::ProjectColour;
use crate::components::nav::project_heading::ProjectHeading;
use crate::components::nav::project_tile::ProjectTile;
use crate::components::nav::projects_bar::ProjectsBar;
use crate::components::nav::rail_area::RailArea;
use crate::components::nav::rail_cell::RailCell;
use crate::components::overlays::{Menu, MenuItem};
use crate::composites::navigation::group_list::AgentDrag;
use crate::theme::{Intent, space};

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
    /// Its state, shown as a mark unless it is the nav's `usual` state.
    pub status: Status,
    /// How long it has been in that state, such as "14m", before the mark; none when the daemon's
    /// view does not say.
    pub since: Option<SharedString>,
    /// Since when it has been in that state, as the clock shows it, such as "14:02".
    pub since_at: Option<SharedString>,
    /// The stage of the issue it is on, whose colour its mark takes while it works.
    pub stage: Option<Stage>,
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
            since: None,
            since_at: None,
            stage: None,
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
    /// n mod 5 + 1.
    pub colour: Option<ProjectColour>,
    /// How many things in the project wait on the person; shown with the Notifications icon when
    /// above 0.
    pub waiting: usize,
    /// Whether a person paused its automatic work.
    pub paused: bool,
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
            paused: false,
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
/// shares, in capitals. Each project is `(id, name)`.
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

/// Where a dragged project goes: into an area (none for the projects in no area), before
/// another project (none for last).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SideNavPlace {
    pub area: Option<SharedString>,
    pub before: Option<SharedString>,
}

/// What a dragged project heading carries.
#[derive(Clone, Debug)]
pub struct ProjectDrag {
    pub id: SharedString,
}

/// What a dragged area card carries.
#[derive(Clone, Debug)]
pub struct AreaDrag {
    pub id: SharedString,
}

/// The item `half` of `at` in `list` puts a dropped item before: `at` itself for the upper half,
/// and for the lower half the next one after `at` that is not the dragged item, none when
/// that is the end.
pub fn before_of(
    list: &[SharedString],
    at: &SharedString,
    dragged: &SharedString,
    half: Half,
) -> Option<SharedString> {
    match half {
        Half::Upper => Some(at.clone()),
        Half::Lower => list
            .iter()
            .skip_while(|id| *id != at)
            .skip(1)
            .find(|id| *id != dragged)
            .cloned(),
    }
}

/// Moves project `id` to `to` in `areas` and the projects in no area, as a drop of its heading
/// asks; an id or area not there leaves both as they were.
pub fn move_project(
    areas: &mut [SideNavArea],
    loose: &mut Vec<SideNavProject>,
    id: &SharedString,
    to: &SideNavPlace,
) {
    if to
        .area
        .as_ref()
        .is_some_and(|a| !areas.iter().any(|x| &x.id == a))
    {
        return;
    }
    let mut moved = None;
    for list in areas
        .iter_mut()
        .map(|a| &mut a.projects)
        .chain([&mut *loose])
    {
        if let Some(at) = list.iter().position(|p| &p.id == id) {
            moved = Some(list.remove(at));
        }
    }
    let Some(moved) = moved else { return };
    let list = match &to.area {
        Some(area) => match areas.iter_mut().find(|a| &a.id == area) {
            Some(a) => &mut a.projects,
            None => return,
        },
        None => loose,
    };
    let at = to
        .before
        .as_ref()
        .and_then(|b| list.iter().position(|p| &p.id == b))
        .unwrap_or(list.len());
    list.insert(at, moved);
}

/// Moves area `id` before `before` (last when none), as a drop of its card asks.
pub fn move_area(areas: &mut Vec<SideNavArea>, id: &SharedString, before: Option<&SharedString>) {
    let Some(from) = areas.iter().position(|a| &a.id == id) else {
        return;
    };
    let moved = areas.remove(from);
    let at = before
        .and_then(|b| areas.iter().position(|a| &a.id == b))
        .unwrap_or(areas.len());
    areas.insert(at, moved);
}

/// Called with a project's or an agent's id, as when its heading or row is clicked.
pub type OnId = Rc<dyn Fn(&SharedString, &mut Window, &mut App)>;
type AgentView = Rc<dyn Fn(&SideNavProject, &SideNavAgent, &App) -> Option<AnyElement>>;
type OnCollapsed = Rc<dyn Fn(bool, &mut Window, &mut App)>;
type OnMoveProject = Rc<dyn Fn(&SharedString, &SideNavPlace, &mut Window, &mut App)>;
type OnMoveArea = Rc<dyn Fn(&SharedString, Option<&SharedString>, &mut Window, &mut App)>;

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
    usual: Option<Status>,
    default_closed: Vec<SharedString>,
    collapsed: bool,
    on_collapsed_change: Option<OnCollapsed>,
    on_move_project: Option<OnMoveProject>,
    on_move_area: Option<OnMoveArea>,
    on_add_project: Option<OnAdd>,
    on_manage: Option<OnAdd>,
    managing: bool,
    on_all: Option<OnAdd>,
    all_shown: bool,
    on_open_area: Option<OnId>,
    on_groups: Option<OnId>,
    on_remove_project: Option<OnId>,
    on_work: Option<OnId>,
    menu_open: Option<SharedString>,
    agent_view: Option<AgentView>,
}

/// Called by the Add project button.
type OnAdd = Rc<dyn Fn(&mut Window, &mut App)>;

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
            usual: None,
            default_closed: Vec::new(),
            collapsed: false,
            on_collapsed_change: None,
            on_move_project: None,
            on_move_area: None,
            on_add_project: None,
            on_manage: None,
            managing: false,
            on_all: None,
            all_shown: false,
            on_open_area: None,
            on_groups: None,
            on_remove_project: None,
            on_work: None,
            menu_open: None,
            agent_view: None,
        }
    }

    /// The app's name, at the top of the column beside the collapse button.
    pub fn product(mut self, product: impl Into<SharedString>) -> Self {
        self.product = Some(product.into());
        self
    }

    /// Projects in no area, after the cards, outside any card.
    pub fn projects(mut self, projects: Vec<SideNavProject>) -> Self {
        self.projects = projects;
        self
    }

    /// The id of the project on screen.
    pub fn selected(mut self, id: impl Into<SharedString>) -> Self {
        self.selected = Some(id.into());
        self
    }

    /// Gives the card holding the selected project the moving hue edge; on by default. Set it off
    /// while another panel on screen has the edge, such as an open IssuePane's.
    pub fn here(mut self, here: bool) -> Self {
        self.here = here;
        self
    }

    /// Called with a project's id when its heading or its tile on the rail is clicked.
    pub fn on_select(
        mut self,
        handler: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }

    /// The id of the agent the person switched to: its row takes a wash of its project's colour.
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

    /// A state the rows leave unsaid, when nearly every agent is in it. Without it every row
    /// shows its mark.
    pub fn usual(mut self, status: Status) -> Self {
        self.usual = Some(status);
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

    /// Called when the person drops a dragged project heading: onto another heading (above or
    /// below it, by the half it lands in), onto a card (last in that area), or onto the projects
    /// in no area (last among them). Without it projects do not drag.
    pub fn on_move_project(
        mut self,
        handler: impl Fn(&SharedString, &SideNavPlace, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_move_project = Some(Rc::new(handler));
        self
    }

    /// Called when the person drops a card dragged by its head onto another card, above or below
    /// it by the half it lands in, with the area it goes before (none for last). Without it cards
    /// do not drag.
    pub fn on_move_area(
        mut self,
        handler: impl Fn(&SharedString, Option<&SharedString>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_move_area = Some(Rc::new(handler));
        self
    }

    /// Called by the Add project button at the end of the Projects bar. Without it there is no
    /// button.
    pub fn on_add_project(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_add_project = Some(Rc::new(handler));
        self
    }

    /// Opens the menu of the project `id` at first: for screenshots and tests.
    pub fn menu_open(mut self, id: Option<SharedString>) -> Self {
        self.menu_open = id;
        self
    }

    /// Called by the Manage button beside Add project. Without it there is no button.
    pub fn on_manage(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_manage = Some(Rc::new(handler));
        self
    }

    /// Whether Manage is on show: its button takes the primary intent.
    pub fn managing(mut self, managing: bool) -> Self {
        self.managing = managing;
        self
    }

    /// Called by the All projects button at the top of the column and of the rail. Without it
    /// there is no button.
    pub fn on_all(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_all = Some(Rc::new(handler));
        self
    }

    /// Whether every project is on show: the All projects button takes the primary intent.
    pub fn all_shown(mut self, shown: bool) -> Self {
        self.all_shown = shown;
        self
    }

    /// Called with an area's id when its card's name is pressed. Without it the name folds the
    /// card, as its plus or minus does.
    pub fn on_open_area(
        mut self,
        handler: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open_area = Some(Rc::new(handler));
        self
    }

    /// Called with a project's id by Groups in its heading's menu. Without it the menu has no
    /// Groups.
    pub fn on_groups(
        mut self,
        handler: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_groups = Some(Rc::new(handler));
        self
    }

    /// Called with a project's id by Pause or Start automatic work in its heading's menu. Without
    /// it the menu has neither.
    pub fn on_work(
        mut self,
        handler: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_work = Some(Rc::new(handler));
        self
    }

    /// Called with a project's id by Remove project in its heading's menu. Without it the menu
    /// has no Remove project.
    pub fn on_remove_project(
        mut self,
        handler: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_remove_project = Some(Rc::new(handler));
        self
    }

    /// Draws an agent's row from what `view` gives for it in its project, such as a view of its
    /// own, in place of the row the nav makes; a row `view` gives none for is made by the nav.
    pub fn agent_view(
        mut self,
        view: impl Fn(&SideNavProject, &SideNavAgent, &App) -> Option<AnyElement> + 'static,
    ) -> Self {
        self.agent_view = Some(Rc::new(view));
        self
    }
}

/// Each project's colour, by id: its own, or colour n mod 5 + 1 for the nth project down the
/// column, the areas' projects first and then those in no area.
pub fn colours(
    areas: &[SideNavArea],
    projects: &[SideNavProject],
) -> HashMap<SharedString, ProjectColour> {
    areas
        .iter()
        .flat_map(|a| a.projects.iter())
        .chain(projects.iter())
        .enumerate()
        .map(|(n, p)| {
            (
                p.id.clone(),
                p.colour.unwrap_or_else(|| ProjectColour::nth(n)),
            )
        })
        .collect()
}

/// An agent's row in the nav, in its project's `colour`, as `piece` of its group's bracket.
/// `show_mark` shows its state's mark, `selected` washes it in the colour, a click calls
/// `on_select` with its id, and `draggable` lets it be dragged onto an IssueCard.
pub fn agent_row(
    a: &SideNavAgent,
    colour: ProjectColour,
    piece: Piece,
    show_mark: bool,
    selected: bool,
    on_select: Option<OnId>,
    draggable: bool,
) -> AnyElement {
    let mut row = AgentRow::new(a.id.clone(), a.name.clone(), a.status, colour, piece)
        .on(a.on.clone())
        .detail(a.detail.clone())
        .since(a.since.clone())
        .since_at(a.since_at.clone())
        .stage(a.stage)
        .show_mark(show_mark)
        .stopping(a.stopping)
        .stop_error(a.stop_error.clone())
        .stopped(a.stopped)
        .selected(selected);
    if let Some(handler) = on_select {
        let id = a.id.clone();
        row = row.on_click(move |window, cx| handler(&id, window, cx));
    }
    if draggable {
        row = row.drag(AgentDrag { id: a.id.clone() });
    }
    row.into_any_element()
}

/// What every row of the column needs to draw itself.
struct Drawing {
    texts: HashMap<SharedString, String>,
    colours: HashMap<SharedString, ProjectColour>,
    selected: Option<SharedString>,
    on_select: Option<OnId>,
    closed: Entity<HashSet<SharedString>>,
    selected_agent: Option<SharedString>,
    on_select_agent: Option<OnId>,
    draggable: bool,
    usual: Option<Status>,
    on_move_project: Option<OnMoveProject>,
    on_groups: Option<OnId>,
    on_remove_project: Option<OnId>,
    on_work: Option<OnId>,
    menu_open: Option<SharedString>,
    /// Each project's area (none for the projects in no area), and the ids in each list.
    area_of: HashMap<SharedString, Option<SharedString>>,
    lists: HashMap<Option<SharedString>, Vec<SharedString>>,
    agent_view: Option<AgentView>,
}

/// Flips whether `id` is folded.
fn toggle(closed: &Entity<HashSet<SharedString>>, id: &SharedString, cx: &mut App) {
    closed.update(cx, |closed, cx| {
        if !closed.remove(id) {
            closed.insert(id.clone());
        }
        cx.notify();
    });
}

impl Drawing {
    fn colour(&self, p: &SideNavProject) -> ProjectColour {
        self.colours
            .get(&p.id)
            .copied()
            .unwrap_or_else(|| p.colour.unwrap_or_else(|| ProjectColour::nth(0)))
    }

    fn is_selected(&self, p: &SideNavProject) -> bool {
        self.selected.as_ref() == Some(&p.id)
    }

    fn is_open(&self, id: &SharedString, cx: &App) -> bool {
        !self.closed.read(cx).contains(id)
    }

    fn letters(&self, p: &SideNavProject) -> String {
        self.texts.get(&p.id).cloned().unwrap_or_default()
    }

    /// A project's tile.
    fn tile(&self, p: &SideNavProject) -> ProjectTile {
        ProjectTile::new(self.colour(p), self.letters(p)).icon(p.icon)
    }

    /// A project's heading, and under it its groups and their agents when it is open.
    fn project(&self, p: &SideNavProject, cx: &App) -> AnyElement {
        let open = self.is_open(&p.id, cx);
        let colour = self.colour(p);
        let agents: usize = p.groups.iter().map(|g| g.agents.len()).sum();
        let mut heading =
            ProjectHeading::new(p.id.clone(), p.name.clone(), colour, self.letters(p))
                .icon(p.icon)
                .shown(self.is_selected(p))
                .note(if p.paused {
                    Some("paused".into())
                } else {
                    (!open && agents > 0)
                        .then(|| SharedString::from(count(agents, "agent", "agents")))
                })
                .waiting(p.waiting);
        if !p.groups.is_empty() {
            let (closed, id) = (self.closed.clone(), p.id.clone());
            heading = heading.fold(open, move |_, cx| toggle(&closed, &id, cx));
        }
        if let Some(handler) = self.on_select.clone() {
            let id = p.id.clone();
            heading = heading.on_select(move |window, cx| handler(&id, window, cx));
        }
        if let Some(handler) = self.on_move_project.clone() {
            let area = self.area_of.get(&p.id).cloned().flatten();
            let list = self.lists.get(&area).cloned().unwrap_or_default();
            let at = p.id.clone();
            heading = heading
                .drag(ProjectDrag { id: p.id.clone() })
                .on_drop::<ProjectDrag>(move |drag, half, window, cx| {
                    if drag.id == at {
                        return;
                    }
                    let place = SideNavPlace {
                        area: area.clone(),
                        before: before_of(&list, &at, &drag.id, half),
                    };
                    handler(&drag.id, &place, window, cx);
                });
        }
        if self.on_groups.is_some() || self.on_remove_project.is_some() || self.on_work.is_some() {
            let (on_work, paused) = (self.on_work.clone(), p.paused);
            let (on_groups, on_remove, id) = (
                self.on_groups.clone(),
                self.on_remove_project.clone(),
                p.id.clone(),
            );
            heading = heading.menu_open(self.menu_open.as_ref() == Some(&p.id));
            heading = heading.menu(move |dismiss, _, _| {
                let item = |key: &str, text: &str, icon, on: &OnId| {
                    let (on, id, dismiss) = (on.clone(), id.clone(), dismiss.clone());
                    MenuItem::new(format!("project-{key}-{id}"), text.to_string())
                        .icon(icon)
                        .on_click(move |_, window, cx| {
                            dismiss(window, cx);
                            on(&id, window, cx);
                        })
                };
                let mut menu = Menu::new();
                if let Some(on) = &on_work {
                    let (text, icon) = if paused {
                        ("Start automatic work", IconName::Play)
                    } else {
                        ("Pause automatic work", IconName::Pause)
                    };
                    menu = menu.child(item("work", text, icon, on));
                }
                if let Some(on) = &on_groups {
                    menu = menu.child(item("groups", "Groups", IconName::FolderShared, on));
                }
                if let Some(on) = &on_remove {
                    menu = menu.child(item("remove", "Remove project", IconName::Trash, on));
                }
                menu.into_any_element()
            });
        }
        let groups = open.then(|| {
            p.groups.iter().map(move |g| {
                let count = g.agents.len();
                div()
                    .flex()
                    .flex_col()
                    .mt(space::s1(cx))
                    .child(
                        GroupHead::new(g.name.clone(), colour)
                            .note(g.note.clone())
                            .linked(count > 0),
                    )
                    .children(
                        g.agents
                            .iter()
                            .enumerate()
                            .map(|(k, a)| self.agent(p, a, colour, Piece::of_agent(k, count), cx)),
                    )
            })
        });
        div()
            .flex()
            .flex_col()
            .child(heading)
            .children(groups.into_iter().flatten())
            .into_any_element()
    }

    /// An agent's row in project `p`: the one `agent_view` gives, or one the nav makes.
    fn agent(
        &self,
        p: &SideNavProject,
        a: &SideNavAgent,
        colour: ProjectColour,
        piece: Piece,
        cx: &App,
    ) -> AnyElement {
        if let Some(row) = self.agent_view.as_ref().and_then(|view| view(p, a, cx)) {
            return row;
        }
        agent_row(
            a,
            colour,
            piece,
            Some(a.status) != self.usual,
            self.selected_agent.as_ref() == Some(&a.id),
            self.on_select_agent.clone(),
            self.draggable,
        )
    }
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
        let mut area_of = HashMap::new();
        let mut lists: HashMap<Option<SharedString>, Vec<SharedString>> = HashMap::new();
        for area in &self.areas {
            for p in &area.projects {
                area_of.insert(p.id.clone(), Some(area.id.clone()));
                lists
                    .entry(Some(area.id.clone()))
                    .or_default()
                    .push(p.id.clone());
            }
        }
        for p in &self.projects {
            area_of.insert(p.id.clone(), None);
            lists.entry(None).or_default().push(p.id.clone());
        }
        let drawing = Drawing {
            texts: tile_text(&names),
            colours: colours(&self.areas, &self.projects),
            selected: self.selected.clone(),
            on_select: self.on_select.clone(),
            closed,
            selected_agent: self.selected_agent.clone(),
            on_select_agent: self.on_select_agent.clone(),
            draggable: self.draggable_agents,
            usual: self.usual,
            on_move_project: self.on_move_project.clone(),
            on_groups: self.on_groups.clone(),
            on_remove_project: self.on_remove_project.clone(),
            on_work: self.on_work.clone(),
            menu_open: self.menu_open.clone(),
            area_of,
            lists,
            agent_view: self.agent_view.clone(),
        };

        let toggle_button = self.on_collapsed_change.clone().map(|handler| {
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

        let all_button = self.on_all.clone().map(|handler| {
            let button = Button::new("all-projects")
                .variant(Variant::Minimal)
                .size(Size::Small)
                .intent(if self.all_shown {
                    Intent::Primary
                } else {
                    Intent::None
                })
                .on_click(move |_, window, cx| handler(window, cx));
            if self.collapsed {
                button.icon(IconName::Layout).tooltip("All projects")
            } else {
                button.text("All projects")
            }
        });

        if self.collapsed {
            return self
                .rail(&drawing, toggle_button, all_button, cx)
                .into_any_element();
        }

        let buttons: Vec<Button> = all_button.into_iter().chain(toggle_button).collect();
        let head = (self.product.is_some() || !buttons.is_empty()).then(|| {
            NavHead::new().product(self.product.clone()).child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(space::s1(cx))
                    .children(buttons),
            )
        });
        let area_ids: Vec<SharedString> = self.areas.iter().map(|a| a.id.clone()).collect();
        let areas: Vec<AnyElement> = self
            .areas
            .iter()
            .map(|area| {
                let open = drawing.is_open(&area.id, cx);
                let waiting: usize = area.projects.iter().map(|p| p.waiting).sum();
                let holds = area.projects.iter().any(|p| drawing.is_selected(p));
                let (closed, id) = (drawing.closed.clone(), area.id.clone());
                let mut card = AreaCard::new(area.id.clone(), area.name.clone())
                    .open(open)
                    .here(self.here && holds)
                    .note((!open).then(|| {
                        SharedString::from(count(area.projects.len(), "project", "projects"))
                    }))
                    .waiting(if open { 0 } else { waiting })
                    .on_fold(move |_, cx| toggle(&closed, &id, cx))
                    .children(area.projects.iter().map(|p| drawing.project(p, cx)));
                if let Some(handler) = self.on_open_area.clone() {
                    let id = area.id.clone();
                    card = card.on_open(move |window, cx| handler(&id, window, cx));
                }
                if let Some(handler) = self.on_move_project.clone() {
                    let into = area.id.clone();
                    card = card.on_drop::<ProjectDrag>(move |drag, _, window, cx| {
                        let place = SideNavPlace {
                            area: Some(into.clone()),
                            before: None,
                        };
                        handler(&drag.id, &place, window, cx);
                    });
                }
                if let Some(handler) = self.on_move_area.clone() {
                    let (at, list) = (area.id.clone(), area_ids.clone());
                    card = card
                        .drag(AreaDrag {
                            id: area.id.clone(),
                        })
                        .on_drop::<AreaDrag>(move |drag, half, window, cx| {
                            if drag.id == at {
                                return;
                            }
                            let before = before_of(&list, &at, &drag.id, half);
                            handler(&drag.id, before.as_ref(), window, cx);
                        });
                }
                card.into_any_element()
            })
            .collect();
        let loose = (!self.projects.is_empty()).then(|| {
            let mut loose =
                LooseProjects::new().children(self.projects.iter().map(|p| drawing.project(p, cx)));
            if let Some(handler) = self.on_move_project.clone() {
                loose = loose.on_drop::<ProjectDrag>(move |drag, _, window, cx| {
                    handler(&drag.id, &SideNavPlace::default(), window, cx);
                });
            }
            loose
        });
        div()
            .flex()
            .flex_col()
            .gap(space::s4(cx))
            .min_w_0()
            .children(head)
            .child(
                ProjectsBar::new().child(
                    div()
                        .flex()
                        .items_center()
                        .gap(space::s1(cx))
                        .children(self.on_manage.clone().map(|handler| {
                            let managing = self.managing;
                            let button = Button::new("manage")
                                .variant(Variant::Minimal)
                                .size(Size::Small)
                                .icon(IconName::Wrench)
                                .tooltip("Manage");
                            let button = if managing {
                                button.intent(Intent::Primary)
                            } else {
                                button
                            };
                            button.on_click(move |_, window, cx| handler(window, cx))
                        }))
                        .children(self.on_add_project.clone().map(|handler| {
                            Button::new("add-project")
                                .variant(Variant::Minimal)
                                .size(Size::Small)
                                .icon(IconName::Add)
                                .tooltip("Add project")
                                .on_click(move |_, window, cx| handler(window, cx))
                        })),
                ),
            )
            .children(areas)
            .children(loose)
            .into_any_element()
    }
}

impl SideNav {
    /// The rail: the project tiles in a column, areas apart, the one on screen selected, the
    /// Notifications mark on a tile that waits.
    fn rail(
        &self,
        drawing: &Drawing,
        toggle: Option<Button>,
        all: Option<Button>,
        cx: &App,
    ) -> impl IntoElement + use<> {
        let cell = |p: &SideNavProject| {
            let mut cell = RailCell::new(p.id.clone(), p.name.clone(), drawing.tile(p))
                .selected(drawing.is_selected(p))
                .waiting(p.waiting);
            if let Some(handler) = drawing.on_select.clone() {
                let id = p.id.clone();
                cell = cell.on_click(move |window, cx| handler(&id, window, cx));
            }
            cell
        };
        let mut first = true;
        let mut column = |projects: &[SideNavProject]| {
            let area = RailArea::new()
                .first(first)
                .children(projects.iter().map(cell));
            first = false;
            area
        };
        let mut areas: Vec<RailArea> = self.areas.iter().map(|a| column(&a.projects)).collect();
        if !self.projects.is_empty() {
            areas.push(column(&self.projects));
        }
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(space::s4(cx))
            .child(NavHead::new().rail(true).children(toggle))
            .children(all)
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

    fn ids(names: &[&str]) -> Vec<SharedString> {
        names
            .iter()
            .map(|n| SharedString::from(n.to_string()))
            .collect()
    }

    #[test]
    fn a_drop_goes_before_the_heading_on_its_upper_half_and_after_it_on_its_lower() {
        let list = ids(&["radar", "mike", "ask-kit", "tether"]);
        let at = |id: &str| SharedString::from(id.to_string());
        assert_eq!(
            before_of(&list, &at("mike"), &at("tether"), Half::Upper),
            Some(at("mike"))
        );
        assert_eq!(
            before_of(&list, &at("mike"), &at("radar"), Half::Lower),
            Some(at("ask-kit"))
        );
        assert_eq!(
            before_of(&list, &at("mike"), &at("ask-kit"), Half::Lower),
            Some(at("tether"))
        );
        assert_eq!(
            before_of(&list, &at("tether"), &at("radar"), Half::Lower),
            None
        );
    }

    fn area(id: &str, projects: &[&str]) -> SideNavArea {
        SideNavArea {
            id: id.to_string().into(),
            name: id.to_string().into(),
            projects: projects
                .iter()
                .map(|p| SideNavProject::new(p.to_string()))
                .collect(),
        }
    }

    fn order(areas: &[SideNavArea], loose: &[SideNavProject]) -> Vec<Vec<String>> {
        areas
            .iter()
            .map(|a| a.projects.iter().map(|p| p.id.to_string()).collect())
            .chain([loose.iter().map(|p| p.id.to_string()).collect()])
            .collect()
    }

    #[test]
    fn a_moved_project_leaves_its_list_and_lands_where_the_drop_says() {
        let mut areas = vec![
            area("temet", &["radar", "mike"]),
            area("guild", &["guild-ui"]),
        ];
        let mut loose = vec![SideNavProject::new("dotfiles")];
        let to = |area: Option<&str>, before: Option<&str>| SideNavPlace {
            area: area.map(|a| a.to_string().into()),
            before: before.map(|b| b.to_string().into()),
        };
        move_project(
            &mut areas,
            &mut loose,
            &"mike".into(),
            &to(Some("guild"), Some("guild-ui")),
        );
        assert_eq!(
            order(&areas, &loose),
            [vec!["radar"], vec!["mike", "guild-ui"], vec!["dotfiles"]]
        );
        move_project(&mut areas, &mut loose, &"radar".into(), &to(None, None));
        assert_eq!(
            order(&areas, &loose),
            [vec![], vec!["mike", "guild-ui"], vec!["dotfiles", "radar"]]
        );
        move_project(
            &mut areas,
            &mut loose,
            &"radar".into(),
            &to(Some("ankh"), None),
        );
        assert_eq!(order(&areas, &loose)[2], ["dotfiles", "radar"]);
    }

    #[test]
    fn a_moved_area_goes_before_the_one_named_or_last() {
        let mut areas = vec![area("temet", &[]), area("guild", &[]), area("watch", &[])];
        let names =
            |areas: &[SideNavArea]| areas.iter().map(|a| a.id.to_string()).collect::<Vec<_>>();
        move_area(&mut areas, &"watch".into(), Some(&"temet".into()));
        assert_eq!(names(&areas), ["watch", "temet", "guild"]);
        move_area(&mut areas, &"watch".into(), None);
        assert_eq!(names(&areas), ["temet", "guild", "watch"]);
    }

    #[test]
    fn projects_take_the_five_colours_in_turn_down_the_column() {
        let colours: Vec<u8> = (0..7).map(|n| ProjectColour::nth(n).number()).collect();
        assert_eq!(colours, vec![1, 2, 3, 4, 5, 1, 2]);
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
        let texts = tile_text(&[
            (SharedString::from("watch-1"), SharedString::from("watch")),
            (SharedString::from("watch-2"), SharedString::from("watch")),
        ]);
        assert_eq!(texts.len(), 2);
        assert!(texts.values().all(|t| t == "WA"));
        assert_eq!(forms("semaphore-hub"), ["S", "SH", "SE"].map(String::from));
        assert_eq!(forms("clacks"), ["C", "C", "CL"].map(String::from));
    }
}
