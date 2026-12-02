//! The steps of one send to an agent, run as work away from the loop: read
//! the screen and ask the agent's runtime what its input box shows, type only
//! into an empty box, and after a send that did not start a turn, look again
//! and press Enter when the text is still in the box.
//!
//! Nothing here types the text a second time. Once the send has returned, no
//! step can end in an error, so the message never goes back to be sent
//! again: herdr-core's own advice is to read first, since a send that seemed
//! to fail may still have arrived.

use std::time::Duration;

use temet_work_core::launch::{InputBox, InputCheck};

use crate::{Delivery, Runner, RunnerError, TerminalId};

/// How many polls in a row may find an agent's box holding text or a dialog
/// before the agent is listed under Problems.
pub const HOLD_POLLS: u32 = 3;

/// How many more times Enter is pressed when the sent text stays in the box.
pub const ENTERS: usize = 2;

/// How much of the sent text, from its start, is looked for in the box.
const PIECE: usize = 24;

/// Why a send is held when the box holds text.
pub const HOLDS_TEXT: &str = "input box holds unsent text";

/// The pauses between the steps after a send that did not start a turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pauses {
    /// From the send to the first look at the box.
    pub observe: Duration,
    /// From each extra Enter to the look after it.
    pub after_enter: [Duration; ENTERS],
}

impl Default for Pauses {
    /// 220 ms before the first look, then 250 ms and 350 ms after each
    /// Enter, as starfane's delivery waits.
    fn default() -> Self {
        Self {
            observe: Duration::from_millis(220),
            after_enter: [Duration::from_millis(250), Duration::from_millis(350)],
        }
    }
}

impl Pauses {
    /// No pause at all, for tests.
    pub fn none() -> Self {
        Self {
            observe: Duration::ZERO,
            after_enter: [Duration::ZERO; ENTERS],
        }
    }
}

/// How one send ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum How {
    /// The text went in, or the steps could not tell otherwise.
    Went,
    /// Nothing was typed, for the reason given: the box holds text or a
    /// dialog is open.
    Held(String),
    /// The text was typed and is still in the box after [`ENTERS`] more
    /// presses of Enter. It is not typed again.
    Stuck,
}

/// What one send did, with a log line for each check and each Enter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Delivered {
    pub how: How,
    pub log: Vec<String>,
}

/// Sends `text` to `terminal` as [`Runner::send`] does with `only_if_idle`,
/// checking the box with `check` before and after. With no check, as for a
/// runtime that has none, it only sends. An error comes back only when
/// nothing was typed: from the screen read before the send when the terminal
/// is gone, or from the send itself.
pub(crate) fn deliver_one(
    runner: &dyn Runner,
    terminal: &TerminalId,
    text: &str,
    check: Option<InputCheck>,
    pauses: &Pauses,
) -> Result<Delivered, RunnerError> {
    let Some(check) = check else {
        runner.send(terminal, text, true)?;
        return Ok(Delivered {
            how: How::Went,
            log: Vec::new(),
        });
    };
    let mut log = Vec::new();
    let before = match runner.screen(terminal) {
        Ok(screen) => check.read(&screen),
        Err(e @ (RunnerError::Gone | RunnerError::Unknown(_))) => return Err(e),
        Err(e) => {
            log.push(format!(
                "could not read the screen before the send: {e}; sent without a check"
            ));
            InputBox::Unrecognised
        }
    };
    match before {
        InputBox::Draft { .. } => {
            return Ok(Delivered {
                how: How::Held(HOLDS_TEXT.into()),
                log,
            });
        }
        InputBox::Dialog(reason) => {
            return Ok(Delivered {
                how: How::Held(reason),
                log,
            });
        }
        InputBox::Empty => log.push("empty, sent".into()),
        InputBox::Unrecognised => log.push("not recognised, sent as it is".into()),
    }
    if runner.send(terminal, text, true)? == Delivery::Started {
        return Ok(Delivered {
            how: How::Went,
            log,
        });
    }
    // From here on the text has gone in: nothing ends in an error.
    std::thread::sleep(pauses.observe);
    let piece = piece(text);
    let mut seen_stuck = false;
    let mut presses = 0;
    loop {
        let stuck = match runner.screen(terminal) {
            Ok(screen) => stuck(&check.read(&screen), &piece),
            Err(e) => {
                let counted = if seen_stuck { "stuck" } else { "sent" };
                log.push(format!(
                    "could not read the screen after the send: {e}; counted {counted}"
                ));
                return Ok(Delivered {
                    how: if seen_stuck { How::Stuck } else { How::Went },
                    log,
                });
            }
        };
        if !stuck {
            if presses == 0 {
                log.push("no turn was reported, and the sent text is not in the box".into());
            } else {
                log.push(format!(
                    "the sent text left the box after Enter ({presses} of {ENTERS})"
                ));
            }
            return Ok(Delivered {
                how: How::Went,
                log,
            });
        }
        seen_stuck = true;
        if presses == ENTERS {
            log.push(format!(
                "the sent text is still in the box after {ENTERS} more Enter presses"
            ));
            return Ok(Delivered {
                how: How::Stuck,
                log,
            });
        }
        if let Err(e) = runner.enter(terminal) {
            log.push(format!(
                "the sent text is still in the box and Enter could not be pressed: {e}; counted stuck"
            ));
            return Ok(Delivered {
                how: How::Stuck,
                log,
            });
        }
        presses += 1;
        log.push(format!(
            "the sent text is still in the box, pressed Enter ({presses} of {ENTERS})"
        ));
        std::thread::sleep(pauses.after_enter[presses - 1]);
    }
}

/// `text` with each run of white space as one space, without its ends.
fn squeezed(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The start of the sent text that is looked for in the box.
fn piece(text: &str) -> String {
    squeezed(text).chars().take(PIECE).collect()
}

/// Whether `shown` holds the sent text: pasted text, or a draft that holds
/// `piece`. The box was empty or not recognised before the send, so the piece
/// was not in it then.
fn stuck(shown: &InputBox, piece: &str) -> bool {
    match shown {
        InputBox::Draft { pasted: true, .. } => true,
        InputBox::Draft { text, .. } => !piece.is_empty() && squeezed(text).contains(piece),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_piece_is_the_start_of_the_text_with_its_white_space_squeezed() {
        assert_eq!(
            piece("  Review round 2 of\nwatch#12:   the clock"),
            "Review round 2 of watch#"
        );
    }

    #[test]
    fn a_draft_holding_the_piece_or_a_paste_is_stuck() {
        let draft = |text: &str, pasted| InputBox::Draft {
            text: text.into(),
            pasted,
        };
        let piece = piece("Mend the clock in the Watch House");
        assert!(stuck(
            &draft("Mend the clock in the Watch House", false),
            &piece
        ));
        assert!(stuck(&draft("[Pasted text #1 +3 lines]", true), &piece));
        assert!(!stuck(&draft("something else", false), &piece));
        assert!(!stuck(&InputBox::Empty, &piece));
        assert!(!stuck(&InputBox::Unrecognised, &piece));
    }
}
