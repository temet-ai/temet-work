use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, AnyView, App, Context, Div, Entity, InteractiveElement, IntoElement, ParentElement,
    Render, SharedString, StatefulInteractiveElement, StyleRefinement, Styled, Task, Window, div,
    px,
};
use temet_work_view::disk::{GB, gigabytes};
use temet_work_view::ids::ProjectId;
use temet_work_view::model::Channel;
use temet_work_view::view::{AccountLine, MachineLine, TrackerState};

use crate::components::controls::button::{Button, Size as ButtonSize, Variant};
use crate::components::feedback::meter::Meter;
use crate::components::labels::status_icon as icon;
use crate::components::look::box_of;
use crate::components::motion::clock::{self, BEAT_MS};
use crate::components::motion::lights::{self, Light};
use crate::components::overlays::popover::{Placement, Popover};
use crate::components::overlays::tooltip::{Tooltip, overlay_edge};
use crate::composites::milestones::MeterList;
use crate::daemon::Watch;
use crate::theme::look::{self, State};
use crate::theme::{colour, shape, space, text};
use crate::view_map::{clock as time, machine_disk, machine_reach};

/// A project's tracker, how it was last read, and its channel.
pub type Tracker = (ProjectId, TrackerState, Option<Channel>);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct StatusData {
    pub machines: Vec<MachineLine>,
    pub accounts: Vec<AccountLine>,
    pub tracker: Option<Tracker>,
    pub watch: Watch,
}

fn item(cx: &App) -> Div {
    let rest = look::get(cx, "StatusItem", "default", State::Rest);
    let hover = look::get(cx, "StatusItem", "default", State::Hover);
    box_of(div(), &rest)
        .h(rest.height)
        .min_w(px(28.))
        .flex()
        .flex_none()
        .gap(space::s2(cx))
        .items_center()
        .justify_center()
        .hover(move |s| s.bg(hover.background))
}

fn board_tip(state: Light, watch: Watch) -> (String, String) {
    let last = watch.last_read_ms.map(time);
    match state {
        Light::Failed => (
            format!(
                "Board read failed at {}",
                time(watch.failed_ms.unwrap_or_default())
            ),
            last.map_or_else(
                || "No board received".into(),
                |at| format!("showing the board from {at}"),
            ),
        ),
        Light::Reading => (
            "Updating the board".into(),
            last.map_or_else(|| "First read".into(), |at| format!("last at {at}")),
        ),
        _ => (
            "Board up to date".into(),
            last.map_or_else(|| "Sample view".into(), |at| format!("at {at}")),
        ),
    }
}

fn tracker_light(t: &TrackerState, now: u64) -> Light {
    if t.held_until_ms.is_some_and(|until| until > now) {
        Light::Held
    } else if t.failed.is_some() {
        Light::Failed
    } else if t.reading {
        Light::Reading
    } else if t.read_ms.is_some() {
        Light::Current
    } else {
        Light::Unknown
    }
}

fn tracker_tip(t: &TrackerState, channel: Option<Channel>, state: Light) -> (String, String) {
    let channel = match channel {
        Some(Channel::Connected) => "channel connected",
        Some(Channel::Lost) => "channel disconnected",
        _ => "channel off",
    };
    let last = t.read_ms.map_or_else(
        || "no successful read".into(),
        |at| format!("last read at {}", time(at)),
    );
    let (title, detail) = match (state, &t.failed) {
        (Light::Held, _) => (
            format!(
                "Rate limit until {}",
                time(t.held_until_ms.unwrap_or_default())
            ),
            last,
        ),
        (_, Some(f)) => (f.why.clone(), format!("failed since {}", time(f.since_ms))),
        (Light::Reading, _) => ("Reading tracker".into(), last),
        _ => ("Read tracker now".into(), last),
    };
    (title, format!("{detail} · {channel}"))
}

type ReadNow = Rc<dyn Fn(ProjectId, &mut App)>;

pub struct StatusLights {
    watch: Option<Entity<Watch>>,
    sample: Watch,
    tracker: Option<Tracker>,
    read: ReadNow,
    timer: Option<Task<()>>,
    pub renders: usize,
}

