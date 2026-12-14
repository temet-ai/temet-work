use jiff::{Timestamp, civil::Date, tz::TimeZone};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Timing {
    Every {
        minutes: u16,
        window: Option<(u16, u16)>,
    },
    Days {
        mask: u8,
        minute: u16,
        end: Option<u16>,
    },
    Cron(Cron),
    After(String),
    On(super::Trigger),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cron {
    minutes: u64,
    hours: u64,
    days: u64,
    months: u64,
    weekdays: u64,
    either_day: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tick {
    pub nominal_ms: u64,
    pub closes_ms: Option<u64>,
}

fn minute(value: &str) -> Result<u16, String> {
    let bad = "at needs a 24-hour time such as 06:30";
    let (hour, minute) = value.trim().split_once(':').ok_or(bad)?;
    if !(1..=2).contains(&hour.len())
        || minute.len() != 2
        || !hour
            .bytes()
            .chain(minute.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return Err(bad.into());
    }
    let h = hour.parse::<u16>().map_err(|_| bad)?;
    let m = minute.parse::<u16>().map_err(|_| bad)?;
    if h >= 24 || m >= 60 {
        return Err(bad.into());
    }
    Ok(h * 60 + m)
}

fn inside(start: u16, end: u16, at: u16) -> bool {
    if start < end {
        (start..end).contains(&at)
    } else {
        at >= start || at < end
    }
}

fn minute_range(minutes: u16, window: Option<(u16, u16)>) -> impl Iterator<Item = u16> {
    (0..1440)
        .step_by(usize::from(minutes.max(1)))
        .filter(move |&m| window.is_none_or(|(a, b)| inside(a, b, m)))
}

impl Timing {
    pub(super) fn every(value: &str, at: Option<&str>) -> Result<Self, String> {
        let at = at
            .map(|value| -> Result<_, String> {
                if let Some((a, b)) = value.split_once(['-', '–']) {
                    let pair = (minute(a)?, minute(b)?);
                    if pair.0 == pair.1 {
                        return Err("at cannot have an empty window".into());
                    }
                    Ok((pair.0, Some(pair.1)))
                } else {
                    Ok((minute(value)?, None))
                }
            })
            .transpose()?;
        let value = value.trim().to_ascii_lowercase();
        if let Some(step) = match value.as_str() {
            "hour" => Some(60),
            v if v.ends_with(['m', 'h'])
                && v[..v.len() - 1].bytes().all(|x| x.is_ascii_digit()) =>
            {
                Some(
                    v[..v.len() - 1]
                        .parse::<u16>()
                        .ok()
                        .and_then(|n| n.checked_mul(if v.ends_with('h') { 60 } else { 1 }))
                        .unwrap_or(0),
                )
            }
            _ => None,
        } {
            if !(5..=1440).contains(&step) {
                return Err("every needs an interval from 5m through 24h".into());
            }
            let window = match at {
                Some((a, Some(b))) => Some((a, b)),
                Some((_, None)) => return Err("at needs a window with an interval".into()),
                None => None,
            };
            if minute_range(step, window).next().is_none() {
                return Err("every never falls inside the at window".into());
            }
            return Ok(Self::Every {
                minutes: step,
                window,
            });
        }
        let mask = match value.as_str() {
            "week" => 1,
            "day" => 127,
            "weekday" => 31,
            days => {
                let mut mask = 0;
                for d in days.split(',').map(str::trim) {
                    let n = [
                        "monday",
                        "tuesday",
                        "wednesday",
                        "thursday",
                        "friday",
                        "saturday",
                        "sunday",
                    ]
                    .iter()
                    .position(|day| d.len() >= 3 && day.starts_with(d))
                    .ok_or("every needs an interval, day, weekday, week or day names")?;
                    mask |= 1 << n;
                }
                mask
            }
        };
        let (minute, end) = at.ok_or("at is required for a day or group of days")?;
        Ok(Self::Days { mask, minute, end })
    }

    pub(super) fn cron(value: &str) -> Result<Self, String> {
        let parts: Vec<_> = value.split_whitespace().collect();
        let [m, h, d, month, w] = parts.as_slice() else {
            return Err("cron needs five fields for minute, hour, day, month and weekday".into());
        };
        let mut weekdays = field(w, 0, 7, &["sun", "mon", "tue", "wed", "thu", "fri", "sat"])?;
        weekdays |= (weekdays >> 7) & 1;
        let result = Self::Cron(Cron {
            minutes: field(m, 0, 59, &[])?,
            hours: field(h, 0, 23, &[])?,
            days: field(d, 1, 31, &[])?,
            months: field(
                month,
                1,
                12,
                &[
                    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov",
                    "dec",
                ],
            )?,
            weekdays,
            either_day: !d.starts_with('*') && !w.starts_with('*'),
        });
        if result.next(&TimeZone::UTC, 0, false).is_none() {
            return Err("cron has no matching date".into());
        }
        Ok(result)
    }

    fn occurrences(&self, date: Date, first: u16, mut emit: impl FnMut(u16, Option<u16>) -> bool) {
        match self {
            Self::Days { mask, minute, end }
                if mask & (1 << date.weekday().to_monday_zero_offset()) != 0 =>
            {
                emit(*minute, *end);
            }
            Self::Every { minutes, window } => {
                for m in minute_range(*minutes, *window).filter(|&m| m >= first) {
                    if !emit(m, None) {
                        break;
                    }
                }
            }
            Self::Cron(c) if c.matches(date) => {
                for h in first / 60..24 {
                    if c.hours & (1 << h) == 0 {
                        continue;
                    }
                    for m in first.saturating_sub(60 * h)..60 {
                        if c.minutes & (1 << m) != 0 && !emit(h * 60 + m, None) {
                            return;
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// Count the remaining starts of a day that ended before the grace period.
    pub(super) fn expired_day(&self, zone: &TimeZone, at_ms: u64, now: u64) -> Option<(u64, u64)> {
        if !matches!(self, Self::Every { .. } | Self::Cron(_))
            || now.saturating_sub(at_ms) < 300_000
        {
            return None;
        }
        let here = Timestamp::from_millisecond(i64::try_from(at_ms).ok()?)
            .ok()?
            .to_zoned_datetime(zone.clone());
        let day = here.date();
        let end = instant(zone, day.tomorrow().ok()?, 0)?;
        if end > now.saturating_sub(300_000) {
            return None;
        }
        let start = instant(zone, day, 0)?;
        if end.checked_sub(start)? != 86_400_000 {
            return None;
        }
        let minute = here.hour() as u16 * 60 + here.minute() as u16;
        if start + u64::from(minute) * 60_000 != at_ms {
            return None;
        }
        let (mut count, mut last) = (0, minute);
        self.occurrences(day, minute + 1, |m, _| {
            count += 1;
            last = m;
            true
        });
        Some((count, start + u64::from(last) * 60_000))
    }

    /// The first occurrence at or after a time, optionally including a window already open.
    pub fn next(&self, zone: &TimeZone, from_ms: u64, open: bool) -> Option<Tick> {
        if matches!(self, Self::After(_) | Self::On(_)) {
            return None;
        }
        let from = Timestamp::from_millisecond(i64::try_from(from_ms).ok()?)
            .ok()?
            .to_zoned_datetime(zone.clone());
        let today = from.date();
        let mut date = if open && matches!(self, Self::Days { end: Some(_), .. }) {
            today.yesterday().ok()?
        } else {
            today
        };
        for _ in 0..(366 * 8 + 2) {
            let mut found: Option<Tick> = None;
            let first = if date == today {
                from.hour() as u16 * 60 + from.minute() as u16
            } else {
                0
            };
            let gap = match self {
                Self::Cron(c) if !c.matches(date) => 0,
                Self::Every { .. } | Self::Cron(_) => forward_gap_minutes(zone, date),
                _ => 0,
            };
            let mut through = u16::MAX;
            self.occurrences(date, first.saturating_sub(gap), |at, until| {
                if at > through {
                    return false;
                }
                let Some(nominal_ms) = instant(zone, date, at) else {
                    return true;
                };
                let closes_ms = until.and_then(|b| {
                    let day = if b < at { date.tomorrow().ok()? } else { date };
                    instant(zone, day, b)
                });
                if closes_ms.is_some_and(|end| end <= nominal_ms) {
                    return true;
                }
                if nominal_ms >= from_ms || (open && closes_ms.is_some_and(|t| from_ms < t)) {
                    if found.is_none_or(|tick| nominal_ms < tick.nominal_ms) {
                        found = Some(Tick {
                            nominal_ms,
                            closes_ms,
                        });
                    }
                    through = through.min(at.saturating_add(gap));
                    return gap > 0;
                }
                true
            });
            if found.is_some() {
                return found;
            }
            date = date.tomorrow().ok()?;
        }
        None
    }
}

impl Timing {
    /// When it starts, in a few words.
    pub fn words(&self) -> String {
        let clock = |m: u16| format!("{:02}:{:02}", m / 60, m % 60);
        match self {
            Self::Every { minutes, window } => {
                let mut out = match minutes {
                    m if m % 60 == 0 => format!("every {}h", m / 60),
                    m => format!("every {m}m"),
                };
                if let Some((a, b)) = window {
                    out.push_str(&format!(" {}-{}", clock(*a), clock(*b)));
                }
                out
            }
            Self::Days { mask, minute, end } => {
                let days = match mask {
                    127 => "every day".into(),
                    31 => "every weekday".into(),
                    mask => ["mon", "tue", "wed", "thu", "fri", "sat", "sun"]
                        .iter()
                        .enumerate()
                        .filter(|(n, _)| mask & (1 << n) != 0)
                        .map(|(_, day)| *day)
                        .collect::<Vec<_>>()
                        .join(","),
                };
                let until = end.map(|end| format!("-{}", clock(end)));
                format!("{days} {}{}", clock(*minute), until.unwrap_or_default())
            }
            Self::Cron(c) => format!(
                "cron {} {} {} {} {}",
                span(c.minutes, 0, 59),
                span(c.hours, 0, 23),
                span(c.days, 1, 31),
                span(c.months, 1, 12),
                span(c.weekdays & 0x7f, 0, 6)
            ),
            Self::After(name) => format!("after {name}"),
            Self::On(trigger) => format!("on {}", trigger.kind.name()),
        }
    }
}

/// The set bits from `first` to `last` as a cron field.
fn span(bits: u64, first: u32, last: u32) -> String {
    let set: Vec<u32> = (first..=last).filter(|n| bits & (1 << n) != 0).collect();
    if set.len() as u32 == last - first + 1 {
        return "*".into();
    }
    let mut out: Vec<(u32, u32)> = Vec::new();
    for n in set {
        match out.last_mut() {
            Some((_, end)) if *end + 1 == n => *end = n,
            _ => out.push((n, n)),
        }
    }
    out.iter()
        .map(|(a, b)| match b - a {
            0 => a.to_string(),
            _ => format!("{a}-{b}"),
        })
        .collect::<Vec<_>>()
        .join(",")
}

fn forward_gap_minutes(zone: &TimeZone, date: Date) -> u16 {
    let midnight = |day: Date| {
        zone.to_timestamp(day.at(0, 0, 0, 0))
            .ok()
            .map(|t| t.as_second())
    };
    let Some(start) = midnight(date) else {
        return 0;
    };
    let Some(end) = date.tomorrow().ok().and_then(midnight) else {
        return 0;
    };
    ((86_400 - (end - start)).max(0) as u64).div_ceil(60) as u16
}

fn instant(zone: &TimeZone, date: Date, minute: u16) -> Option<u64> {
    let dt = date.at((minute / 60) as i8, (minute % 60) as i8, 0, 0);
    let ts = zone.to_timestamp(dt).ok()?;
    ts.as_millisecond().try_into().ok()
}

impl Cron {
    fn matches(&self, date: Date) -> bool {
        if self.months & (1 << date.month()) == 0 {
            return false;
        }
        let weekday = self.weekdays & (1 << date.weekday().to_sunday_zero_offset()) != 0;
        let day = self.days & (1 << date.day()) != 0;
        if self.either_day {
            day || weekday
        } else {
            day && weekday
        }
    }
}

fn field(text: &str, first: u32, last: u32, names: &[&str]) -> Result<u64, String> {
    let invalid = || format!("cron field needs values from {first} through {last}");
    let number = |s: &str| {
        s.parse::<u32>()
            .ok()
            .or_else(|| {
                names
                    .iter()
                    .position(|&n| n.eq_ignore_ascii_case(s))
                    .map(|i| first + i as u32)
            })
            .filter(|v| (first..=last).contains(v))
            .ok_or_else(invalid)
    };
    let mut result = 0;
    for item in text.split(',') {
        let (span, step) = match item.split_once('/') {
            None => (item, 1),
            Some((s, n)) => (
                s,
                n.parse::<u32>()
                    .ok()
                    .filter(|&k| k > 0)
                    .ok_or("cron step must be positive")?,
            ),
        };
        let (lo, hi) = if span == "*" {
            (first, last)
        } else if let Some((a, b)) = span.split_once('-') {
            (number(a)?, number(b)?)
        } else {
            let n = number(span)?;
            (n, if item.contains('/') { last } else { n })
        };
        if lo > hi {
            return Err("cron range runs backwards".into());
        }
        for n in (lo..=hi).step_by(step as usize) {
            result |= 1 << n;
        }
    }
    Ok(result)
}
