//! The agents of an issue, with actions for their live and ended sessions.

use crate::components::controls::button::{Button, Size, Variant};
use crate::components::controls::fold_toggle::{FoldBody, FoldToggle};
use crate::components::labels::heading::Heading;
use crate::components::labels::state_mark::{AgentState, StateMark};
use crate::components::labels::text::{Text, TextRole};
use crate::components::surfaces::cut_panel::CutPanel;
use crate::theme::space;
use gpui::{
    App, InteractiveElement, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window,
    div, px,
};
use std::rc::Rc;
use temet_work_view::view::{Agent, StateWord};

type Action = Rc<dyn Fn(&str, bool, &mut Window, &mut App)>;
type Stop = Rc<dyn Fn(&str, &mut Window, &mut App)>;

pub fn state(a: &Agent) -> AgentState {
    match a.state {
        StateWord::Working => AgentState::Working,
        StateWord::Blocked => AgentState::Blocked,
        StateWord::Errored => AgentState::Failed,
        StateWord::Ended => AgentState::Ended,
        StateWord::Idle => AgentState::Idle,
        StateWord::Unknown => AgentState::Unknown,
    }
}

pub fn details(a: &Agent) -> String {
    let model = a.model.as_deref().unwrap_or_default();
    let effort = a
        .effort
        .as_ref()
        .map(|e| format!(", {e}"))
        .unwrap_or_default();
    format!("{} · {model}{effort}", a.machine)
}

#[derive(IntoElement)]
pub struct AgentsCard {
    agents: Vec<Agent>,
    action: Action,
    stop: Stop,
    fold: Option<FoldToggle>,
}

impl AgentsCard {
    pub fn new(
        agents: Vec<Agent>,
        action: impl Fn(&str, bool, &mut Window, &mut App) + 'static,
        stop: impl Fn(&str, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            agents,
            action: Rc::new(action),
            stop: Rc::new(stop),
            fold: None,
        }
    }

    /// What folds the card to its head, at the right of it.
    pub fn fold(mut self, fold: FoldToggle) -> Self {
        self.fold = Some(fold);
        self
    }
}

impl RenderOnce for AgentsCard {
    fn render(mut self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let now_ms = crate::components::motion::clock::epoch_ms(cx);
        self.agents.sort_by_key(|a| {
            (
                match a.state {
                    StateWord::Blocked | StateWord::Errored => 0,
                    StateWord::Working => 1,
                    StateWord::Ended => 3,
                    _ => 2,
                },
                std::cmp::Reverse(a.started),
            )
        });
        let head = div()
            .flex()
            .items_center()
            .gap(space::s3(cx))
            .child(Heading::new("Agents"))
            .child(
                Text::new(TextRole::Accent)
                    .child(Text::new(TextRole::Code).child(self.agents.len().to_string())),
            )
            .child(div().flex_1());
        let folded = self.fold.as_ref().is_some_and(FoldToggle::folded);
        let head = head.children(self.fold);
        let rows = self
            .agents
            .into_iter()
            .map(|a| {
                let id = a.id.0.clone();
                let group: SharedString = format!("agent-row-{id}").into();
                let end = a.state == StateWord::Ended;
                let action = self.action.clone();
                let target = id.clone();
                let go = Button::new(SharedString::from(format!("agent-go-{id}")))
                    .text(if end { "Resume" } else { "Go to session" })
                    .variant(Variant::Minimal)
                    .size(Size::Small)
                    .on_click(move |_, w, cx| action(&target, end, w, cx));
                let stop = self.stop.clone();
                let target = id.clone();
                let stop = (!end).then(|| {
                    Button::new(SharedString::from(format!("agent-stop-{id}")))
                        .text("Stop")
                        .variant(Variant::Minimal)
                        .size(Size::Small)
                        .on_click(move |_, w, cx| stop(&target, w, cx))
                });
                let age = a.started_ms.map(|at| crate::view_map::ago(now_ms, at));
                div()
                    .id(group.clone())
                    .group(group.clone())
                    .min_h(px(32.))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(space::s2(cx))
                            .child(
                                Text::new(TextRole::Note)
                                    .child(a.runtime.clone().unwrap_or_default()),
                            )
                            .child(id.clone())
                            .child(div().flex_1())
                            .children(age.map(|age| {
                                Text::new(TextRole::Muted)
                                    .child(Text::new(TextRole::Code).child(age))
                            }))
                            .child(StateMark::new(
                                SharedString::from(format!("agent-mark-{id}")),
                                state(&a),
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(Text::new(TextRole::Note).child(details(&a)))
                            .child(
                                div()
                                    .flex()
                                    .opacity(0.)
                                    .group_hover(group, |s| s.opacity(1.))
                                    .child(go)
                                    .children(stop),
                            ),
                    )
            })
            .collect::<Vec<_>>();
        CutPanel::new()
            .padded(true)
            .child(head)
            .child(FoldBody::new("Agents", folded, div().children(rows)))
    }
}
