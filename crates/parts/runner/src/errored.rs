//! What an agent's screen says about the error its turn ended on: the line that
//! names it, and whether that line names a usage limit. Both are pure: text goes
//! in, and nothing is read from anywhere else.

/// The line on `screen` that names the error a turn ended on: the last line
/// above the screen's bottom rule that says "error" or "limit", else the last
/// such line below it, with leading marks taken off. `None` when there is none.
pub fn error_line(screen: &str) -> Option<String> {
    let lines: Vec<&str> = screen.lines().collect();
    let rule = lines.iter().rposition(|l| is_rule(l));
    let (above, below) = lines.split_at(rule.unwrap_or(lines.len()));
    above
        .iter()
        .rev()
        .chain(below.iter().rev())
        .map(|l| {
            l.trim_start_matches(|c: char| !c.is_alphanumeric())
                .trim_end()
        })
        .find(|l| {
            let l = l.to_lowercase();
            l.contains("error") || l.contains("limit")
        })
        .map(String::from)
}

/// Whether a line is a horizontal rule, as a terminal app draws one above and
/// below its input box.
fn is_rule(line: &str) -> bool {
    let line = line.trim();
    line.chars().count() >= 3 && line.chars().all(|c| c == '─' || c == '━')
}

/// Whether `line` names a usage limit: it says "limit", and not of a context.
/// Its reset time, if it gives one, is not read.
pub fn names_limit(line: &str) -> bool {
    let line = line.to_lowercase();
    line.contains("limit") && !line.contains("context")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_that_names_a_usage_limit_is_one_whatever_its_reset_says() {
        for line in [
            "You've hit your 5-hour limit · resets 5:40pm",
            "You've hit your weekly limit · resets Dec 14, 9am",
            "Usage limit reached · limit resets 5:40pm · example.com/wrap-up",
            "You've hit your usage limit. Try again at 5:40 PM.",
        ] {
            assert!(names_limit(line), "{line}");
        }
        for line in [
            "API Error: 529 overloaded",
            "Context limit reached · /compact or /clear to continue",
            "",
        ] {
            assert!(!names_limit(line), "{line}");
        }
    }

    /// The bottom of a terminal whose turn ended on a usage limit, as herdr-core
    /// read it, with its link and time zone swapped for made-up ones.
    const LIMITED: &str = "\
  ⎿  You've hit your 5-hour limit · resets 5:40pm (Europe/Lisbon)
     /upgrade or /usage-credits to finish what you’re working on.
─────────────────────────────────────────────────────
❯
─────────────────────────────────────────────────────
  ⚠ Usage limit reached · limit resets 5:40pm · example.com/wrap-up · /upgrade to keep using Claude Code
  ⏵⏵ auto mode on (shift+tab to cycle) · ← 1 agent";

    #[test]
    fn the_error_line_is_the_last_one_above_the_bottom_rule_that_names_it() {
        assert_eq!(
            error_line(LIMITED).as_deref(),
            Some("You've hit your 5-hour limit · resets 5:40pm (Europe/Lisbon)")
        );
    }

    #[test]
    fn the_status_bar_names_the_error_when_nothing_above_does() {
        let bar_only = LIMITED.lines().skip(2).collect::<Vec<_>>().join("\n");
        assert_eq!(
            error_line(&bar_only).as_deref(),
            Some(
                "Usage limit reached · limit resets 5:40pm · example.com/wrap-up · /upgrade to keep \
                 using Claude Code"
            )
        );
        assert_eq!(
            error_line("● API Error: 529 overloaded\n> ").as_deref(),
            Some("API Error: 529 overloaded")
        );
        assert_eq!(error_line("$ cat\nall is well\n"), None);
    }
}
