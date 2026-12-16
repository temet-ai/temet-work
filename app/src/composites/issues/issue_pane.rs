//! The issue head and one scrolling column of its cards. The head stays put; q closes it.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, ElementId, FocusHandle, InteractiveElement, IntoElement, ParentElement,
    RenderOnce, SharedString, StatefulInteractiveElement, Styled, Subscription, Window, div,
};

use crate::components::controls::button::{Button, Size, Variant};
use crate::components::labels::heading::{Heading, HeadingSize};
use crate::components::labels::icon::IconName;
use crate::components::labels::status_tag::{Status, StatusTag};
use crate::components::labels::text::{Text, TextRole};
use crate::components::lists::property_list::{PropertyItem, PropertyList};
use crate::components::overlays::popover::{Placement, Popover};
use crate::components::surfaces::head_row::{HeadRow, HeadRowKind};
use crate::components::surfaces::pane_body::PaneBody;
use crate::composites::decisions::decision_row::{
    Decision, DecisionRow, OverturnChoice, OverturnDraft,
};
use crate::composites::issues::check_list::{CheckList, PlanCheck};
use crate::composites::issues::issue_actions::IssueActions;
use crate::composites::issues::stages_card::{StagesCard, StartStage};
use crate::theme::space;

/// How an issue is to be done and shown to be done.
#[derive(Clone, Debug, PartialEq)]
pub struct IssuePlan {
    /// The folder the work happens in, with its machine, such as omit:~/work/watch-2.
    pub folder: Option<SharedString>,
    /// How the work is merged.
    pub merge: Option<SharedString>,
    pub checks: Vec<PlanCheck>,
}

/// An issue's pull request.
#[derive(Clone, Debug, PartialEq)]
pub struct IssuePullRequest {
    pub number: u32,
    /// The repository it is in, when the issue has pull requests in more than one.
    pub repo: Option<SharedString>,
    /// Whether it has merged.
    pub merged: Option<bool>,
    pub branch: Option<SharedString>,
    /// Where its CI stands.
    pub ci: Option<Status>,
    /// Text in place of the CI status word, such as "CI passed in 3 m 12 s".
    pub ci_text: Option<SharedString>,
    /// Lines added and removed.
    pub lines: Option<(u32, u32)>,
    pub files: Option<u32>,
}

/// A decision taken on the issue, with an id to tell it apart, and where its overturn stands
/// when one is under way.
#[derive(Clone, Debug, PartialEq)]
pub struct IssueDecision {
    /// Unique among the issue's decisions.
    pub id: SharedString,
    pub decision: Decision,
    /// Opens the row's overturn confirm at first, with these filled in.
    pub draft: Option<OverturnDraft>,
    /// Set while the app sends the overturn.
    pub pending: bool,
    /// Why the last send failed, such as the daemon's reply.
    pub error: Option<SharedString>,
}

