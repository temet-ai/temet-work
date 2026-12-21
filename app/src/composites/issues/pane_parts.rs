//! The issue pane's labels, metadata and read cards.

use std::collections::BTreeSet;
use std::rc::Rc;

use gpui::{
    AnyElement, App, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, px,
};
use gpui_component::text::TextView;
use temet_work_view::pane::{FilesRead, IssueRead, Label, PullChecks, TimelineRead};
use temet_work_view::view::NoteLine;

use crate::activity;
use crate::components::controls::button::{Button, Size, Variant};
use crate::components::controls::fold_toggle::{FoldBody, FoldToggle};
use crate::components::labels::copy_text::copy_text;
use crate::components::labels::heading::Heading;
use crate::components::labels::icon::IconName;
use crate::components::labels::stage_square::SquareSize;
use crate::components::labels::state_mark::{AgentState, StateMark};
use crate::components::labels::text::{Text, TextRole};
use crate::components::overlays::tooltip::Tooltip;
use crate::components::surfaces::cut_panel::CutPanel;
use crate::pages::project::IssueDetail;
use crate::pane_reads::{PaneReads, ReadKind};
use crate::theme::{Intent, colour, space, text};

#[derive(Clone)]
pub enum Action {
    Retry(ReadKind),
    OpenIssue(SharedString),
    Earlier(ReadKind),
    Picker,
    RetryPicker,
    Label(String),
    Note(NoteLine),
    About(String, String),
    Expand(String, String),
    CloseText,
    /// Folds a section to its head, or opens it again, by its title.
    Fold(SharedString),
}

pub type Handler = Rc<dyn Fn(Action, &mut Window, &mut App)>;

fn button(
    id: impl Into<SharedString>,
    text: impl Into<SharedString>,
    action: Action,
    on: &Handler,
) -> Button {
    let on = on.clone();
    Button::new(id.into())
        .variant(Variant::Minimal)
        .size(Size::Small)
        .text(text)
        .on_click(move |_, w, cx| on(action.clone(), w, cx))
}

