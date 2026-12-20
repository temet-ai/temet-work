//! ProblemList: what is wrong now, as the daemon reports it, in a panel under the page head: one
//! row each with what it is about and what is wrong. The rows scroll in an area of their own, as
//! tall as the person drags it. A press on a row opens what it is about; Details and Clear do not.

use std::collections::BTreeSet;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Div, ElementId, FocusHandle, InteractiveElement, IntoElement, ParentElement,
    Pixels, RenderOnce, ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Window,
    div,
};

use crate::components::controls::button::{Button, Size, Variant};
use crate::components::labels::heading::Heading;
use crate::components::labels::heading_title::HeadingTitle;
use crate::components::labels::icon::{Icon, IconName};
use crate::components::labels::text::{Text, TextRole};
use crate::components::lists::list_row::ListRow;
use crate::components::lists::reveal::reveal_if;
use crate::components::surfaces::cut_panel::CutPanel;
use crate::components::surfaces::edge_drag::{EdgeDrag, Grows};
use crate::components::surfaces::head_row::{HeadRow, HeadRowKind};
use crate::theme::{Intent, size, space};

/// What a problem is about, which says whose pages list it.
#[derive(Clone, Debug, PartialEq)]
pub enum Scope {
    /// One project, or one area, by its id.
    Project(SharedString),
    /// The daemon, a machine or an account: every project.
    Machine,
    /// One thing whose project the daemon does not say, such as a worktree.
    Unplaced,
}

/// What a problem is about, when the window has a place for it.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// An issue by its whole id, `project#key`, and the project that lists it.
    Issue {
        project: SharedString,
        id: SharedString,
    },
    Project(SharedString),
}

/// One thing that is wrong now, as the daemon reports it.
#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    /// What it is about, such as "errored: author-4".
    pub name: SharedString,
    /// What is wrong, such as "author-4 stopped on an error: usage limit reached".
    pub text: SharedString,
    pub scope: Scope,
    /// What a press on it opens; none when only its details can be read.
    pub target: Option<Target>,
    /// Which report of it this is, as the page counts them: one that went away and came back, or
    /// whose text changed, has another.
    pub report: u64,
}

impl Problem {
    /// The problem in whole, as its details show it and Copy copies it.
    pub fn diagnostic(&self) -> SharedString {
        format!("{}\n{}", self.name, self.text).into()
    }
}

/// A row of the list: one problem, or one fault that many problems share.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub problem: Problem,
    /// The reports of the problems a fault's row stands for, and whether their own rows are
    /// drawn under it.
    pub group: Option<(Vec<u64>, bool)>,
}

impl Entry {
    /// The reports it stands for.
    pub fn reports(&self) -> Vec<u64> {
        match &self.group {
            Some((reports, _)) => reports.clone(),
            None => vec![self.problem.report],
        }
    }

    /// What tells its row from the others.
    fn key(&self) -> String {
        match &self.group {
            Some(_) => format!("{}: {}", self.problem.name, self.problem.text),
            None => self.problem.name.to_string(),
        }
    }
}

impl From<Problem> for Entry {
    fn from(problem: Problem) -> Self {
        Self {
            problem,
            group: None,
        }
    }
}

pub(super) type OnPress = Rc<dyn Fn(&mut Window, &mut App)>;
type OnReport = Rc<dyn Fn(u64, &mut Window, &mut App)>;
type OnHeight = Rc<dyn Fn(Option<Pixels>, &mut Window, &mut App)>;
type OnClear = Rc<dyn Fn(&[u64], &mut Window, &mut App)>;

/// How tall the rows may be, and how short and tall the person can drag them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RowsHeight {
    pub most: Pixels,
    pub range: (Pixels, Pixels),
}

#[derive(IntoElement)]
pub struct ProblemList {
    height: Option<RowsHeight>,
    on_height: Option<OnHeight>,
    problems: Vec<Entry>,
    cleared: Vec<Entry>,
    cleared_open: bool,
    of: Option<SharedString>,
    all: usize,
    on_open: Option<OnReport>,
    on_details: Option<OnReport>,
    on_clear: Option<OnClear>,
    on_cleared: Option<OnPress>,
    on_all: Option<OnPress>,
    on_close: Option<OnPress>,
}

