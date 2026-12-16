//! Pure selection of one milestone's recently closed issues over a bounded
//! 24-hour day window ending at the daemon's request time.

use serde::{Deserialize, Serialize};

/// The default lookback window for milestone closed issues, in 24-hour periods.
pub const DEFAULT_DAYS: u64 = 7;

/// One 24-hour period in milliseconds.
pub const DAY_MS: u64 = 24 * 60 * 60 * 1000;

pub(crate) fn default_days() -> u64 {
    DEFAULT_DAYS
}

/// One candidate issue row checked by [`select`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    /// The repository that owns the row (`OWNER/NAME`).
    pub repo: String,
    /// The issue number.
    pub number: u64,
    /// The issue title.
    pub title: String,
    /// The issue's milestone number, if assigned.
    pub milestone: Option<u64>,
    /// The issue state reported by the service.
    pub state: String,
    /// Whether the row represents a pull request rather than an issue.
    pub is_pull_request: bool,
    /// The RFC 3339 closure timestamp, if closed.
    pub closed_at: Option<String>,
    /// The RFC 3339 update timestamp, if reported.
    pub updated_at: Option<String>,
}

/// One compact closed issue row returned for a milestone query.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClosedRow {
    /// The issue number.
    pub number: u64,
    /// The issue title.
    pub title: String,
    /// The milestone number.
    pub milestone: u64,
    /// The RFC 3339 closure timestamp.
    pub closed_at: String,
}

/// Validates `milestone` and `days` and returns the inclusive lower bound in
/// Unix milliseconds for a request at `now_ms`.
pub fn cutoff_ms(now_ms: u64, milestone: u64, days: u64) -> Result<u64, String> {
    if milestone == 0 {
        return Err("milestone must be a positive number".into());
    }
    if days == 0 {
        return Err("days must be a positive number".into());
    }
    let span_ms = days
        .checked_mul(DAY_MS)
        .ok_or_else(|| format!("days {days} is too large to represent"))?;
    now_ms
        .checked_sub(span_ms)
        .ok_or_else(|| format!("days {days} exceeds the current request time"))
}

/// Parses an RFC 3339 timestamp into milliseconds since the Unix epoch.
pub fn parse_rfc3339_ms(text: &str) -> Option<u64> {
    let bytes = text.as_bytes();
    if bytes.len() < 20
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || !matches!(bytes[10], b'T' | b't')
        || bytes[13] != b':'
        || bytes[16] != b':'
    {
        return None;
    }
    let year = parse_digits(&bytes[0..4])?;
    let month = parse_digits(&bytes[5..7])?;
    let day = parse_digits(&bytes[8..10])?;
    let hour = parse_digits(&bytes[11..13])?;
    let minute = parse_digits(&bytes[14..16])?;
    let second = parse_digits(&bytes[17..19])?;
    if !(1970..=9999).contains(&year)
        || !(1..=12).contains(&month)
        || day < 1
        || day > days_in_month(year, month)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return None;
    }
    let mut pos = 19;
    let mut frac_ms = 0_u32;
    if bytes.get(pos) == Some(&b'.') {
        pos += 1;
        let start = pos;
        while pos < bytes.len() && bytes[pos].is_ascii_digit() {
            pos += 1;
        }
        let len = pos - start;
        if len == 0 || len > 9 {
            return None;
        }
        let mut scale = 100_u32;
        for &digit in &bytes[start..pos.min(start + 3)] {
            frac_ms += u32::from(digit - b'0') * scale;
            scale /= 10;
        }
    }
    let offset_s: i128 = match &bytes[pos..] {
        [b'Z' | b'z'] => 0,
        [sign @ (b'+' | b'-'), h1, h2, b':', m1, m2] => {
            let oh = parse_digits(&[*h1, *h2])?;
            let om = parse_digits(&[*m1, *m2])?;
            if oh > 23 || om > 59 {
                return None;
            }
            let mag = i128::from(oh) * 3600 + i128::from(om) * 60;
            if *sign == b'+' { mag } else { -mag }
        }
        _ => return None,
    };
    let days = days_from_civil(i64::from(year), i64::from(month), i64::from(day));
    let secs = i128::from(days) * 86_400
        + i128::from(hour) * 3600
        + i128::from(minute) * 60
        + i128::from(second)
        - offset_s;
    let ms = secs.checked_mul(1000)?.checked_add(i128::from(frac_ms))?;
    u64::try_from(ms).ok()
}

