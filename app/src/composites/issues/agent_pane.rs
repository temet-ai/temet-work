//! One agent's identity, terminal screen and decisions in the issue pane's place.

use crate::components::controls::button::{Button, Variant};
use crate::components::labels::copy_text::copy_text;
use crate::components::labels::heading::Heading;
use crate::components::labels::icon::IconName;
use crate::components::labels::state_mark::StateMark;
use crate::components::labels::text::{Text, TextRole};
use crate::components::lists::property_list::{PropertyItem, PropertyList};
use crate::components::surfaces::terminal_view::TerminalView;
use crate::components::surfaces::{HeadRow, HeadRowKind, PaneBody, PaneClose};
use crate::composites::decisions::decision_row::DecisionRow;
use crate::composites::issues::issue_pane::IssueDecision;
use crate::theme::space;
use gpui::{
    App, InteractiveElement, IntoElement, ParentElement, SharedString, StatefulInteractiveElement,
    Styled, Window, div,
};
use temet_work_view::view::{Agent, StateWord};

#[derive(Clone, Debug, PartialEq)]
pub struct AgentPane {
    pub agent: Agent,
    pub screen: SharedString,
    /// Whether `screen` is the agent's, and not a word in its place while none has come.
    pub read: bool,
    /// Why the last read failed, or why there is none.
    pub problem: Option<SharedString>,
    /// Whether its screen can be read and it can be stopped now.
    pub open: bool,
    /// A person's stop of it is on its way.
    pub stopping: bool,
    /// Why the last stop failed.
    pub stop_error: Option<SharedString>,
}

impl AgentPane {
    /// The pane of `agent` with `screen` in its terminal.
    pub fn new(agent: Agent, screen: impl Into<SharedString>) -> Self {
        Self {
            agent,
            screen: screen.into(),
            read: true,
            problem: None,
            open: true,
            stopping: false,
            stop_error: None,
        }
    }

    /// Whether the agent has neither ended nor been stopped by a person.
    pub fn runs(&self) -> bool {
        self.agent.state != StateWord::Ended && !self.agent.stopped_by_person
    }

    /// The pane; `key` is the issue it goes back to, none for a pane opened from no issue. One
    /// that is `open` has Stop in its head, and one that is not shows only a screen it read.
    pub fn draw(
        &self,
        key: Option<&str>,
        decisions: &[IssueDecision],
        back: impl Fn(&mut Window, &mut App) + 'static,
        close: impl Fn(&mut Window, &mut App) + 'static,
        stop: impl Fn(&mut Window, &mut App) + 'static,
        cx: &App,
    ) -> impl IntoElement {
        let a = &self.agent;
        let state = super::agents_card::state(a);
        let stop = self.open.then(|| {
            Button::new("agent-stop")
                .text("Stop")
                .icon(IconName::Stop)
                .variant(Variant::Minimal)
                .loading(self.stopping)
                .on_click(move |_, w, cx| stop(w, cx))
        });
        let (project, issue) = a
            .issue
            .as_deref()
            .and_then(|id| id.split_once('#'))
            .map_or((None, None), |(project, key)| {
                (Some(project.to_string()), Some(format!("#{key}")))
            });
        let on = [("Project", project), ("Issue", issue)]
            .into_iter()
            .filter_map(|(label, value)| Some(PropertyItem::new(label, value?)));
        let word = match &a.activity {
            _ if a.stopped_by_person => "Stopped by you".to_string(),
            Some(activity) => format!("{}: {activity}", state.word()),
            None => state.word().to_string(),
        };
        div()
            .flex()
            .flex_col()
            .min_h_0()
            .debug_selector(|| "agent-pane".into())
            .child(
                HeadRow::new(HeadRowKind::Pane).child(
                    div()
                        .flex()
                        .items_center()
                        .child(div().flex_1().flex().children(key.map(|key| {
                            Button::new("agent-back")
                                .text(format!(
                                    "Back to #{}",
                                    key.rsplit('#').next().unwrap_or(key)
                                ))
                                .variant(Variant::Minimal)
                                .on_click(move |_, w, cx| back(w, cx))
                        })))
                        .children(stop)
                        .child(PaneClose::new("agent-close", close)),
                ),
            )
            .child(
                PaneBody::new("agent-pane-body")
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .gap(space::s4(cx))
                    .overflow_y_scroll()
                    .child(Heading::new(a.id.0.clone()))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(space::s2(cx))
                            .child(StateMark::new("agent-pane-state", state))
                            .child(div().min_w_0().child(word)),
                    )
                    .children(self.stop_error.clone().map(|why| {
                        Text::new(TextRole::Danger)
                            .child(copy_text("agent-stop-error", format!("Not stopped: {why}")))
                    }))
                    .child(PropertyList::new(
                        on.chain([
                            PropertyItem::new("Role", a.role.clone()),
                            PropertyItem::new("Machine", a.machine.0.clone()),
                            PropertyItem::new("Runtime", a.runtime.clone().unwrap_or_default()),
                            PropertyItem::new("Model", a.model.clone().unwrap_or_default()),
                            PropertyItem::new("Effort", a.effort.clone().unwrap_or_default()),
                        ])
                        .collect(),
                    ))
                    .children(self.problem.clone().map(|why| {
                        Text::new(TextRole::Note).child(copy_text("agent-problem", why))
                    }))
                    .children(
                        (self.read || self.open).then(|| TerminalView::new(self.screen.clone())),
                    )
                    .children(
                        decisions
                            .iter()
                            .filter(|d| d.decision.by.as_ref() == a.id.0)
                            .map(|d| DecisionRow::new(d.id.clone(), d.decision.clone())),
                    ),
            )
    }
}
