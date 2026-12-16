//! WorldLine: what the whole daemon has going, on one line: the issues at work, the decisions
//! that wait on the person, and the agents that run and on how many machines.

use gpui::{App, IntoElement, ParentElement, RenderOnce, Styled, Window, div};

use crate::components::labels::attention_text::AttentionText;
use crate::components::labels::text::{Text, TextRole};
use crate::theme::space;

/// The figures of a [`WorldLine`], over every project.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WorldFacts {
    /// The issues an agent works on.
    pub at_work: usize,
    /// The decisions that wait on the person.
    pub waiting: usize,
    /// The agents that run: not ended, and not stopped by a person.
    pub agents: usize,
    /// The machines those agents run on.
    pub machines: usize,
}

impl WorldFacts {
    /// "4 at work".
    pub fn work_words(&self) -> String {
        format!("{} at work", self.at_work)
    }

    /// "1 decision pending", "3 decisions pending"; nothing when none waits.
    pub fn waiting_words(&self) -> Option<String> {
        match self.waiting {
            0 => None,
            1 => Some("1 decision pending".into()),
            n => Some(format!("{n} decisions pending")),
        }
    }

    /// "7 agents on 2 machines", "no agents running".
    pub fn agent_words(&self) -> String {
        let count = |n: usize, one: &str| match n {
            1 => format!("1 {one}"),
            n => format!("{n} {one}s"),
        };
        match self.agents {
            0 => "no agents running".into(),
            n => format!(
                "{} on {}",
                count(n, "agent"),
                count(self.machines, "machine")
            ),
        }
    }
}

#[derive(IntoElement)]
pub struct WorldLine {
    facts: WorldFacts,
}

impl WorldLine {
    pub fn new(facts: WorldFacts) -> Self {
        Self { facts }
    }
}

impl RenderOnce for WorldLine {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let muted = |words: String| Text::new(TextRole::Muted).child(words);
        let dot = || muted("\u{b7}".into());
        let waiting = self.facts.waiting_words().map(|words| {
            [
                dot().into_any_element(),
                AttentionText::new().child(words).into_any_element(),
            ]
        });
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(space::s3(cx))
            .child(muted(self.facts.work_words()))
            .children(waiting.into_iter().flatten())
            .child(dot())
            .child(muted(self.facts.agent_words()))
    }
}
