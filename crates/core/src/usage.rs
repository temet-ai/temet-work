//! An account's usage windows: how much of each of its runtime's usage limits
//! it has used, and when each resets ([`crate::model::Account`]). A window is named by its
//! length in minutes, and one at its limit holds new agents back on the account until it resets.
//!
//! [`check`] and the rounding of a reset to the minute are ported from swarmy
//! (`koorchik/swarmy`, `src/core/limits.rs`, `Reading::parse` and
//! `Reading::window_end`, at commit `89b0d59`), under its MIT licence:
//!
//! > MIT License
//! >
//! > Copyright (c) 2026 Viktor Turskyi
//! >
//! > Permission is hereby granted, free of charge, to any person obtaining a
//! > copy of this software and associated documentation files (the
//! > "Software"), to deal in the Software without restriction, including
//! > without limitation the rights to use, copy, modify, merge, publish,
//! > distribute, sublicense, and/or sell copies of the Software, and to permit
//! > persons to whom the Software is furnished to do so, subject to the
//! > following conditions:
//! >
//! > The above copyright notice and this permission notice shall be included
//! > in all copies or substantial portions of the Software.
//! >
//! > THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS
//! > OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
//! > MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN
//! > NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM,
//! > DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR
//! > OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE
//! > USE OR OTHER DEALINGS IN THE SOFTWARE.

use std::collections::{BTreeMap, BTreeSet};

use crate::model::{Account, Limit};
use crate::world::World;

/// One minute, in milliseconds.
const MINUTE_MS: u64 = 60_000;

/// One reading as a runtime's reader prints it, a JSON object on a line of its
/// own, before it is checked. It is not logged: [`check`] makes the
/// [`Window`] that is.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct RawReading {
    /// The window's length in minutes: 300 for five hours, 10080 for a week.
    pub window_mins: u32,
    /// The percent of the window used, as the runtime gave it.
    pub used_percent: f64,
    /// When the window resets, in seconds since 1970.
    pub resets_at_s: i64,
    /// When the runtime first gave these figures, in milliseconds since 1970.
    pub seen_ms: u64,
    /// When the runtime last gave them, in milliseconds since 1970.
    pub confirmed_ms: u64,
    /// Where the reader found them, such as `statusline`.
    pub source: String,
    /// A digest of the login the runtime reported, never the login itself;
    /// none when it reported none.
    #[serde(default)]
    pub identity: Option<String>,
}

/// One usage window of an account, checked ([`check`]): what is logged and
/// kept.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Window {
    /// The window's length in minutes.
    pub window_mins: u32,
    /// The whole percent used, rounded down, so only a true 100 holds starts.
    /// Above 100 is kept as it is.
    pub used: u16,
    /// When it resets, rounded to the minute, in milliseconds since 1970.
    pub resets_ms: u64,
    /// When the runtime first gave these figures, in milliseconds since 1970.
    pub seen_ms: u64,
    /// Where the reader found them.
    pub source: String,
    /// A digest of the login the runtime reported.
    #[serde(default)]
    pub identity: Option<String>,
}

/// `raw` as a [`Window`], its reset rounded to the nearest minute, or why it cannot be one: a
/// percent not finite or below 0, a time seen or confirmed more than a minute after `now_ms` (the
/// daemon's clock, ms since 1970), or a reset later than one window and an hour from `now_ms`.
pub fn check(raw: &RawReading, now_ms: u64) -> Result<Window, String> {
    let p = raw.used_percent;
    if !p.is_finite() || p < 0.0 {
        return Err(format!("a percent of {p} is not a percent used"));
    }
    let late = now_ms.saturating_add(MINUTE_MS);
    if raw.seen_ms > late || raw.confirmed_ms > late {
        return Err("it was read after now: the clocks disagree".into());
    }
    let resets_ms = u64::try_from(raw.resets_at_s)
        .ok()
        .and_then(|s| s.checked_mul(1000))
        .ok_or_else(|| format!("a reset at {} s is not a time", raw.resets_at_s))?;
    let longest = now_ms
        .saturating_add(u64::from(raw.window_mins).saturating_mul(MINUTE_MS))
        .saturating_add(60 * MINUTE_MS);
    if resets_ms > longest {
        return Err(format!(
            "its reset is more than a {}-minute window and an hour from now",
            raw.window_mins
        ));
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let used = p.floor().min(f64::from(u16::MAX)) as u16;
    Ok(Window {
        window_mins: raw.window_mins,
        used,
        resets_ms: to_minute(resets_ms),
        seen_ms: raw.seen_ms,
        source: raw.source.clone(),
        identity: raw.identity.clone(),
    })
}

/// `ms` rounded to the nearest minute.
pub fn to_minute(ms: u64) -> u64 {
    ms.saturating_add(MINUTE_MS / 2) / MINUTE_MS * MINUTE_MS
}

/// Whether `window`'s reset has passed at `now_ms`, so it shows as reset and
/// not as its last percent.
pub fn has_reset(window: &Window, now_ms: u64) -> bool {
    now_ms >= window.resets_ms
}

/// The daemon's clock and its offset from UTC, put in the world by the host at
/// each batch ([`crate::Host::advance`]) for what `status` shows. It is not
/// built from events.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Clock {
    /// The time of the latest batch, in milliseconds since 1970.
    pub now_ms: u64,
    /// The daemon's time zone at that time, in seconds east of UTC.
    pub offset_s: i32,
}

