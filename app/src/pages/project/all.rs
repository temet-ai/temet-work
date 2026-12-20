//! The pages across every project: All projects, the same page for one area, and Agents, every
//! agent under its machine. They draw what the daemon's summary holds and follow nothing.

use gpui::{App, Context, IntoElement, ParentElement, SharedString, WeakEntity, Window};

use super::problems::{ProblemFacts, count_view};
use super::room::{RoomFacts, room_actions};
use super::{Project, agent_pane_build, keep, keep_keyed, view_of};
use crate::components::Intent;
use crate::components::controls::segmented_control::{SegmentedControl, SegmentedControlOption};
use crate::components::surfaces::app_shell::AppShell;
use crate::composites::daemon::world_line::{WorldFacts, WorldLine};
use crate::composites::issues::agent_pane::AgentPane;
use crate::composites::issues::issue_pane::IssueDecision;
use crate::composites::navigation::group_list::{GroupList, GroupListGroup};
use crate::composites::navigation::page_header::PageHeader;
use crate::composites::projects::project_card::{ProjectCard, ProjectCardFacts};
use crate::composites::projects::project_cards::ProjectCards;
use crate::composites::projects::project_work::ProjectWork;
use crate::pages::part::{Build, Part, Slot};
use crate::view_map;
use temet_work_view::attention::Attention;

/// Which page the main column shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Screen {
    /// One project, the one chosen.
    #[default]
    Project,
    /// A card for every project, or for those of one area.
    Projects { area: Option<SharedString> },
    /// Every agent, under its machine.
    Agents,
}

/// What the pages across every project show.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AllView {
    pub cards: Vec<ProjectCardFacts>,
    pub line: WorldFacts,
    /// The machines, each with its agents.
    pub machines: Vec<GroupListGroup>,
    /// Every agent the view lists, for the pane of the one opened.
    pub agents: Vec<temet_work_view::view::Agent>,
    /// The decisions that wait on the person, for the pane of the agent that took them.
    pub decisions: Vec<IssueDecision>,
    /// What each project's summary lists, with the project: the issues that need the person and
    /// the one to start next.
    pub attention: Vec<(SharedString, Attention)>,
}

/// The head of a page across every project: its title and, for all of them, which page is on.
#[derive(Clone, PartialEq)]
pub(super) struct AllHeaderFacts {
    title: SharedString,
    agents: bool,
    /// Whether the View control is drawn; an area's page has none.
    views: bool,
    problems: ProblemFacts,
    room: RoomFacts,
}

/// The agent open in the side pane of the Agents page.
#[derive(Clone, PartialEq)]
pub(super) struct AgentSideFacts {
    pub(super) pane: AgentPane,
    pub(super) decisions: Vec<IssueDecision>,
}

impl Project {
    /// Which page the main column shows.
    pub fn screen(&self) -> &Screen {
        &self.screen
    }

    /// Whether the main column shows one project.
    pub(super) fn on_project(&self) -> bool {
        self.screen == Screen::Project
    }

    /// Shows every project's card, or those of `area`, in place of the project or Manage.
    pub fn show_projects(&mut self, area: Option<SharedString>) {
        self.show(Screen::Projects { area });
    }

    /// Shows every agent on every machine.
    pub fn show_agents(&mut self) {
        self.show(Screen::Agents);
    }

    fn show(&mut self, screen: Screen) {
        self.close();
        self.close_manage();
        self.actions_open = false;
        self.screen = screen;
        self.set_problems_open(false);
        self.forget_list();
    }

    /// Opens the issue `key` in the pane, in `project`, as a click on its square does.
    pub fn show_issue(&mut self, project: &SharedString, key: &SharedString) {
        self.choose_project(project);
        self.select(key);
    }

