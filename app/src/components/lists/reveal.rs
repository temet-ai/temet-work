//! An action every row has, such as Overturn, shown only on the row under the pointer.

use gpui::{Div, InteractiveElement, IntoElement, ParentElement, Styled, div};

/// The group a ListRow's box belongs to, which [`reveal`] shows its action on.
pub(crate) const ROW_GROUP: &str = "tm-row";
/// A revealed action's opacity, hidden, 0, and shown, 1, on the row
/// under the pointer.
const HIDDEN: f32 = 0.;
const SHOWN: f32 = 1.;

/// An action every row has, such as Overturn, shown only on the row under the
/// pointer. It keeps its place, so nothing moves when it shows, and takes clicks while hidden.
/// (It is not shown for focus inside the row: GPUI styles no element by the focus inside it.)
pub fn reveal(action: impl IntoElement) -> Div {
    div()
        .flex()
        .opacity(HIDDEN)
        .group_hover(ROW_GROUP, |style| style.opacity(SHOWN))
        .child(action)
}

/// [`reveal`] that is shown whether or not the pointer is on the row, when `shown`.
pub fn reveal_if(action: impl IntoElement, shown: bool) -> Div {
    if shown {
        div().flex().opacity(SHOWN).child(action)
    } else {
        reveal(action)
    }
}
