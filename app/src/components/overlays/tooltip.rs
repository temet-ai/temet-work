//! Tooltip (`blueprint-tooltip`): a short label shown on hover, for the name of an icon-only
//! control or the full text of a cut-short value, on the side of its trigger that `placement`
//! names, with an arrow pointing at the trigger. `compact` is the smaller tooltip the design uses
//! everywhere.
//!
//! GPUI's own `.tooltip()` places its view at the pointer, and gpui-component's tooltips, which
//! place theirs by side, are not open to the app; so the tooltip notes its trigger's bounds and
//! its hover itself, and draws above everything with `deferred(anchored())`, as gpui-base's
//! popups do.

use gpui::{
    AnyElement, App, Bounds, Div, ElementId, Entity, InteractiveElement, IntoElement,
    ParentElement, Pixels, RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window,
    anchored, canvas, deferred, div, point,
};

use crate::components::look::{box_of, type_of};
use crate::theme::look::{self, State};
use crate::theme::{colour, shape, space};

/// The side of its trigger a tooltip or popover opens on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Placement {
    #[default]
    Top,
    Bottom,
    Left,
    Right,
}

/// Where the tooltip is between frames: its trigger's bounds, measured after layout, and whether
/// the pointer is on it.
#[derive(Clone, Copy, Debug, Default)]
struct TipState {
    bounds: Option<Bounds<Pixels>>,
    hovered: bool,
}

#[derive(IntoElement)]
pub struct Tooltip {
    id: ElementId,
    content: SharedString,
    placement: Placement,
    compact: bool,
    is_open: Option<bool>,
    child: Option<AnyElement>,
}

impl Tooltip {
    /// A tooltip saying `content`. `id` is its identity in the window, which keeps its hover
    /// between frames.
    pub fn new(id: impl Into<ElementId>, content: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            content: content.into(),
            placement: Placement::Top,
            compact: false,
            is_open: None,
            child: None,
        }
    }

    /// The side of the trigger it opens on; top when left out.
    pub fn placement(mut self, placement: Placement) -> Self {
        self.placement = placement;
        self
    }

    /// The smaller tooltip: less padding and a line of `1rem`.
    pub fn compact(mut self, compact: bool) -> Self {
        self.compact = compact;
        self
    }

    /// Holds the tooltip open, or shut, whatever the pointer does: for a screenshot.
    pub fn is_open(mut self, open: bool) -> Self {
        self.is_open = Some(open);
        self
    }

    /// The trigger: the element the tooltip is about.
    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.child = Some(child.into_any_element());
        self
    }
}

/// The 1 px edge every overlay floats on, `--tm-shadow-overlay` (`0 0 0 1px var(--tm-edge)`):
/// the design system measured it on the Toast, and its overrides give the same shadow to
/// popovers, menus and tooltips.
pub(crate) fn overlay_edge<E: Styled>(el: E, cx: &App) -> E {
    el.shadow(look::get(cx, "Toast", "default", State::Rest).shadow)
}

/// An overlay's arrow, `depth` rows of whole pixels deep, pointing away from the overlay on
/// `side`, filled with `fill` and outlined in the overlay's edge. Its base row lies over the
/// overlay's edge, so the edge opens where the arrow leaves it, as Blueprint's arrow does.
pub(crate) fn arrow(side: Placement, depth: usize, fill: gpui::Hsla, cx: &App) -> Div {
    let unit = shape::border(cx);
    let edge = colour::edge(cx);
    // Row 0 is the tip: two units of edge; each row after it is two units wider, its ends edge
    // and its middle fill.
    let rows = (0..depth).map(|i| {
        let line = |len: Pixels, colour| {
            let el = div().bg(colour);
            match side {
                Placement::Top | Placement::Bottom => el.w(len).h(unit),
                Placement::Left | Placement::Right => el.h(len).w(unit),
            }
        };
        let middle = unit * (2 * i) as f32;
        let row = div().flex().flex_none();
        let row = match side {
            Placement::Top | Placement::Bottom => row.flex_row(),
            Placement::Left | Placement::Right => row.flex_col(),
        };
        row.child(line(unit, edge))
            .children((i > 0).then(|| line(middle, fill)))
            .child(line(unit, edge))
    });
    let el = div().flex().flex_none().items_center();
    // The arrow on an overlay's top points up: its tip comes first.
    match side {
        Placement::Bottom => el.flex_col().children(rows),
        Placement::Top => el.flex_col_reverse().children(rows),
        Placement::Right => el.flex_row().children(rows),
        Placement::Left => el.flex_row_reverse().children(rows),
    }
}

