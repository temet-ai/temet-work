//! The page's problems: which of the daemon's the page on show lists, the count in its head and
//! the list, open on request.

use gpui::{App, Context, IntoElement, SharedString, WeakEntity};

use super::{Project, Screen, keep};
use crate::composites::daemon::problem_count::ProblemCount;
use crate::composites::daemon::problem_list::{Problem, ProblemList, Scope};
use crate::pages::part::{Build, Slot};

/// The count in the page head.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct ProblemFacts {
    count: usize,
    open: bool,
}

/// The open list: the problems of the page on show, and how many there are in all.
#[derive(Clone, PartialEq)]
pub(super) struct ProblemListFacts {
    problems: Vec<Problem>,
    /// The project or area they are of; none for every project's.
    of: Option<SharedString>,
    all: usize,
}

impl Project {
    /// The problems the page on show lists: every one on All projects and Agents; on a project
    /// or an area its own and the machine's.
    pub fn problems(&self) -> impl Iterator<Item = &Problem> {
        let own = match &self.screen {
            Screen::Project => Some(vec![self.view.project.clone()]),
            Screen::Projects { area: Some(area) } => {
                let cards = self.placed_cards().into_iter().map(|card| card.id);
                Some(cards.chain([area.clone()]).collect())
            }
            Screen::Projects { area: None } | Screen::Agents => None,
        };
        self.view.problems.iter().filter(move |p| match &p.scope {
            Scope::Project(id) => own.as_ref().is_none_or(|own| own.contains(id)),
            Scope::Machine => true,
            Scope::Unplaced => own.is_none(),
        })
    }

    /// Whether the list of problems is on show.
    pub fn problems_open(&self) -> bool {
        self.problems_open
    }

    /// Shows or hides the list of problems. With none to list it is closed, so a later problem
    /// is a count until the person asks again.
    pub fn set_problems_open(&mut self, open: bool) {
        self.problems_open = open && self.problems().next().is_some();
        self.dirty = true;
    }

    /// Shows every project with every problem listed.
    pub fn show_all_problems(&mut self) {
        self.show_projects(None);
        self.set_problems_open(true);
    }

    pub(super) fn problem_facts(&self) -> ProblemFacts {
        ProblemFacts {
            count: self.problems().count(),
            open: self.problems_open,
        }
    }

    /// Gives the list its facts while it is open, and drops it otherwise.
    pub(super) fn sync_problems(
        &mut self,
        page: &WeakEntity<Project>,
        drawing: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.problems_open || self.blank {
            self.parts.problems = None;
            return;
        }
        let facts = ProblemListFacts {
            problems: self.problems().cloned().collect(),
            of: match &self.screen {
                Screen::Project => Some(self.view.title.clone()),
                Screen::Projects { area: Some(_) } => Some(self.all_title()),
                Screen::Projects { area: None } | Screen::Agents => None,
            }
            .map(|of| format!("{of} and the daemon").into()),
            all: self.view.problems.len(),
        };
        let build = || list_build(page.clone());
        keep(
            &mut self.parts.problems,
            facts,
            drawing,
            Slot::Cached,
            build,
            cx,
        );
    }
}

/// The list, with what closes it and what shows every project's.
fn list_build(page: WeakEntity<Project>) -> Build<ProblemListFacts> {
    std::rc::Rc::new(move |f: &ProblemListFacts, _, _| {
        ProblemList::new(f.problems.clone())
            .of(f.of.clone())
            .all(f.all, press(&page, Project::show_all_problems))
            .on_close(press(&page, |p| p.set_problems_open(false)))
            .into_any_element()
    })
}

/// The count for a page head, which opens and closes the list.
pub(super) fn count_view(f: ProblemFacts, page: &WeakEntity<Project>) -> ProblemCount {
    ProblemCount::new(f.count)
        .open(f.open)
        .on_toggle(press(page, move |p| p.set_problems_open(!f.open)))
}

fn press(
    page: &WeakEntity<Project>,
    act: impl Fn(&mut Project) + 'static,
) -> impl Fn(&mut gpui::Window, &mut App) + 'static {
    let page = page.clone();
    move |_, cx| {
        page.update(cx, |p, cx: &mut Context<Project>| {
            act(p);
            p.changed(cx);
        })
        .ok();
    }
}
