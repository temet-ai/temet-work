use super::pane_parts::{self, Action, Handler};
use crate::components::controls::{
    InputGroup, TextArea,
    button::{Button, Size, Variant},
    select::Select,
};
use crate::components::labels::heading::{Heading, HeadingSize};
use crate::components::labels::icon::IconName;
use crate::components::labels::text::{Text, TextRole};
use crate::components::motion::grow;
use crate::components::overlays::popover::{Placement, Popover};
use crate::components::overlays::stack;
use crate::theme::{Intent, colour};
use gpui::{
    App, FocusHandle, InteractiveElement, IntoElement, ParentElement, RenderOnce, SharedString,
    Styled, Window, div, px,
};
use std::rc::Rc;
use temet_work_view::pane::Label;

#[derive(Clone, Default)]
pub struct Draft {
    pub title: SharedString,
    pub body: SharedString,
    pub milestone: Option<String>,
    pub labels: Vec<String>,
    pub invalid: bool,
    /// Why the issue written from this draft was refused.
    pub refused: Option<SharedString>,
    pub picker: bool,
}

pub enum Edit {
    Title(SharedString),
    Body(SharedString),
    Milestone(Option<String>),
    Label(String),
    Picker(bool),
    Create,
    Cancel,
}

type Change = Rc<dyn Fn(Edit, &mut App)>;

#[derive(IntoElement)]
pub struct NewIssueForm {
    pub project: String,
    pub draft: Draft,
    pub milestones: Vec<String>,
    pub labels: Vec<Label>,
    pub since: u64,
    pub change: Change,
}

impl RenderOnce for NewIssueForm {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let note = |value: &'static str| Text::new(TextRole::Note).child(value);
        let change = self.change.clone();
        let focus: Rc<std::cell::RefCell<Option<FocusHandle>>> = Rc::default();
        let description = focus.clone();
        let title = InputGroup::new("new-title")
            .autofocus()
            .pane_title()
            .fill(true)
            .intent(if self.draft.invalid {
                Intent::Danger
            } else {
                Intent::None
            })
            .placeholder("Title")
            .value(self.draft.title)
            .on_change(move |v, _, cx| change(Edit::Title(v.clone()), cx))
            .on_enter(move |_, window, cx| {
                if let Some(handle) = description.borrow().as_ref() {
                    window.focus(handle, cx);
                }
            });
        let change = self.change.clone();
        let area = TextArea::new("new-description")
            .rows(7)
            .fill(true)
            .focus_handle(focus)
            .value(self.draft.body)
            .on_change(move |v, _, cx| change(Edit::Body(v.clone()), cx));
        let change = self.change.clone();
        let select = Select {
            id: "new-issue-milestone".into(),
            empty: "No milestone".into(),
            selected: self.draft.milestone,
            options: self.milestones,
            pick: Rc::new(move |v, cx| change(Edit::Milestone(v), cx)),
        };
        let close = self.change.clone();
        let mut parts = vec![
            div()
                .flex()
                .items_start()
                .justify_between()
                .child(
                    div()
                        .min_w_0()
                        .child(Heading::new("New issue").size(HeadingSize::Pane))
                        .child(Text::new(TextRole::Note).child(self.project)),
                )
                .child(
                    Button::new("close-issue")
                        .variant(Variant::Minimal)
                        .size(Size::Small)
                        .icon(IconName::Cross)
                        .tooltip("Close (Esc)")
                        .on_click(move |_, _, cx| close(Edit::Cancel, cx)),
                )
                .into_any_element(),
            div()
                .flex()
                .flex_col()
                .gap(px(5.))
                .child(title)
                .children(self.draft.refused.map(|why| {
                    div()
                        .debug_selector(|| "new-issue-refused".into())
                        .child(Text::new(TextRole::Danger).child(why))
                }))
                .into_any_element(),
            div()
                .flex()
                .flex_col()
                .gap(px(5.))
                .child(area)
                .child(note("Markdown, as on GitHub"))
                .into_any_element(),
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .child(note("Milestone"))
                .child(select)
                .into_any_element(),
        ];
        if !self.labels.is_empty() {
            let selected: Vec<_> = self
                .labels
                .iter()
                .filter(|l| self.draft.labels.contains(&l.name))
                .cloned()
                .collect();
            let change = self.change.clone();
            let on: Handler = Rc::new(move |action, _, cx| {
                if let Action::Label(name) = action {
                    change(Edit::Label(name), cx)
                }
            });
            let change = self.change.clone();
            let picker = Popover::new("new-labels")
                .placement(Placement::BottomEnd)
                .is_open(self.draft.picker)
                .on_interaction(move |open, _, cx| change(Edit::Picker(open), cx))
                .content(
                    pane_parts::label_picker(&self.labels, &selected, false, &on, cx)
                        .bg(colour::raised(cx))
                        .px(px(10.)),
                )
                .child(
                    Button::new("pick-label")
                        .variant(Variant::Minimal)
                        .text("+"),
                );
            parts.push(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(note("Labels"))
                    .children(selected.iter().map(|l| pane_parts::label_tag(l, cx)))
                    .child(picker)
                    .into_any_element(),
            );
        }
        let create = self.change.clone();
        let cancel = self.change.clone();
        parts.push(
            div()
                .flex()
                .items_center()
                .flex_wrap()
                .gap(px(8.))
                .child(
                    Button::new("create-issue")
                        .intent(Intent::Primary)
                        .text("Create")
                        .on_click(move |_, _, cx| create(Edit::Create, cx)),
                )
                .child(
                    Button::new("cancel-issue")
                        .variant(Variant::Minimal)
                        .text("Cancel")
                        .on_click(move |_, _, cx| cancel(Edit::Cancel, cx)),
                )
                .child(note(if cfg!(target_os = "macos") {
                    "Cmd+Enter creates · Esc cancels"
                } else {
                    "Ctrl+Enter creates · Esc cancels"
                }))
                .into_any_element(),
        );
        div()
            .id("new-issue-form")
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .px(px(12.))
            .py(px(10.))
            .gap(px(14.))
            .capture_key_down(move |event, _, cx| {
                let key = &event.keystroke;
                let action = match key.key.as_str() {
                    _ if stack::took(cx) => return,
                    "escape" => Edit::Cancel,
                    "enter" if key.modifiers.control || key.modifiers.platform => Edit::Create,
                    _ => return,
                };
                cx.stop_propagation();
                (self.change)(action, cx);
            })
            .children(parts.into_iter().enumerate().map(|(n, part)| {
                let progress = grow::built(self.since, n, window, cx);
                div()
                    .flex_none()
                    .relative()
                    .top(px(10. * (1. - progress)))
                    .opacity(if progress == 0. { 0. } else { 1. })
                    .child(part)
            }))
    }
}