/// The rows of a tooltip's arrow: Blueprint's 14 px arrow box shows about seven pixels of its
/// point, the tooltip's padding less a pixel.
fn tip_depth(cx: &App) -> usize {
    (f32::from(space::s3(cx) + shape::border(cx))).round() as usize
}

/// The tooltip's box, with its arrow on the side that faces the trigger.
fn bubble(
    content: SharedString,
    placement: Placement,
    compact: bool,
    window: &Window,
    cx: &App,
) -> Div {
    let look = look::get(cx, "Tooltip", "default", State::Rest);
    // The bubble draws in `--tm-surface-tooltip`; the measured look holds it.
    let fill = look.background;
    let mut text = overlay_edge(box_of(type_of(div(), &look), &look), cx).whitespace_nowrap();
    text = if compact {
        // `.bp6-tooltip.bp6-compact .bp6-popover-content { line-height: 1rem; padding:
        // var(--bp-surface-spacing) calc(var(--bp-surface-spacing) * 2) }`.
        text.py(space::s2(cx))
            .px(space::s4(cx))
            .line_height(window.rem_size())
    } else {
        text.line_height(look.height - look.padding.top - look.padding.bottom)
    };
    let text = text.child(content);
    // The arrow faces the trigger: on the bubble's side opposite to `placement`.
    let (side, mut el) = match placement {
        Placement::Top => (Placement::Bottom, div().flex().flex_col_reverse()),
        Placement::Bottom => (Placement::Top, div().flex().flex_col()),
        Placement::Left => (Placement::Right, div().flex().flex_row_reverse()),
        Placement::Right => (Placement::Left, div().flex().flex_row()),
    };
    let point = arrow(side, tip_depth(cx), fill, cx);
    // Its base row lies over the bubble's edge.
    let unit = shape::border(cx);
    let point = match placement {
        Placement::Top => point.mt(-unit),
        Placement::Bottom => point.mb(-unit),
        Placement::Left => point.ml(-unit),
        Placement::Right => point.mr(-unit),
    };
    el = el.items_center().child(point.relative()).child(text);
    el
}

impl RenderOnce for Tooltip {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state: Entity<TipState> =
            window.use_keyed_state(self.id.clone(), cx, |_, _| TipState::default());
        let TipState { bounds, hovered } = *state.read(cx);
        let open = self.is_open.unwrap_or(hovered);

        let measured = state.clone();
        let measure = canvas(
            move |b, _, cx| {
                measured.update(cx, |s, cx| {
                    if s.bounds != Some(b) {
                        s.bounds = Some(b);
                        cx.notify();
                    }
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();

        let hover = state.clone();
        let press = state.clone();
        let trigger = div()
            .id(self.id)
            .relative()
            .min_w_0()
            .children(self.child)
            .child(measure)
            .on_hover(move |on, _, cx| {
                hover.update(cx, |s, cx| {
                    s.hovered = *on;
                    cx.notify();
                });
            })
            // A press on the trigger closes the tooltip, as Blueprint's does.
            .on_mouse_down(gpui::MouseButton::Left, move |_, _, cx| {
                press.update(cx, |s, cx| {
                    s.hovered = false;
                    cx.notify();
                });
            });

        let shown = match (open, bounds) {
            (true, Some(bounds)) => {
                // `.bp6-popover` sits a spacing step off its target, past the arrow.
                let gap = space::s2(cx);
                let (anchor, corner, offset) = match self.placement {
                    Placement::Top => (
                        gpui::Anchor::BottomCenter,
                        gpui::Anchor::TopCenter,
                        point(Pixels::ZERO, -gap),
                    ),
                    Placement::Bottom => (
                        gpui::Anchor::TopCenter,
                        gpui::Anchor::BottomCenter,
                        point(Pixels::ZERO, gap),
                    ),
                    Placement::Left => (
                        gpui::Anchor::RightCenter,
                        gpui::Anchor::LeftCenter,
                        point(-gap, Pixels::ZERO),
                    ),
                    Placement::Right => (
                        gpui::Anchor::LeftCenter,
                        gpui::Anchor::RightCenter,
                        point(gap, Pixels::ZERO),
                    ),
                };
                let tip = bubble(self.content, self.placement, self.compact, window, cx);
                Some(deferred(
                    anchored()
                        .attach(bounds, corner)
                        .anchor(anchor)
                        .offset(offset)
                        .child(tip),
                ))
            }
            _ => None,
        };
        trigger.children(shown)
    }
}