impl World {
    /// Whether `window` says something the log does not hold for `account`: no
    /// reading of its window is kept, or an older one has a different percent,
    /// reset or login.
    pub fn usage_news(&self, account: &Account, window: &Window) -> bool {
        let Some(kept) = self
            .usage
            .get(account)
            .and_then(|w| w.get(&window.window_mins))
        else {
            return true;
        };
        window.seen_ms >= kept.seen_ms
            && (window.used, window.resets_ms, &window.identity)
                != (kept.used, kept.resets_ms, &kept.identity)
    }

    /// Keeps `window` for `account`, unless the kept reading of the same
    /// window is newer. A reading of another login than the account's other
    /// kept windows drops them.
    pub(crate) fn keep_usage(&mut self, account: &Account, window: &Window) {
        let kept = self.usage.entry(account.clone()).or_default();
        if kept
            .get(&window.window_mins)
            .is_some_and(|k| k.seen_ms > window.seen_ms)
        {
            return;
        }
        kept.retain(|_, k| k.identity == window.identity);
        kept.insert(window.window_mins, window.clone());
    }

    /// Records a limit on `account` until a minute after `window`'s reset when
    /// the window is at 100% or more, newer than what is kept and resets after `at_ms`, when it
    /// was logged ([`World::record_limit`]). A limit already recorded that opens later stays.
    pub(crate) fn record_full(&mut self, at_ms: Option<u64>, account: &Account, window: &Window) {
        if window.used < 100
            || at_ms.is_some_and(|at| window.resets_ms <= at)
            || self
                .usage
                .get(account)
                .and_then(|w| w.get(&window.window_mins))
                .is_some_and(|k| k.seen_ms > window.seen_ms)
        {
            return;
        }
        let opens_ms = window
            .resets_ms
            .saturating_add(crate::limit::RESET_GRACE_MS);
        if self
            .limits
            .get(account)
            .is_some_and(|l| l.opens_ms >= opens_ms)
        {
            return;
        }
        self.limits.insert(
            account.clone(),
            Limit {
                resets_ms: window.resets_ms,
                opens_ms,
            },
        );
    }

    /// The accounts `status` lists: each with a kept window or a limit, and
    /// each whose runtime has a reader and a live agent
    /// ([`World::account_programs`]).
    pub fn accounts(&self) -> BTreeSet<Account> {
        self.usage
            .iter()
            .filter(|(_, w)| !w.is_empty())
            .map(|(a, _)| a)
            .chain(self.limits.keys())
            .chain(self.account_programs.keys())
            .cloned()
            .collect()
    }

    /// When the runtime last gave `window`'s figures for `account`: the later
    /// of the time the runner part last read them ([`World::usage_confirmed`])
    /// and the time they were first seen.
    pub fn usage_confirmed_ms(&self, account: &Account, window: &Window) -> u64 {
        self.usage_confirmed
            .get(&(account.clone(), window.window_mins))
            .copied()
            .unwrap_or(0)
            .max(window.seen_ms)
    }
}

/// The kept windows of each account, by their length in minutes.
pub type Windows = BTreeMap<u32, Window>;

#[cfg(test)]
#[path = "usage_tests.rs"]
mod tests;
