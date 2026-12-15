//! AreaCard: an area of the navigation column as a rounded card with its folder tile, name and
//! fold; folded, it counts its projects and what waits on the person. The card holding the
//! project on screen has the moving hue edge (`here`).

use std::cell::Cell;
use std::f32::consts::FRAC_PI_2;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, ElementId, Hsla, InteractiveElement, IntoElement, ParentElement,
    Pixels, Point, RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window, canvas,
    div, point,
};

use crate::components::labels::icon::{Icon, IconName};
use crate::components::nav::drag::{
    DropHook, DropLook, Half, Hook, bounds_probe, drag_hook, drop_hook,
};
use crate::components::nav::fold_button::FoldButton;
use crate::components::nav::nav_note::NavNote;
use crate::components::nav::waiting_count::WaitingCount;
use crate::components::surfaces::cut_panel::{drift, paint_here, path};
use crate::theme::{colour, shape, size, space, text};

type OnClick = Rc<dyn Fn(&mut Window, &mut App)>;

/// How many straight pieces draw each rounded corner of the hue edge.
const CORNER_STEPS: usize = 8;

#[derive(IntoElement)]
pub struct AreaCard {
    id: SharedString,
    name: SharedString,
    open: bool,
    here: bool,
    note: Option<SharedString>,
    waiting: usize,
    on_fold: Option<OnClick>,
    on_open: Option<OnClick>,
    drag: Option<Hook>,
    drops: Vec<DropHook>,
    children: Vec<AnyElement>,
}

impl AreaCard {
    /// The card of the area `id`, named `name`.
    pub fn new(id: impl Into<SharedString>, name: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            open: true,
            here: false,
            note: None,
            waiting: 0,
            on_fold: None,
            on_open: None,
            drag: None,
            drops: Vec::new(),
            children: Vec::new(),
        }
    }

    /// Open, showing its projects, or folded.
    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    /// The area holding the project on screen: the moving hue edge in place of the quiet one.
    pub fn here(mut self, here: bool) -> Self {
        self.here = here;
        self
    }

    /// Muted text after the name, such as how many projects a folded area holds.
    pub fn note(mut self, note: Option<SharedString>) -> Self {
        self.note = note;
        self
    }

    /// How many things wait on the person in the area, shown when above 0.
    pub fn waiting(mut self, waiting: usize) -> Self {
        self.waiting = waiting;
        self
    }

    /// Called when the fold is pressed, and the name too without [`AreaCard::on_open`].
    pub fn on_fold(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_fold = Some(Rc::new(handler));
        self
    }

    /// Called when the name is pressed, in place of folding the card.
    pub fn on_open(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_open = Some(Rc::new(handler));
        self
    }

    /// Lets the card be dragged by its head, carrying `value`, with the area's name at the
    /// pointer.
    pub fn drag<T: 'static>(mut self, value: T) -> Self {
        self.drag = Some(drag_hook(value, self.name.clone()));
        self
    }

    /// Takes a dragged `T` dropped on the card, with the half it lands in: the card takes the
    /// selected wash while one is over it. Several kinds may be taken.
    pub fn on_drop<T: 'static>(
        mut self,
        handler: impl Fn(&T, Half, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.drops.push(drop_hook(handler));
        self
    }
}

