//! ProjectWork: whether a project works by itself, in words, with the button that pauses or
//! starts it. The page head shows it whole; a card shows the state only while it is paused.

use std::rc::Rc;

use gpui::{App, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window, div};

use crate::components::controls::button::{Button, Size, Variant};
use crate::components::labels::icon::{Icon, IconName};
use crate::components::labels::text::{Text, TextRole};
use crate::components::lists::reveal::reveal_if;
use crate::theme::space;

/// The automatic work of one project.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProjectWorkFacts {
    pub project: SharedString,
    /// Since when a person has it paused, such as "20 Dec 18:58"; none while it runs.
    pub paused: Option<SharedString>,
    /// Whether a pause or a start is on its way.
    pub pending: bool,
}

type OnChange = Rc<dyn Fn(&ProjectWorkFacts, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct ProjectWork {
    facts: ProjectWorkFacts,
    in_card: bool,
    on_change: OnChange,
}

impl ProjectWork {
    pub fn new(
        facts: ProjectWorkFacts,
        on_change: impl Fn(&ProjectWorkFacts, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            facts,
            in_card: false,
            on_change: Rc::new(on_change),
        }
    }

    /// In a project's card, where Pause shows under the pointer alone.
    pub fn in_card(mut self) -> Self {
        self.in_card = true;
        self
    }
}

impl RenderOnce for ProjectWork {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let paused = self.facts.paused.clone();
        let place = if self.in_card { "card" } else { "head" };
        let (word, action, tip) = match &paused {
            Some(since) => (
                format!("paused since {since}"),
                "Start",
                "Let its issues and schedules run by themselves",
            ),
            None => (
                "running".to_string(),
                "Pause",
                "Nothing starts by itself until you press Start; agents at work finish",
            ),
        };
        let (facts, change) = (self.facts.clone(), self.on_change);
        let button = Button::new(SharedString::from(format!(
            "project-work-{place}-{}",
            self.facts.project
        )))
        .size(Size::Small)
        .variant(Variant::Outlined)
        .text(action)
        .tooltip(tip)
        .loading(self.facts.pending)
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            change(&facts, window, cx);
        });
        let shown = !self.in_card || paused.is_some();
        let state = shown.then(|| {
            div()
                .flex()
                .items_center()
                .gap(space::s2(cx))
                .children(paused.is_some().then(|| Icon::new(IconName::Pause)))
                .child(Text::new(TextRole::Note).child(word))
        });
        let label = (!self.in_card).then(|| Text::new(TextRole::Label).child("Automatic work"));
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(space::s3(cx))
            .children(label)
            .children(state)
            .child(reveal_if(button, shown || self.facts.pending))
    }
}
