//! The drags and drops the navigation column's parts take: a drag a part starts, a drop it
//! takes, and which half of it a drop lands in.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    App, AppContext, Bounds, Div, InteractiveElement, IntoElement, Pixels, SharedString, Stateful,
    StatefulInteractiveElement, Styled, Window,
};

use crate::components::surfaces::drag_ghost::DragGhost;

/// Behaviour a composite hangs on a component's own element, such as a drag it starts, while
/// the component keeps its look.
pub type Hook = Box<dyn FnOnce(Stateful<Div>) -> Stateful<Div>>;

/// Starts a drag carrying `value` from the element, with `label` following the pointer in a
/// [`DragGhost`].
pub fn drag_hook<T: 'static>(value: T, label: SharedString) -> Hook {
    Box::new(move |el| {
        el.on_drag(value, move |_, _, _, cx| {
            let label = label.clone();
            cx.new(|_| DragGhost::new(label))
        })
    })
}

/// Where a drop lands on the element that takes it: in its upper or its lower half.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Half {
    Upper,
    Lower,
}

/// Takes a drop of a `T` on the element: `over` is the element's look while a `T` is dragged
/// over it, and the handler learns which half of the element the drop landed in.
pub(crate) type DropHook = Box<dyn FnOnce(Stateful<Div>, DropLook) -> Stateful<Div>>;

/// How the element taking a drop looks while one is over it, and where it was last drawn.
pub(crate) struct DropLook {
    pub over: Rc<dyn Fn(gpui::StyleRefinement) -> gpui::StyleRefinement>,
    pub bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
}

/// A drop of a `T`, handled by `handler` with the half it landed in.
pub(crate) fn drop_hook<T: 'static>(
    handler: impl Fn(&T, Half, &mut Window, &mut App) + 'static,
) -> DropHook {
    Box::new(move |el, look| {
        let over = look.over.clone();
        let bounds = look.bounds.clone();
        el.drag_over::<T>(move |style, _, _, _| over(style))
            .on_drop::<T>(move |value, window, cx| {
                let lower = bounds
                    .get()
                    .is_some_and(|b| window.mouse_position().y > b.center().y);
                let half = if lower { Half::Lower } else { Half::Upper };
                handler(value, half, window, cx);
            })
    })
}

/// An element that notes where it is drawn, for a drop's half: put it in the element taking
/// the drop.
pub(crate) fn bounds_probe(cell: Rc<Cell<Option<Bounds<Pixels>>>>) -> impl IntoElement {
    gpui::canvas(move |b, _, _| cell.set(Some(b)), |_, _, _, _| {})
        .absolute()
        .size_full()
}
