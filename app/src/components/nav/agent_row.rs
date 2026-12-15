//! AgentRow: an agent, under its group in the navigation column ([`AgentRow::new`]), or as one
//! line of columns at the theme's widths in GroupList ([`AgentRow::dense`]), whose columns drop
//! as the row narrows ([`room`]).

use std::rc::Rc;

use gpui::{
    AnyElement, App, Entity, InteractiveElement, IntoElement, ParentElement, Pixels, RenderOnce,
    SharedString, StatefulInteractiveElement, Styled, Window, canvas, div,
};

use crate::components::Intent;
use crate::components::labels::attention_text::AttentionText;
use crate::components::labels::icon::{Icon, IconName};
use crate::components::labels::stage_tag::Stage;
use crate::components::labels::state_mark::{AgentState, StateMark};
use crate::components::labels::status_tag::Status;
use crate::components::nav::bracket::{Bracket, Piece};
use crate::components::nav::drag::{Hook, drag_hook};
use crate::components::nav::project_colour::ProjectColour;
use crate::components::overlays::tooltip::Tooltip;
use crate::theme::size::AgentColumns;
use crate::theme::{colour, shape, size, space, text};

/// The wash behind the current agent: 17% of the project's colour, over transparent.
const WASH: f32 = 17.;

/// The cells of the context gauge.
pub const GAUGE_CELLS: usize = 10;

type OnClick = Rc<dyn Fn(&mut Window, &mut App)>;

/// How full an agent's context is: the tokens in it, and its model's window when known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContextFill {
    pub tokens: u64,
    pub window: Option<u64>,
}

/// What an agent has used: tokens, and what they cost in cents of a US dollar where its runtime
/// reports a cost.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Used {
    pub tokens: u64,
    pub cost_cents: Option<u64>,
}

/// An agent's state in one minute of its series: the one that most needed a person.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Minute {
    Blocked,
    Errored,
    Working,
    Idle,
    Ended,
}

impl Minute {
    /// Every state, the one that most needs a person first.
    pub const ALL: [Minute; 5] = [
        Self::Blocked,
        Self::Errored,
        Self::Working,
        Self::Idle,
        Self::Ended,
    ];

    /// Its word, as the series' tooltip counts it.
    pub fn word(self) -> &'static str {
        match self {
            Self::Blocked => "blocked",
            Self::Errored => "failed",
            Self::Working => "working",
            Self::Idle => "idle",
            Self::Ended => "ended",
        }
    }
}

/// The work folder an agent shares with other live agents, and how many live agents are in it,
/// itself counted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharedFolder {
    pub folder: SharedString,
    pub agents: usize,
}

/// Which of the columns that drop a dense row has room for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Room {
    pub usage: bool,
    pub context: bool,
    pub series: bool,
}

/// The room a dense row `width` wide has, its columns `gap` apart: the name, model, state and
/// the activity at its narrowest always stay; usage needs its width beside them, the gauge its
/// own as well, and the series the rest.
pub fn room(width: Pixels, columns: &AgentColumns, gap: Pixels) -> Room {
    let stay = columns.name + columns.model + columns.state + columns.activity + gap * 3.;
    let usage = stay + gap + columns.usage;
    let context = usage + gap + columns.context;
    let series = context + gap + columns.series;
    Room {
        usage: width >= usage,
        context: width >= context,
        series: width >= series,
    }
}

/// A count of tokens as a row shows it: `950`, `84k`, `1.3M`.
pub fn tokens(n: u64) -> SharedString {
    let thousands = (n + 500) / 1_000;
    if n < 1_000 {
        n.to_string().into()
    } else if thousands < 1_000 {
        format!("{thousands}k").into()
    } else {
        let tenths = (n + 50_000) / 100_000;
        format!("{}.{}M", tenths / 10, tenths % 10).into()
    }
}

/// Cents of a US dollar as dollars: `$12.34`.
pub fn dollars(cents: u64) -> SharedString {
    format!("${}.{:02}", cents / 100, cents % 100).into()
}

/// The gauge of `tokens` in a window of `window`: how many of its 10 cells are filled, and the
/// percentage, each rounded. `None` for a window of 0.
pub fn gauge(tokens: u64, window: u64) -> Option<(usize, u64)> {
    if window == 0 {
        return None;
    }
    let cells = (tokens.saturating_mul(10) + window / 2) / window;
    let percent = (tokens.saturating_mul(100) + window / 2) / window;
    Some((
        usize::try_from(cells)
            .unwrap_or(GAUGE_CELLS)
            .min(GAUGE_CELLS),
        percent,
    ))
}

