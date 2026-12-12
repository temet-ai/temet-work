use crate::components::motion::lights::{self, Colour, Eyes, Light};
use crate::theme::colour::status;
use gpui::{App, Div, ParentElement, Styled, div, px, svg};

const ICON_PX: f32 = 18.;
const UNIT: f32 = ICON_PX / 24.;

fn body(cx: &App, path: &'static str, colour: Colour) -> Div {
    div()
        .relative()
        .size(px(ICON_PX))
        .flex_none()
        .child(svg().path(path).size_full().text_color(status(cx, colour)))
}

fn mark(cx: &App, colour: Colour, x: i8, y: i8, w: i8, h: i8) -> Div {
    let at = |n| px(f32::from(n) * UNIT);
    div()
        .absolute()
        .left(at(x))
        .top(at(y))
        .w(at(w))
        .h(at(h))
        .bg(status(cx, colour))
}

pub fn rack(cx: &App, state: Light, beat: u64) -> Div {
    let mut icon = body(cx, "icons/status/rack.svg", Colour::Off);
    for y in [5, 14] {
        icon = icon.child(mark(cx, Colour::Cut, 4, y, 16, 5));
    }
    for ((x, y), (colour, opacity)) in [(5, 6), (10, 6), (15, 6), (5, 15), (10, 15), (15, 15)]
        .into_iter()
        .zip(lights::rack(state, beat))
    {
        icon = icon.child(mark(cx, colour, x, y, 3, 3).opacity(opacity));
    }
    icon
}

pub fn tracker(cx: &App, eyes: Eyes) -> Div {
    let mut icon = body(cx, "icons/status/tracker.svg", Colour::Body)
        .child(mark(cx, Colour::Cut, 3, 9, 18, 9).rounded(px(2.)));
    for x in [7, 16] {
        icon = match eyes {
            Eyes::Cross => {
                for i in -2..=2 {
                    for y in [13 + i, 13 - i] {
                        icon = icon.child(mark(cx, Colour::Red, x + i, y, 2, 2));
                    }
                }
                icon
            }
            Eyes::Open(dx) => icon.child(mark(cx, Colour::Green, x + dx - 1, 11, 3, 5)),
            Eyes::Shut => icon.child(mark(cx, Colour::Green, x - 2, 14, 5, 1)),
            Eyes::Half => icon.child(mark(cx, Colour::Amber, x - 2, 13, 5, 3)),
            Eyes::Unlit => icon.child(mark(cx, Colour::Unlit, x - 1, 11, 3, 5)),
        }
    }
    icon
}

pub fn account(cx: &App, colour: Colour) -> Div {
    body(cx, "icons/status/account.svg", Colour::Body)
        .child(mark(cx, Colour::Cut, 13, 13, 10, 10).rounded_full())
        .child(mark(cx, colour, 15, 15, 6, 6).rounded_full())
}

pub fn machine(cx: &App, colour: Colour) -> Div {
    body(cx, "icons/status/machine.svg", Colour::Body)
        .child(mark(cx, Colour::Cut, 3, 5, 18, 11))
        .child(mark(cx, colour, 5, 7, 5, 3))
        .child(mark(cx, colour, 5, 12, 12, 2))
}
