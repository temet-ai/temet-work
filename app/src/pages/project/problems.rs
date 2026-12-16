//! The page's problems: which of the daemon's the page on show lists, the count in its head and
//! the list, open on request, and which of them a person cleared. The daemon is told of none of it.

use std::collections::{BTreeMap, BTreeSet};

use gpui::{App, Context, IntoElement, SharedString, WeakEntity};

use super::{Project, Screen, keep};
use crate::composites::daemon::problem_count::ProblemCount;
use crate::composites::daemon::problem_list::{Problem, ProblemList, Scope};
use crate::pages::part::{Build, Slot};
use crate::problem_key;

/// The problems the daemon reports, and which of those reports a person cleared in this window.
#[derive(Default)]
pub(super) struct Reports {
    /// The number given to the last new report.
    last: u64,
    /// The text and the report of each problem there is now, by its name.
    now: BTreeMap<SharedString, (SharedString, u64)>,
    cleared: BTreeSet<u64>,
}

impl Reports {
    /// Takes in every problem there is now and numbers each: as before while
    /// [`problem_key::same_report`] holds, anew when it is new, says something else or is back.
    pub(super) fn hear(&mut self, problems: &mut [Problem]) {
        let before = std::mem::take(&mut self.now);
        for p in problems {
            p.report = match before.get(&p.name) {
                Some((text, report)) if problem_key::same_report(&p.name, text, &p.text) => *report,
                _ => {
                    self.last += 1;
                    self.last
                }
            };
            self.now.insert(p.name.clone(), (p.text.clone(), p.report));
        }
        let now: BTreeSet<u64> = self.now.values().map(|(_, report)| *report).collect();
        self.cleared.retain(|report| now.contains(report));
    }

    /// Clears those of `reports` that are still there.
    fn clear(&mut self, reports: &[u64]) {
        let now = self.now.values().map(|(_, report)| *report);
        self.cleared.extend(now.filter(|r| reports.contains(r)));
    }
}

/// The count in the page head.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct ProblemFacts {
    count: usize,
    cleared: usize,
    open: bool,
}

/// The open list: the problems of the page on show, and how many there are in all.
#[derive(Clone, PartialEq)]
pub(super) struct ProblemListFacts {
    problems: Vec<Problem>,
    /// Those of the page a person cleared, and whether their rows are on show.
    cleared: Vec<Problem>,
    cleared_open: bool,
    /// The project or area they are of; none for every project's.
    of: Option<SharedString>,
    all: usize,
}

impl Project {
    /// The problems the page on show lists and counts: those [`Project::reported`] there that no
    /// person cleared.
    pub fn problems(&self) -> impl Iterator<Item = &Problem> {
        self.reported()
            .filter(|p| !self.reports.cleared.contains(&p.report))
    }

    /// The problems of the page on show that a person cleared and the daemon still reports.
    pub fn cleared_problems(&self) -> impl Iterator<Item = &Problem> {
        self.reported()
            .filter(|p| self.reports.cleared.contains(&p.report))
    }

    /// Clears the problems with these [`Problem::report`] numbers in this window, until one
    /// says something else, or goes away and comes back. A number no longer there clears nothing.
    pub fn clear_problems(&mut self, reports: &[u64]) {
        self.reports.clear(reports);
        self.settle_problems();
    }

    /// Takes in the problems of a view with no page to draw.
    pub fn hear_problems(&mut self, mut problems: Vec<Problem>) {
        self.reports.hear(&mut problems);
    }

    /// What the daemon reports for the page on show: every problem on All projects and Agents; on
    /// a project or an area its own and the machine's.
    fn reported(&self) -> impl Iterator<Item = &Problem> {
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

    /// Shows or hides the list of problems. When all of the page's are cleared, it shows those.
    pub fn set_problems_open(&mut self, open: bool) {
        self.problems_open = open;
        if open && self.problems().next().is_none() {
            self.cleared_open = true;
        }
        self.settle_problems();
    }

    /// Shows or hides the cleared problems in the open list.
    pub fn toggle_cleared(&mut self) {
        self.cleared_open = !self.cleared_open;
        self.settle_problems();
    }

    /// Closes the list when it has no row left to show, so a later problem is a count until the
    /// person asks again.
    pub(super) fn settle_problems(&mut self) {
        self.problems_open = self.problems_open
            && (self.problems().next().is_some()
                || (self.cleared_open && self.cleared_problems().next().is_some()));
        self.cleared_open = self.cleared_open && self.problems_open;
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
            cleared: self.cleared_problems().count(),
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
            cleared: self.cleared_problems().cloned().collect(),
            cleared_open: self.cleared_open,
            of: match &self.screen {
                Screen::Project => Some(self.view.title.clone()),
                Screen::Projects { area: Some(_) } => Some(self.all_title()),
                Screen::Projects { area: None } | Screen::Agents => None,
            }
            .map(|of| format!("{of} and the daemon").into()),
            all: {
                let cleared = &self.reports.cleared;
                let all = self.view.problems.iter();
                all.filter(|p| !cleared.contains(&p.report)).count()
            },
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

/// The list, with what clears its rows, shows the cleared ones or every project's, and closes it.
fn list_build(page: WeakEntity<Project>) -> Build<ProblemListFacts> {
    std::rc::Rc::new(move |f: &ProblemListFacts, _, _| {
        let clears = page.clone();
        ProblemList::new(f.problems.clone())
            .of(f.of.clone())
            .on_clear(move |reports, _, cx| {
                act(&clears, cx, |p| p.clear_problems(reports));
            })
            .cleared(
                f.cleared.clone(),
                f.cleared_open,
                press(&page, Project::toggle_cleared),
            )
            .all(f.all, press(&page, Project::show_all_problems))
            .on_close(press(&page, |p| p.set_problems_open(false)))
            .into_any_element()
    })
}

/// The count for a page head, which opens and closes the list.
pub(super) fn count_view(f: ProblemFacts, page: &WeakEntity<Project>) -> ProblemCount {
    ProblemCount::new(f.count)
        .cleared(f.cleared)
        .open(f.open)
        .on_toggle(press(page, move |p| p.set_problems_open(!f.open)))
}

fn press(
    page: &WeakEntity<Project>,
    change: impl Fn(&mut Project) + 'static,
) -> impl Fn(&mut gpui::Window, &mut App) + 'static {
    let page = page.clone();
    move |_, cx| act(&page, cx, &change)
}

fn act(page: &WeakEntity<Project>, cx: &mut App, change: impl Fn(&mut Project)) {
    page.update(cx, |p, cx: &mut Context<Project>| {
        change(p);
        p.changed(cx);
    })
    .ok();
}
