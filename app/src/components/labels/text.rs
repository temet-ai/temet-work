//! Text in a role: a run of words, or anything inline with them, in the colour, size and face its
//! role gives, such as an issue's key in the code face or a quiet note under a title. The user
//! sets only its layout.

use gpui::{
    AnyElement, App, Div, IntoElement, ParentElement, RenderOnce, StyleRefinement, Styled, Window,
    div,
};

use crate::components::labels::spans::CHECK_LINES;
use crate::components::look::{code, type_of, under};
use crate::theme::look::{self, State};
use crate::theme::{Hue, Intent, colour, text};

/// What the text is, which sets how it draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextRole {
    /// The code face at the code size, in the colour of the text around it: a key, a path, a
    /// command.
    Code,
    /// An issue's key in the code face at the small size, such as the key at the start of a
    /// decision's meta line.
    Key,
    /// Muted text in the size around it, such as "Daemon" before the hold's state or "No issues".
    Muted,
    /// A label in the body size, muted: a page fact's label, or what became of an overturned
    /// decision.
    Label,
    /// Small muted text, such as "11 decisions" under an issue's title.
    Note,
    /// Small muted text on a line of its own height, such as a card's "11 decisions" or a closed
    /// lane's count at a stage.
    Quiet,
    /// A count after a name, muted in the normal weight, such as an issue group's count.
    Count,
    /// Text in the danger colour, such as a hold that failed.
    Danger,
    /// Text in the accent, such as a time set for a milestone.
    Accent,
    /// Text in the colour of a link, such as a card's count or the link that switches its view.
    Link,
    /// An issue's title: up to two lines, then an ellipsis.
    Title,
    /// A check's done-when while it is shut: its first [`CHECK_LINES`] lines, the last ending
    /// in an ellipsis when there is more.
    Clamped,
}

#[derive(IntoElement)]
pub struct Text {
    role: TextRole,
    base: Div,
}

impl Text {
    pub fn new(role: TextRole) -> Self {
        Self { role, base: div() }
    }
}

impl ParentElement for Text {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.base.extend(elements);
    }
}

impl Styled for Text {
    fn style(&mut self) -> &mut StyleRefinement {
        self.base.style()
    }
}

/// How a role draws, on any element.
pub(crate) fn in_role<E: Styled>(el: E, role: TextRole, cx: &App) -> E {
    let rest = State::Rest;
    match role {
        TextRole::Code => code(el, cx),
        TextRole::Key => type_of(
            el,
            &look::get(cx, "DecisionRow", "tm-decision-issue tm-row-meta", rest),
        )
        .font_family(text::code_family(cx)),
        TextRole::Muted => el.text_color(colour::muted(cx)),
        TextRole::Label => type_of(
            el,
            &look::get(cx, "PageHeader", "tm-pagehead-fact tm-pagehead-muted", rest),
        ),
        TextRole::Note => el.text_size(text::small(cx)).text_color(colour::muted(cx)),
        TextRole::Quiet => {
            let quiet = look::get(
                cx,
                "IssueCard",
                "tm-card-foot tm-card-muted tm-card-updated",
                rest,
            );
            type_of(el, &quiet).line_height(quiet.height)
        }
        TextRole::Count => el
            .font_weight(text::normal_weight(cx))
            .text_color(colour::muted(cx)),
        TextRole::Danger => el.text_color(colour::intent_text(cx, Intent::Danger)),
        TextRole::Accent => el.text_color(colour::hue_text(cx, Hue::Accent)),
        TextRole::Link => el.text_color(colour::intent_text(cx, Intent::Primary)),
        TextRole::Title => type_of(
            el,
            &look::get(cx, "IssueTable", "tm-issue-title tm-issues", rest),
        )
        .line_clamp(2)
        .text_ellipsis(),
        TextRole::Clamped => el.line_clamp(CHECK_LINES).text_ellipsis(),
    }
}

impl RenderOnce for Text {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let role = self.role;
        under(self.base, |el| in_role(el, role, cx))
    }
}