fn parse_digits(slice: &[u8]) -> Option<u32> {
    let mut value = 0_u32;
    for &b in slice {
        if !b.is_ascii_digit() {
            return None;
        }
        value = value.checked_mul(10)?.checked_add(u32::from(b - b'0'))?;
    }
    Some(value)
}

fn days_in_month(year: u32, month: u32) -> u32 {
    let leap = (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400);
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => 0,
    }
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Selects the closed issues of `repo` and `milestone` whose actual `closed_at`
/// falls within `[now_ms - days * DAY_MS, now_ms]`, in one pass.
pub fn select(
    repo: &str,
    milestone: u64,
    days: u64,
    now_ms: u64,
    candidates: impl IntoIterator<Item = Candidate>,
) -> Result<Vec<ClosedRow>, String> {
    let cutoff = cutoff_ms(now_ms, milestone, days)?;
    Ok(candidates
        .into_iter()
        .filter_map(|row| {
            if row.is_pull_request
                || !row.repo.eq_ignore_ascii_case(repo)
                || row.milestone != Some(milestone)
                || row.state != "closed"
            {
                return None;
            }
            let closed_at = row.closed_at?;
            let closed_ms = parse_rfc3339_ms(&closed_at)?;
            if closed_ms < cutoff || closed_ms > now_ms {
                return None;
            }
            Some(ClosedRow {
                number: row.number,
                title: row.title,
                milestone,
                closed_at,
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPO: &str = "ankh-morpork/watch";

    fn candidate(
        number: u64,
        title: &str,
        milestone: Option<u64>,
        state: &str,
        closed_at: Option<&str>,
        updated_at: Option<&str>,
    ) -> Candidate {
        Candidate {
            repo: REPO.into(),
            number,
            title: title.into(),
            milestone,
            state: state.into(),
            is_pull_request: false,
            closed_at: closed_at.map(str::to_string),
            updated_at: updated_at.map(str::to_string),
        }
    }

    #[test]
    fn fixed_clock_table_selects_closed_milestone_issues_across_windows_and_validates_bounds() {
        let now_ms = parse_rfc3339_ms("2026-12-12T12:00:00Z").expect("fixed clock");
        let mut mixed_case = candidate(
            11,
            "Closed two days ago",
            Some(2),
            "closed",
            Some("2026-12-10T12:00:00Z"),
            Some("2026-12-10T12:00:00Z"),
        );
        mixed_case.repo = "Ankh-Morpork/Watch".into();
        let mut pull = candidate(
            22,
            "Pull request closed today",
            Some(2),
            "closed",
            Some("2026-12-12T10:00:00Z"),
            Some("2026-12-12T10:00:00Z"),
        );
        pull.is_pull_request = true;
        let mut other_repo = candidate(
            27,
            "Another repository closed today",
            Some(2),
            "closed",
            Some("2026-12-12T10:00:00Z"),
            Some("2026-12-12T10:00:00Z"),
        );
        other_repo.repo = "quirm/guard".into();
        let rows = vec![
            candidate(
                10,
                "Exact upper boundary",
                Some(2),
                "closed",
                Some("2026-12-12T12:00:00Z"),
                Some("2026-12-12T12:00:00Z"),
            ),
            mixed_case,
            candidate(
                12,
                "Exact three-day boundary",
                Some(2),
                "closed",
                Some("2026-12-09T12:00:00Z"),
                Some("2026-12-09T12:00:00Z"),
            ),
            candidate(
                13,
                "Exact seven-day boundary",
                Some(2),
                "closed",
                Some("2026-12-05T12:00:00Z"),
                Some("2026-12-05T12:00:00Z"),
            ),
            candidate(
                14,
                "Seven-day boundary with offset",
                Some(2),
                "closed",
                Some("2026-12-05T14:00:00+02:00"),
                Some("2026-12-05T14:00:00+02:00"),
            ),
            candidate(
                15,
                "Just outside seven-day boundary",
                Some(2),
                "closed",
                Some("2026-12-05T11:59:59.999Z"),
                Some("2026-12-05T12:00:00Z"),
            ),
            candidate(
                16,
                "Exact ten-day boundary",
                Some(2),
                "closed",
                Some("2026-12-02T12:00:00Z"),
                Some("2026-12-02T12:00:00Z"),
            ),
            candidate(
                17,
                "Just outside ten-day boundary",
                Some(2),
                "closed",
                Some("2026-12-02T11:59:59Z"),
                Some("2026-12-12T11:00:00Z"),
            ),
            candidate(
                18,
                "Future closure past request time",
                Some(2),
                "closed",
                Some("2026-12-12T12:00:01Z"),
                Some("2026-12-12T12:00:01Z"),
            ),
            candidate(
                19,
                "Other milestone closed today",
                Some(3),
                "closed",
                Some("2026-12-12T08:00:00Z"),
                Some("2026-12-12T08:00:00Z"),
            ),
            candidate(
                20,
                "No milestone closed today",
                None,
                "closed",
                Some("2026-12-12T08:00:00Z"),
                Some("2026-12-12T08:00:00Z"),
            ),
            candidate(
                21,
                "Open issue in milestone 2",
                Some(2),
                "open",
                None,
                Some("2026-12-12T10:00:00Z"),
            ),
            pull,
            candidate(
                23,
                "Reopened issue carrying old closed_at",
                Some(2),
                "open",
                Some("2026-12-11T10:00:00Z"),
                Some("2026-12-12T10:00:00Z"),
            ),
            candidate(
                24,
                "Old closure edited today",
                Some(2),
                "closed",
                Some("2026-11-15T09:00:00Z"),
                Some("2026-12-12T11:30:00Z"),
            ),
            candidate(
                25,
                "Closed without closed_at",
                Some(2),
                "closed",
                None,
                Some("2026-12-12T10:00:00Z"),
            ),
            candidate(
                26,
                "Closed with unparseable closed_at",
                Some(2),
                "closed",
                Some("not-a-timestamp"),
                Some("2026-12-12T10:00:00Z"),
            ),
            other_repo,
        ];

        for (case, days, expected) in [
            ("three-day window", 3_u64, &[10_u64, 11, 12][..]),
            (
                "default seven-day window",
                DEFAULT_DAYS,
                &[10, 11, 12, 13, 14][..],
            ),
            ("ten-day window", 10, &[10, 11, 12, 13, 14, 15, 16][..]),
        ] {
            let selected = select(REPO, 2, days, now_ms, rows.clone()).expect(case);
            let numbers: Vec<u64> = selected.iter().map(|r| r.number).collect();
            assert_eq!(numbers, expected, "{case}");
        }

        let compact = select(REPO, 2, 1, now_ms, rows).expect("one-day window");
        assert_eq!(
            serde_json::to_string(&compact).expect("compact json"),
            r#"[{"number":10,"title":"Exact upper boundary","milestone":2,"closed_at":"2026-12-12T12:00:00Z"}]"#
        );

        for (case, now, milestone, days) in [
            ("zero milestone", now_ms, 0_u64, 7_u64),
            ("zero days", now_ms, 2, 0),
            ("overflowing days", now_ms, 2, u64::MAX),
            ("days exceeding request clock", now_ms, 2, 100_000),
            ("days exceeding small clock", DAY_MS - 1, 2, 1),
        ] {
            assert!(cutoff_ms(now, milestone, days).is_err(), "{case}");
        }
        assert_eq!(cutoff_ms(DAY_MS, 2, 1), Ok(0));
        assert_eq!(parse_rfc3339_ms("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_rfc3339_ms("2026-02-29T00:00:00Z"), None);
        assert_eq!(
            parse_rfc3339_ms("2024-02-29T00:00:00Z"),
            Some(1_709_164_800_000)
        );
    }
}