type OnOverturn = Rc<dyn Fn(&SharedString, &OverturnChoice, &mut Window, &mut App)>;
type OnClose = Rc<dyn Fn(&mut Window, &mut App)>;
type OnActions = Rc<dyn Fn(bool, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct IssuePane {
    issue_key: SharedString,
    title: SharedString,
    plan: Option<IssuePlan>,
    pull: Option<IssuePullRequest>,
    stages: Option<StagesCard>,
    agents: Option<super::agents_card::AgentsCard>,
    decisions: Option<Vec<IssueDecision>>,
    detail: crate::pages::project::IssueDetail,
    reads: crate::pane_reads::PaneReads,
    on_read: super::pane_parts::Handler,
    on_overturn: Option<OnOverturn>,
    on_close: Option<OnClose>,
    actions: Option<IssueActions>,
    actions_open: bool,
    on_actions: Option<OnActions>,
    actions_focus: Option<FocusHandle>,
}

impl IssuePane {
    pub fn agents(mut self, agents: Option<super::agents_card::AgentsCard>) -> Self {
        self.agents = agents;
        self
    }
    pub fn new(issue_key: impl Into<SharedString>, title: impl Into<SharedString>) -> Self {
        Self {
            issue_key: issue_key.into(),
            title: title.into(),
            plan: None,
            pull: None,
            stages: None,
            agents: None,
            decisions: None,
            detail: Default::default(),
            reads: Default::default(),
            on_read: Rc::new(|_, _, _| {}),
            on_overturn: None,
            on_close: None,
            actions: None,
            actions_open: false,
            on_actions: None,
            actions_focus: None,
        }
    }

    /// The issue's actions menu, behind a button at the right of the head.
    pub fn actions(mut self, actions: IssueActions) -> Self {
        self.actions = Some(actions);
        self
    }

    /// Whether the actions menu is open: its Popover's `isOpen`, which the page holds.
    pub fn actions_open(mut self, open: bool) -> Self {
        self.actions_open = open;
        self
    }

    /// Called with the state the person asks the actions menu for: its Popover's
    /// `onInteraction`.
    pub fn on_actions(mut self, handler: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_actions = Some(Rc::new(handler));
        self
    }

    /// The focus the actions button holds, so the focus can go back to it once what its menu
    /// opened, such as RefineDialog, has closed.
    pub fn actions_focus(mut self, focus: &FocusHandle) -> Self {
        self.actions_focus = Some(focus.clone());
        self
    }

    pub fn plan(mut self, plan: Option<IssuePlan>) -> Self {
        self.plan = plan;
        self
    }

    pub fn pull(mut self, pull: Option<IssuePullRequest>) -> Self {
        self.pull = pull;
        self
    }

    /// The Stages card, first under the head.
    pub fn stages(mut self, stages: Option<StagesCard>) -> Self {
        self.stages = stages;
        self
    }

    pub fn decisions(mut self, decisions: Option<Vec<IssueDecision>>) -> Self {
        self.decisions = decisions;
        self
    }

    pub fn content(
        mut self,
        detail: crate::pages::project::IssueDetail,
        reads: crate::pane_reads::PaneReads,
        handler: super::pane_parts::Handler,
    ) -> Self {
        self.detail = detail;
        self.reads = reads;
        self.on_read = handler;
        self
    }

    /// What starts the issue's stage, in the head of its Stages card.
    pub fn start(mut self, start: Option<StartStage>) -> Self {
        self.stages = self.stages.map(|stages| stages.start(start));
        self
    }

    /// Called with a decision's id and the option and reason given, once its overturn is
    /// confirmed. Without it the decisions have no Overturn button.
    pub fn on_overturn(
        mut self,
        handler: impl Fn(&SharedString, &OverturnChoice, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_overturn = Some(Rc::new(handler));
        self
    }

    /// Closes the pane. With it the head has a close button, and q closes the pane unless the
    /// focus is in a text field.
    pub fn on_close(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(handler));
        self
    }
}

/// The deadline every open decision shares, which the rows then leave out; none when there is
/// one open decision or fewer, or they differ.
pub fn one_deadline(decisions: &[Decision]) -> Option<SharedString> {
    let open: Vec<&Decision> = decisions
        .iter()
        .filter(|d| d.overturned.is_none())
        .collect();
    let first = open.first()?.overturn_before.clone();
    (open.len() > 1 && open.iter().all(|d| d.overturn_before == first))
        .then_some(first)
        .flatten()
}

/// What closes the pane on q: the latest `on_close`, read by an observer of every keystroke the
/// app takes, which lives as long as the pane is drawn.
struct CloseOnQ {
    on_close: Rc<RefCell<Option<OnClose>>>,
    _keys: Subscription,
}

/// Whether a keystroke closes the pane: a q with no modifier but shift, typed outside a text
/// field (an `Input` key context on the focused path).
pub fn closes(key: &str, command: bool, in_field: bool) -> bool {
    key == "q" && !command && !in_field
}

impl RenderOnce for IssuePane {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let key = self.issue_key.clone();
        if let Some(on_close) = self.on_close.clone() {
            let id = ElementId::Name(SharedString::from(format!("pane-q-{key}")));
            let state = window.use_keyed_state(id, cx, |_, cx| CloseOnQ {
                on_close: Rc::default(),
                _keys: cx.observe_keystrokes(|this: &mut CloseOnQ, event, window, cx| {
                    let m = &event.keystroke.modifiers;
                    let in_field = event.context_stack.iter().any(|c| c.contains("Input"));
                    let command = m.control || m.alt || m.platform;
                    if !closes(&event.keystroke.key, command, in_field) {
                        return;
                    }
                    let handler = this.on_close.borrow().clone();
                    if let Some(handler) = handler {
                        handler(window, cx);
                    }
                }),
            });
            *state.read(cx).on_close.borrow_mut() = Some(on_close);
        }

        let close = self.on_close.clone().map(|on_close| {
            Button::new(SharedString::from(format!("pane-close-{key}")))
                .variant(Variant::Minimal)
                .size(Size::Small)
                .icon(IconName::Cross)
                .on_click(move |_, window, cx| on_close(window, cx))
        });
        let actions_focus = self.actions_focus;
        let on_actions = self.on_actions;
        let actions_open = self.actions_open;
        let actions = self.actions.map(|menu| {
            let mut button = Button::new("issue-actions")
                .icon(IconName::More)
                .variant(Variant::Minimal)
                .size(Size::Small);
            if let Some(focus) = &actions_focus {
                button = button.track_focus(focus);
            }
            let mut popover = Popover::new("issue-actions-popover")
                .placement(Placement::BottomEnd)
                .is_open(actions_open)
                .content(menu)
                .child(button);
            if let Some(handler) = on_actions {
                popover = popover.on_interaction(move |open, window, cx| handler(open, window, cx));
            }
            popover
        });
        let buttons = (actions.is_some() || close.is_some()).then(|| {
            div()
                .flex()
                .flex_none()
                .gap(space::s1(cx))
                .children(actions)
                .children(close)
        });
        let head = HeadRow::new(HeadRowKind::Pane)
            .flex()
            .flex_none()
            .justify_between()
            .items_start()
            .gap(space::s4(cx))
            .debug_selector(|| "pane-head".to_string())
            .child(
                div()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_start()
                            .gap(space::s3(cx))
                            .child(
                                div()
                                    .flex_none()
                                    .max_w_full()
                                    .debug_selector(|| "pane-title".to_string())
                                    .child(Heading::new(self.title).size(HeadingSize::Pane)),
                            )
                            .child(super::pane_parts::labels(
                                &self.reads,
                                &self.detail,
                                &self.on_read,
                                cx,
                            )),
                    )
                    .child(super::pane_parts::meta_line(
                        &key,
                        &self.detail,
                        self.reads
                            .data::<temet_work_view::pane::IssueRead>(
                                crate::pane_reads::ReadKind::Issue,
                            )
                            .as_ref(),
                        cx,
                    ))
                    .children(super::pane_parts::dependencies(
                        &self.detail,
                        &self.on_read,
                        cx,
                    )),
            )
            .children(buttons);

        let mut panels: Vec<(&str, &'static str, AnyElement)> = Vec::new();
        if let Some(plan) = self.plan {
            let props = [
                plan.folder
                    .map(|folder| PropertyItem::new("Folder", folder).mono(true)),
                plan.merge.map(|merge| PropertyItem::new("Merge", merge)),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>();
            let panel = div()
                .flex()
                .flex_col()
                .gap(space::s5(cx))
                .children((!props.is_empty()).then(|| PropertyList::new(props)))
                .child(CheckList::new(
                    SharedString::from(format!("checks-{key}")),
                    plan.checks,
                ));
            panels.push(("plan", "Plan", panel.into_any_element()));
        }
        if let Some(pull) = self.pull {
            let ci = pull.ci.map(|status| match pull.ci_text {
                Some(text) => StatusTag::new(status).children(text),
                None => StatusTag::new(status),
            });
            let props = PropertyList::new(
                [
                    Some(PropertyItem::new("Number", format!("#{}", pull.number))),
                    pull.repo
                        .map(|repo| PropertyItem::new("Repository", repo).mono(true)),
                    pull.merged.map(|merged| {
                        PropertyItem::new("State", if merged { "Merged" } else { "Open" })
                    }),
                    pull.branch
                        .map(|branch| PropertyItem::new("Branch", branch).mono(true)),
                    ci.map(|ci| PropertyItem::element("CI", ci)),
                    pull.lines.map(|(added, removed)| {
                        PropertyItem::new("Lines", format!("+{added} \u{2212}{removed}"))
                    }),
                    pull.files
                        .map(|files| PropertyItem::new("Files", files.to_string())),
                ]
                .into_iter()
                .flatten()
                .collect(),
            );
            panels.push(("pull", "Pull request", props.into_any_element()));
        }
        if let Some(decisions) = self.decisions.filter(|d| !d.is_empty()) {
            let plain: Vec<Decision> = decisions.iter().map(|d| d.decision.clone()).collect();
            let shared = one_deadline(&plain);
            let deadline = shared.clone().map(|d| {
                Text::new(TextRole::Note)
                    .pb(space::s3(cx))
                    .child(format!("Overturn before {d}"))
            });
            let shared = shared.is_some();
            let on_overturn = self.on_overturn;
            let rows = decisions.into_iter().map(|d| {
                let mut decision = d.decision;
                if shared {
                    decision.overturn_before = None;
                }
                let row = DecisionRow::new(d.id.clone(), decision)
                    .default_draft(d.draft)
                    .pending(d.pending)
                    .error(d.error);
                match on_overturn.clone() {
                    Some(handler) => {
                        let id = d.id;
                        row.on_overturn(move |choice, window, cx| handler(&id, choice, window, cx))
                    }
                    None => row,
                }
            });
            let panel = div().children(deadline).children(rows);
            panels.push(("decisions", "Decisions", panel.into_any_element()));
        }

        use super::pane_parts;
        use crate::pane_reads::ReadKind;
        let mut parts = Vec::new();
        if let Some(stages) = self.stages {
            parts.push(stages.into_any_element());
        }
        if let Some(agents) = self.agents {
            parts.push(agents.into_any_element());
        }
        if let Some(pull) = pane_parts::read_card(ReadKind::Ci, &self.reads, &self.on_read, cx) {
            panels.retain(|p| p.0 != "pull");
            parts.push(pull);
        } else if let Some(n) = panels.iter().position(|p| p.0 == "pull") {
            let (_, title, content) = panels.remove(n);
            parts.push(pane_parts::card(title, content, cx));
        }
        if let Some(files) = pane_parts::read_card(ReadKind::Files, &self.reads, &self.on_read, cx)
        {
            parts.push(files);
        }
        for (_, title, content) in panels {
            parts.push(pane_parts::card(title, content, cx));
        }
        if let Some(notes) = pane_parts::notes_card(&self.detail, &self.reads, &self.on_read, cx) {
            parts.push(notes);
        }
        if let Some(cost) = pane_parts::cost_line(&self.detail, cx) {
            parts.push(cost);
        }
        if let Some(activity) =
            pane_parts::read_card(ReadKind::Activity, &self.reads, &self.on_read, cx)
        {
            parts.push(activity);
        }
        if let Some(text) = pane_parts::read_card(ReadKind::Issue, &self.reads, &self.on_read, cx) {
            parts.push(text);
        }
        let expanded = self.reads.expanded.as_ref().map(|(title, text)| {
            let on = self.on_read.clone();
            crate::components::overlays::dialog::Dialog::new("pane-expanded")
                .is_open(true)
                .wide(true)
                .title(title.clone())
                .child(pane_parts::markdown("pane-expanded-text", text.clone()))
                .on_close(move |w, cx| on(pane_parts::Action::CloseText, w, cx))
        });
        let since = self.reads.since_ms;
        let parts: Vec<_> = parts
            .into_iter()
            .enumerate()
            .map(|(n, part)| {
                let progress = crate::components::motion::grow::built(since, n, window, cx);
                div()
                    .flex_none()
                    .relative()
                    .top(gpui::px(10. * (1. - progress)))
                    .opacity(if progress == 0. { 0. } else { 1. })
                    .child(part)
            })
            .collect();

        let scroll = PaneBody::new(SharedString::from(format!("pane-scroll-{key}")))
            .debug_selector(|| "pane-scroll".to_string())
            .flex()
            .flex_col()
            .min_h_0()
            .gap(space::s5(cx))
            .overflow_y_scroll()
            .children(parts);
        div()
            .flex()
            .flex_col()
            .min_h_0()
            .debug_selector(|| "pane".to_string())
            .child(head)
            .child(scroll)
            .children(expanded)
    }
}
