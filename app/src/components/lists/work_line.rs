//! WorkLine: an issue an agent works on, as one 28 px line under a milestone's head: its number,
//! its title, its stage and round in the stage's colour, the agent that works on it, how long it
//! has worked and its StateMark. A click opens the issue.

use std::rc::Rc;

use gpui::{
    App, ClickEvent, ElementId, InteractiveElement, IntoElement, ParentElement, RenderOnce,
    SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};

use crate::components::labels::stage_tag::Stage;
use crate::components::labels::state_mark::StateMark;
use crate::components::labels::status_tag::Status;
use crate::components::look::code;
use crate::theme::{self, colour, text};

/// How tall a line is, in pixels.
pub const LINE_HEIGHT: f32 = 28.;

/// An issue an agent works on, with what its line says.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkFacts {
    /// The issue's key.
    pub key: SharedString,
    /// Its number, such as 12.
    pub number: SharedString,
    pub title: SharedString,
    pub stage: Stage,
    /// The review round it is in; 0 before its first review.
    pub round: usize,
    /// The agent that works on it, or the first of them.
    pub agent: SharedString,
    pub runtime: Option<SharedString>,
    /// How many agents work on it.
    pub agents: usize,
    /// How long the agent has been in its state, such as 14m.
    pub worked: SharedString,
    /// The agent's state, as its mark.
    pub state: Status,
    /// Since when it has been in that state, as the clock shows it.
    pub since_at: Option<SharedString>,
    /// How urgent: 0 needs a person, 1 working, 2 idle, 3 done, 4 ended.
    pub rank: u8,
}

impl WorkFacts {
    /// The stage and the round, such as `fixing · round 2`.
    pub fn stage_words(&self) -> String {
        if self.stage.has_round() && self.round > 0 {
            format!("{} \u{b7} round {}", self.stage.name(), self.round)
        } else {
            self.stage.name().to_string()
        }
    }
}

type OnOpen = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct WorkLine {
    facts: WorkFacts,
    on_open: Option<OnOpen>,
}

impl WorkLine {
    pub fn new(facts: WorkFacts) -> Self {
        Self {
            facts,
            on_open: None,
        }
    }

    pub fn on_open(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for WorkLine {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let f = self.facts;
        let muted = colour::muted(cx);
        let stage_colour =
            colour::stage(cx, theme::stage_look(f.stage.name(), None).colour).unwrap_or(muted);
        let small = text::small(cx);
        let stage_words = f.stage_words();
        let who = [
            Some(f.agent.to_string()),
            f.runtime.as_ref().map(|r| r.to_string()),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" \u{b7} ");
        let selector = format!("work-{}", f.key);
        let hover = colour::hover(cx);
        let mut line = div()
            .id(ElementId::Name(selector.clone().into()))
            .debug_selector({
                let selector = selector.clone();
                || selector
            })
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(8.))
            .h(px(LINE_HEIGHT))
            .w_full()
            .text_size(text::body(cx))
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .child(
                code(div(), cx)
                    .flex_none()
                    .w(px(36.))
                    .text_color(muted)
                    .child(f.number.clone()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(f.title.clone()),
            )
            .child(
                code(div(), cx)
                    .flex_none()
                    .text_size(small)
                    .text_color(stage_colour)
                    .child(stage_words),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(small)
                    .text_color(muted)
                    .child(who),
            );
        if f.agents > 1 {
            line = line.child(
                code(div(), cx)
                    .flex_none()
                    .text_size(small)
                    .text_color(muted)
                    .child(format!("\u{d7}{}", f.agents)),
            );
        }
        line = line
            .child(
                code(div(), cx)
                    .flex_none()
                    .text_size(small)
                    .text_color(muted)
                    .child(f.worked.clone()),
            )
            .child(
                StateMark::of(format!("{selector}-mark"), f.state)
                    .stage(Some(f.stage))
                    .since(f.since_at.clone()),
            );
        if let Some(handler) = self.on_open {
            line = line.on_click(move |event, window, cx| handler(event, window, cx));
        }
        line
    }
}
