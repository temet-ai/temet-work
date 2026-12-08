//! The corpus reviewer's report, read into the conflicts it names: one line each,
//! `contradiction PATH:LINE PATH:LINE WHY`, `repeat PATH:LINE PATH:LINE WHY`, or `none`.

use temet_work_core::gate::{Conflict, ConflictKind, Location};

/// How a report's lines are written, for the refusals that name a line it cannot read.
pub const FORMAT: &str = "each line is `contradiction PATH:LINE PATH:LINE WHY`, \
                          `repeat PATH:LINE PATH:LINE WHY`, or `none` alone";

/// The conflicts `text` reports, in its order. Blank lines and lines starting with `-` are
/// skipped; a line it cannot read is refused with its number, counted from 1.
pub fn parse(text: &str) -> Result<Vec<Conflict>, String> {
    let mut conflicts = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('-') || line == "none" {
            continue;
        }
        conflicts.push(conflict(line).map_err(|why| format!("line {}: {why}; {FORMAT}", i + 1))?);
    }
    Ok(conflicts)
}

/// The most words one place may take, as a kept rule's path `rule N` takes two.
const PLACE_WORDS: usize = 3;

/// One report line read as a conflict, or why it is not one.
fn conflict(line: &str) -> Result<Conflict, String> {
    let words: Vec<&str> = line.split_whitespace().collect();
    let kind = match words.first().copied().unwrap_or_default() {
        "contradiction" => ConflictKind::Contradiction,
        "repeat" => ConflictKind::Repeat,
        other => return Err(format!("{other} is not contradiction, repeat or none")),
    };
    let rest = words.get(1..).unwrap_or_default();
    let (a, rest) = location(rest)?;
    let (b, rest) = location(rest)?;
    if rest.is_empty() {
        return Err("it gives no reason after the two places".into());
    }
    Ok(Conflict {
        kind,
        a,
        b,
        why: rest.join(" "),
    })
}

/// The place `words` start with, `PATH:LINE` split at its last colon, and the words after
/// it; the path may hold spaces, up to [`PLACE_WORDS`] words.
fn location<'a>(words: &'a [&'a str]) -> Result<(Location, &'a [&'a str]), String> {
    for end in 1..=PLACE_WORDS.min(words.len()) {
        let place = words[..end].join(" ");
        let Some((path, line)) = place.rsplit_once(':') else {
            continue;
        };
        let Some(line) = line.parse::<u64>().ok().filter(|n| *n > 0) else {
            continue;
        };
        if path.is_empty() {
            return Err(format!("{place} names no path"));
        }
        let location = Location {
            path: path.to_string(),
            line,
        };
        return Ok((location, &words[end..]));
    }
    Err(match words.first() {
        Some(word) => format!("it names fewer than two places PATH:LINE, at {word}"),
        None => "it names fewer than two places".into(),
    })
}