impl StatusLights {
    pub fn new(
        watch: Option<Entity<Watch>>,
        read: impl Fn(ProjectId, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) -> Self {
        if let Some(w) = &watch {
            cx.observe(w, |_, _, cx| cx.notify()).detach();
        }
        Self {
            watch,
            sample: Watch::default(),
            tracker: None,
            read: Rc::new(read),
            timer: None,
            renders: 0,
        }
    }

    pub fn sync(&mut self, data: &StatusData, cx: &mut Context<Self>) {
        if self.tracker != data.tracker || self.sample != data.watch {
            self.tracker.clone_from(&data.tracker);
            self.sample = data.watch;
            cx.notify();
        }
    }

    pub fn view(entity: &Entity<Self>, cx: &App) -> AnyElement {
        let width = if entity.read(cx).tracker.is_some() {
            62.
        } else {
            30.
        };
        AnyView::from(entity.clone())
            .cached(
                StyleRefinement::default()
                    .w(px(width))
                    .h(px(24.))
                    .flex_none(),
            )
            .into_any_element()
    }

    fn schedule(&mut self, busy: bool, now: u64, cx: &mut Context<Self>) {
        if !busy || cx.reduce_motion() {
            self.timer = None;
        } else if self.timer.is_none() {
            let wait = Duration::from_millis(BEAT_MS - now % BEAT_MS);
            let timer = cx.background_executor().timer(wait);
            self.timer = Some(cx.spawn(async move |this, cx| {
                timer.await;
                let _ = this.update(cx, |lights, cx| {
                    lights.timer = None;
                    if !cx.reduce_motion() {
                        cx.notify();
                    }
                });
            }));
        }
    }
}

impl Render for StatusLights {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.renders += 1;
        let now = clock::epoch_ms(cx);
        let beat = clock::beat(cx, BEAT_MS);
        let watch = self.watch.as_ref().map_or(self.sample, |w| *w.read(cx));
        let board = lights::freshness(watch, now);
        let tracker = self.tracker.as_ref().map(|(_, t, _)| tracker_light(t, now));
        self.schedule(
            board == Light::Reading || tracker == Some(Light::Reading),
            now,
            cx,
        );
        let (title, detail) = board_tip(board, watch);
        let resting = |state| {
            if state == Light::Reading && cx.reduce_motion() {
                Light::Current
            } else {
                state
            }
        };
        let rack = Tooltip::new("board-light", title)
            .detail(detail)
            .child(item(cx).child(icon::rack(cx, resting(board), beat)));
        let mut row = div().flex().gap(space::s1(cx)).child(rack);
        if let (Some((id, t, channel)), Some(state)) = (&self.tracker, tracker) {
            let (title, detail) = tracker_tip(t, *channel, state);
            let read = self.read.clone();
            let project = id.clone();
            let button = item(cx)
                .id("read-tracker")
                .debug_selector(|| "read-tracker".into())
                .cursor_pointer()
                .child(icon::tracker(cx, lights::eyes(resting(state), beat)))
                .on_click(move |_, _, cx| read(project.clone(), cx));
            row = row.child(
                Tooltip::new("tracker-light", title)
                    .detail(detail)
                    .child(button),
            );
        }
        row
    }
}

/// How many characters of a daemon's name the status row has room for.
const NAME_SHOWN: usize = 24;

/// `name` cut to [`NAME_SHOWN`] characters: a path to its end, any other name to its start.
fn short(name: &str) -> String {
    let long = name.chars().count();
    if long <= NAME_SHOWN {
        return name.into();
    }
    if name.starts_with('/') {
        let end: String = name.chars().skip(long + 1 - NAME_SHOWN).collect();
        format!("\u{2026}{end}")
    } else {
        let start: String = name.chars().take(NAME_SHOWN - 1).collect();
        format!("{start}\u{2026}")
    }
}

/// The daemon the window follows, by name: a click lists the others.
pub fn daemon(
    name: &SharedString,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    Button::new("daemon-name")
        .text(short(name))
        .size(ButtonSize::Small)
        .variant(Variant::Outlined)
        .tooltip(format!("{name}: open another daemon"))
        .on_click(move |_, window, cx| on_click(window, cx))
        .into_any_element()
}

fn account_item(a: &AccountLine, index: usize, cx: &App) -> AnyElement {
    let name = a.account.name.as_deref().unwrap_or("default");
    let title = format!("{} · {name} on {}", a.account.runtime, a.account.machine);
    let (label, detail) = if let Some(f) = &a.failing {
        (
            "Failed",
            format!("{} · retry at {}", f.line, time(f.retry_ms)),
        )
    } else if a.recovering {
        (
            "Retrying",
            format!("Recovery in progress · {} waiting", a.waiting),
        )
    } else if let Some(at) = a.next_continue_ms {
        (
            "Limited",
            format!("{} waiting · retry at {}", a.waiting, time(at)),
        )
    } else {
        ("", "Available".into())
    };
    let colour = lights::account(a.failing.is_some(), a.next_continue_ms.is_some());
    Tooltip::new(("account", index), title)
        .detail(detail)
        .child(
            item(cx)
                .child(icon::account(cx, colour))
                .children((!label.is_empty()).then_some(label)),
        )
        .into_any_element()
}

