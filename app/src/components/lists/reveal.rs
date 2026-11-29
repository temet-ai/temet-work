//! An action every row has, such as Overturn, shown only on the row under the pointer.

use gpui::{Div, InteractiveElement, IntoElement, ParentElement, Styled, div};

/// The group a ListRow's box belongs to, which [`reveal`] shows its action on.
pub(crate) const ROW_GROUP: &str = "tm-row";
/// A revealed action's opacity, hidden and shown: `.tm-reveal { opacity: 0 }`, and 1 on the row
/// under the pointer.
const HIDDEN: f32 = 0.;
const SHOWN: f32 = 1.;

/// `.tm-reveal`: an action every row has, such as Overturn, shown only on the row under the
/// pointer. It keeps its place, so nothing moves when it shows, and takes clicks while hidden.
/// (`.tm-row:focus-within` has no counterpart: GPUI styles no element by the focus inside it.)
pub fn reveal(action: impl IntoElement) -> Div {
    div()
        .flex()
        .opacity(HIDDEN)
        .group_hover(ROW_GROUP, |style| style.opacity(SHOWN))
        .child(action)
}
