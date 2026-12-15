//! One agent's identity, terminal screen and decisions in the issue pane's place.

use crate::components::controls::button::{Button, Variant};
use crate::components::labels::heading::Heading;
use crate::components::labels::state_mark::StateMark;
use crate::components::labels::text::{Text, TextRole};
use crate::components::lists::property_list::{PropertyItem, PropertyList};
use crate::components::surfaces::terminal_view::TerminalView;
use crate::components::surfaces::{HeadRow, HeadRowKind, PaneBody};
use crate::composites::decisions::decision_row::DecisionRow;
use crate::composites::issues::issue_pane::IssueDecision;
use crate::theme::space;
use gpui::{
    App, InteractiveElement, IntoElement, ParentElement, SharedString, StatefulInteractiveElement,
    Styled, Window, div,
};
use temet_work_core::view::Agent;

#[derive(Clone, Debug, PartialEq)]
pub struct AgentPane {
    pub agent: Agent,
    pub screen: SharedString,
    pub problem: Option<SharedString>,
}

impl AgentPane {
    /// The pane; `key` is the issue it goes back to, none for a pane opened from no issue.
    pub fn draw(
        &self,
        key: Option<&str>,
        decisions: &[IssueDecision],
        back: impl Fn(&mut Window, &mut App) + 'static,
        close: impl Fn(&mut Window, &mut App) + 'static,
        cx: &App,
    ) -> impl IntoElement {
        let a = &self.agent;
        let state = super::agents_card::state(a);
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
                        .child(
                            Button::new("agent-close")
                                .text("Close")
                                .variant(Variant::Minimal)
                                .on_click(move |_, w, cx| close(w, cx)),
                        ),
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
                            .gap(space::s2(cx))
                            .child(StateMark::new("agent-pane-state", state))
                            .child(state.word()),
                    )
                    .child(PropertyList::new(vec![
                        PropertyItem::new("Role", a.role.clone()),
                        PropertyItem::new("Machine", a.machine.0.clone()),
                        PropertyItem::new("Runtime", a.runtime.clone().unwrap_or_default()),
                        PropertyItem::new("Model", a.model.clone().unwrap_or_default()),
                        PropertyItem::new("Effort", a.effort.clone().unwrap_or_default()),
                    ]))
                    .children(
                        self.problem
                            .clone()
                            .map(|why| Text::new(TextRole::Note).child(why)),
                    )
                    .child(TerminalView::new(self.screen.clone()))
                    .children(
                        decisions
                            .iter()
                            .filter(|d| d.decision.by.as_ref() == a.id.0)
                            .map(|d| DecisionRow::new(d.id.clone(), d.decision.clone())),
                    ),
            )
    }
}