/// The series' tooltip: how many of the last 30 minutes were in each state, the one that most
/// needed a person first, such as "Last 30 min: 17 working, 1 idle".
pub fn series_words(series: &[Option<Minute>]) -> SharedString {
    let counts: Vec<String> = Minute::ALL
        .into_iter()
        .filter_map(|m| {
            let n = series.iter().filter(|s| **s == Some(m)).count();
            (n > 0).then(|| format!("{n} {}", m.word()))
        })
        .collect();
    if counts.is_empty() {
        "Last 30 min: not started".into()
    } else {
        format!("Last 30 min: {}", counts.join(", ")).into()
    }
}

#[derive(IntoElement)]
pub struct AgentRow {
    id: SharedString,
    name: SharedString,
    on: Option<SharedString>,
    detail: Option<SharedString>,
    status: Status,
    show_mark: bool,
    since: Option<SharedString>,
    since_at: Option<SharedString>,
    stage: Option<Stage>,
    stopping: bool,
    stop_error: Option<SharedString>,
    stopped: bool,
    selected: bool,
    colour: ProjectColour,
    piece: Option<Piece>,
    dense: bool,
    ended: bool,
    machine: Option<SharedString>,
    model: Option<SharedString>,
    activity: Option<SharedString>,
    context: Option<ContextFill>,
    usage: Option<Used>,
    series: Vec<Option<Minute>>,
    shared: Option<SharedFolder>,
    on_click: Option<OnClick>,
    drag: Option<Hook>,
}

