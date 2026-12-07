//! A card on the board: its key and actions button at the top, its title up to three lines, a line
//! of tags when it has any, and a foot of tags and notes with how long ago it changed at the right. The panel ground in a 1 px
//! edge, the hover ground under the pointer and the focus ring from the keyboard; `selected` is
//! the selected wash with a line above and below, `target` a line all round while something
//! dragged is over it. The user adds what a press, a key or a drag does.

use gpui::{
    AnyElement, App, Div, ElementId, InteractiveElement, Interactivity, IntoElement, ParentElement,
    RenderOnce, SharedString, Stateful, StatefulInteractiveElement, StyleRefinement, Styled,
    Window, div,
};

use crate::components::labels::text::{TextRole, in_role};
use crate::components::look::{box_of, type_of, under};
use crate::theme::look::{self, State};
use crate::theme::{colour, shape, size, space, text};

/// A revealed action's opacity, hidden and shown.
const HIDDEN: f32 = 0.;
const SHOWN: f32 = 1.;

/// The group a card's box belongs to, which its revealed actions button shows on.
const CARD_GROUP: &str = "tm-card";

/// A 1 px line inside a box, all round, in `colour`: a card's edge in another colour.
pub(crate) fn edge_in<E: Styled>(el: E, colour: gpui::Hsla, cx: &App) -> E {
    let mut edge = look::get(cx, "IssueCard", "tm-card", State::Rest).shadow;
    for s in &mut edge {
        s.color = colour;
    }
    el.shadow(edge)
}

#[derive(IntoElement)]
pub struct Card {
    base: Stateful<Div>,
    selected: bool,
    target: bool,
    key: SharedString,
    actions: Option<(AnyElement, bool)>,
    title: SharedString,
    tags: Vec<AnyElement>,
    foot: Vec<AnyElement>,
    updated: Option<AnyElement>,
}

impl Card {
    /// The card for `key` and `title`; `id` is its identity in the window.
    pub fn new(
        id: impl Into<ElementId>,
        key: impl Into<SharedString>,
        title: impl Into<SharedString>,
    ) -> Self {
        Self {
            base: div().id(id),
            selected: false,
            target: false,
            key: key.into(),
            actions: None,
            title: title.into(),
            tags: Vec::new(),
            foot: Vec::new(),
            updated: None,
        }
    }

    /// The card open in the pane: the selected wash with a line above and below.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// The card something dragged is over that takes it: a line all round.
    pub fn target(mut self, target: bool) -> Self {
        self.target = target;
        self
    }

    /// Its actions button at the top right: shown on the card under the pointer and while
    /// `shown`; it keeps its place, so nothing moves when it shows, and takes clicks while hidden.
    pub fn actions(mut self, actions: impl IntoElement, shown: bool) -> Self {
        self.actions = Some((actions.into_any_element(), shown));
        self
    }

    /// Tags on a line of their own between the title and the foot, wrapping, so cards with tags
    /// keep one height of foot.
    pub fn tags(mut self, items: impl IntoIterator<Item = AnyElement>) -> Self {
        self.tags.extend(items);
        self
    }

    /// What its foot holds, wrapping: tags, and notes as quiet text.
    pub fn foot(mut self, items: impl IntoIterator<Item = AnyElement>) -> Self {
        self.foot.extend(items);
        self
    }

    /// How long ago it changed, at the foot's right end.
    pub fn updated(mut self, updated: Option<impl IntoElement>) -> Self {
        self.updated = updated.map(IntoElement::into_any_element);
        self
    }
}

impl Styled for Card {
    fn style(&mut self) -> &mut StyleRefinement {
        self.base.style()
    }
}

impl InteractiveElement for Card {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.base.interactivity()
    }
}

impl StatefulInteractiveElement for Card {}

/// The card's box, its edge, hover ground and focus ring.
fn card_box(el: Stateful<Div>, selected: bool, target: bool, cx: &App) -> Stateful<Div> {
    let variant = if selected {
        "tm-card tm-card-selected"
    } else {
        "tm-card"
    };
    let rest = look::get(cx, "IssueCard", variant, State::Rest);
    let hover = look::get(cx, "IssueCard", variant, State::Hover);
    let edge = if target {
        // The edge in the selected line's colour.
        let mut edge = look::get(cx, "IssueCard", "tm-card", State::Rest).shadow;
        for s in &mut edge {
            s.color = colour::selected_line(cx);
        }
        edge
    } else {
        rest.shadow.clone()
    };
    // The focus outline as two rings outside the box: the page's ground in the offset, then the
    // focus colour.
    let (width, offset) = shape::focus_ring(cx);
    let mut ring = edge.clone();
    if let Some(first) = edge.first() {
        let mut gap = first.clone();
        gap.inset = false;
        gap.spread_radius = offset;
        gap.color = colour::page(cx);
        let mut line = gap.clone();
        line.spread_radius = offset + width;
        line.color = colour::focus(cx);
        ring.push(gap);
        ring.push(line);
    }
    let el = box_of(type_of(el, &rest), &rest).group(CARD_GROUP);
    let el = if target { el.shadow(edge) } else { el };
    el.flex()
        .flex_col()
        .gap(space::s2(cx))
        .cursor_pointer()
        .hover(move |style| style.bg(hover.background))
        .focus_visible(move |style| style.shadow(ring))
}

impl RenderOnce for Card {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let rest = State::Rest;
        let (selected, target) = (self.selected, self.target);
        let el = under(self.base, |el| card_box(el, selected, target, cx));

        let head_look = look::get(cx, "IssueCard", "tm-card tm-card-head", rest);
        let key_look = look::get(cx, "IssueCard", "tm-card-head tm-mono", rest);
        let actions = self.actions.map(|(action, shown)| {
            let el = div().ml_auto().flex().child(action);
            if shown {
                el.opacity(SHOWN)
            } else {
                el.opacity(HIDDEN)
                    .group_hover(CARD_GROUP, |style| style.opacity(SHOWN))
            }
        });
        let head = type_of(div(), &head_look)
            .flex()
            .items_center()
            .gap(space::s3(cx))
            .min_h(size::row_side(cx))
            .child(
                type_of(div(), &key_look)
                    .font_family(text::code_family(cx))
                    .line_height(key_look.height)
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(self.key),
            )
            .children(actions);
        let title = type_of(
            div(),
            &look::get(cx, "IssueCard", "tm-card tm-card-title", rest),
        )
        .line_clamp(3)
        .text_ellipsis()
        .child(self.title);
        let foot = (!self.foot.is_empty() || self.updated.is_some()).then(|| {
            div()
                .flex()
                .flex_wrap()
                .items_end()
                .gap_y(space::s2(cx))
                .gap_x(space::s3(cx))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(space::s2(cx))
                        .min_w_0()
                        .max_w_full()
                        .children(self.foot),
                )
                .children(self.updated.map(|updated| {
                    in_role(div(), TextRole::Quiet, cx)
                        .flex_none()
                        .ml_auto()
                        .whitespace_nowrap()
                        .child(updated)
                }))
        });
        let tags = (!self.tags.is_empty()).then(|| {
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(space::s2(cx))
                .children(self.tags)
        });
        el.child(head).child(title).children(tags).children(foot)
    }
}