impl ProblemList {
    /// The problems, in the daemon's order.
    /// The rows in the order given.
    pub fn new(problems: Vec<impl Into<Entry>>) -> Self {
        Self {
            height: None,
            on_height: None,
            problems: problems.into_iter().map(Into::into).collect(),
            cleared: Vec::new(),
            cleared_open: false,
            of: None,
            all: 0,
            on_open: None,
            on_details: None,
            on_clear: None,
            on_cleared: None,
            on_all: None,
            on_close: None,
        }
    }

    /// Whose problems these are, beside the title; without it, every project's.
    pub fn of(mut self, of: Option<SharedString>) -> Self {
        self.of = of;
        self
    }

    /// The rows' height, and what takes the one the person drags or steps their edge to, or none
    /// by a double click on it.
    pub fn height(
        mut self,
        height: RowsHeight,
        change: impl Fn(Option<Pixels>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.height = Some(height);
        self.on_height = Some(Rc::new(change));
        self
    }

    /// What a press on a row opens, called with the report drawn there.
    pub fn on_open(mut self, open: impl Fn(u64, &mut Window, &mut App) + 'static) -> Self {
        self.on_open = Some(Rc::new(open));
        self
    }

    /// What a row's Details opens, called with the report drawn there.
    pub fn on_details(mut self, open: impl Fn(u64, &mut Window, &mut App) + 'static) -> Self {
        self.on_details = Some(Rc::new(open));
        self
    }

    /// What clears problems, called with the reports drawn: one from its row, shown under the
    /// pointer, or each of `problems` from the head.
    pub fn on_clear(mut self, clear: impl Fn(&[u64], &mut Window, &mut App) + 'static) -> Self {
        self.on_clear = Some(Rc::new(clear));
        self
    }

    /// The problems cleared and still reported, whether their rows are `open` under the others,
    /// and what shows or hides them.
    pub fn cleared(
        mut self,
        cleared: Vec<Entry>,
        open: bool,
        toggle: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.cleared = cleared;
        self.cleared_open = open;
        self.on_cleared = Some(Rc::new(toggle));
        self
    }

    /// How many problems every project has together, and what shows them. The button is drawn
    /// only when that is more than this list has.
    pub fn all(mut self, all: usize, show: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.all = all;
        self.on_all = Some(Rc::new(show));
        self
    }

    pub fn on_close(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(handler));
        self
    }
}

/// "1 problem" or "3 problems".
pub fn count(n: usize) -> String {
    if n == 1 {
        "1 problem".into()
    } else {
        format!("{n} problems")
    }
}

/// The focus of the control `id`, kept between frames, which Tab stops at.
pub(super) fn stop(id: &str, window: &mut Window, cx: &mut App) -> FocusHandle {
    let key = ElementId::Name(format!("{id}-focus").into());
    let kept = window.use_keyed_state(key, cx, |_, cx| cx.focus_handle().tab_stop(true));
    kept.read(cx).clone()
}

/// Where the keyboard is in a row: on the row, its Details or its Clear.
#[derive(Clone)]
struct Stops {
    row: FocusHandle,
    details: FocusHandle,
    clear: FocusHandle,
}

impl Stops {
    /// Those of the row of the problem `name`, whichever report of it is drawn.
    fn of(name: &str, window: &mut Window, cx: &mut App) -> Self {
        let mut stop = |part: &str| stop(&format!("{part}-{name}"), window, cx);
        Self {
            row: stop("problem"),
            details: stop("details"),
            clear: stop("clear"),
        }
    }

    /// Whether the keyboard is on one of them.
    fn held(&self, window: &Window) -> bool {
        window.last_input_was_keyboard()
            && [&self.row, &self.details, &self.clear]
                .iter()
                .any(|stop| stop.is_focused(window))
    }
}

/// The rows' scroll position, and the row the keyboard was on when it was last drawn.
#[derive(Default)]
struct Scroll {
    handle: ScrollHandle,
    held: Option<usize>,
}

