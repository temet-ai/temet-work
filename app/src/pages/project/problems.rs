//! The page's problems: which of the daemon's the page on show lists, the count in its head and
//! the list, open on request, which of them a person cleared, and what opening one shows: its
//! issue or project, or its details. The daemon is asked to act on none of it.

use std::collections::{BTreeMap, BTreeSet};

use gpui::{App, Context, FocusHandle, IntoElement, SharedString, WeakEntity, Window};

use super::{Project, Screen, keep};
use crate::composites::daemon::problem_count::ProblemCount;
use crate::composites::daemon::problem_details::ProblemDetails;
use crate::composites::daemon::problem_list::{
    Entry, Problem, ProblemList, RowsHeight, Scope, Target,
};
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

/// How many problems of one fault make one row.
const SHARED: usize = 4;

/// The rows of `problems`, what stops work first: each fault that [`SHARED`] or more of them
/// share in one row, with their own rows under it while `open` holds it.
fn rows<'a>(problems: impl Iterator<Item = &'a Problem>, open: &BTreeSet<u64>) -> Vec<Entry> {
    let mut faults: BTreeMap<(u8, String, String), Vec<&Problem>> = BTreeMap::new();
    for p in problems {
        let rank = problem_key::rank(&p.name);
        let (about, reason) = problem_key::fault(&p.name, &p.text)
            .unwrap_or_else(|| (p.name.to_string(), String::new()));
        faults.entry((rank, about, reason)).or_default().push(p);
    }
    let mut rows = Vec::new();
    for ((_, about, reason), of) in faults {
        if of.len() >= SHARED {
            let report = fault_report(&about, &reason);
            let shown = open.contains(&report);
            rows.push(Entry {
                problem: Problem {
                    name: about.into(),
                    text: reason.into(),
                    scope: Scope::Machine,
                    target: None,
                    report,
                },
                group: Some((of.iter().map(|p| p.report).collect(), shown)),
            });
            if !shown {
                continue;
            }
        }
        rows.extend(of.into_iter().cloned().map(Entry::from));
    }
    rows
}

/// The number a fault's row is pressed by, apart from every report's.
fn fault_report(about: &str, reason: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hash = std::hash::DefaultHasher::new();
    (about, reason).hash(&mut hash);
    hash.finish() | FAULT
}

/// The bit a fault's number has and a report's has not.
const FAULT: u64 = 1 << 63;

/// The open issues the daemon has told the window of. It sends a project's once the window
/// follows the project, and before that only those at work.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OpenIssues {
    /// The issues, as `project#key`.
    pub issues: BTreeSet<SharedString>,
    /// The projects with every open issue among them.
    pub whole: BTreeSet<SharedString>,
}

/// What a press on a problem left to show.
#[derive(Default)]
pub(super) struct Opened {
    open_issues: OpenIssues,
    /// The problem whose issue opens once its project's issues arrive.
    awaited: Option<Problem>,
    /// The problem whose details are on show, and the focus they took.
    details: Option<(Problem, Option<FocusHandle>)>,
    /// The faults whose problems are drawn under their row.
    faults: BTreeSet<u64>,
    /// The focus of the count in the page head.
    count: Option<FocusHandle>,
}

/// The details on show: the problem, what its button opens and the issue no project lists.
pub(super) type DetailsFacts = (Problem, Option<Target>, Option<SharedString>);

/// The count in the page head.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct ProblemFacts {
    focus: FocusHandle,
    count: usize,
    cleared: usize,
    open: bool,
}

/// The open list: the problems of the page on show, and how many there are in all.
#[derive(Clone, PartialEq)]
pub(super) struct ProblemListFacts {
    problems: Vec<Entry>,
    /// Those of the page a person cleared, and whether their rows are on show.
    cleared: Vec<Entry>,
    cleared_open: bool,
    /// The project or area they are of; none for every project's.
    of: Option<SharedString>,
    all: usize,
    height: RowsHeight,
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

    /// Takes in which open issues the daemon has told of. Call it before [`Project::set_view`].
    pub fn set_open_issues(&mut self, open: OpenIssues) {
        self.opened_problem.open_issues = open;
    }

    /// The issue `problem` is about, when the daemon has told every open issue of its project and
    /// that one is not among them.
    fn gone(&self, problem: &Problem) -> Option<SharedString> {
        let Some(Target::Issue { project, id }) = &problem.target else {
            return None;
        };
        let open = &self.opened_problem.open_issues;
        (open.whole.contains(project) && !open.issues.contains(id)).then(|| id.clone())
    }

