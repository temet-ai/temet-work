//! Tells, from the visible screen of an agent's terminal, whether it is at a
//! prompt, in a turn, or between turns. tmux reports none of this, so the
//! runner reads it from the screen, as herdr-core does.
//!
//! The markers come from screens of the real programs recorded in
//! `tests/screens/` (Claude Code 2.1, Codex 0.172), and are looked for in the
//! bottom [`BOTTOM`] lines that hold text, case-insensitively, in this order:
//! a prompt's marker, then a turn's, then an idle input line's. A screen with
//! none of them is [`Classified::Unknown`]: nothing is called a turn without a
//! turn's marker on screen, and nothing is typed into a screen the runner
//! does not know, since it may be a prompt it does not know.

/// What a screen shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Classified {
    /// Stopped at a prompt, of the kind named (`permission`, `trust`,
    /// `question`): typing would answer it.
    Prompt(String),
    /// In a turn.
    Turn,
    /// Between turns, at its input line.
    Idle,
    /// None of the markers.
    Unknown,
}

/// How many of the screen's last lines that hold text are read.
pub const BOTTOM: usize = 24;

/// Markers of a prompt, with its kind.
const PROMPTS: [(&str, &str); 10] = [
    // Codex asks whether to trust a new folder.
    ("trust this folder?", "trust"),
    // Claude Code asks the same.
    ("do you trust the files in this folder", "trust"),
    ("yes, i trust this folder", "trust"),
    // Claude Code asks before a tool runs.
    ("do you want to proceed?", "permission"),
    ("do you want to make this edit", "permission"),
    ("do you want to create", "permission"),
    ("esc to cancel · tab to amend", "permission"),
    // Codex asks before a command runs.
    ("would you like to run the following command", "permission"),
    ("press enter to confirm or esc to cancel", "permission"),
    // Codex offers an update before it starts.
    ("enter continue · esc skip", "question"),
];

/// Markers of a turn: Claude Code and Codex show "esc to interrupt" while
/// they work, Gemini CLI "(esc to cancel, 4s)", opencode "esc interrupt".
const TURNS: [&str; 3] = ["esc to interrupt", "(esc to cancel,", "esc interrupt"];

/// Whether `line` is an idle input line: Claude Code's `❯`, Codex's `›` with
/// its "? for shortcuts", Gemini CLI's "type your message".
fn idle_line(line: &str) -> bool {
    let t = line.trim();
    t == "❯"
        || t.starts_with("❯ ")
        || t.starts_with("› ")
        || t.contains("? for shortcuts")
        || t.contains("type your message")
}

/// What `screen` shows.
pub fn classify(screen: &str) -> Classified {
    let lines: Vec<String> = screen
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(str::to_lowercase)
        .collect();
    let bottom = &lines[lines.len().saturating_sub(BOTTOM)..];
    for (marker, kind) in PROMPTS {
        if bottom.iter().any(|l| l.contains(marker)) {
            return Classified::Prompt(kind.to_string());
        }
    }
    if bottom.iter().any(|l| TURNS.iter().any(|m| l.contains(m))) {
        return Classified::Turn;
    }
    if bottom.iter().any(|l| idle_line(l)) {
        return Classified::Idle;
    }
    Classified::Unknown
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recorded(name: &str) -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/screens")
            .join(name);
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    }

    fn prompt(kind: &str) -> Classified {
        Classified::Prompt(kind.into())
    }

    #[test]
    fn claude_code_working_idle_and_at_a_permission_prompt() {
        assert_eq!(classify(&recorded("claude-working.txt")), Classified::Turn);
        assert_eq!(classify(&recorded("claude-idle.txt")), Classified::Idle);
        assert_eq!(
            classify(&recorded("claude-permission.txt")),
            prompt("permission")
        );
    }

    #[test]
    fn codex_working_idle_and_at_its_prompts() {
        assert_eq!(classify(&recorded("codex-working.txt")), Classified::Turn);
        assert_eq!(classify(&recorded("codex-idle.txt")), Classified::Idle);
        assert_eq!(
            classify(&recorded("codex-permission.txt")),
            prompt("permission")
        );
        assert_eq!(classify(&recorded("codex-trust.txt")), prompt("trust"));
        assert_eq!(classify(&recorded("codex-update.txt")), prompt("question"));
    }

    #[test]
    fn claude_codes_folder_trust_question_is_a_trust_prompt() {
        let screen = " Do you trust the files in this folder?\n\n ❯ 1. Yes, I trust this folder\n   2. No, exit\n";
        assert_eq!(classify(screen), prompt("trust"));
    }

    #[test]
    fn a_screen_with_no_marker_is_unknown_never_a_turn() {
        for screen in [
            "",
            "vimes@watch:~/src/watch$ ",
            "contract-line-1\ncontract-line-1\n",
            // Half drawn: the banner is up, the input line not yet.
            " ▐▛███▛█   Claude Code v2.1.334\n▝▜██████▀  Haiku 5.5\n",
        ] {
            assert_eq!(classify(screen), Classified::Unknown, "{screen:?}");
        }
    }

    #[test]
    fn only_the_bottom_lines_are_read() {
        let mut screen = String::from("Do you want to proceed?\n");
        for n in 0..BOTTOM {
            screen.push_str(&format!("line {n}\n"));
        }
        screen.push_str("❯ \n");
        assert_eq!(classify(&screen), Classified::Idle);
    }
}