    /// Opens the pane of the agent `id` beside the Agents page. The agent already open stays as
    /// it is.
    pub fn open_listed_agent(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.agent_pane.as_ref().is_some_and(|p| p.agent.id.0 == id) {
            return;
        }
        let agent = self.view.all.agents.iter().find(|a| a.id.0 == id).cloned();
        if let Some(agent) = agent {
            self.open_session(agent, cx);
        }
    }

    /// The cards on show, as SideNav orders and colours their projects now.
    pub(super) fn placed_cards(&self) -> Vec<ProjectCardFacts> {
        let (areas, loose) = self.nav();
        let mut cards = view_map::place_cards(&self.view.all.cards, &areas, &loose);
        for card in &mut cards {
            card.work.pending = self.work_asked.contains(&card.id);
        }
        if let Screen::Projects { area: Some(area) } = &self.screen {
            cards.retain(|c| c.area.as_ref() == Some(area));
        }
        cards
    }

    pub(super) fn all_title(&self) -> SharedString {
        let area = match &self.screen {
            Screen::Projects { area } => area.as_ref(),
            _ => None,
        };
        area.map_or_else(
            || "All projects".into(),
            |id| {
                let known = self.view.areas.iter().find(|a| &a.id == id);
                known.map_or_else(|| id.clone(), |a| a.name.clone())
            },
        )
    }

    /// Gives the parts of the pages across every project their facts, and drops those of a page
    /// not on show.
    pub(super) fn sync_all(
        &mut self,
        page: &WeakEntity<Project>,
        drawing: bool,
        cx: &mut Context<Self>,
    ) {
        let shown = !self.blank && !self.on_project();
        let agents = shown && self.screen == Screen::Agents;
        let projects = shown && !agents;
        let whole = self.screen == Screen::Projects { area: None };
        if shown {
            let facts = AllHeaderFacts {
                title: self.all_title(),
                agents,
                views: agents || whole,
                problems: self.problem_facts(cx),
                room: self.room_facts(cx),
            };
            let built = page.clone();
            let build = || header_build(built);
            keep(
                &mut self.parts.all_header,
                facts,
                drawing,
                Slot::Cached,
                build,
                cx,
            );
        } else {
            self.parts.all_header = None;
        }
        if projects && whole && self.view.daemon.answering {
            let facts = self.view.all.line;
            let build = || -> Build<WorldFacts> {
                std::rc::Rc::new(|f, _, _| WorldLine::new(*f).into_any_element())
            };
            keep(
                &mut self.parts.world,
                facts,
                drawing,
                Slot::Cached,
                build,
                cx,
            );
        } else {
            self.parts.world = None;
        }
        self.sync_needs(page, projects, drawing, cx);
        let cards: Vec<(SharedString, ProjectCardFacts)> = if projects {
            let cards = self.placed_cards();
            cards.into_iter().map(|c| (c.id.clone(), c)).collect()
        } else {
            Vec::new()
        };
        self.parts.project_order = cards.iter().map(|(id, _)| id.clone()).collect();
        keep_keyed(
            &self.parts.projects,
            cards,
            drawing,
            || card_build(page.clone()),
            |f, new| *f = new,
            cx,
        );
        if agents {
            let facts = self.view.all.machines.clone();
            let built = page.clone();
            let build = || machines_build(built);
            keep(
                &mut self.parts.machines,
                facts,
                drawing,
                Slot::Cached,
                build,
                cx,
            );
        } else {
            self.parts.machines = None;
        }
        match self.agent_pane().filter(|_| agents) {
            Some(pane) => {
                let facts = AgentSideFacts {
                    pane,
                    decisions: self.view.all.decisions.clone(),
                };
                let built = page.clone();
                let build = || agent_pane_build(built);
                keep(
                    &mut self.parts.agent_side,
                    facts,
                    drawing,
                    Slot::Every,
                    build,
                    cx,
                );
            }
            None => self.parts.agent_side = None,
        }
    }

