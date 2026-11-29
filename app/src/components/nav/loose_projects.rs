//! LooseProjects (`.tm-sidenav-loose`, SideNav): the projects in no area, after the cards and
//! outside any card, their tiles lined up with the cards' projects. While a project from a card
//! is dragged and none is loose, it holds "No area", where the project can be dropped.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, ElementId, InteractiveElement, IntoElement, ParentElement, RenderOnce, Styled,
    Window, div,
};

use crate::components::nav::drag::{DropHook, DropLook, Half, bounds_probe, drop_hook};
use crate::components::nav::nav_note::NavNote;
use crate::theme::{colour, shape, size, space};

#[derive(IntoElement, Default)]
pub struct LooseProjects {
    drops: Vec<DropHook>,
    children: Vec<AnyElement>,
}

impl LooseProjects {
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes a dragged `T` dropped below the cards: the space takes the selected wash while one
    /// is over it.
    pub fn on_drop<T: 'static>(
        mut self,
        handler: impl Fn(&T, Half, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.drops.push(drop_hook(handler));
        self
    }
}

impl ParentElement for LooseProjects {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for LooseProjects {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let wash = colour::selected_fill(cx);
        let bounds = Rc::new(Cell::new(None));
        let empty = self.children.is_empty();
        let mut el = div()
            .id(ElementId::Name("loose-projects".into()))
            .relative()
            .flex()
            .flex_col()
            .min_h(size::row_side(cx))
            .px(space::s2(cx) + shape::border(cx))
            .rounded(shape::nav_radii(cx).0)
            .child(bounds_probe(bounds.clone()))
            .children(self.children);
        if empty {
            el = el.justify_center().child(NavNote::new("No area"));
        }
        for drop in self.drops {
            el = drop(
                el,
                DropLook {
                    over: Rc::new(move |s| s.bg(wash)),
                    bounds: bounds.clone(),
                },
            );
        }
        el
    }
}
