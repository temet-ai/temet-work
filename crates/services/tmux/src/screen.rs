//! Tells, from the visible screen of an agent's terminal, whether it is at a
//! prompt, in a turn, or between turns, from markers in the bottom [`BOTTOM`] lines.
//! A screen with none of them is [`Classified::Unknown`].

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
const PROMPTS: [(&str, &str); 16] = [
    ("enter to select", "question"),
    ("enter to confirm", "permission"),
    ("permission required", "permission"),
    ("trust this folder?", "trust"),
    ("do you trust the files in this folder", "trust"),
    ("yes, i trust this folder", "trust"),
    ("do you want to proceed?", "permission"),
    ("do you want to make this edit", "permission"),
    ("do you want to create", "permission"),
    ("esc to cancel · tab to amend", "permission"),
    ("would you like to run the following command", "permission"),
    ("press enter to confirm or esc to cancel", "permission"),
    ("enter continue · esc skip", "question"),
    ("allow once", "permission"),
    ("requesting permission for:", "permission"),
    ("do you trust the contents of this project", "trust"),
];

/// Markers of a turn: Claude Code and Codex show "esc to interrupt" while
/// they work, Gemini CLI "(esc to cancel, 4s)", opencode "esc interrupt".
const TURNS: [&str; 3] = ["esc to interrupt", "(esc to cancel,", "esc interrupt"];

/// Whether `line` is the footer agy shows in a turn: "esc to cancel" at the start
/// of the line, then its end or at least two spaces.
fn turn_footer(line: &str) -> bool {
    line.strip_prefix("esc to cancel")
        .is_some_and(|rest| rest.is_empty() || rest.starts_with("  "))
}

/// Whether `line` is an idle input line: Claude Code's `❯`, Codex's `›` with
/// its "? for shortcuts", Gemini CLI's "type your message".
fn idle_line(line: &str) -> bool {
    let t = line.trim();
    t == "❯"
        || t.starts_with("❯ ")
        || t == "›"
        || t.starts_with("› ")
        || matches!(
            t,
            "┃ ask anything, / for commands, @ for context…"
                | "┃ ask anything, / for commands, @ for context..."
                | "| ask anything, / for commands, @ for context…"
                | "| ask anything, / for commands, @ for context..."
        )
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
    if bottom
        .iter()
        .any(|l| turn_footer(l) || TURNS.iter().any(|m| l.contains(m)))
    {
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
    fn agy_working_idle_and_at_its_prompts() {
        assert_eq!(classify(&recorded("agy-working.txt")), Classified::Turn);
        assert_eq!(classify(&recorded("agy-idle.txt")), Classified::Idle);
        assert_eq!(
            classify(&recorded("agy-permission.txt")),
            prompt("permission")
        );
        assert_eq!(classify(&recorded("agy-trust.txt")), prompt("trust"));
    }

    #[test]
    fn claude_codes_folder_trust_question_is_a_trust_prompt() {
        let screen = " Do you trust the files in this folder?\n\n ❯ 1. Yes, I trust this folder\n   2. No, exit\n";
        assert_eq!(classify(screen), prompt("trust"));
    }

    #[test]
    fn startup_recognises_empty_runtime_composers() {
        let mini = recorded("mini-idle.txt");
        for screen in [
            "┃ Ask anything, / for commands, @ for context…",
            "┃ Ask anything, / for commands, @ for context...",
            "| Ask anything, / for commands, @ for context…",
            "| Ask anything, / for commands, @ for context...",
            "│ > Type your message or @path/to/file │",
            "›",
            "❯",
        ] {
            assert_eq!(classify(screen), Classified::Idle, "{screen}");
        }
        for overlay in [
            "Do you trust the files in this folder?",
            "Do you trust the contents of this project?",
            "Permission required",
            "Allow once",
            "Enter to select",
        ] {
            assert!(
                matches!(
                    classify(&format!("{mini}\n{overlay}")),
                    Classified::Prompt(_)
                ),
                "{overlay}"
            );
        }
        assert_eq!(classify("┃ Vimes"), Classified::Unknown);
        for screen in [
            "",
            "vimes@watch:~/src/watch$ ",
            "contract-line-1\ncontract-line-1\n",
            " ▐▛███▛█   Claude Code v2.1.334\n▝▜██████▀  Haiku 5.5\n",
            "  Esc to cancel",
            "Esc to cancel · lamp",
            "lamp · Esc to cancel",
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
