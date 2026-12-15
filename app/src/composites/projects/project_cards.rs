//! ProjectCards: the projects' cards side by side, in as many columns of one width as fit. Each
//! card goes to the next column in turn, so they read left to right in the order given.

use gpui::{
    AnyElement, App, Entity, IntoElement, ParentElement, Pixels, RenderOnce, Styled, Window,
    canvas, div,
};

use crate::theme::{size, space};

#[derive(IntoElement, Default)]
pub struct ProjectCards {
    children: Vec<AnyElement>,
}

impl ProjectCards {
    pub fn new() -> Self {
        Self::default()
    }
}

impl ParentElement for ProjectCards {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

/// How many columns at least `card` wide and `gap` apart fit in `width`, for `cards` cards: at
/// least one, and no more than there are cards.
pub fn columns(width: Pixels, card: Pixels, gap: Pixels, cards: usize) -> usize {
    let fit = ((width + gap) / (card + gap)).floor() as usize;
    fit.min(cards).max(1)
}

impl RenderOnce for ProjectCards {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let width: Entity<Pixels> =
            window.use_keyed_state("project-cards-width", cx, |_, _| Pixels::ZERO);
        let gap = space::s5(cx);
        let n = columns(
            *width.read(cx),
            size::project_card(cx),
            gap,
            self.children.len(),
        );
        let mut placed: Vec<Vec<AnyElement>> = (0..n).map(|_| Vec::new()).collect();
        for (i, card) in self.children.into_iter().enumerate() {
            placed[i % n].push(card);
        }
        let measure = canvas(
            move |bounds, _, cx| {
                width.update(cx, |w, cx| {
                    if *w != bounds.size.width {
                        *w = bounds.size.width;
                        cx.notify();
                    }
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        div()
            .relative()
            .flex()
            .items_start()
            .w_full()
            .gap(gap)
            .child(measure)
            .children(placed.into_iter().map(|cards| {
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(gap)
                    .children(cards)
            }))
    }
}
