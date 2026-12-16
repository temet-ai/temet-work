//! StateMark: an agent's state as a mark alone, with its word, and since when, in a tooltip. The
//! mark's shape says the state and its colour says the stage the agent works at, so neither relies
//! on colour.

use gpui::{
    App, InteractiveElement, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window,
    div, px,
};

use crate::components::labels::icon::{Icon, IconName};
use crate::components::labels::stage_square::{SquareLook, SquareSize, StageSquare};
use crate::components::labels::stage_tag::Stage;
use crate::components::labels::status_tag::Status;
use crate::components::overlays::tooltip::{Placement, Tooltip};
use crate::theme::values::Rgba;
use crate::theme::{self, Hue, colour, size};

/// The states an agent is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentState {
    Working,
    Blocked,
    Idle,
    Done,
    Failed,
    Waiting,
    Ended,
    /// Nothing says what it does now.
    Unknown,
}

impl AgentState {
    pub const ALL: [AgentState; 8] = [
        Self::Working,
        Self::Blocked,
        Self::Idle,
        Self::Done,
        Self::Failed,
        Self::Waiting,
        Self::Ended,
        Self::Unknown,
    ];

    /// The state a status stands for.
    pub fn from_status(status: Status) -> Self {
        match status {
            Status::Running | Status::InProgress => Self::Working,
            Status::Waiting => Self::Waiting,
            Status::Passed | Status::Resolved => Self::Done,
            Status::Blocked => Self::Blocked,
            Status::Failed => Self::Failed,
            Status::Unknown => Self::Unknown,
            Status::Idle | Status::Open => Self::Idle,
        }
    }

    /// The word the tooltip opens with.
    pub fn word(self) -> &'static str {
        match self {
            Self::Working => "Working",
            Self::Blocked => "Blocked",
            Self::Idle => "Idle",
            Self::Done => "Done",
            Self::Failed => "Failed",
            Self::Waiting => "Waiting",
            Self::Ended => "Ended",
            Self::Unknown => "Not known",
        }
    }
}

#[derive(IntoElement)]
pub struct StateMark {
    id: SharedString,
    state: AgentState,
    stage: Option<Stage>,
    flow: Option<(SharedString, Option<Rgba>)>,
    since: Option<SharedString>,
}

impl StateMark {
    /// The mark of `state`, under the tooltip named `id` in the window.
    pub fn new(id: impl Into<SharedString>, state: AgentState) -> Self {
        Self {
            id: id.into(),
            state,
            stage: None,
            flow: None,
            since: None,
        }
    }

    /// The mark of `status`.
    pub fn of(id: impl Into<SharedString>, status: Status) -> Self {
        Self::new(id, AgentState::from_status(status))
    }

    /// The stage of the issue the agent works on, whose colour and moving mark a working agent
    /// takes; without one it takes the accent and the sweep.
    pub fn stage(mut self, stage: Option<Stage>) -> Self {
        self.stage = stage;
        self
    }

    /// The name and color of a stage in a project flow.
    pub fn flow_stage(mut self, stage: Option<(SharedString, Option<Rgba>)>) -> Self {
        self.flow = stage;
        self
    }

    /// Since when the agent has been in its state, as the clock shows it, such as 14:02.
    pub fn since(mut self, since: Option<SharedString>) -> Self {
        self.since = since;
        self
    }

    /// The tooltip's words: the state, and since when where it is known.
    pub fn tip(&self) -> SharedString {
        match &self.since {
            Some(since) => format!("{} since {since}", self.state.word()).into(),
            None => self.state.word().into(),
        }
    }
}

impl RenderOnce for StateMark {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let tip = self.tip();
        let icon = size::small_icon(cx);
        let dot = size::nav_mark(cx);
        let muted = colour::muted(cx);
        let square = |look| {
            let name = self
                .stage
                .filter(|stage| theme::stage(stage.name()).is_some_and(|v| v.mark.is_some()))
                .map_or("", Stage::name);
            let (name, color) = self
                .flow
                .as_ref()
                .map_or((name, None), |(name, color)| (name.as_ref(), *color));
            StageSquare::new(
                format!("{}-square", self.id),
                name.to_owned(),
                SquareSize::Row,
                look,
            )
            .colour(color)
        };
        let mark = match self.state {
            AgentState::Working => square(SquareLook::AtWork { idle: false }).into_any_element(),
            AgentState::Blocked => {
                square(SquareLook::Needs { sent_back: false }).into_any_element()
            }
            AgentState::Failed => {
                let attention = colour::attention(cx);
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(SquareSize::Row.pixels()))
                    .rounded(theme::shape::radius(cx))
                    .border(px(1.5))
                    .border_color(attention)
                    .child(
                        Icon::new(IconName::Cross)
                            .standard_at(px(7.))
                            .color(attention),
                    )
                    .into_any_element()
            }
            AgentState::Idle => div()
                .size(dot)
                .rounded_full()
                .border(size::project_rule(cx))
                .border_color(muted)
                .into_any_element(),
            AgentState::Ended => div()
                .size(dot)
                .rounded_full()
                .border(size::project_rule(cx))
                .border_dashed()
                .border_color(muted)
                .into_any_element(),
            AgentState::Done => div()
                .size(dot)
                .rounded_full()
                .bg(colour::hue(cx, Hue::Done))
                .into_any_element(),
            AgentState::Waiting => Icon::new(IconName::Time)
                .standard_at(icon)
                .into_any_element(),
            AgentState::Unknown => Icon::new(IconName::Minus)
                .standard_at(icon)
                .into_any_element(),
        };
        let selector = format!("state-mark-{}", self.id);
        Tooltip::new(self.id, tip)
            .compact(true)
            .placement(Placement::Right)
            .child(
                div()
                    .debug_selector(move || selector.clone())
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(icon)
                    .text_color(muted)
                    .child(mark),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_status_has_a_state_and_a_tooltip_with_since_when() {
        let states: Vec<(Status, AgentState)> = Status::ALL
            .iter()
            .map(|s| (*s, AgentState::from_status(*s)))
            .collect();
        assert_eq!(
            states,
            vec![
                (Status::Passed, AgentState::Done),
                (Status::Resolved, AgentState::Done),
                (Status::Running, AgentState::Working),
                (Status::InProgress, AgentState::Working),
                (Status::Waiting, AgentState::Waiting),
                (Status::Idle, AgentState::Idle),
                (Status::Open, AgentState::Idle),
                (Status::Blocked, AgentState::Blocked),
                (Status::Failed, AgentState::Failed),
                (Status::Unknown, AgentState::Unknown),
            ]
        );
        let mark = StateMark::new("m", AgentState::Working).since(Some("14:02".into()));
        assert_eq!(mark.tip(), "Working since 14:02");
        assert_eq!(StateMark::new("m", AgentState::Idle).tip(), "Idle");
    }
}
