//! The corpus reviewer's report, read into the conflicts it names: one line each,
//! `contradiction PATH:LINE PATH:LINE WHY`, `repeat PATH:LINE PATH:LINE WHY`, or `none`.

use temet_work_core::gate::{Conflict, ConflictKind, Location};

/// How a report's lines are written, for the refusals that name a line it cannot read.
pub const FORMAT: &str = "each line is `contradiction PATH:LINE PATH:LINE WHY`, \
                          `repeat PATH:LINE PATH:LINE WHY`, or `none` alone";

/// The conflicts `text` reports, in its order. Blank lines and lines starting with `-` are
/// skipped; a line it cannot read is refused with its number, counted from 1. A report with
/// no line left, or with `none` beside a conflict, is refused.
pub fn parse(text: &str) -> Result<Vec<Conflict>, String> {
    let mut conflicts = Vec::new();
    let mut none = None;
    for (i, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('-') {
            continue;
        }
        if line == "none" {
            none = Some(i + 1);
            continue;
        }
        conflicts.push(conflict(line).map_err(|why| format!("line {}: {why}; {FORMAT}", i + 1))?);
    }
    match (none, conflicts.is_empty()) {
        (None, true) => Err(format!(
            "the report names no conflict and does not say none; {FORMAT}"
        )),
        (Some(n), false) => Err(format!(
            "line {n}: none goes alone, and the report names conflicts too; {FORMAT}"
        )),
        _ => Ok(conflicts),
    }
}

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
/// it. A place is one word, or two for a kept rule's path, `rule N:LINE`.
fn location<'a>(words: &'a [&'a str]) -> Result<(Location, &'a [&'a str]), String> {
    let end = if words.first() == Some(&"rule") { 2 } else { 1 };
    let place = words
        .get(..end)
        .ok_or("it names fewer than two places PATH:LINE")?
        .join(" ");
    let (path, line) = place
        .rsplit_once(':')
        .and_then(|(path, line)| Some((path, line.parse::<u64>().ok().filter(|n| *n > 0)?)))
        .ok_or_else(|| format!("{place} is not a place PATH:LINE, with a line counted from 1"))?;
    if path.is_empty() {
        return Err(format!("{place} names no path"));
    }
    let location = Location {
        path: path.to_string(),
        line,
    };
    Ok((location, &words[end..]))
}