/// The row of `problem`, with `end` at its right, opened by `press`.
fn row(
    entry: Entry,
    cleared: bool,
    end: Vec<AnyElement>,
    stops: &Stops,
    press: Option<OnReport>,
    window: &Window,
    cx: &App,
) -> Div {
    let Entry { problem, group } = entry;
    let selector = format!("problem-{}", problem.name);
    let report = problem.report;
    let name = match &group {
        None => problem.name,
        Some((reports, _)) => format!("{} {}", reports.len(), problem.name).into(),
    };
    let mark = group.map(|(_, open)| {
        Icon::new(if open {
            IconName::Minus
        } else {
            IconName::Plus
        })
    });
    let name = div()
        .flex()
        .items_center()
        .gap(space::s2(cx))
        .children(mark)
        .child(Text::new(TextRole::Code).child(name));
    let mut row = if cleared {
        ListRow::new(Text::new(TextRole::Muted).child(name))
    } else {
        ListRow::new(name)
    }
    .meta(plainly(&problem.text))
    .inset(true);
    if !end.is_empty() {
        let end = div().flex().gap(space::s2(cx)).children(end);
        row = row.end(reveal_if(end, stops.held(window)));
    }
    if let Some(press) = press {
        row = row.on_press(("problem-row", report), &stops.row, move |window, cx| {
            press(report, window, cx);
        });
    }
    div().debug_selector(|| selector).child(row)
}

/// A problem's text with its count of failures in words and the time of its next try on the clock.
pub fn plainly(text: &str) -> String {
    let mut out = text
        .replace("failed 1 time(s)", "failed once")
        .replace("time(s)", "times");
    const NEXT: &str = "next attempt at ";
    while let Some(at) = out.find(NEXT) {
        let rest = &out[at + NEXT.len()..];
        let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let time = rest[..digits]
            .parse()
            .ok()
            .filter(|_| rest[digits..].starts_with(" ms"))
            .and_then(chrono::DateTime::from_timestamp_millis);
        let Some(time) = time else { break };
        let time = time.with_timezone(&chrono::Local).format("%H:%M on %-d %b");
        let end = at + NEXT.len() + digits + " ms".len();
        out.replace_range(at..end, &format!("next try at {time}"));
    }
    out
}

