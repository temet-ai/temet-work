//! The one clock every moving mark reads: the time since 1970, so two marks of one stage show the
//! same frame at the same instant wherever they are on screen. A test or a screenshot fixes it.

use std::time::{SystemTime, UNIX_EPOCH};

use gpui::{App, Global};

/// The beat of the status bar's lights, in milliseconds.
pub const BEAT_MS: u64 = 300;

/// Where the time comes from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Clock {
    /// The system clock.
    #[default]
    System,
    /// A fixed time, in milliseconds since 1970.
    Fixed(u64),
}

impl Global for Clock {}

/// The time now, in milliseconds since 1970; 0 for a system clock set before 1970.
pub fn epoch_ms(cx: &App) -> u64 {
    match cx.try_global::<Clock>() {
        Some(Clock::Fixed(ms)) => *ms,
        _ => SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|d| u64::try_from(d.as_millis()).ok())
            .unwrap_or(0),
    }
}

/// How far into its cycle a mark is at `now_ms`, in milliseconds.
pub fn phase_ms(now_ms: u64, cycle_ms: u64) -> u64 {
    now_ms % cycle_ms.max(1)
}

/// Which beat of `ms` milliseconds the clock is in: the status bar's lights are on in the even
/// beats.
pub fn beat(cx: &App, ms: u64) -> u64 {
    epoch_ms(cx) / ms.max(1)
}