    /// Puts the page across every project into `shell`.
    pub(super) fn all_page(&self, shell: AppShell, cx: &App) -> AppShell {
        let parts = &self.parts;
        let mut shell = shell
            .children(parts.all_header.as_ref().map(|p| Part::view(p, cx)))
            .children(parts.problems.as_ref().map(|p| Part::view(p, cx)))
            .children(parts.world.as_ref().map(|p| Part::view(p, cx)))
            .children(parts.needs.as_ref().map(|p| Part::view(p, cx)))
            .children(parts.next.as_ref().map(|p| Part::view(p, cx)))
            .children(parts.machines.as_ref().map(|p| Part::view(p, cx)));
        if !parts.project_order.is_empty() {
            let cards = parts
                .project_order
                .iter()
                .filter_map(|id| view_of(&parts.projects, id, cx));
            shell = shell.child(ProjectCards::new().children(cards));
        }
        if let Some(side) = &parts.agent_side {
            shell = shell.side_fit(Part::view(side, cx));
        }
        shell
    }
}

/// The head of a page across every project, with the View control that switches between them.
fn header_build(page: WeakEntity<Project>) -> Build<AllHeaderFacts> {
    const PROJECTS: &str = "projects";
    const AGENTS: &str = "agents";
    std::rc::Rc::new(move |f: &AllHeaderFacts, _: &mut Window, _: &mut App| {
        let header = PageHeader::new(f.title.clone()).beside(count_view(&f.problems, &page));
        let room = room_actions(&f.room, &page);
        if !f.views {
            return header.actions(room).into_any_element();
        }
        let page = page.clone();
        let option = |label: &'static str, value: &'static str| SegmentedControlOption {
            label: label.into(),
            value: value.into(),
        };
        let options = vec![option("Projects", PROJECTS), option("Agents", AGENTS)];
        let control = SegmentedControl::new("all-view", options)
            .intent(Intent::Primary)
            .value(if f.agents { AGENTS } else { PROJECTS })
            .on_value_change(move |value: &SharedString, _: &mut Window, cx: &mut App| {
                let agents = value == AGENTS;
                page.update(cx, |p, cx| {
                    if agents {
                        p.show_agents();
                    } else {
                        p.show_projects(None);
                    }
                    p.changed(cx);
                })
                .ok();
            });
        header
            .actions_label("View")
            .actions([control.into_any_element()].into_iter().chain(room))
            .into_any_element()
    })
}

/// A project's card: a click opens the project, and one on a square its issue in the project.
fn card_build(page: WeakEntity<Project>) -> Build<ProjectCardFacts> {
    std::rc::Rc::new(move |f: &ProjectCardFacts, _: &mut Window, _: &mut App| {
        let (opens, issues) = (page.clone(), page.clone());
        let (id, project) = (f.id.clone(), f.id.clone());
        let works = page.clone();
        let work = ProjectWork::new(f.work.clone(), move |work, _, cx| {
            works
                .update(cx, |p, cx| p.change_work(&work.project, cx))
                .ok();
        });
        ProjectCard::new(f.clone())
            .work(work)
            .on_open(move |_, cx| {
                opens
                    .update(cx, |p, cx| {
                        p.choose_project(&id);
                        p.changed(cx);
                    })
                    .ok();
            })
            .on_issue(move |key, _, cx| {
                issues
                    .update(cx, |p, cx| {
                        p.show_issue(&project, key);
                        p.changed(cx);
                    })
                    .ok();
            })
            .into_any_element()
    })
}

/// Every agent under its machine: a click on one opens its pane.
fn machines_build(page: WeakEntity<Project>) -> Build<Vec<GroupListGroup>> {
    std::rc::Rc::new(
        move |machines: &Vec<GroupListGroup>, _: &mut Window, _: &mut App| {
            let page = page.clone();
            GroupList::new(machines.clone())
                .title("Machines")
                .on_select_agent(move |id, _, cx| {
                    page.update(cx, |p, cx| p.open_listed_agent(id, cx)).ok();
                })
                .into_any_element()
        },
    )
}