fn clickable_text(
    id: impl Into<SharedString>,
    text: impl Into<SharedString>,
    disabled: bool,
    on: impl Fn(&mut Window, &mut App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let id = id.into();
    let selector = id.to_string();
    let el = div()
        .id(id)
        .debug_selector(move || selector)
        .flex_none()
        .self_start()
        .max_w_full()
        .child(text.into());
    if disabled {
        el
    } else {
        el.cursor_pointer()
            .hover(|style| style.underline())
            .on_click(move |_, w, cx| on(w, cx))
    }
}

fn action_text(
    id: impl Into<SharedString>,
    text: impl Into<SharedString>,
    action: Action,
    on: &Handler,
    disabled: bool,
) -> gpui::Stateful<gpui::Div> {
    let on = on.clone();
    clickable_text(id, text, disabled, move |w, cx| on(action.clone(), w, cx))
}

pub fn markdown(id: impl Into<SharedString>, text: String) -> impl IntoElement {
    div().child(TextView::markdown(id.into(), text))
}

pub fn label_tag(label: &Label, cx: &App) -> impl IntoElement {
    use crate::components::look::{box_of, type_of};
    use crate::theme::look::{self, State};
    let look = look::get(cx, "Tag", "minimal", State::Rest);
    let colour = u32::from_str_radix(label.colour.trim_start_matches('#'), 16)
        .ok()
        .map(gpui::rgb)
        .map(Into::into)
        .unwrap_or_else(|| colour::muted(cx));
    box_of(type_of(div(), &look), &look)
        .flex()
        .items_center()
        .gap(px(5.))
        .rounded(px(2.))
        .child(div().size(px(8.)).flex_none().bg(colour))
        .child(
            label
                .name
                .strip_prefix("area: ")
                .unwrap_or(&label.name)
                .to_string(),
        )
}

fn date(ms: u64) -> String {
    i64::try_from(ms)
        .ok()
        .and_then(chrono::DateTime::from_timestamp_millis)
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%d %b %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

pub fn meta_line(
    key: &str,
    detail: &IssueDetail,
    read: Option<&IssueRead>,
    cx: &App,
) -> impl IntoElement {
    let mut parts = Vec::new();
    if let Some(r) = read {
        let m = &r.meta;
        if !m.assignees.is_empty() {
            parts.push(format!("assigned to {}", m.assignees.join(", ")));
        }
        if let Some(n) = m.comments {
            parts.push(format!("{n} comments"));
        }
        if let Some(t) = m.closed_ms {
            parts.push(format!("closed {}", date(t)));
        }
        if let Some(author) = &m.author {
            parts.push(format!(
                "opened by {author}{}",
                m.opened_ms
                    .map(|t| format!(" {}", date(t)))
                    .unwrap_or_default()
            ));
        } else if let Some(t) = m.opened_ms {
            parts.push(format!("opened {}", date(t)));
        }
    }
    let key = key.to_string();
    let url = detail.tracker_url.clone();
    let link = clickable_text("pane-tracker", key, false, move |_, cx| {
        if let Some(url) = &url {
            cx.open_url(url);
        }
    })
    .text_color(colour::intent_text(cx, Intent::Primary));
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(space::s1(cx))
        .text_size(text::small(cx))
        .text_color(colour::muted(cx))
        .child(link)
        .children(parts.into_iter().enumerate().map(|(n, part)| {
            div()
                .debug_selector(move || format!("pane-meta-{n}"))
                .max_w_full()
                .child(format!("· {part}"))
        }))
}

pub fn dependencies(detail: &IssueDetail, on: &Handler, cx: &App) -> Option<AnyElement> {
    let keys: Vec<_> = detail
        .facts
        .iter()
        .filter_map(|fact| match &fact.value {
            crate::pages::project::FactValue::Keys(keys) => Some(keys),
            _ => None,
        })
        .flatten()
        .collect();
    if keys.is_empty() {
        return None;
    }
    Some(
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .child(Text::new(TextRole::Note).child("Waits for"))
            .children(keys.into_iter().map(|key| {
                button(
                    format!("waits-for-{key}"),
                    key.clone(),
                    Action::OpenIssue(key.clone()),
                    on,
                )
            }))
            .gap(space::s1(cx))
            .into_any_element(),
    )
}

pub(crate) fn label_picker(
    labels: &[Label],
    selected: &[Label],
    disabled: bool,
    on: &Handler,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    let mut all = labels.to_vec();
    all.sort_by_key(|l| (!l.name.starts_with("area:"), l.name.to_lowercase()));
    let mut picker = div()
        .id("pane-label-picker")
        .w(px(420.))
        .max_w_full()
        .max_h(px(225.))
        .overflow_y_scroll()
        .flex()
        .flex_col();
    let mut was_area = false;
    for label in all {
        let area = label.name.starts_with("area:");
        if was_area && !area {
            picker = picker.child(div().h(px(1.)).bg(colour::border(cx)));
        }
        was_area = area;
        let checked = selected.iter().any(|l| l.name == label.name);
        let on = on.clone();
        let name = label.name.clone();

        picker = picker.child(
            div()
                .id(SharedString::from(format!("label-{name}")))
                .debug_selector({
                    let name = name.clone();
                    move || format!("label-{name}")
                })
                .h(px(30.))
                .flex()
                .items_center()
                .justify_between()
                .cursor_pointer()
                .on_click(move |_, w, cx| {
                    if !disabled {
                        on(Action::Label(name.clone()), w, cx);
                    }
                })
                .child(label_tag(&label, cx))
                .children(checked.then(|| Text::new(TextRole::Note).child("✓"))),
        );
    }
    picker
}

pub fn labels(reads: &PaneReads, detail: &IssueDetail, on: &Handler, cx: &App) -> impl IntoElement {
    let read = reads.data::<IssueRead>(ReadKind::Issue).unwrap_or_default();
    let selected = read.meta.labels;
    let mut row = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(4.))
        .children(selected.iter().map(|l| label_tag(l, cx)));
    if detail.labels_repo.is_some() {
        use crate::components::overlays::popover::{Placement, Popover};
        let disabled = reads.write_pending || reads.data::<IssueRead>(ReadKind::Issue).is_none();
        let mut picker = label_picker(&reads.labels, &selected, disabled, on, cx);
        if reads.picker_pending {
            picker = picker.child(Text::new(TextRole::Note).child("Loading labels…"));
        }
        if let Some(why) = &reads.picker_error {
            picker = picker
                .child(Text::new(TextRole::Note).child(why.clone()))
                .child(button(
                    "pane-labels-retry",
                    "Try again",
                    Action::RetryPicker,
                    on,
                ));
        }
        let on = on.clone();
        row = row.child(
            Popover::new("pane-labels")
                .placement(Placement::BottomEnd)
                .is_open(reads.picker_open)
                .on_interaction(move |_, w, cx| on(Action::Picker, w, cx))
                .content(picker)
                .child(
                    Button::new("pane-add-label")
                        .variant(Variant::Minimal)
                        .size(Size::Small)
                        .icon(IconName::Add)
                        .text("Label"),
                ),
        );
    }
    row
}

/// The titles of the sections folded to their heads, and what folds and opens them.
#[derive(Clone, Copy)]
pub struct Folds<'a> {
    pub folded: &'a BTreeSet<SharedString>,
    pub on: &'a Handler,
}