    /// What opening `problem` goes to now: nothing for an issue that is gone, a project no longer
    /// listed, or the project on show.
    fn destination(&self, problem: &Problem) -> Option<Target> {
        let (Target::Issue { project, .. } | Target::Project(project)) = problem.target.as_ref()?;
        let here = self.on_project() && &self.view.project == project;
        let listed = self.view.all.cards.iter().any(|card| &card.id == project);
        let nowhere = match &problem.target {
            Some(Target::Project(_)) => here,
            _ => self.gone(problem).is_some(),
        };
        problem.target.clone().filter(|_| listed && !nowhere)
    }

    /// The problem reported as `report`, while it still is.
    fn report(&self, report: u64) -> Option<Problem> {
        let mut now = self.view.problems.iter();
        now.find(|p| p.report == report).cloned()
    }

    /// Opens what the problem `report` is about, or shows and hides a fault's own problems: its issue in its project, at once or when the
    /// project's issues arrive, or its project. Any other problem shows its details, which give
    /// the focus back to `from`. A report no longer there opens nothing.
    pub fn open_problem(&mut self, report: u64, from: Option<FocusHandle>) {
        if report & FAULT != 0 {
            if !self.opened_problem.faults.remove(&report) {
                self.opened_problem.faults.insert(report);
            }
            return;
        }
        if let Some(problem) = self.report(report) {
            self.go_to(problem, from);
        }
    }

    /// Shows the problem `report` whole, as [`Project::open_problem`] does for one with no
    /// destination.
    pub fn open_problem_details(&mut self, report: u64, from: Option<FocusHandle>) {
        if let Some(problem) = self.report(report) {
            self.show_details(problem, from);
        }
    }

    fn show_details(&mut self, problem: Problem, from: Option<FocusHandle>) {
        self.opened_problem.details = Some((problem, from));
        self.copied = None;
    }

    /// The problem whose details are on show.
    pub fn problem_details(&self) -> Option<&Problem> {
        self.opened_problem.details.as_ref().map(|(p, _)| p)
    }

    fn go_to(&mut self, problem: Problem, from: Option<FocusHandle>) {
        match self.destination(&problem) {
            None => self.show_details(problem, from),
            Some(Target::Project(id)) => {
                self.choose_project(&id);
            }
            Some(Target::Issue { project, .. }) => {
                self.choose_project(&project);
                self.opened_problem.awaited = Some(problem);
                self.settle_awaited();
            }
        }
    }

    /// Forgets the issue a problem was to open, as the person has gone elsewhere.
    pub(super) fn stop_awaiting(&mut self) {
        self.opened_problem.awaited = None;
    }

    /// Opens the awaited issue once its project lists it, or the problem's details once every
    /// open issue of the project is known without it. Another project on show ends the wait.
    pub(super) fn settle_awaited(&mut self) {
        let Some(problem) = self.opened_problem.awaited.take() else {
            return;
        };
        let Some(Target::Issue { project, id }) = &problem.target else {
            return;
        };
        if self.blank {
            self.opened_problem.awaited = Some(problem);
        } else if self.on_project() && &self.view.project == project {
            if self.summary(id).is_some() {
                let id = id.clone();
                if !self.select(&id) {
                    self.back_to_issue();
                }
            } else if self.gone(&problem).is_some() {
                self.show_details(problem, None);
            } else {
                self.opened_problem.awaited = Some(problem);
            }
        }
    }

    /// Lets go of what a person cleared, opened or waits for among another run's problems, and
    /// says whether any was open. The next reports get numbers no earlier one had.
    pub(super) fn forget_problems(&mut self) -> bool {
        self.reports.hear(&mut []);
        self.cleared_open = false;
        let before = std::mem::take(&mut self.opened_problem);
        self.opened_problem.count = before.count;
        before.details.is_some() || before.awaited.is_some()
    }

    /// Closes the details. The focus goes back to the row they were opened from, or to the count
    /// when the list no longer has that row.
    fn close_details(&mut self, window: &mut Window, cx: &mut App) {
        let Some((problem, from)) = self.opened_problem.details.take() else {
            return;
        };
        let shown = self.problems_open
            && (self.problems().any(|p| p.name == problem.name)
                || (self.cleared_open && self.cleared_problems().any(|p| p.name == problem.name)));
        let focus = from.filter(|_| shown);
        focus
            .unwrap_or_else(|| self.count_focus(cx))
            .focus(window, cx);
    }

