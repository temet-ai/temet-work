//! AgentRow (`.tm-sidenav-agent`, SideNav): an agent under its group. Its name and what it is on
//! wrap in the first column; at the right of the first line, how long it has been in its state
//! and its [`AgentMark`], or what became of the person's stop of it; a failed stop's reason runs
//! under both, in the danger colour. Its piece of the group's [`Bracket`] sits in the gutter. The
//! agent switched to takes a wash of its project's colour from one side of the card to the other.

use std::rc::Rc;

use gpui::{
    AnyElement, App, ElementId, InteractiveElement, IntoElement, ParentElement, RenderOnce,
    SharedString, StatefulInteractiveElement, Styled, Window, div,
};

use crate::components::Intent;
use crate::components::labels::attention_text::AttentionText;
use crate::components::labels::icon::{Icon, IconName};
use crate::components::labels::status_tag::Status;
use crate::components::nav::agent_mark::AgentMark;
use crate::components::nav::bracket::{Bracket, Piece};
use crate::components::nav::drag::{Hook, drag_hook};
use crate::components::nav::project_colour::ProjectColour;
use crate::components::overlays::tooltip::Tooltip;
use crate::theme::{colour, shape, size, space, text};

/// `.tm-sidenav-agent[aria-current="true"]::before`: `color-mix(in srgb, var(--tm-project) 17%,
/// transparent)`.
const WASH: f32 = 17.;

type OnClick = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct AgentRow {
    id: SharedString,
    name: SharedString,
    on: Option<SharedString>,
    detail: Option<SharedString>,
    status: Status,
    show_mark: bool,
    since: Option<SharedString>,
    stopping: bool,
    stop_error: Option<SharedString>,
    stopped: bool,
    selected: bool,
    colour: ProjectColour,
    piece: Piece,
    on_click: Option<OnClick>,
    drag: Option<Hook>,
}

impl AgentRow {
    /// The row of agent `id`, named `name`, in `status`, in a project of `colour`, holding `piece`
    /// of its group's bracket.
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
            stopping: false,
            stop_error: None,
            stopped: false,
            selected: false,
            colour,
            piece,
            on_click: None,
            drag: None,
        }
    }

    /// What it works on, such as an issue key, in the code face after the name.
    pub fn on(mut self, on: Option<SharedString>) -> Self {
        self.on = on;
        self
    }

    /// The text shown on hover over the row, such as "omit · opus".
    pub fn detail(mut self, detail: Option<SharedString>) -> Self {
        self.detail = detail;
        self
    }

    /// Whether the row shows its state's mark; off for the state nearly every agent is in.
    pub fn show_mark(mut self, show: bool) -> Self {
        self.show_mark = show;
        self
    }

    /// How long it has been in its state, such as "14m", before the mark.
    pub fn since(mut self, since: Option<SharedString>) -> Self {
        self.since = since;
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

    pub fn on_click(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }

    /// Lets the row be dragged, carrying `value`, with the agent's name at the pointer.
    pub fn drag<T: 'static>(mut self, value: T) -> Self {
        self.drag = Some(drag_hook(value, self.name.clone()));
        self
    }
}

impl RenderOnce for AgentRow {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let icon = size::small_icon(cx);
        let line = size::nav_line(cx);
        let state = |el: gpui::Div| {
            el.flex()
                .flex_none()
                .items_center()
                .gap(space::s1(cx))
                .text_size(text::small(cx))
                .whitespace_nowrap()
        };
        let end: AnyElement = if self.stopped {
            state(div())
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
                .into_any_element()
        } else if self.stop_error.is_some() {
            state(div())
                .text_color(colour::intent_text(cx, Intent::Danger))
                .child(Icon::new(IconName::Error).standard_at(icon))
                .child("Not stopped")
                .into_any_element()
        } else if self.stopping {
            state(div())
                .text_color(colour::muted(cx))
                .child("Stopping")
                .into_any_element()
        } else {
            div()
                .flex()
                .items_center()
                .gap(space::s3(cx))
                .children(self.since.map(|since| {
                    div()
                        .text_color(colour::muted(cx))
                        .font_family(text::code_family(cx))
                        .text_size(text::tiny(cx))
                        .child(since)
                }))
                .children(
                    self.show_mark
                        .then(|| AgentMark::new(format!("mark-{}", self.id), self.status)),
                )
                .into_any_element()
        };
        let main = div()
            .flex()
            .flex_1()
            .flex_wrap()
            .items_baseline()
            .gap_x(space::s3(cx))
            .min_w_0()
            .line_height(line)
            .child(self.name.clone())
            .children(self.on.map(|on| {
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
            .id(ElementId::Name(selector.clone().into()))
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
            // The wash reaches the card's sides, past the card's padding.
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
            .children(self.stop_error.filter(|_| !self.stopped).map(|why| {
                div()
                    .relative()
                    .text_color(colour::intent_text(cx, Intent::Danger))
                    .text_size(text::small(cx))
                    .child(why)
            }));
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
            .child(Bracket::new(self.piece, self.colour))
    }
}