impl Folds<'_> {
    pub fn toggle(&self, title: &str) -> FoldToggle {
        let on = self.on.clone();
        let title = SharedString::from(title.to_string());
        FoldToggle::new(title.clone(), self.folded.contains(&title), move |w, cx| {
            on(Action::Fold(title.clone()), w, cx)
        })
    }
}

/// A section of the pane: its title, its content and, when it folds, what folds it to its title.
pub fn card(
    title: &str,
    content: impl IntoElement,
    fold: impl Into<Option<FoldToggle>>,
    cx: &App,
) -> AnyElement {
    div()
        .debug_selector({
            let title = title.to_string();
            move || format!("pane-card-{title}")
        })
        .child(
            CutPanel::new()
                .padded(true)
                .child(section(title, fold, content, space::s3(cx))),
        )
        .into_any_element()
}

/// A section's title with what folds it at the right, and `gap` under it its content.
fn section(
    title: &str,
    fold: impl Into<Option<FoldToggle>>,
    content: impl IntoElement,
    gap: gpui::Pixels,
) -> gpui::Div {
    let fold = fold.into();
    let folded = fold.as_ref().is_some_and(FoldToggle::folded);
    let body = FoldBody::new(title.to_string(), folded, content).gap(gap);
    div()
        .flex()
        .flex_col()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(Heading::new(title.to_string()))
                .children(fold),
        )
        .child(body)
}