    fn count_focus(&mut self, cx: &mut App) -> FocusHandle {
        let focus = &mut self.opened_problem.count;
        focus
            .get_or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone()
    }

    pub(super) fn details_facts(&self) -> Option<DetailsFacts> {
        let problem = self.problem_details()?;
        let (to, gone) = (self.destination(problem), self.gone(problem));
        Some((problem.clone(), to, gone))
    }

    /// The details on show, over the page.
    pub(super) fn details_view(&self, page: &WeakEntity<Project>) -> Option<ProblemDetails> {
        let (problem, target, gone) = self.details_facts()?;
        let text = problem.diagnostic();
        let copied = self.copied.as_ref() == Some(&text);
        let copies = page.clone();
        Some(
            ProblemDetails::new(problem)
                .gone(gone)
                .copied(copied)
                .on_open(
                    target.as_ref(),
                    press(page, |p, window, cx| {
                        let problem = p.problem_details().cloned();
                        p.close_details(window, cx);
                        if let Some(problem) = problem {
                            p.go_to(problem, None);
                        }
                    }),
                )
                .on_copy(move |_, cx| {
                    copies
                        .update(cx, |p, cx| {
                            p.copy(text.clone(), cx);
                            cx.notify();
                        })
                        .ok();
                })
                .on_close(press(page, |p, window, cx| p.close_details(window, cx))),
        )
    }

    pub(super) fn problem_facts(&mut self, cx: &mut App) -> ProblemFacts {
        ProblemFacts {
            focus: self.count_focus(cx),
            count: rows(self.problems(), &BTreeSet::new()).len(),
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
            problems: rows(self.problems(), &self.opened_problem.faults),
            cleared: rows(self.cleared_problems(), &self.opened_problem.faults),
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
            height: self.problems_height(cx),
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
        let (opens, details, clears) = (page.clone(), page.clone(), page.clone());
        let heights = page.clone();
        ProblemList::new(f.problems.clone())
            .of(f.of.clone())
            .height(f.height, move |height, window, cx| {
                act(&heights, window, cx, |p, _, _| {
                    p.set_problems_height(height)
                });
            })
            .on_open(move |report, window, cx| {
                let from = window.focused(cx);
                act(&opens, window, cx, |p, _, _| p.open_problem(report, from));
            })
            .on_details(move |report, window, cx| {
                let from = window.focused(cx);
                act(&details, window, cx, |p, _, _| {
                    p.open_problem_details(report, from);
                });
            })
            .on_clear(move |reports, window, cx| {
                act(&clears, window, cx, |p, _, _| p.clear_problems(reports));
            })
            .cleared(
                f.cleared.clone(),
                f.cleared_open,
                press(&page, |p, _, _| p.toggle_cleared()),
            )
            .all(f.all, press(&page, |p, _, _| p.show_all_problems()))
            .on_close(press(&page, |p, _, _| p.set_problems_open(false)))
            .into_any_element()
    })
}

/// The count for a page head, which opens and closes the list.
pub(super) fn count_view(f: &ProblemFacts, page: &WeakEntity<Project>) -> ProblemCount {
    let open = f.open;
    ProblemCount::new(f.count)
        .cleared(f.cleared)
        .open(f.open)
        .focus(&f.focus)
        .on_toggle(press(page, move |p, _, _| p.set_problems_open(!open)))
}

fn press(
    page: &WeakEntity<Project>,
    change: impl Fn(&mut Project, &mut Window, &mut App) + 'static,
) -> impl Fn(&mut Window, &mut App) + 'static {
    let page = page.clone();
    move |window, cx| act(&page, window, cx, &change)
}

/// Makes a person's `change`. A key press that leaves no list puts the focus on the count, as
/// the control it was on is gone.
fn act(
    page: &WeakEntity<Project>,
    window: &mut Window,
    cx: &mut App,
    change: impl FnOnce(&mut Project, &mut Window, &mut App),
) {
    page.update(cx, |p, cx: &mut Context<Project>| {
        let listed = p.problems_open;
        change(p, window, cx);
        if listed && !p.problems_open && window.last_input_was_keyboard() {
            p.count_focus(cx).focus(window, cx);
        }
        p.changed(cx);
    })
    .ok();
}
