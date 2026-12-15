//! What agy's input box shows, from its screen's text: the box between two rules
//! of `─` that starts with `>`, or the dialog or turn the lines below the last
//! rule tell of ([`::harness::Harness::input_check`]).

use ::harness::input::{InputBox, after_mark, bottom, box_text, is_rule, lines, shows_any};

/// The start of the line of keys every dialog has.
const DIALOG: &str = "↑/↓ Navigate";

/// The start of the footer while a turn runs. A permission dialog has it too.
const WORKING: &str = "esc to cancel";

/// The end of the placeholder in an empty box.
const PLACEHOLDER: &str = "(shift+tab to cycle)";

/// The badge agy shows in the box for pasted text.
const PASTED: &str = "[Pasted text";

/// What the input box on `screen` shows.
pub fn input_box(screen: &str) -> InputBox {
    let all = lines(screen);
    let close = all.iter().rposition(|l| is_rule(l));
    let tail = close.map_or(bottom(&all), |at| &all[at + 1..]);
    let shows = |start: &str| tail.iter().any(|l| l.starts_with(start));
    if shows(DIALOG) {
        return InputBox::Dialog(dialog(&all, tail).into());
    }
    if shows(WORKING) {
        return InputBox::Working;
    }
    let Some(text) = close.and_then(|at| boxed(&all[..at])) else {
        return InputBox::Unrecognised;
    };
    if text.is_empty() || text.ends_with(PLACEHOLDER) {
        InputBox::Empty
    } else {
        InputBox::Draft {
            pasted: text.contains(PASTED),
            text,
        }
    }
}

/// Which dialog is open, by its own words: in `tail`, or for the setup screens,
/// whose title is far above the last rule, in `all`.
fn dialog(all: &[&str], tail: &[&str]) -> &'static str {
    if shows_any(tail, &["requesting permission for"]) {
        "a permission dialog is open"
    } else if shows_any(tail, &["do you trust the contents of this project"]) {
        "a trust dialog is open"
    } else if shows_any(all, &["welcome to antigravity cli"]) {
        "a setup dialog is open"
    } else {
        "a dialog is open"
    }
}

/// The text of the box whose lower rule follows `above`, or `None` when the lines
/// under the rule before it do not start with a prompt mark.
fn boxed(above: &[&str]) -> Option<String> {
    let open = above.iter().rposition(|l| is_rule(l))?;
    let (first, rest) = above[open + 1..].split_first()?;
    Some(box_text(after_mark(first, '>')?, rest))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_recorded_screen_gives_its_reading() {
        let empty = include_str!("screens/empty.txt");
        let working = include_str!("screens/working.txt");
        let permission = include_str!("screens/permission.txt");
        let trust = include_str!("screens/trust.txt");
        let draft = |text: &str, pasted| InputBox::Draft {
            text: text.into(),
            pasted,
        };
        let dialog = |why: &str| InputBox::Dialog(why.into());
        let placeholder = "> Auto mode: edits & safe commands auto-approved (shift+tab to cycle)";
        let status = "\n  /srv/watch/lamps  issue-12  esc to cancel nothing";
        let quoted = format!("{trust}\n{permission}");
        for (name, screen, read) in [
            ("placeholder", empty.to_string(), InputBox::Empty),
            (
                "bare mark",
                empty.replace(placeholder, ">"),
                InputBox::Empty,
            ),
            (
                "status line under the footer",
                format!("{empty}{status}"),
                InputBox::Empty,
            ),
            (
                "reply that quotes the dialogs",
                format!("{quoted}\n{empty}"),
                InputBox::Empty,
            ),
            (
                "draft",
                include_str!("screens/draft.txt").into(),
                draft("lamp", false),
            ),
            (
                "pasted",
                include_str!("screens/pasted.txt").into(),
                draft("[Pasted text #1 +121 lines]", true),
            ),
            ("working", working.into(), InputBox::Working),
            (
                "working below quoted dialogs",
                format!("{quoted}\n{working}{status}"),
                InputBox::Working,
            ),
            (
                "permission",
                permission.into(),
                dialog("a permission dialog is open"),
            ),
            ("trust", trust.into(), dialog("a trust dialog is open")),
            (
                "trust above a status line",
                format!("{trust}{status}"),
                dialog("a trust dialog is open"),
            ),
            (
                "first run",
                include_str!("screens/first-run.txt").into(),
                dialog("a setup dialog is open"),
            ),
            (
                "another dialog",
                format!("{empty}\n  ↑/↓ Navigate · enter Select"),
                dialog("a dialog is open"),
            ),
            ("shell", "$ ls\nrota.txt\n$".into(), InputBox::Unrecognised),
        ] {
            assert_eq!(input_box(&screen), read, "{name}");
        }
    }
}