impl RenderOnce for ProblemList {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let shown = self.problems.len();
        let cleared = self.cleared.len();
        if shown == 0 && (cleared == 0 || !self.cleared_open) {
            return div().hidden().into_any_element();
        }
        let title = if shown == 0 {
            HeadingTitle::new().child("Cleared problems")
        } else {
            HeadingTitle::new()
                .child(Icon::new(IconName::CrossCircle).intent(Intent::Danger))
                .child("Problems")
        };
        let whose = self.of.clone().unwrap_or_else(|| "every project".into());
        let mut heading = Heading::new(title);
        if let Some(of) = self.of {
            heading = heading.note(of);
        }
        let small = |id: ElementId| Button::new(id).variant(Variant::Minimal).size(Size::Small);
        let mut button = |id: &'static str, press: OnPress| {
            small(id.into())
                .track_focus(&stop(id, window, cx))
                .on_click(move |_, window, cx| press(window, cx))
        };
        let each = |entries: &[Entry]| -> BTreeSet<u64> {
            entries.iter().flat_map(Entry::reports).collect()
        };
        let (reports, cleared_count) = (each(&self.problems), each(&self.cleared).len());
        let reports: Vec<u64> = reports.into_iter().collect();
        let listed = reports.len();
        let toggle = self
            .on_cleared
            .filter(|_| shown > 0 && cleared > 0)
            .map(|press| {
                let verb = if self.cleared_open { "Hide" } else { "Show" };
                button("problems-cleared", press).text(format!("{verb} {cleared_count} cleared"))
            });
        let all = self
            .on_all
            .filter(|_| self.all > listed)
            .map(|press| button("problems-all", press).text("Show every project's"));
        let close = self.on_close.map(|press| {
            button("problems-close", press)
                .icon(IconName::Cross)
                .tooltip("Close")
        });
        let clear_all = self.on_clear.clone().filter(|_| listed > 1).map(|clear| {
            let newest = reports.iter().copied().max().unwrap_or_default();
            div().debug_selector(|| "problems-clear-all".into()).child(
                small(("problems-clear-all", newest).into())
                    .text("Clear all")
                    .tooltip(format!("Clear the {listed} problems of {whose}"))
                    .track_focus(&stop("problems-clear-all", window, cx))
                    .on_click(move |_, window, cx| clear(&reports, window, cx)),
            )
        });
        let (on_open, on_details, on_clear) = (self.on_open, self.on_details, self.on_clear);
        let listed = self.problems.into_iter().map(|p| (p, false));
        let also = self.cleared.into_iter().map(|p| (p, true));
        let drawn: Vec<(Entry, bool)> = listed.chain(also.filter(|_| self.cleared_open)).collect();
        let stops: Vec<Stops> = drawn
            .iter()
            .map(|(p, _)| Stops::of(&p.key(), window, cx))
            .collect();
        let labelled = self.cleared_open && shown > 0 && cleared > 0;
        let scroll = window.use_keyed_state("problems-scroll", cx, |_, _| Scroll::default());
        let held = stops.iter().position(|stops| stops.held(window));
        let scrolled = scroll.update(cx, |scroll, _| {
            if let Some(at) = held.filter(|_| scroll.held != held) {
                let label = usize::from(labelled && at >= shown);
                scroll.handle.scroll_to_item(at + label);
            }
            scroll.held = held;
            scroll.handle.clone()
        });
        let mut rows = Vec::with_capacity(drawn.len());
        for (i, (p, cleared)) in drawn.into_iter().enumerate() {
            let (report, reports) = (p.problem.report, p.reports());
            let action = |part: &str, text: &str, focus: &FocusHandle, press: OnPress| {
                let selector = format!("{part}-{}", p.problem.name);
                let id = ElementId::Name(format!("problem-{part}-{report}").into());
                div()
                    .debug_selector(|| selector)
                    .child(
                        small(id)
                            .text(SharedString::from(text.to_string()))
                            .track_focus(focus)
                            .on_click(move |_, window, cx| {
                                cx.stop_propagation();
                                press(window, cx);
                            }),
                    )
                    .into_any_element()
            };
            let details = on_details
                .clone()
                .filter(|_| p.group.is_none())
                .map(|open| {
                    let press: OnPress = Rc::new(move |window, cx| open(report, window, cx));
                    action("details", "Details", &stops[i].details, press)
                });
            let next = match i {
                _ if i + 1 < shown => Some(i + 1),
                _ => i.checked_sub(1),
            };
            let next = next.map(|next| stops[next].row.clone());
            let clear = on_clear.clone().filter(|_| !cleared).map(|clear| {
                let press: OnPress = Rc::new(move |window, cx| {
                    if let Some(next) = next.as_ref().filter(|_| window.last_input_was_keyboard()) {
                        next.focus(window, cx);
                    }
                    clear(&reports, window, cx);
                });
                action("clear", "Clear", &stops[i].clear, press)
            });
            let end = details.into_iter().chain(clear).collect();
            rows.push(row(p, cleared, end, &stops[i], on_open.clone(), window, cx));
        }
        let edge = self.height.zip(self.on_height).filter(|_| rows.len() > 1);
        let edge = edge.map(|(height, change)| {
            let (least, most) = height.range;
            let (at, step) = (size::edge_grip(cx) / 2., space::s6(cx));
            let drawn = scrolled.clone();
            let now = move || drawn.bounds().size.height;
            let drawn = scrolled.clone();
            let fit = move |wanted: Pixels| {
                let whole = drawn.bounds().size.height + drawn.max_offset().y;
                Some(wanted.round().min(whole.ceil()).clamp(least, most))
            };
            let (drag, reset, stepped, size) =
                (change.clone(), change.clone(), fit.clone(), now.clone());
            EdgeDrag::new("problems-edge", Grows::Down, at, now)
                .on_drag(move |wanted, window, cx| drag(fit(wanted), window, cx))
                .on_step(move |more, window, cx| {
                    let wanted = if more { size() + step } else { size() - step };
                    change(stepped(wanted), window, cx);
                })
                .on_reset(move |window, cx| reset(None, window, cx))
        });
        let most = self
            .height
            .map_or_else(|| size::problem_rows_max(cx), |h| h.most);
        let cleared_rows = rows.split_off(shown);
        CutPanel::new()
            .child(
                HeadRow::new(HeadRowKind::Panel).child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_start()
                        .justify_between()
                        .gap(space::s4(cx))
                        .child(heading)
                        .child(
                            div()
                                .flex()
                                .flex_none()
                                .mt(-space::s1(cx))
                                .items_center()
                                .gap(space::s2(cx))
                                .children(clear_all)
                                .children(toggle)
                                .children(all)
                                .children(close),
                        ),
                ),
            )
            .child(
                div()
                    .relative()
                    .child(
                        div()
                            .id("problems-list")
                            .debug_selector(|| "problems-list".into())
                            .max_h(most)
                            .overflow_y_scroll()
                            .track_scroll(&scrolled)
                            .children(rows)
                            .children(labelled.then(|| {
                                ListRow::new(Text::new(TextRole::Label).child("Cleared"))
                                    .inset(true)
                            }))
                            .children(cleared_rows),
                    )
                    .children(edge),
            )
            .into_any_element()
    }
}