fn machine_row(m: &MachineLine, index: usize, cx: &App) -> AnyElement {
    let full = m.slots.is_some_and(|n| m.holders.len() >= n)
        || m.commands.is_some_and(|n| m.command_holders.len() >= n);
    let count = |used: usize, limit: Option<usize>| {
        limit.map_or_else(|| used.to_string(), |n| format!("{used}/{n}"))
    };
    let slots = format!(
        "{} sessions · {} commands",
        count(m.holders.len(), m.slots),
        count(m.command_holders.len(), m.commands)
    );
    let names = |names: &[String]| {
        if names.is_empty() {
            "none".to_string()
        } else {
            names.join(", ")
        }
    };
    let slots_tip = format!(
        "Sessions {}\nCommands {}\nAccepts {}",
        names(&m.holders),
        names(&m.command_holders),
        m.accept.as_deref().map_or_else(|| "all".into(), names)
    );
    let reached = machine_reach(m);
    let slots = div()
        .text_color(if full {
            colour::attention(cx)
        } else {
            colour::text(cx)
        })
        .child(slots);
    let head = div()
        .flex()
        .items_center()
        .justify_between()
        .child(m.name.to_string())
        .child(
            Tooltip::new(("slots", index), slots_tip)
                .compact(true)
                .child(slots),
        );
    let mut row = div()
        .pt(space::s4(cx))
        .child(head)
        .child(div().text_color(colour::muted(cx)).child(reached));
    match (m.disk_free_bytes, m.disk_limit_gb) {
        (Some(bytes), Some(limit)) if limit > 0 => {
            let value = bytes as f32 / (limit as f32 * GB as f32);
            row = row.child(Meter::new(
                "Free disk",
                value,
                format!("{} / {limit} GB minimum", gigabytes(bytes)),
            ));
        }
        (Some(bytes), _) => row = row.child(format!("{} free", gigabytes(bytes))),
        (None, _) => row = row.child("Disk not read"),
    }
    let held = machine_disk(m).into_iter().map(|(label, value)| {
        div()
            .flex()
            .w_full()
            .px(space::s2(cx))
            .child(
                div()
                    .w(px(64.))
                    .flex_none()
                    .text_color(colour::muted(cx))
                    .child(label),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .whitespace_normal()
                    .text_color(colour::attention(cx))
                    .child(value),
            )
    });
    row.children(held).into_any_element()
}

pub fn items(
    data: &StatusData,
    lights: &Entity<StatusLights>,
    open: bool,
    toggle: impl Fn(bool, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Vec<AnyElement> {
    let mut items = vec![StatusLights::view(lights, cx)];
    items.extend(
        data.accounts
            .iter()
            .enumerate()
            .map(|(i, a)| account_item(a, i, cx)),
    );
    if !data.machines.is_empty() {
        let total = data.machines.len();
        let reached = data.machines.iter().filter(|m| m.reached).count();
        let trigger = item(cx)
            .cursor_pointer()
            .debug_selector(|| "machines".into())
            .child(icon::machine(cx, lights::machine(reached, total)))
            .child(format!("{reached} of {total}"));
        let tip = Tooltip::new("machines-tip", "Machines")
            .detail(format!("{reached} of {total} reached"))
            .child(trigger);
        let mut pop = Popover::new("machine-list")
            .placement(Placement::TopEnd)
            .child(tip)
            .is_open(open)
            .on_interaction(toggle);
        if open {
            let list = MeterList::new("Machines", vec![]).rows(
                data.machines
                    .iter()
                    .enumerate()
                    .map(|(i, m)| machine_row(m, i, cx)),
            );
            pop = pop.content(
                overlay_edge(div(), cx)
                    .bg(colour::raised(cx))
                    .rounded(shape::radius(cx))
                    .w(px(300.))
                    .p(space::s5(cx))
                    .text_size(text::small(cx))
                    .text_color(colour::text(cx))
                    .id("machines-scroll")
                    .max_h(px(480.))
                    .overflow_y_scroll()
                    .child(list),
            );
        }
        items.push(pop.into_any_element());
    }
    items
}

#[cfg(test)]
mod tests {
    use super::short;

    #[test]
    fn a_long_name_keeps_its_start_and_a_path_its_end() {
        for (name, shown) in [
            ("Readers", "Readers"),
            (
                "The lamps of Treacle Mine Road",
                "The lamps of Treacle Mi\u{2026}",
            ),
            (
                "/run/user/1000/readers/daemon.sock",
                "\u{2026}000/readers/daemon.sock",
            ),
        ] {
            assert_eq!(short(name), shown);
        }
    }
}
