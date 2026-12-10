//! The moving marks inside a stage's square: where each part of a mark is at a moment of its
//! cycle, as shares of the square's size, and MarkView, the view that draws one and asks for the
//! frames it needs.

use std::sync::atomic::{AtomicUsize, Ordering};

use gpui::{
    App, Context, Hsla, IntoElement, ParentElement, Render, Styled, Window, div, linear_color_stop,
    linear_gradient, relative,
};

use super::clock::{epoch_ms, phase_ms};
use crate::theme::MarkKind;

/// How a part of a mark fades.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fade {
    Solid,
    /// Clear at its left edge, strongest at its right.
    In,
    /// Strongest at its left edge, clear at its right.
    Out,
    /// Clear at both edges, strongest in the middle.
    Both,
    /// Clear at its top edge, strongest at its foot.
    Foot,
}

/// One part of a mark: where it is, as shares of the square's size from its top left corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quad {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub fade: Fade,
}

const fn quad(x: f32, y: f32, w: f32, h: f32, fade: Fade) -> Quad {
    Quad { x, y, w, h, fade }
}

/// How long a mark's cycle is, in milliseconds.
pub fn cycle_ms(kind: MarkKind) -> u64 {
    match kind {
        MarkKind::Lines | MarkKind::Blocks | MarkKind::Join => 2400,
        MarkKind::Read => 3600,
        MarkKind::Fall | MarkKind::Sweep => 1600,
    }
}

fn ease(x1: f32, y1: f32, x2: f32, y2: f32, t: f32) -> f32 {
    gpui_base::animation::cubic_bezier(x1, y1, x2, y2)(t.clamp(0., 1.))
}

fn in_out(t: f32) -> f32 {
    ease(0.42, 0., 0.58, 1., t)
}

fn share(t: f32, start: f32, length: f32) -> f32 {
    ((t - start) / length).clamp(0., 1.)
}

/// The mark's parts `t` milliseconds into its cycle.
pub fn frame(kind: MarkKind, t: f32) -> Vec<Quad> {
    match kind {
        MarkKind::Lines => lines(t),
        MarkKind::Blocks => blocks(t),
        MarkKind::Read => band(0.5, in_out(read_travel(t))),
        MarkKind::Join => join(join_gap(t)),
        MarkKind::Fall => fall(fall_travel(t)),
        MarkKind::Sweep => band(0.5, in_out(share(t, 0., 1520.)))
            .into_iter()
            .filter(|_| t < 1520.)
            .collect(),
    }
}

/// The mark's parts when it stands still.
pub fn held(kind: MarkKind) -> Vec<Quad> {
    match kind {
        MarkKind::Lines => lines(1500.),
        MarkKind::Blocks => blocks(1500.),
        MarkKind::Read => band(0.5, 0.25),
        MarkKind::Join => join(0.),
        MarkKind::Fall => fall(0.5),
        MarkKind::Sweep => band(0.5, 0.5),
    }
}

/// The mark's parts at `now_ms` on the shared clock, or the held ones when `still`.
pub fn at(kind: MarkKind, now_ms: u64, still: bool) -> Vec<Quad> {
    if still {
        held(kind)
    } else {
        frame(kind, phase_ms(now_ms, cycle_ms(kind)) as f32)
    }
}

fn lines(t: f32) -> Vec<Quad> {
    let shrink = share(t, 1968., 240.);
    [(0.20, 0.64), (0.43, 0.64), (0.66, 0.40)]
        .into_iter()
        .enumerate()
        .filter_map(|(i, (y, w))| {
            let grown = in_out(share(t, 480. * i as f32, 432.));
            let w = w * grown * (1. - shrink);
            (w > 0.).then(|| quad(0.18, y, w, 0.14, Fade::Solid))
        })
        .collect()
}

fn blocks(t: f32) -> Vec<Quad> {
    let (h, w) = (0.20, 0.72);
    if t >= 2208. {
        return Vec::new();
    }
    let folded = share(t, 1968., 240.);
    [0.66, 0.40, 0.14]
        .into_iter()
        .enumerate()
        .filter_map(|(i, rest)| {
            let start = 480. * i as f32;
            if t < start {
                return None;
            }
            let drop = ease(0.42, 0., 1., 1., share(t, start, 288.));
            let top = -h + (rest + h) * drop;
            let (top, height) = (top + h * folded, h * (1. - folded));
            (height > 0.).then(|| quad(0.14, top, w, height, Fade::Solid))
        })
        .collect()
}

fn read_travel(t: f32) -> f32 {
    if t < 1800. {
        t / 1800.
    } else {
        1. - (t - 1800.) / 1800.
    }
}

fn band(width: f32, along: f32) -> Vec<Quad> {
    vec![quad(
        -width + (1. + width) * along,
        0.,
        width,
        1.,
        Fade::Both,
    )]
}

fn join_gap(t: f32) -> f32 {
    if t < 1440. {
        1. - in_out(share(t, 0., 1080.))
    } else {
        in_out(share(t, 1440., 960.))
    }
}

fn join(gap: f32) -> Vec<Quad> {
    let away = 0.45 * gap;
    vec![
        quad(-away, 0.16, 0.5, 0.68, Fade::In),
        quad(0.5 + away, 0.16, 0.5, 0.68, Fade::Out),
    ]
}