pub fn read_card(
    kind: ReadKind,
    reads: &PaneReads,
    folds: Folds<'_>,
    cx: &App,
) -> Option<AnyElement> {
    let on = folds.on;
    let fold = folds.toggle(kind.name());
    let state = reads.reads.get(&kind)?;
    if let Some(why) = &state.error {
        return Some(card(
            kind.name(),
            div()
                .flex()
                .flex_col()
                .child(Text::new(TextRole::Note).child(copy_text(
                    SharedString::from(format!("pane-why-{kind:?}")),
                    why.clone(),
                )))
                .child(button(
                    format!("pane-retry-{kind:?}"),
                    "Try again",
                    Action::Retry(kind),
                    on,
                )),
            fold,
            cx,
        ));
    }
    if state.value.is_none() {
        return state.pending.then(|| {
            let loading = Text::new(TextRole::Note).child("Loading…");
            card(kind.name(), loading, fold, cx)
        });
    }
    let mut body = div().flex().flex_col().gap(space::s2(cx));
    match kind {
        ReadKind::Issue => {
            let read = state.data::<IssueRead>()?;
            let text = if read.text.is_empty() {
                "No description.".into()
            } else {
                read.text
            };
            return Some(
                div()
                    .border_t_1()
                    .border_color(colour::border(cx))
                    .pt(space::s5(cx))
                    .child(section(
                        kind.name(),
                        fold,
                        markdown("pane-description", text),
                        space::s3(cx),
                    ))
                    .into_any_element(),
            );
        }
        ReadKind::Ci => {
            let pulls = state.data::<Vec<PullChecks>>()?;
            if pulls.is_empty() {
                return None;
            }
            for pull in pulls {
                let title = format!("#{} {}", pull.number, pull.title.unwrap_or_default());
                let url = pull.url.clone();
                body = body
                    .child(
                        div().flex().child(
                            Button::new(SharedString::from(format!(
                                "pull-{}-{}",
                                pull.project, pull.number
                            )))
                            .variant(Variant::Minimal)
                            .size(Size::Small)
                            .text(title)
                            .on_click(move |_, _, cx| {
                                if let Some(url) = &url {
                                    cx.open_url(url);
                                }
                            }),
                        ),
                    )
                    .child(Text::new(TextRole::Note).child(format!(
                            "{}{}",
                            pull.state,
                            pull.base
                                .map(|b| format!(" · into {b}"))
                                .unwrap_or_default()
                        )));
                for (n, check) in pull.checks.into_iter().enumerate() {
                    let state = match check.state.as_str() {
                        "passed" | "skipped" => AgentState::Done,
                        "failed" => AgentState::Failed,
                        "running" => AgentState::Working,
                        "cancelled" => AgentState::Ended,
                        _ => AgentState::Waiting,
                    };
                    let id = format!("check-{}-{}-{n}", pull.project, pull.number);
                    let mut row = div().flex().items_center().gap(space::s2(cx)).child(
                        div()
                            .debug_selector({
                                let id = id.clone();
                                move || format!("{id}-slot")
                            })
                            .size(px(SquareSize::Row.pixels()))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(StateMark::new(format!("{id}-state"), state)),
                    );
                    if let Some(output) = check.output.filter(|_| check.state == "failed") {
                        row = row.child(action_text(
                            id,
                            check.name.clone(),
                            Action::Expand(check.name, output),
                            on,
                            false,
                        ));
                    } else {
                        row = row.child(div().debug_selector(move || id).child(check.name));
                    }
                    body = body.child(row);
                }
            }
        }
        ReadKind::Files => {
            let files = state.data::<FilesRead>()?;
            let all: Vec<_> = files
                .pulls
                .iter()
                .flat_map(|p| p.files.iter().map(move |f| (p, f)))
                .collect();
            if all.is_empty() {
                return None;
            }
            let tooltip = all
                .iter()
                .map(|(p, f)| format!("{}: {}", p.project, f.path))
                .collect::<Vec<_>>()
                .join("\n");
            for (n, (_, f)) in all.iter().take(8).enumerate() {
                body = body.child(
                    Text::new(TextRole::Note)
                        .font_family(crate::theme::text::code_family(cx))
                        .child(copy_text(
                            ("changed-file", n),
                            format!(
                                "{}  +{} −{}",
                                f.path,
                                f.added.map(|n| n.to_string()).unwrap_or_else(|| "—".into()),
                                f.removed
                                    .map(|n| n.to_string())
                                    .unwrap_or_else(|| "—".into())
                            ),
                        )),
                );
            }
            if all.len() > 8 {
                body = body.child(Text::new(TextRole::Note).child(format!("+{}", all.len() - 8)));
            }
            return Some(card(
                kind.name(),
                Tooltip::new("pane-all-files", tooltip).child(body),
                fold,
                cx,
            ));
        }
        ReadKind::Activity => {
            let read = state.data::<TimelineRead>()?;
            let oldest = read.entries.last().map(|e| e.at_ms);
            let told: Vec<_> = read
                .entries
                .into_iter()
                .filter_map(|entry| Some((activity::told(&entry)?, entry)))
                .collect();
            if told.is_empty() && !state.pending {
                let none = match oldest.filter(|_| read.earlier > 0) {
                    Some(at) => format!("Nothing new since {}", date(at)),
                    None => "No recorded activity yet".to_string(),
                };
                body = body.child(Text::new(TextRole::Note).child(none));
            }
            for (n, (words, entry)) in told.into_iter().enumerate() {
                let who = [
                    entry.agent.map(|a| a.to_string()),
                    entry.machine.map(|m| m.to_string()),
                ]
                .into_iter()
                .flatten()
                .filter(|who| !words.contains(who.as_str()))
                .collect::<Vec<_>>()
                .join(" · ");
                let row = div()
                    .debug_selector(move || format!("activity-entry-{n}"))
                    .flex()
                    .flex_col()
                    .child(Text::new(TextRole::Note).child(date(entry.at_ms)))
                    .child(copy_text(("activity-words", n), words.clone()))
                    .children((!who.is_empty()).then(|| Text::new(TextRole::Note).child(who)));
                body = body.child(row);
                if let Some(about) = entry.about {
                    body = body.child(
                        action_text(
                            format!("activity-{n}"),
                            match about.split_once(':').map(|(kind, _)| kind) {
                                Some("note") => "Open note",
                                Some("agent") => "Open run",
                                Some("step") => "Open stage",
                                _ => "Open message",
                            },
                            Action::About(about, words),
                            on,
                            false,
                        )
                        .text_color(colour::intent_text(cx, Intent::Primary)),
                    );
                }
            }
            if read.earlier > 0 {
                body = body.child(
                    action_text(
                        "pane-earlier",
                        "Earlier changes",
                        Action::Earlier(kind),
                        on,
                        state.pending,
                    )
                    .text_color(colour::intent_text(cx, Intent::Primary)),
                );
            }
        }
    }
    Some(card(kind.name(), body, fold, cx))
}

