//! PageHeader: the head of a screen's main column, the page title and a
//! wrapping line of facts about what is shown.

use gpui::{
    AnyElement, App, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window, div,
};

use crate::components::labels::fact::Fact;
use crate::components::labels::heading::{Heading, HeadingSize};
use crate::components::labels::icon::IconName;
use crate::components::labels::text::{Text, TextRole};
use crate::theme::space;

/// A short labelled fact under the title, such as where the issues live.
#[derive(Clone, Debug, PartialEq)]
pub struct PageFact {
    /// What the value is, such as Issues or Code; shown muted.
    pub label: SharedString,
    pub value: SharedString,
    /// An icon before the label.
    pub icon: Option<IconName>,
}

#[derive(IntoElement)]
pub struct PageHeader {
    title: SharedString,
    beside: Option<AnyElement>,
    facts: Vec<PageFact>,
    actions: Vec<AnyElement>,
    actions_label: Option<SharedString>,
}

impl PageHeader {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            beside: None,
            facts: Vec::new(),
            actions: Vec::new(),
            actions_label: None,
        }
    }

    /// What stands after the title on its line, such as ProblemCount.
    pub fn beside(mut self, beside: impl IntoElement) -> Self {
        self.beside = Some(beside.into_any_element());
        self
    }

    /// Controls for the whole screen, at the right, in a row, such as a SegmentedControl, or a
    /// SegmentedControl, a muted label and another. They move under the title when the column is
    /// too narrow for both.
    pub fn actions(mut self, actions: impl IntoIterator<Item = AnyElement>) -> Self {
        self.actions = actions.into_iter().collect();
        self
    }

    /// Muted text before the controls, such as "Group by".
    pub fn actions_label(mut self, label: impl Into<SharedString>) -> Self {
        self.actions_label = Some(label.into());
        self
    }

    pub fn facts(mut self, facts: Vec<PageFact>) -> Self {
        self.facts = facts;
        self
    }
}

impl RenderOnce for PageHeader {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let facts = (!self.facts.is_empty()).then(|| {
            div()
                .flex()
                .flex_wrap()
                .gap_y(space::s1(cx))
                .gap_x(space::s6(cx))
                .mt(space::s2(cx))
                .children(
                    self.facts
                        .into_iter()
                        .map(|fact| Fact::new(fact.label, fact.value).icon(fact.icon)),
                )
        });
        div()
            .flex()
            .flex_wrap()
            .justify_between()
            .items_start()
            .gap_y(space::s4(cx))
            .gap_x(space::s6(cx))
            .child(
                div()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_x(space::s4(cx))
                            .child(Heading::new(self.title).size(HeadingSize::Page))
                            .children(self.beside),
                    )
                    .children(facts),
            )
            .children((!self.actions.is_empty()).then(|| {
                div()
                    .flex()
                    .flex_wrap()
                    .min_w_0()
                    .items_center()
                    .gap(space::s4(cx))
                    .whitespace_nowrap()
                    .children(
                        self.actions_label
                            .map(|label| Text::new(TextRole::Label).child(label)),
                    )
                    .children(self.actions)
            }))
    }
}