fn fall_travel(t: f32) -> f32 {
    let legs = [(0., 0.), (760., 0.18), (1216., 0.5), (1520., 1.)];
    if t >= 1520. {
        return -1.;
    }
    legs.windows(2)
        .find(|pair| t <= pair[1].0)
        .map_or(0., |pair| {
            let [(t0, p0), (t1, p1)] = [pair[0], pair[1]];
            p0 + (p1 - p0) * (t - t0) / (t1 - t0)
        })
}

fn fall(travel: f32) -> Vec<Quad> {
    if travel < 0. {
        return Vec::new();
    }
    vec![quad(0., -0.5 + 1.5 * travel, 1., 0.5, Fade::Foot)]
}

fn gradient(angle: f32, from: Hsla, to: Hsla) -> gpui::Background {
    linear_gradient(
        angle,
        linear_color_stop(from, 0.),
        linear_color_stop(to, 1.),
    )
}

/// The parts as elements inside a square, in `colour`.
pub fn draw(quads: Vec<Quad>, colour: Hsla) -> impl IntoElement {
    let clear = colour.opacity(0.);
    div()
        .absolute()
        .size_full()
        .children(quads.into_iter().map(move |q| {
            let part = div()
                .absolute()
                .left(relative(q.x))
                .top(relative(q.y))
                .w(relative(q.w))
                .h(relative(q.h));
            match q.fade {
                Fade::Solid => part.bg(colour),
                Fade::In => part.bg(gradient(90., clear, colour)),
                Fade::Out => part.bg(gradient(90., colour, clear)),
                Fade::Foot => part.bg(gradient(180., clear, colour)),
                Fade::Both => part
                    .flex()
                    .child(
                        div()
                            .w(relative(0.5))
                            .h_full()
                            .bg(gradient(90., clear, colour)),
                    )
                    .child(
                        div()
                            .w(relative(0.5))
                            .h_full()
                            .bg(gradient(90., colour, clear)),
                    ),
            }
        }))
}

static RENDERS: AtomicUsize = AtomicUsize::new(0);

/// How many times a MarkView has been rendered, for tests that count the work a tick does.
pub fn renders() -> usize {
    RENDERS.load(Ordering::Relaxed)
}

/// A moving mark at work. It reads the shared clock when it renders and asks for the next frame
/// for itself only; under reduced motion it draws its held frame and asks for none.
pub struct MarkView {
    pub kind: MarkKind,
    pub colour: Hsla,
}

impl MarkView {
    /// The parts it draws now.
    pub fn quads(&self, cx: &App) -> Vec<Quad> {
        at(self.kind, epoch_ms(cx), cx.reduce_motion())
    }
}

impl Render for MarkView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        RENDERS.fetch_add(1, Ordering::Relaxed);
        if !cx.reduce_motion() {
            window.request_animation_frame();
        }
        draw(self.quads(cx), self.colour)
    }
}

#[cfg(test)]
mod tests {
    use gpui::{AppContext, TestAppContext};

    use super::super::clock::Clock;
    use super::*;

    const KINDS: [MarkKind; 6] = [
        MarkKind::Lines,
        MarkKind::Blocks,
        MarkKind::Read,
        MarkKind::Join,
        MarkKind::Fall,
        MarkKind::Sweep,
    ];

    #[test]
    fn squares_made_at_different_times_draw_one_frame_and_a_still_square_its_held_one() {
        let mut cx = TestAppContext::single();
        for kind in KINDS {
            let mut make = |at: u64| {
                cx.update(|cx| cx.set_global(Clock::Fixed(at)));
                cx.new(|_| MarkView {
                    kind,
                    colour: gpui::red(),
                })
            };
            let (first, second) = (make(1_000), make(4_321));
            let mut moved = false;
            for now in [0, 1, 500, 777, 1_999, 123_456_789] {
                cx.update(|cx| cx.set_global(Clock::Fixed(now)));
                let a = first.read_with(&cx, |v, cx| v.quads(cx));
                let b = second.read_with(&cx, |v, cx| v.quads(cx));
                assert_eq!(a, b, "{kind:?} at {now}");
                assert_eq!(a, frame(kind, phase_ms(now, cycle_ms(kind)) as f32));
                moved |= a != held(kind);
            }
            assert!(moved, "{kind:?} never leaves its held frame");
            cx.update(|cx| cx.set_reduce_motion(true));
            for now in [0, 500, 777, 123_456_789] {
                cx.update(|cx| cx.set_global(Clock::Fixed(now)));
                for view in [&first, &second] {
                    let drawn = view.read_with(&cx, |v, cx| v.quads(cx));
                    assert_eq!(drawn, held(kind), "{kind:?} at {now}");
                }
            }
            cx.update(|cx| cx.set_reduce_motion(false));
        }
        let (_, window) = cx.add_window_view(|_, _| MarkView {
            kind: MarkKind::Sweep,
            colour: gpui::red(),
        });
        let frames_asked = |window: &mut gpui::VisualTestContext| {
            window.update(|window, cx| window.draw(cx).clear(cx));
            window.update(|window, cx| window.simulate_next_frame(cx))
        };
        assert!(
            frames_asked(window) > 0,
            "a mark at work asks for the next frame"
        );
        window.update(|_, cx| cx.set_reduce_motion(true));
        frames_asked(window);
        assert_eq!(frames_asked(window), 0, "a still mark asks for none");
        assert_eq!(
            frame(MarkKind::Fall, 1216.),
            vec![quad(0., 0.25, 1., 0.5, Fade::Foot)]
        );
        assert!(frame(MarkKind::Fall, 1550.).is_empty());
        assert!(frame(MarkKind::Blocks, 2300.).is_empty());
    }
}
