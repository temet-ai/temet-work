//! AgentMark (`.tm-sidenav-mark`, SideNav): an agent's state as Herdr's Raster draws it, a small
//! mark that changes shape with the state, the state's word on hover: a spinner while it runs, a
//! ring when idle, a clock while it waits, a dot when it passed, and the icon and word, in the
//! warning or danger colour, when it is blocked or failed. Each mark is as wide as a 12 px icon,
//! so the times before them line up. The spinner stands still, as Button's does: no motion token
//! holds Blueprint's turn.

use gpui::{App, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window, div};

use crate::components::Intent;
use crate::components::controls::button::spinner_at;
use crate::components::labels::icon::{Icon, IconName};
use crate::components::labels::status_tag::Status;
use crate::components::overlays::tooltip::{Placement, Tooltip};
use crate::theme::{colour, size, space, text};

/// The shape a state takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// Running or in progress.
    Spinner,
    /// Waiting.
    Clock,
    /// Passed or resolved.
    Dot,
    /// Blocked or failed: the status's icon and word.
    Flag,
    /// Idle, or open.
    Ring,
}

impl Mark {
    /// The mark for `status`.
    pub fn of(status: Status) -> Self {
        match status {
            Status::Running | Status::InProgress => Self::Spinner,
            Status::Waiting => Self::Clock,
            Status::Passed | Status::Resolved => Self::Dot,
            Status::Blocked | Status::Failed => Self::Flag,
            Status::Idle | Status::Open => Self::Ring,
        }
    }
}

#[derive(IntoElement)]
pub struct AgentMark {
    id: SharedString,
    status: Status,
}

impl AgentMark {
    /// The mark of `status`, under the tooltip named `id` in the window.
    pub fn new(id: impl Into<SharedString>, status: Status) -> Self {
        Self {
            id: id.into(),
            status,
        }
    }
}

impl RenderOnce for AgentMark {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let word: SharedString = self.status.view().word.into();
        let icon = size::small_icon(cx);
        if Mark::of(self.status) == Mark::Flag {
            let (glyph, intent) = if self.status == Status::Blocked {
                (IconName::BanCircle, Intent::Warning)
            } else {
                (IconName::CrossCircle, Intent::Danger)
            };
            return div()
                .flex()
                .flex_none()
                .items_center()
                .gap(space::s1(cx))
                .whitespace_nowrap()
                .text_color(colour::intent_text(cx, intent))
                .text_size(text::tiny(cx))
                .font_weight(text::heading_weight(cx))
                .child(Icon::new(glyph).standard_at(icon))
                .child(word)
                .into_any_element();
        }
        let dot = size::nav_mark(cx);
        let muted = colour::muted(cx);
        let mark = match Mark::of(self.status) {
            Mark::Spinner => {
                spinner_at(cx, icon, colour::intent_fill(cx, Intent::Primary)).into_any_element()
            }
            Mark::Clock => Icon::new(IconName::Time)
                .standard_at(icon)
                .into_any_element(),
            Mark::Dot => div()
                .size(dot)
                .rounded_full()
                .bg(colour::intent_fill(cx, Intent::Success))
                .into_any_element(),
            _ => div()
                .size(dot)
                .rounded_full()
                .border(size::project_rule(cx))
                .border_color(muted)
                .into_any_element(),
        };
        Tooltip::new(self.id, word)
            .compact(true)
            .placement(Placement::Right)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(icon)
                    .text_color(muted)
                    .child(mark),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_state_has_the_mark_raster_draws_for_it() {
        let marks: Vec<(Status, Mark)> = Status::ALL.iter().map(|s| (*s, Mark::of(*s))).collect();
        assert_eq!(
            marks,
            vec![
                (Status::Passed, Mark::Dot),
                (Status::Resolved, Mark::Dot),
                (Status::Running, Mark::Spinner),
                (Status::InProgress, Mark::Spinner),
                (Status::Waiting, Mark::Clock),
                (Status::Idle, Mark::Ring),
                (Status::Open, Mark::Ring),
                (Status::Blocked, Mark::Flag),
                (Status::Failed, Mark::Flag),
            ]
        );
    }
}