impl AgentRow {
    /// The row of agent `id` in the navigation column, named `name`, in `status`, in a project
    /// of `colour`, holding `piece` of its group's bracket.
    pub fn new(
        id: impl Into<SharedString>,
        name: impl Into<SharedString>,
        status: Status,
        colour: ProjectColour,
        piece: Piece,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            on: None,
            detail: None,
            status,
            show_mark: true,
            since: None,
            since_at: None,
            stage: None,
            stopping: false,
            stop_error: None,
            stopped: false,
            selected: false,
            colour,
            piece: Some(piece),
            dense: false,
            ended: false,
            machine: None,
            model: None,
            activity: None,
            context: None,
            usage: None,
            series: Vec::new(),
            shared: None,
            on_click: None,
            drag: None,
        }
    }

    /// The row of agent `id` as one line of columns, as GroupList lists it, named `name`, in
    /// `status`.
    pub fn dense(
        id: impl Into<SharedString>,
        name: impl Into<SharedString>,
        status: Status,
    ) -> Self {
        Self {
            dense: true,
            piece: None,
            ..Self::new(id, name, status, ProjectColour::One, Piece::Last)
        }
    }

    /// What it works on, such as an issue key, in the code face after the name.
    pub fn on(mut self, on: Option<SharedString>) -> Self {
        self.on = on;
        self
    }

    /// The text shown on hover over the row, such as "omit · opus"; the navigation form only.
    pub fn detail(mut self, detail: Option<SharedString>) -> Self {
        self.detail = detail;
        self
    }

    /// Whether the row shows its state's mark; off for the state nearly every agent is in. A
    /// dense row always shows it.
    pub fn show_mark(mut self, show: bool) -> Self {
        self.show_mark = show;
        self
    }

    /// How long it has been in its state, such as "14m", beside the mark.
    pub fn since(mut self, since: Option<SharedString>) -> Self {
        self.since = since;
        self
    }

    /// Since when it has been in its state, as the clock shows it, such as "14:02": the mark's
    /// tooltip says it.
    pub fn since_at(mut self, since_at: Option<SharedString>) -> Self {
        self.since_at = since_at;
        self
    }

    /// The stage of the issue it works on, whose colour its mark takes while it works.
    pub fn stage(mut self, stage: Option<Stage>) -> Self {
        self.stage = stage;
        self
    }

    /// A stop the person sent is on its way: "Stopping" in place of the mark.
    pub fn stopping(mut self, stopping: bool) -> Self {
        self.stopping = stopping;
        self
    }

    /// Why the person's stop failed: the Error icon and "Not stopped" in place of the mark, and
    /// the reason under the row.
    pub fn stop_error(mut self, error: Option<SharedString>) -> Self {
        self.stop_error = error;
        self
    }

    /// The person stopped the agent: the Stop icon and "Stopped by you" in place of the mark.
    pub fn stopped(mut self, stopped: bool) -> Self {
        self.stopped = stopped;
        self
    }

    /// The agent the person switched to.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// The agent has ended: its mark is the ended one, whatever its status.
    pub fn ended(mut self, ended: bool) -> Self {
        self.ended = ended;
        self
    }

    /// The machine it runs on, in a column after the name; a dense row only. Without it the row
    /// has no such column.
    pub fn machine(mut self, machine: Option<SharedString>) -> Self {
        self.machine = machine;
        self
    }

    /// The model it runs on; a dense row's column after the name and any machine.
    pub fn model(mut self, model: Option<SharedString>) -> Self {
        self.model = model;
        self
    }

    /// Its own line on what it is doing, cut with an ellipsis to fit; a dense row only.
    pub fn activity(mut self, activity: Option<SharedString>) -> Self {
        self.activity = activity;
        self
    }

    /// How full its context is; a dense row only. With no window known the cell shows the
    /// tokens alone.
    pub fn context(mut self, context: Option<ContextFill>) -> Self {
        self.context = context;
        self
    }

    /// What it has used: dollars where a cost is given, else tokens; a dense row only.
    pub fn usage(mut self, usage: Option<Used>) -> Self {
        self.usage = usage;
        self
    }

    /// Its state in each of the last 30 minutes, oldest first, `None` before it started; a dense
    /// row only.
    pub fn series(mut self, series: Vec<Option<Minute>>) -> Self {
        self.series = series;
        self
    }

    /// The folder it shares with other live agents: the folder icon and how many, after the
    /// issue. Shown from two agents up; a dense row only.
    pub fn shared(mut self, shared: Option<SharedFolder>) -> Self {
        self.shared = shared;
        self
    }

    pub fn on_click(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }

    /// Lets the row be dragged, carrying `value`, with the agent's name at the pointer.
    pub fn drag<T: 'static>(mut self, value: T) -> Self {
        self.drag = Some(drag_hook(value, self.name.clone()));
        self
    }

    /// What stands at the state's place: the person's stop and what became of it, else the
    /// time in state and the mark, the mark first when `mark_first`.
    fn state(&mut self, cx: &App, mark_first: bool) -> AnyElement {
        let icon = size::small_icon(cx);
        let state = |el: gpui::Div| {
            el.flex()
                .flex_none()
                .items_center()
                .gap(space::s1(cx))
                .text_size(text::small(cx))
                .whitespace_nowrap()
        };
        if self.stopped {
            return state(div())
                .child(
                    AttentionText::new().child(
                        div()
                            .flex()
                            .items_center()
                            .gap(space::s1(cx))
                            .child(Icon::new(IconName::Stop).standard_at(icon))
                            .child("Stopped by you"),
                    ),
                )
                .into_any_element();
        }
        if self.stop_error.is_some() {
            return state(div())
                .text_color(colour::intent_text(cx, Intent::Danger))
                .child(Icon::new(IconName::Error).standard_at(icon))
                .child("Not stopped")
                .into_any_element();
        }
        if self.stopping {
            return state(div())
                .text_color(colour::muted(cx))
                .child("Stopping")
                .into_any_element();
        }
        let since = self.since.take().map(|since| {
            div()
                .debug_selector({
                    let id = self.id.clone();
                    move || format!("agent-since-{id}")
                })
                .text_color(colour::muted(cx))
                .font_family(text::code_family(cx))
                .text_size(text::tiny(cx))
                .child(since)
        });
        let mark = (self.show_mark || self.dense).then(|| {
            let state = if self.ended {
                AgentState::Ended
            } else {
                AgentState::from_status(self.status)
            };
            StateMark::new(format!("mark-{}", self.id), state)
                .stage(self.stage)
                .since(self.since_at.clone())
        });
        let row = div().flex().items_center().gap(space::s3(cx));
        if mark_first {
            row.children(mark).children(since).into_any_element()
        } else {
            row.children(since).children(mark).into_any_element()
        }
    }

    fn render_nav(mut self, cx: &mut App) -> AnyElement {
        let line = size::nav_line(cx);
        let end = self.state(cx, false);
        let main = div()
            .flex()
            .flex_1()
            .flex_wrap()
            .items_baseline()
            .gap_x(space::s3(cx))
            .min_w_0()
            .line_height(line)
            .child(self.name.clone())
            .children(self.on.clone().map(|on| {
                div()
                    .text_color(colour::muted(cx))
                    .font_family(text::code_family(cx))
                    .text_size(text::tiny(cx))
                    .child(on)
            }));
        let (_, row_radius, _) = shape::nav_radii(cx);
        let hover = colour::hover(cx);
        let selector = format!("agent-{}", self.id);
        let mut row = div()
            .id(gpui::ElementId::Name(selector.clone().into()))
            .debug_selector(|| selector)
            .relative()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .pt(size::nav_row_pad(cx))
            .pb(size::nav_row_pad(cx))
            .pr(space::s4(cx))
            .pl(size::nav_indent(cx))
            .text_size(text::small(cx))
            .cursor_pointer();
        row = if self.selected {
            row.child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(-space::s2(cx))
                    .right(-space::s2(cx))
                    .bg(colour::project_mixed(cx, self.colour.number(), WASH)),
            )
        } else {
            row.rounded(row_radius).hover(move |s| s.bg(hover))
        };
        row = row
            .child(
                div()
                    .relative()
                    .flex()
                    .items_start()
                    .gap(space::s4(cx))
                    .child(main)
                    .child(div().flex().items_center().h(line).child(end)),
            )
            .children(
                self.stop_error
                    .clone()
                    .filter(|_| !self.stopped)
                    .map(|why| {
                        div()
                            .relative()
                            .text_color(colour::intent_text(cx, Intent::Danger))
                            .text_size(text::small(cx))
                            .child(why)
                    }),
            );
        if let Some(handler) = self.on_click {
            row = row.on_click(move |_, window, cx| handler(window, cx));
        }
        if let Some(drag) = self.drag.filter(|_| !self.stopped) {
            row = drag(row);
        }
        let row: AnyElement = match self.detail {
            Some(detail) => {
                Tooltip::new(SharedString::from(format!("agent-tip-{}", self.id)), detail)
                    .compact(true)
                    .child(row)
                    .into_any_element()
            }
            None => row.into_any_element(),
        };
        div()
            .relative()
            .child(row)
            .children(self.piece.map(|piece| Bracket::new(piece, self.colour)))
            .into_any_element()
    }

    fn render_dense(mut self, window: &mut Window, cx: &mut App) -> AnyElement {
        let id = self.id.clone();
        let columns = size::agent_columns(cx);
        let gap = space::s5(cx);
        let width: Entity<Pixels> = window.use_keyed_state(
            SharedString::from(format!("agent-width-{id}")),
            cx,
            |_, _| Pixels::MAX,
        );
        let pad = space::s2(cx);
        let machine_column = match &self.machine {
            Some(_) => columns.machine + gap,
            None => Pixels::ZERO,
        };
        let shown = room(*width.read(cx) - pad * 2. - machine_column, &columns, gap);
        let tag = |what: &str| {
            let selector = format!("agent-{what}-{id}");
            move || selector
        };
        let quiet = |el: gpui::Div| {
            el.text_color(colour::muted(cx))
                .font_family(text::code_family(cx))
                .text_size(text::tiny(cx))
                .whitespace_nowrap()
        };
        let cell = |w: Pixels| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .w(w)
                .min_w_0()
                .overflow_hidden()
        };
        let icon = size::small_icon(cx);

        let shared = self.shared.take().filter(|s| s.agents >= 2).map(|s| {
            Tooltip::new(
                SharedString::from(format!("agent-shared-tip-{id}")),
                format!("{}: {} live agents", s.folder, s.agents),
            )
            .compact(true)
            .child(
                quiet(div())
                    .debug_selector(tag("shared"))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(space::s1(cx))
                    .child(Icon::new(IconName::FolderShared).standard_at(icon))
                    .child(s.agents.to_string()),
            )
        });
        let name = cell(columns.name)
            .debug_selector(tag("name"))
            .gap(space::s3(cx))
            .child(div().flex_none().child(self.name.clone()))
            .children(
                self.on
                    .take()
                    .map(|on| quiet(div()).min_w_0().truncate().child(on)),
            )
            .children(shared);
        let machine = self.machine.take().map(|machine| {
            cell(columns.machine).child(
                div()
                    .debug_selector(tag("machine"))
                    .min_w_0()
                    .text_color(colour::muted(cx))
                    .truncate()
                    .child(machine),
            )
        });
        let model = cell(columns.model).children(self.model.take().map(|model| {
            div()
                .debug_selector(tag("model"))
                .min_w_0()
                .text_color(colour::muted(cx))
                .truncate()
                .child(model)
        }));
        let state = cell(columns.state).child(
            div()
                .debug_selector(tag("state"))
                .child(self.state(cx, true)),
        );
        let activity =
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .children(self.activity.take().map(|line| {
                    div()
                        .debug_selector(tag("activity"))
                        .min_w_0()
                        .truncate()
                        .child(line)
                }));
        let context = shown.context.then(|| {
            cell(columns.context).children(self.context.map(|c| {
                let filled = c.window.and_then(|w| gauge(c.tokens, w));
                let words = match c.window {
                    Some(w) => format!("Context {} of {}", tokens(c.tokens), tokens(w)),
                    None => format!("Context {}, window not known", tokens(c.tokens)),
                };
                let reading = match filled {
                    Some((cells, percent)) => div()
                        .flex()
                        .items_center()
                        .gap(space::s3(cx))
                        .child(
                            div()
                                .debug_selector(tag("gauge"))
                                .flex()
                                .flex_none()
                                .gap(columns.cell_gap)
                                .children((0..GAUGE_CELLS).map(|n| {
                                    div().w(columns.cell).h(columns.bar).bg(if n < cells {
                                        colour::intent_text(cx, Intent::Primary)
                                    } else {
                                        colour::edge(cx)
                                    })
                                })),
                        )
                        .child(
                            quiet(div())
                                .debug_selector(tag("percent"))
                                .child(format!("{percent}%")),
                        ),
                    None => quiet(div()).child(tokens(c.tokens)),
                };
                Tooltip::new(SharedString::from(format!("agent-context-tip-{id}")), words)
                    .compact(true)
                    .child(reading.debug_selector(tag("context")))
            }))
        });
        let usage = shown.usage.then(|| {
            cell(columns.usage).children(self.usage.map(|u| {
                let (value, words) = match u.cost_cents {
                    Some(cents) => (
                        dollars(cents),
                        format!("Used {} tokens, {}", tokens(u.tokens), dollars(cents)),
                    ),
                    None => (
                        tokens(u.tokens),
                        format!("Used {} tokens", tokens(u.tokens)),
                    ),
                };
                Tooltip::new(SharedString::from(format!("agent-usage-tip-{id}")), words)
                    .compact(true)
                    .child(quiet(div()).debug_selector(tag("usage")).child(value))
            }))
        });
        let series = shown.series.then(|| {
            let marks = std::mem::take(&mut self.series);
            cell(columns.series).children((!marks.is_empty()).then(|| {
                let words = series_words(&marks);
                let bar = columns.bar;
                let strip = div()
                    .debug_selector(tag("series"))
                    .flex()
                    .flex_none()
                    .items_end()
                    .h(bar)
                    .gap(columns.minute_gap)
                    .children(marks.into_iter().map(|minute| {
                        let mark = div().flex_none().w(columns.minute);
                        match minute {
                            None => mark,
                            Some(Minute::Working) => {
                                mark.h(bar).bg(colour::intent_text(cx, Intent::Primary))
                            }
                            Some(Minute::Blocked) => {
                                mark.h(bar).bg(colour::intent_text(cx, Intent::Warning))
                            }
                            Some(Minute::Errored) => {
                                mark.h(bar).bg(colour::intent_text(cx, Intent::Danger))
                            }
                            Some(Minute::Idle) => mark.h(bar / 2.).bg(colour::muted(cx)),
                            Some(Minute::Ended) => mark.h(bar / 4.).bg(colour::edge(cx)),
                        }
                    }));
                Tooltip::new(SharedString::from(format!("agent-series-tip-{id}")), words)
                    .compact(true)
                    .child(strip)
            }))
        });

        let measure = canvas(
            move |bounds, _, cx| {
                width.update(cx, |w, cx| {
                    if *w != bounds.size.width {
                        *w = bounds.size.width;
                        cx.notify();
                    }
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        let hover = colour::hover(cx);
        let mut row = div()
            .id(SharedString::from(format!("agent-row-{id}")))
            .debug_selector(tag("row"))
            .relative()
            .flex()
            .items_center()
            .gap(gap)
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .line_height(size::nav_line(cx))
            .py(size::nav_row_pad(cx))
            .px(pad)
            .border_t(shape::border(cx))
            .border_color(colour::edge_quiet(cx))
            .text_size(text::small(cx))
            .hover(move |s| s.bg(hover))
            .child(name)
            .children(machine)
            .child(model)
            .child(state)
            .child(activity)
            .children(context)
            .children(usage)
            .children(series)
            .child(measure);
        if let Some(handler) = self.on_click {
            row = row
                .cursor_pointer()
                .on_click(move |_, window, cx| handler(window, cx));
        }
        if let Some(drag) = self.drag.filter(|_| !self.stopped) {
            row = drag(row);
        }
        row.into_any_element()
    }
}

impl RenderOnce for AgentRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        if self.dense {
            self.render_dense(window, cx)
        } else {
            self.render_nav(cx)
        }
    }
}
