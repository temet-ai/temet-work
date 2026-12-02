//! What Claude Code's input box shows, from its screen's text: its check
//! for the runner part, before and after the daemon types into an agent
//! ([`::harness::Harness::input_check`]).
//!
//! Claude Code draws its input box between two rules of `─`, with `❯` (or
//! `>` inside an older framed box) at the start of its first line, and a
//! line or two of status under it. A dialog takes the box's place, so it
//! counts only when the bottom of the screen shows no box: one quoted higher
//! up in the conversation does not.

use ::harness::input::{
    InputBox, after_mark, bottom, box_text, is_rule, lines, shows_all, shows_any,
};

/// The prompt marks at the start of the box's first line.
const MARKS: [char; 2] = ['❯', '>'];

/// How many lines of status may follow the box's lower rule.
const UNDER: usize = 4;

/// Words of the dialog that asks to trust a folder.
const TRUST: [&str; 3] = [
    "trust this folder",
    "do you trust the files in this folder",
    "do you trust the contents of this directory",
];

/// The footers of a dialog that offers a choice.
const CHOICE: [&str; 3] = ["enter to select", "enter to confirm", "esc to cancel"];

/// The badge Claude Code shows in the box for pasted text.
const PASTED: &str = "[Pasted text";

/// What the input box on `screen` shows.
pub fn input_box(screen: &str) -> InputBox {
    let all = lines(screen);
    if let Some(text) = boxed(&all) {
        return if text.is_empty() || placeholder(&text) {
            InputBox::Empty
        } else {
            InputBox::Draft {
                pasted: text.contains(PASTED),
                text,
            }
        };
    }
    let bottom = bottom(&all);
    if shows_any(bottom, &TRUST) {
        InputBox::Dialog("a trust dialog is open".into())
    } else if shows_all(bottom, &["update available"])
        && shows_any(bottom, &["update now", "skip until next version"])
    {
        InputBox::Dialog("an update dialog is open".into())
    } else if shows_any(bottom, &CHOICE) {
        InputBox::Dialog("a dialog is open".into())
    } else {
        InputBox::Unrecognised
    }
}

/// The text of the box at the bottom of `lines`: the lines between its last
/// two rules, when at most [`UNDER`] lines follow the lower one and the first
/// line between them starts with a prompt mark. A box so tall that its upper
/// rule is above the screen, as when an interrupt put a long brief back, is
/// the lines above the one rule there is, unless a dialog's words are under
/// it. `None` when no such box is there, as while a dialog shows.
fn boxed(lines: &[&str]) -> Option<String> {
    let rules: Vec<usize> = (0..lines.len()).filter(|&i| is_rule(lines[i])).collect();
    let close = *rules.last()?;
    if lines.len() - 1 - close > UNDER {
        return None;
    }
    let Some(open) = rules.len().checked_sub(2).map(|i| rules[i]) else {
        let shown = &lines[..close];
        let dialog = shows_any(bottom(lines), &TRUST) || shows_any(bottom(lines), &CHOICE);
        return (!shown.is_empty() && !dialog).then(|| box_text(shown[0], &shown[1..]));
    };
    if open + 1 >= close {
        return None;
    }
    let first = MARKS.iter().find_map(|m| after_mark(lines[open + 1], *m))?;
    Some(box_text(first, &lines[open + 2..close]))
}

/// Whether `text` is the placeholder Claude Code shows in an empty box,
/// `Try "…"`.
fn placeholder(text: &str) -> bool {
    text.starts_with("Try \"") && text.ends_with('"')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(text: &str, pasted: bool) -> InputBox {
        InputBox::Draft {
            text: text.into(),
            pasted,
        }
    }

    #[test]
    fn an_empty_box_is_empty() {
        assert_eq!(
            input_box(include_str!("screens/empty.txt")),
            InputBox::Empty
        );
    }

    #[test]
    fn a_box_with_its_placeholder_is_empty() {
        assert_eq!(
            input_box(include_str!("screens/placeholder.txt")),
            InputBox::Empty
        );
    }

    #[test]
    fn text_typed_and_not_sent_is_a_draft() {
        assert_eq!(
            input_box(include_str!("screens/draft.txt")),
            draft("check the clacks tower", false)
        );
    }

    #[test]
    fn a_prompt_put_back_by_an_interrupt_is_a_draft() {
        let InputBox::Draft { text, pasted } = input_box(include_str!("screens/interrupted.txt"))
        else {
            panic!("not a draft");
        };
        assert!(
            text.contains("Write a long essay about the history"),
            "{text}"
        );
        assert!(!pasted);
    }

    #[test]
    fn pasted_text_left_in_the_box_is_a_pasted_draft() {
        assert_eq!(
            input_box(include_str!("screens/pasted.txt")),
            draft("[Pasted text #1 +14 lines]", true)
        );
    }

    #[test]
    fn the_trust_dialog_is_a_dialog() {
        assert_eq!(
            input_box(include_str!("screens/trust.txt")),
            InputBox::Dialog("a trust dialog is open".into())
        );
    }

    #[test]
    fn a_question_is_a_dialog() {
        assert_eq!(
            input_box(include_str!("screens/question.txt")),
            InputBox::Dialog("a dialog is open".into())
        );
    }

    #[test]
    fn a_dialog_quoted_above_the_box_is_no_dialog() {
        assert_eq!(
            input_box(include_str!("screens/quoted-dialog.txt")),
            InputBox::Empty
        );
    }

    #[test]
    fn a_box_taller_than_the_screen_is_a_draft() {
        // An interrupted brief fills the screen: its upper rule and prompt mark
        // are above the top.
        let rule = "─".repeat(80);
        let screen = format!(
            "  review round 2 of ankh-morpork/watch#12\n  the clock in the Watch House\n{rule}\n  \
             8a419993-5b3e-4b96-9475-6d841ce2ab9f   SV   $0.00\n  ⏵⏵ auto mode on (shift+tab to cycle)"
        );
        assert_eq!(
            input_box(&screen),
            draft(
                "review round 2 of ankh-morpork/watch#12 the clock in the Watch House",
                false
            )
        );
    }

    #[test]
    fn a_screen_with_no_box_and_no_dialog_is_unrecognised() {
        assert_eq!(input_box("$ ls\nrota.txt\n$"), InputBox::Unrecognised);
        assert_eq!(input_box(""), InputBox::Unrecognised);
    }
}
