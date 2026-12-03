//! Small pieces each runtime's check of a screen builds on
//! ([`crate::Harness::input_check`]): a screen's lines, rules drawn with
//! box-drawing characters, a prompt mark at the start of a line, and words a
//! dialog shows. Each runtime puts them together its own way, since their
//! screens differ; none of them reads anything but the text it is given.

pub use temet_work_core::launch::{InputBox, InputCheck};

/// How many of a screen's last lines that are not blank count as its bottom,
/// where an input box or a dialog is drawn. A dialog quoted higher up in the
/// conversation is above them.
pub const BOTTOM: usize = 12;

/// The lines of `screen` that are not blank, top to bottom, with the white
/// space at their ends left out. A no-break space counts as white space.
pub fn lines(screen: &str) -> Vec<&str> {
    screen
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect()
}

/// The last [`BOTTOM`] of `lines`.
pub fn bottom<'a>(lines: &'a [&'a str]) -> &'a [&'a str] {
    &lines[lines.len().saturating_sub(BOTTOM)..]
}

/// Whether `c` is a box-drawing character (U+2500 to U+257F).
pub fn is_frame(c: char) -> bool {
    ('\u{2500}'..='\u{257f}').contains(&c)
}

/// Whether `line` is a rule: box-drawing characters only, such as the line of
/// `─` above and below an input box.
pub fn is_rule(line: &str) -> bool {
    let line = line.trim();
    !line.is_empty() && line.chars().all(is_frame)
}

/// `text` without the white space and box-drawing characters at its ends.
pub fn unframed(text: &str) -> &str {
    text.trim_matches(|c: char| c.is_whitespace() || is_frame(c))
}

/// What follows the prompt mark `mark` at the start of `line`, once the white
/// space and box-drawing characters before the mark are left out; `None`
/// when the line does not start with it. The mark is followed by white space
/// or by nothing, as an empty box's line ends at the mark.
pub fn after_mark(line: &str, mark: char) -> Option<&str> {
    let rest = line
        .trim_start_matches(|c: char| c.is_whitespace() || is_frame(c))
        .strip_prefix(mark)?;
    (rest.is_empty() || rest.starts_with(char::is_whitespace)).then(|| unframed(rest))
}

/// Whether `lines`, as one lower-case text, hold every one of `words`.
pub fn shows_all(lines: &[&str], words: &[&str]) -> bool {
    let text = lines.join("\n").to_lowercase();
    words.iter().all(|w| text.contains(w))
}

/// Whether `lines`, as one lower-case text, hold any one of `words`.
pub fn shows_any(lines: &[&str], words: &[&str]) -> bool {
    let text = lines.join("\n").to_lowercase();
    words.iter().any(|w| text.contains(w))
}

/// The box's text from what follows the prompt mark on its first line and the
/// lines under it, joined with a space, each without its frame.
pub fn box_text(first: &str, rest: &[&str]) -> String {
    std::iter::once(first)
        .chain(rest.iter().map(|l| unframed(l)))
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mark_counts_at_the_start_of_a_line_only_when_white_space_or_nothing_follows() {
        assert_eq!(after_mark("❯\u{a0}", '❯'), Some(""));
        assert_eq!(after_mark("❯", '❯'), Some(""));
        assert_eq!(
            after_mark("│ > fix the clock │", '>'),
            Some("fix the clock")
        );
        assert_eq!(
            after_mark("❯ check the clacks", '❯'),
            Some("check the clacks")
        );
        assert_eq!(after_mark("❯1. Tump Tower", '❯'), None);
        assert_eq!(after_mark("  ⏺ Done", '❯'), None);
    }

    #[test]
    fn a_rule_is_box_drawing_only() {
        assert!(is_rule("──────────"));
        assert!(is_rule("╰────╯"));
        assert!(!is_rule("── Tower ──"));
        assert!(!is_rule(""));
    }

    #[test]
    fn lines_leave_out_blank_ones_and_the_ends_of_each() {
        assert_eq!(lines("\n  a \n\u{a0}\n b"), vec!["a", "b"]);
    }
}
