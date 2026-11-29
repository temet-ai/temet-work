//! An issue's card on the board: the panel ground in a 1 px edge, the hover ground under the
//! pointer, the focus ring from the keyboard, and the selected and drop-target forms.

use gpui::{App, Div, InteractiveElement, IntoElement, ParentElement, Stateful, Styled, div};

use crate::components::class::{Class, apply};
use crate::components::look::{box_of, type_of};
use crate::theme::look::{self, State};
use crate::theme::{colour, shape, space};

/// A revealed action's opacity, hidden and shown.
const HIDDEN: f32 = 0.;
const SHOWN: f32 = 1.;

/// A 1 px line inside a box, all round, in `colour`: a card's edge in another colour.
pub(crate) fn edge_in<E: Styled>(el: E, colour: gpui::Hsla, cx: &App) -> E {
    let mut edge = look::get(cx, "IssueCard", "tm-card", State::Rest).shadow;
    for s in &mut edge {
        s.color = colour;
    }
    el.shadow(edge)
}

/// The group an IssueCard's box belongs to, which its revealed actions button shows on.
pub(crate) const CARD_GROUP: &str = "tm-card";

/// An IssueCard's box (`.tm-card`): the panel ground inside a 1 px edge, the hover ground
/// under the pointer, and the focus ring when the keyboard puts focus on it. `selected` draws
/// the card open in the pane (`.tm-card-selected`): the selected wash with a line above and
/// below; `target` the card an agent is dragged over (`.tm-card-target`): a line all round.
pub fn card(el: Stateful<Div>, selected: bool, target: bool, cx: &App) -> Stateful<Div> {
    let variant = if selected {
        "tm-card tm-card-selected"
    } else {
        "tm-card"
    };
    let rest = look::get(cx, "IssueCard", variant, State::Rest);
    let hover = look::get(cx, "IssueCard", variant, State::Hover);
    let edge = if target {
        // `box-shadow: inset 0 0 0 1px var(--tm-selected-line)`: the edge in the line's colour.
        let mut edge = look::get(cx, "IssueCard", "tm-card", State::Rest).shadow;
        for s in &mut edge {
            s.color = colour::selected_line(cx);
        }
        edge
    } else {
        rest.shadow.clone()
    };
    // `.tm-card:focus-visible { outline: var(--bp-emphasis-focus-width) solid
    // var(--bp-emphasis-focus-color); outline-offset: var(--bp-emphasis-focus-offset) }`: the
    // outline as two rings outside the box, the page's ground in the offset, then the colour.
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

/// `.tm-card-menu.tm-reveal`: a card's actions button, shown on the card under the pointer, on the
/// selected card and while its menu is open (`shown`); it keeps its place, so nothing moves when it
/// shows, and takes clicks while hidden.
pub fn card_reveal(action: impl IntoElement, shown: bool, cx: &App) -> Div {
    let el = apply(div(), Class::CardMenu, cx).flex().child(action);
    if shown {
        el.opacity(SHOWN)
    } else {
        el.opacity(HIDDEN)
            .group_hover(CARD_GROUP, |style| style.opacity(SHOWN))
    }
}
