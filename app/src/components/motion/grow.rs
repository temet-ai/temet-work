//! Growing on the shared clock: parts that build up one step after another, and a body that grows
//! open or shrinks shut with the reveal movement. Each asks for the next frame while it moves and
//! for none once it is still; under reduced motion it is at its end at once.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use gpui::{App, Window};

use super::clock::epoch_ms;
use super::{reduced, step, steps};
use crate::theme::motion::{self as token, Step};

static ASKED: AtomicUsize = AtomicUsize::new(0);

/// How many frames growing parts have asked for, for tests that count the work a tick does.
pub fn asked() -> usize {
    ASKED.load(Ordering::Relaxed)
}

fn ask(window: &Window) {
    ASKED.fetch_add(1, Ordering::Relaxed);
    window.request_animation_frame();
}

/// How much of the part at `index` of a build-up that began at `since_ms` shows, from 0 to 1:
/// each part grows with the reveal movement, one step after the part before it.
pub fn built(since_ms: u64, index: usize, window: &Window, cx: &App) -> f32 {
    if reduced(cx) {
        return 1.;
    }
    let gap = step(steps::STEP).duration;
    let delay = gap * u32::try_from(index).unwrap_or(u32::MAX);
    share(
        epoch_ms(cx).saturating_sub(since_ms),
        delay,
        step(steps::REVEAL_OPEN),
        window,
    )
}

/// How far a body's reveal that began at `since_ms` has got, from 0 to 1, growing open when
/// `opening` and shrinking shut otherwise.
pub fn revealed(since_ms: u64, opening: bool, window: &Window, cx: &App) -> f32 {
    if reduced(cx) {
        return 1.;
    }
    let id = if opening {
        steps::REVEAL_OPEN
    } else {
        steps::REVEAL_SHUT
    };
    share(
        epoch_ms(cx).saturating_sub(since_ms),
        Duration::ZERO,
        step(id),
        window,
    )
}

fn share(gone_ms: u64, delay: Duration, s: &Step, window: &Window) -> f32 {
    let gone = Duration::from_millis(gone_ms);
    if gone < delay {
        ask(window);
        return 0.;
    }
    let t = (gone - delay).as_secs_f32() / s.duration.as_secs_f32().max(f32::EPSILON);
    if t >= 1. {
        return 1.;
    }
    ask(window);
    token::ease(s.curve)(t)
}