pub fn notes_card(
    detail: &IssueDetail,
    reads: &PaneReads,
    folds: Folds<'_>,
    cx: &App,
) -> Option<AnyElement> {
    const TITLE: &str = "Notes and messages";
    let on = folds.on;
    if detail.notes.is_empty() && detail.messages.is_empty() {
        return None;
    }
    let mut body = div().flex().flex_col().gap(space::s3(cx));
    for note in &detail.notes {
        let meta = format!(
            "{} · {} · {}{} · {}",
            note.kind,
            note.by
                .as_ref()
                .map(ToString::to_string)
                .unwrap_or_else(|| "person".into()),
            note.stage.as_deref().unwrap_or_default(),
            note.round
                .map(|r| format!(" round {r}"))
                .unwrap_or_default(),
            date(note.at_ms)
        );
        body = body
            .child(
                div()
                    .debug_selector({
                        let id = note.id.clone();
                        move || format!("note-meta-{id}")
                    })
                    .child(Text::new(TextRole::Note).child(meta)),
            )
            .child(action_text(
                format!("note-{}", note.id),
                note.text.lines().next().unwrap_or_default().to_string(),
                Action::Note(note.clone()),
                on,
                false,
            ));
    }
    let activity = reads
        .data::<TimelineRead>(ReadKind::Activity)
        .unwrap_or_default();
    for m in &detail.messages {
        let at = activity
            .entries
            .iter()
            .find(|e| e.about.as_deref() == Some(&format!("message:{}", m.n)))
            .map(|e| format!(" · {}", date(e.at_ms)))
            .unwrap_or_default();
        body = body
            .child(Text::new(TextRole::Note).child(format!("{} → {}{at}", m.from, m.to)))
            .child(div().child(m.text.clone()));
    }
    Some(card(TITLE, body, folds.toggle(TITLE), cx))
}

pub fn cost_line(detail: &IssueDetail, cx: &App) -> Option<AnyElement> {
    let live: Vec<_> = detail
        .agents
        .iter()
        .filter(|a| a.state != temet_work_view::view::StateWord::Ended)
        .collect();
    if detail.used.is_empty() && live.is_empty() {
        return None;
    }
    let tokens: u64 = detail.used.iter().map(|u| u.tokens).sum::<u64>()
        + live
            .iter()
            .filter_map(|a| a.usage.as_ref())
            .map(|u| u.tokens)
            .sum::<u64>();
    let costs: Vec<_> = detail
        .used
        .iter()
        .filter_map(|u| u.cost_cents)
        .chain(
            live.iter()
                .filter_map(|a| a.usage.as_ref().and_then(|u| u.cost_cents)),
        )
        .collect();
    let cost = if costs.is_empty() {
        "Cost unavailable".into()
    } else {
        format!("${:.2}", costs.iter().sum::<u64>() as f64 / 100.)
    };
    let mut breakdown = detail
        .used
        .iter()
        .map(|u| {
            format!(
                "{}: {} tokens · {}",
                u.role,
                u.tokens,
                u.cost_cents
                    .map(|c| format!("${:.2}", c as f64 / 100.))
                    .unwrap_or_else(|| "cost unavailable".into())
            )
        })
        .collect::<Vec<_>>();
    breakdown.extend(live.iter().filter_map(|a| {
        a.usage.as_ref().map(|u| {
            format!(
                "{}: {} tokens · {} · still counting",
                a.role,
                u.tokens,
                u.cost_cents
                    .map(|c| format!("${:.2}", c as f64 / 100.))
                    .unwrap_or_else(|| "cost unavailable".into())
            )
        })
    }));
    let tooltip = breakdown.join("\n");
    Some(card(
        "Cost",
        Tooltip::new("pane-cost", tooltip).child(div().child(format!(
            "{cost} · {tokens} tokens{}",
            if live.is_empty() {
                ""
            } else {
                " · still counting"
            }
        ))),
        None,
        cx,
    ))
}
