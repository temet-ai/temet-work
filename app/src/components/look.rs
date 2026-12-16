//! The helpers that turn a measured look into GPUI style, and that place text on a line box as
//! a browser does: for the components only.

use gpui::{App, BoxShadow, Pixels, Point, Refineable, Styled, Window, font, px};

use crate::theme::look::{self, Look, State};
use crate::theme::{colour, shape, text};

/// The focus line of what the keyboard is on: around it, or within its edge (`inside`) for a row
/// its neighbours would cover.
pub(crate) fn focus_line(cx: &App, inside: bool) -> Vec<BoxShadow> {
    let (width, offset) = shape::focus_ring(cx);
    let line = |spread, color| BoxShadow {
        color,
        offset: Point::default(),
        blur_radius: Pixels::ZERO,
        spread_radius: spread,
        inset: inside,
    };
    if inside {
        return vec![line(width, colour::focus(cx))];
    }
    vec![
        line(offset, colour::page(cx)),
        line(offset + width, colour::focus(cx)),
    ]
}

/// How far below the top of its line box the baseline of `size` text sits, in the text face in
/// force, as GPUI places a line: half the leading, then the ascent. GPUI rounds a line height to
/// whole pixels (`TextStyle::line_height_in_pixels`), so the line is rounded first.
pub(crate) fn baseline(cx: &App, size: Pixels, line: Pixels) -> Pixels {
    let line = line.round();
    let system = cx.text_system();
    let id = system.resolve_font(&font(text::family(cx)));
    let ascent = system.ascent(id, size);
    let descent = system.descent(id, size).abs();
    (line - ascent - descent) / 2. + ascent
}

/// The height of a line box, no taller than `line`, that GPUI centres in a box of `line` and
/// draws `size` text in on the pixel row a browser draws it in a line of `line`.
pub(crate) fn browser_line(cx: &App, size: Pixels, line: Pixels) -> Pixels {
    let system = cx.text_system();
    let id = system.resolve_font(&font(text::family(cx)));
    let ascent = system.ascent(id, size);
    let descent = system.descent(id, size).abs();
    let browser = ascent.round() + ((line - ascent.round() - descent.round()) / 2.).floor();
    let top = |height: Pixels| px((f32::from((line - height) / 2.) - 0.5).ceil());
    let tallest = f32::from(line.round()) as i32;
    let shortest = f32::from((ascent + descent).ceil()) as i32;
    (shortest..=tallest)
        .rev()
        .map(|whole| px(whole as f32))
        .find(|&height| top(height) + baseline(cx, size, height).round() == browser)
        .unwrap_or(line)
}

/// How far a line box reaches below its baseline, in the text style in force: the font's
/// descent plus half the leading. GPUI gives the descent as a negative offset from the
/// baseline, as fonts store it.
pub(crate) fn below_baseline(window: &Window) -> Pixels {
    let style = window.text_style();
    let rem = window.rem_size();
    let font_size = style.font_size.to_pixels(rem);
    let line = style.line_height_in_pixels(rem);
    let text = window.text_system();
    let font = text.resolve_font(&style.font());
    let ascent = text.ascent(font, font_size);
    let descent = text.descent(font, font_size).abs();
    (line - (ascent + descent)) / 2. + descent
}

/// How far to move text in `low`'s look down so its baseline meets that of text in `high`'s
/// look beside it: such text is aligned on its baseline, as a browser aligns it with
/// `align-items: baseline`. A look's height is its one line box.
pub(crate) fn to_baseline(cx: &App, high: &Look, low: &Look) -> Pixels {
    baseline(cx, high.font_size, high.height) - baseline(cx, low.font_size, low.height)
}

/// The colour, size and weight of a look's text.
pub(crate) fn type_of<E: Styled>(el: E, look: &Look) -> E {
    el.text_color(look.text)
        .text_size(look.font_size)
        .font_weight(look.font_weight)
}

/// A look's padding.
pub(crate) fn padded<E: Styled>(el: E, look: &Look) -> E {
    let p = look.padding;
    el.pt(p.top).pr(p.right).pb(p.bottom).pl(p.left)
}

/// A look's box: its ground, padding, borders, corner and shadows.
pub(crate) fn box_of<E: Styled>(el: E, look: &Look) -> E {
    let p = look.padding;
    let b = look.border;
    let mut el = el
        .bg(look.background)
        .pt(p.top)
        .pr(p.right)
        .pb(p.bottom)
        .pl(p.left)
        .rounded(look.radius)
        .border_t(b.top)
        .border_r(b.right)
        .border_b(b.bottom)
        .border_l(b.left);
    if let Some(colour) = look.border_colour {
        el = el.border_color(colour);
    }
    if look.shadow.is_empty() {
        el
    } else {
        el.shadow(look.shadow.clone())
    }
}

/// The code face at the code size, in the colour of the text around it.
pub(crate) fn code<E: Styled>(el: E, cx: &App) -> E {
    el.text_size(look::get(cx, "AppShell", "tm-mono tm-props-item", State::Rest).font_size)
        .font_family(text::code_family(cx))
}

/// A part's own style put on `el` first, and the style its user gave `el` over it, as if the
/// part's style had been set before the user's.
pub(crate) fn under<E: Styled>(mut el: E, own: impl FnOnce(E) -> E) -> E {
    let theirs = std::mem::take(el.style());
    let mut el = own(el);
    el.style().refine(&theirs);
    el
}
