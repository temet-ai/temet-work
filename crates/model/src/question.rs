//! Questions an agent puts to the arbiter (`temet-work arbitrate`) and the arbiter's
//! rulings on them (`temet-work rule --question`). A question is a record on its
//! issue; while one is open the issue needs an arbiter.

use crate::ids::{AgentId, IssueId};
use crate::model::Role;

/// The most text a question may hold, so an arbiter's brief holds every open one whole.
pub const QUESTION_BYTES: usize = 8 * 1024;

/// What a ruling on a question offers a person who overturns it.
pub const RULED_OPTIONS: [&str; 2] = ["as ruled", "not as ruled"];

/// The most of an agent's last reply a stalled agent's question carries.
const REPLY_BYTES: usize = 4 * 1024;

/// The lines of a terminal's screen that a stalled agent's question carries.
const REPLY_LINES: usize = 60;

/// The question the runner raises for `agent`, the `role` of an issue that has not moved since
/// its last reminder: the tail of its terminal's screen, which holds its last reply, without
/// control characters.
pub fn stalled_text(role: Role, agent: &AgentId, issue: &IssueId, screen: &str) -> String {
    let lines: Vec<&str> = screen
        .lines()
        .map(str::trim_end)
        .filter(|l| !l.trim().is_empty())
        .collect();
    let tail = lines[lines.len().saturating_sub(REPLY_LINES)..].join("\n");
    let tail: String = tail
        .chars()
        .filter(|c| *c == '\n' || *c == '\t' || !c.is_control())
        .collect();
    let mut from = tail.len().saturating_sub(REPLY_BYTES);
    while !tail.is_char_boundary(from) {
        from += 1;
    }
    format!(
        "The {role} {agent} of {issue} has not moved it since its last reminder: no commit, note, \
         message or decision. It was reminded and answered with nothing the loop can see, so it \
         may be blocked on a decision it may not make. The end of its terminal, which holds its \
         last reply, reads:\n---\n{}\n---\nDecide what it should do to go on, or whether it \
         should stop and be replaced.",
        &tail[from..],
        role = role.name(),
    )
}