impl ParentElement for AreaCard {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

/// The outline of a box with rounded corners of `radius`, inset by `inset` on every side, as
/// points clockwise from the top left: a convex outline the hue edge can be cut into bands of.
pub(crate) fn rounded(b: Bounds<Pixels>, inset: Pixels, radius: Pixels) -> Vec<Point<Pixels>> {
    let (l, t) = (b.left() + inset, b.top() + inset);
    let (r, bt) = (b.right() - inset, b.bottom() - inset);
    let radius = radius.max(Pixels::ZERO);
    let corners = [
        (point(l + radius, t + radius), 2. * FRAC_PI_2),
        (point(r - radius, t + radius), 3. * FRAC_PI_2),
        (point(r - radius, bt - radius), 0.),
        (point(l + radius, bt - radius), FRAC_PI_2),
    ];
    let mut points = Vec::with_capacity(4 * (CORNER_STEPS + 1));
    for (centre, start) in corners {
        for step in 0..=CORNER_STEPS {
            let a = start + FRAC_PI_2 * step as f32 / CORNER_STEPS as f32;
            points.push(point(
                centre.x + radius * a.cos(),
                centre.y + radius * a.sin(),
            ));
        }
    }
    points
}

impl RenderOnce for AreaCard {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (card_radius, row_radius, _) = shape::nav_radii(cx);
        let hover = colour::hover(cx);
        let on_fold = self.on_fold.clone();
        let mut name = div()
            .id(ElementId::Name(format!("area-{}", self.id).into()))
            .debug_selector({
                let id = self.id.clone();
                move || format!("area-{id}")
            })
            .flex()
            .flex_1()
            .self_stretch()
            .items_center()
            .gap(space::s4(cx))
            .min_w_0()
            .px(space::s3(cx))
            .rounded(row_radius)
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(size::project_tile(cx) + space::s3(cx))
                    .rounded(row_radius)
                    .bg(colour::tile_ground(cx))
                    .text_color(colour::muted(cx))
                    .child(
                        Icon::new(if self.open {
                            IconName::FolderOpen
                        } else {
                            IconName::FolderClose
                        })
                        .standard_at(size::folder_icon(cx)),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .font_weight(text::heading_weight(cx))
                    .child(self.name.clone()),
            );
        if let Some(handler) = self.on_open.or_else(|| on_fold.clone()) {
            name = name.on_click(move |_, window, cx| handler(window, cx));
        }
        let fold = {
            let button = FoldButton::new(format!("fold-{}", self.id), self.open);
            match on_fold {
                Some(handler) => button.on_click(move |window, cx| handler(window, cx)),
                None => button,
            }
        };
        let mut head = div()
            .id(ElementId::Name(format!("area-head-{}", self.id).into()))
            .flex()
            .items_center()
            .gap(space::s1(cx))
            .min_h(size::row_side(cx) + space::s3(cx))
            .pr(space::s1(cx))
            .child(name)
            .children(self.note.map(NavNote::new))
            .children(
                (self.waiting > 0)
                    .then(|| WaitingCount::new(format!("waiting-{}", self.id), self.waiting)),
            )
            .child(fold);
        if let Some(drag) = self.drag {
            head = drag(head);
        }

        let wash = colour::selected_fill(cx);
        let bounds = Rc::new(Cell::new(None));
        let inner_radius = if self.here {
            card_radius - shape::here_width(cx)
        } else {
            card_radius
        };
        let mut inner = div()
            .id(ElementId::Name(format!("area-card-{}", self.id).into()))
            .relative()
            .flex()
            .flex_col()
            .p(space::s2(cx))
            .rounded(inner_radius)
            .child(bounds_probe(bounds.clone()))
            .child(head)
            .children(
                self.open
                    .then(|| div().flex().flex_col().children(self.children)),
            );
        for drop in self.drops {
            inner = drop(
                inner,
                DropLook {
                    over: Rc::new(move |s| s.bg(wash)),
                    bounds: bounds.clone(),
                },
            );
        }

        if !self.here {
            return div()
                .relative()
                .border(shape::border(cx))
                .border_color(colour::edge(cx))
                .rounded(card_radius)
                .bg(colour::card_ground(cx))
                .child(inner)
                .into_any_element();
        }
        let edge = shape::here_width(cx);
        let hues = colour::here(cx);
        let drift = drift(cx);
        let moving = !cx.reduce_motion();
        let (panel, ground): (Hsla, Hsla) = (colour::panel(cx), colour::card_ground(cx));
        let back = canvas(
            |_, _, _| {},
            move |b, _, window, _| {
                let outer = rounded(b, Pixels::ZERO, card_radius);
                paint_here(window, b, &outer, &hues, drift);
                if moving {
                    window.request_animation_frame();
                }
                let body = rounded(b, edge, card_radius - edge);
                for fill in [panel, ground] {
                    if let Some(p) = path(&body) {
                        window.paint_path(p, fill);
                    }
                }
            },
        )
        .absolute()
        .size_full();
        div()
            .relative()
            .child(back)
            .child(div().p(edge).child(inner))
            .into_any_element()
    }
}
