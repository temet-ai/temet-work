//! What Codex's input box shows, from its screen's text: its check for the
//! runner part, before and after the daemon types into an agent
//! ([`::harness::Harness::input_check`]).
//!
//! Codex draws its input box as a line that starts with `›`, with a line or
//! two of status under it and no rules. A dialog that offers a choice marks
//! its first option with the same `›`, followed by the option's number, so a
//! numbered line under the mark, with a dialog's words, is a dialog. The
//! conversation's earlier prompts also start with `›`: the box is the last
//! such line.

use ::harness::input::{InputBox, after_mark, bottom, lines, shows_any};

/// The prompt mark at the start of the box's line.
const MARK: char = '›';

/// The placeholders Codex shows in an empty box. `Ask Codex to do anything`
/// was recorded from codex-cli 0.172.0; the others are the ones its TUI picks
/// from for a new session, which were not seen on this machine.
const PLACEHOLDERS: [&str; 9] = [
    "Ask Codex to do anything",
    "Explain this codebase",
    "Summarize recent commits",
    "Implement {feature}",
    "Find and fix a bug in @filename",
    "Write tests for @filename",
    "Improve documentation in @filename",
    "Run /review on my current changes",
    "Use /skills to list available skills",
];

/// Words of the dialog that asks to trust a folder.
const TRUST: [&str; 2] = [
    "do you trust the contents of this directory",
    "trust this folder",
];

/// Words of the dialog that offers an update.
const UPDATE: [&str; 3] = ["update available", "update now", "skip until next version"];

/// The footers of a dialog that offers a choice.
const CHOICE: [&str; 4] = [
    "enter to select",
    "enter to confirm",
    "press enter to continue",
    "enter continue",
];

/// The badge Codex shows in the box for pasted text.
const PASTED: &str = "[Pasted Content";

/// What the input box on `screen` shows.
pub fn input_box(screen: &str) -> InputBox {
    let all = lines(screen);
    let bottom = bottom(&all);
    let boxed = bottom
        .iter()
        .rposition(|l| after_mark(l, MARK).is_some())
        .map(|at| (at, after_mark(bottom[at], MARK).unwrap_or_default()));
    match boxed {
        Some((at, text)) if !(option(text) && bottom[at + 1..].iter().any(|l| option(l))) => {
            if text.is_empty() || PLACEHOLDERS.contains(&text) {
                InputBox::Empty
            } else {
                InputBox::Draft {
                    pasted: text.contains(PASTED),
                    text: text.to_string(),
                }
            }
        }
        _ => dialog(bottom),
    }
}

/// What a screen with no input box at its bottom shows: a dialog, by its
/// words, or nothing the check knows.
fn dialog(bottom: &[&str]) -> InputBox {
    if shows_any(bottom, &TRUST) {
        InputBox::Dialog("a trust dialog is open".into())
    } else if shows_any(bottom, &UPDATE) {
        InputBox::Dialog("an update dialog is open".into())
    } else if shows_any(bottom, &CHOICE) {
        InputBox::Dialog("a dialog is open".into())
    } else {
        InputBox::Unrecognised
    }
}

/// Whether `line` starts with an option's number, as `2. Skip` does.
fn option(line: &str) -> bool {
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    digits > 0 && line[digits..].starts_with(". ")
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
    fn a_box_with_its_placeholder_is_empty() {
        assert_eq!(
            input_box(include_str!("screens/placeholder.txt")),
            InputBox::Empty
        );
    }

    #[test]
    fn an_empty_box_is_empty() {
        assert_eq!(
            input_box(
                "› Ask Codex to do anything\n\n  GPT-6-Astra xhigh · /home/vimes/src/pseudopolis"
            ),
            InputBox::Empty
        );
        assert_eq!(input_box("›\n  ? for shortcuts"), InputBox::Empty);
    }

    #[test]
    fn text_typed_and_not_sent_is_a_draft() {
        assert_eq!(
            input_box(include_str!("screens/draft.txt")),
            draft("check the clacks tower", false)
        );
    }

    #[test]
    fn pasted_text_left_in_the_box_is_a_pasted_draft() {
        assert_eq!(
            input_box(include_str!("screens/pasted.txt")),
            draft("[Pasted Content 1532 chars]", true)
        );
    }

    #[test]
    fn the_update_dialog_is_a_dialog() {
        assert_eq!(
            input_box(include_str!("screens/update.txt")),
            InputBox::Dialog("an update dialog is open".into())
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
        let screen = "  Which tower of the clacks should I check first?\n\n› 1. Tump Tower\n  2. Ankh Tower\n\n  enter to select · esc to cancel";
        assert_eq!(
            input_box(screen),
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
    fn a_draft_that_starts_with_a_number_is_a_draft() {
        assert_eq!(
            input_box("› 1. Mend the clock\n  GPT-6-Astra xhigh · /home/vimes/src/pseudopolis"),
            draft("1. Mend the clock", false)
        );
    }

    #[test]
    fn a_screen_with_no_box_and_no_dialog_is_unrecognised() {
        assert_eq!(input_box("$ ls\nrota.txt\n$"), InputBox::Unrecognised);
    }
}
