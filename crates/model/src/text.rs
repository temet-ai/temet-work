//! The loop's state as plain text, for the command line, for agents and for
//! tests: one section per kind of object, one line per object.

use crate::model::{AgentState, Issue, PointState, Review, Stage};
use std::fmt::Write;

/// A stage in a word or two.
pub fn stage(stage: Stage) -> String {
    match stage {
        Stage::New => "new".into(),
        Stage::Refining => "refining".into(),
        Stage::Ready => "ready".into(),
        Stage::Working => "working".into(),
        Stage::InReview { round } => format!("in review, round {round}"),
        Stage::Fixing { round } => format!("fixing, round {round}"),
        Stage::Arbitration { round } => format!("with the arbiter after round {round}"),
        Stage::Merging => "merging".into(),
        Stage::Done => "done".into(),
    }
}

/// An agent's state in a few words.
pub fn agent_state(state: &AgentState) -> String {
    match state {
        AgentState::Working { doing } if doing.is_empty() => "working".into(),
        AgentState::Working { doing } => format!("working: {doing}"),
        AgentState::Idle => "idle".into(),
        AgentState::Blocked { reason } => format!("blocked: {reason}"),
        AgentState::Errored { line, .. } if line.is_empty() => "error".into(),
        AgentState::Errored { line, .. } => format!("error: {line}"),
        AgentState::Ended => "ended".into(),
        AgentState::Unknown => "unknown".into(),
    }
}

fn review_facts(
    size: Option<&[crate::tests_changed::ChangeSize]>,
    opened: Option<&[String]>,
    took_ms: Option<u64>,
) -> String {
    let size = size
        .map(|sizes| {
            sizes
                .iter()
                .map(|s| {
                    format!(
                        "{}: +{} -{} lines in {} files",
                        s.repo, s.added, s.removed, s.files
                    )
                })
                .collect::<Vec<_>>()
                .join("; ")
        })
        .unwrap_or_else(|| "unread".into());
    let opened = opened
        .map(|paths| {
            let listed = paths
                .iter()
                .take(5)
                .map(|p| clean(p))
                .collect::<Vec<_>>()
                .join(", ");
            if paths.is_empty() {
                "0".into()
            } else {
                let more = if paths.len() > 5 {
                    format!(", +{} more", paths.len() - 5)
                } else {
                    String::new()
                };
                format!("{} ({listed}{more})", paths.len())
            }
        })
        .unwrap_or_else(|| "unread".into());
    let took = took_ms
        .map(|ms| format!("{}m{}s", ms / 60_000, ms % 60_000 / 1000))
        .unwrap_or_else(|| "unread".into());
    format!("Change: {size}; files opened: {opened}; took: {took}")
}

/// One block of lines for each of `issue`'s finished review rounds: its verdict,
/// each point with the author's reply and what the next round made of it, whole
/// or with `pointer` cut as [`crate::fit::cut`] cuts it.
pub fn round_blocks(issue: &Issue, pointer: Option<&str>) -> Vec<String> {
    let said = |text: &str| match pointer {
        None => indented(text, 9),
        Some(pointer) => crate::fit::Item::new(text).printed(9, usize::MAX, pointer),
    };
    let block = |(at, r): (usize, &Review)| {
        let mut out = String::new();
        let verdict = if r.approve { "approved" } else { "blocked" };
        let _ = writeln!(out, "  Round {}: {verdict}", r.round);
        let _ = writeln!(
            out,
            "    {}",
            review_facts(r.size.as_deref(), r.opened.as_deref(), r.took_ms)
        );
        let next = issue.reviews.get(at + 1).filter(|n| n.round > 1);
        for (n, point) in r.points.iter().enumerate() {
            let reply = r.replies.get(n).map_or("none on record", String::as_str);
            let state = match (r.states.get(n), next) {
                (None, _) => "not on record".to_string(),
                (Some(_), None) => "not judged by a later round".into(),
                (Some(state), Some(next)) => {
                    let judged = match state {
                        PointState::Open => "kept open",
                        PointState::Resolved => "resolved",
                        PointState::Unknown => "marked with a word this build lacks",
                    };
                    let later = if next.round == r.round {
                        "the later "
                    } else {
                        ""
                    };
                    format!("{judged} by {later}round {}", next.round)
                }
            };
            let _ = writeln!(
                out,
                "    {}. {}\n       The author's reply: {}\n       State: {state}",
                n + 1,
                said(point),
                said(reply),
            );
        }
        out
    };
    issue.reviews.iter().enumerate().map(block).collect()
}

/// What is said after an issue's review rounds: for one with its arbiter whose
/// last block has no replies, where the author's answers are. Empty otherwise.
pub fn after_rounds(issue: &Issue) -> String {
    if matches!(issue.stage, Stage::Arbitration { .. })
        && let Some(last) = issue
            .reviews
            .last()
            .filter(|r| r.blocks() && r.replies.is_empty())
    {
        return format!(
            "  The points of round {} are the dispute: the author's answers to them are in the \
             issue's messages, not here.\n",
            last.round
        );
    }
    String::new()
}

/// `text` with each line after its first indented `by` spaces, so that none of
/// them reads as a line of the list it is printed in, and with the controls
/// [`clean`] drops dropped.
pub fn indented(text: &str, by: usize) -> String {
    lined(&clean(text), by)
}

/// `text`, which [`clean`] has cleaned, with each line after its first indented
/// `by` spaces.
pub(crate) fn lined(text: &str, by: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    lines.join(&format!("\n{:by$}", ""))
}

/// `text` with every control character (U+0000 to U+001F, DEL, U+0080 to U+009F) dropped but a
/// line feed and a tab, and every other line break (carriage return, NEL, U+2028, U+2029) made a
/// line feed.
pub fn clean(text: &str) -> String {
    cleaned(text).collect()
}

/// The characters of `text` as [`clean`] leaves them, one at a time.
pub(crate) fn cleaned(text: &str) -> impl Iterator<Item = char> + '_ {
    let mut chars = text.chars().peekable();
    std::iter::from_fn(move || {
        loop {
            match chars.next()? {
                '\r' if chars.peek() == Some(&'\n') => {}
                '\r' | '\u{85}' | '\u{2028}' | '\u{2029}' => return Some('\n'),
                c @ ('\n' | '\t') => return Some(c),
                c if c.is_control() => {}
                c => return Some(c),
            }
        }
    })
}

/// A bounded single line of useful event fields. Never serialize an event
/// whole: starts also contain authentication digests and private launch data.
pub fn event_detail(event: &crate::Event) -> String {
    use crate::Event;
    let session = |id: Option<&str>| id.map(|s| format!("; session {s}")).unwrap_or_default();
    let detail = match event {
        Event::ReviewMetered { meter, .. } if meter.requested => format!(
            "round {} verdict requested from {}",
            meter.round, meter.agent
        ),
        Event::ReviewMetered { meter, .. } => {
            format!("round {} request baseline for {}", meter.round, meter.agent)
        }
        Event::ReviewFinished {
            round,
            verdict,
            size,
            opened,
            took_ms,
            ..
        } => {
            let verdict = if matches!(verdict, crate::Verdict::Approve) {
                "approved"
            } else {
                "blocked"
            };
            format!(
                "round {round}: {verdict}; {}",
                review_facts(size.as_deref(), opened.as_deref(), *took_ms)
            )
        }
        Event::AgentStarted {
            agent,
            role,
            machine,
            session_id,
            ..
        } => format!(
            "{agent} ({}) on {machine}{}",
            role.name(),
            session(session_id.as_deref())
        ),
        Event::AgentChanged { agent, state, lost } => format!(
            "{agent}: {}{}",
            agent_state(state),
            if *lost { "; program lost" } else { "" }
        ),
        Event::AgentNotStarted { agent, why } => format!("{agent}: {why}"),
        Event::StoppedAfterReminders { agent }
        | Event::QuotaTurnRan { agent }
        | Event::AgentStoppedByPerson { agent }
        | Event::AgentResumeAsked { agent, .. } => agent.to_string(),
        Event::SessionResumed {
            agent,
            from,
            session_id,
        } => format!("{agent} from {from}; session {session_id}"),
        Event::SessionNotResumed { agent, from, why } => format!("{agent} from {from}: {why}"),
        Event::SessionForked { agent, warm } => format!("{agent} from warm session {warm}"),
        Event::SessionNotForked { agent, warm, why } => {
            format!("{agent} from warm session {warm}: {why}")
        }
        Event::SessionFound { agent, session_id } => format!("{agent}; session {session_id}"),
        Event::Continued { agent, due_ms } => format!("{agent}; due {due_ms}"),
        Event::NoteWritten { note } => format!(
            "{} {} by {}{}: {}",
            note.kind.name(),
            note.id,
            note.by
                .as_ref()
                .map(ToString::to_string)
                .unwrap_or_else(|| "person/client".into()),
            session(note.session.as_deref()),
            note.text
        ),
        Event::MessageSent { message } => format!(
            "message {} from {} to {}: {}",
            message.n,
            message.from,
            message.to.name(),
            message.text
        ),
        Event::MessageHeard {
            message,
            agent,
            resumed,
            ..
        } => format!(
            "message {message} reached {agent}{}",
            if *resumed { "; resumed" } else { "" }
        ),
        Event::MessageNotHeard { message, why, .. } => format!("message {message}: {why}"),
        Event::MergeRefused { reason, .. } => reason.clone(),
        Event::StepStarted { step }
        | Event::StepChanged { step }
        | Event::StepEnded { step }
        | Event::StepLost { step } => format!(
            "step {} {} on {}{}{}",
            step.step,
            step.stage,
            step.machine,
            session(step.session.as_deref()),
            step.result
                .as_ref()
                .map(|r| format!("; {r:?}"))
                .unwrap_or_default()
        ),
        Event::StepFeedback { step, feedback, .. } => format!(
            "step {step}: {:?}{}{}, {} corrections, {} verdicts, {} lessons{}",
            feedback.read,
            if feedback.judged { ", judged" } else { "" },
            feedback
                .why
                .as_ref()
                .map(|w| format!(" ({w})"))
                .unwrap_or_default(),
            feedback.corrections.len(),
            feedback.verdicts.len(),
            feedback.lessons.len(),
            feedback
                .arm
                .as_ref()
                .map(|a| format!(", arm {a}"))
                .unwrap_or_default()
        ),
        Event::StepOutcomeSent { step, sent, .. } => match &sent.failed {
            Some(why) => format!("step {step}: not sent: {why}"),
            None => format!("step {step}: sent"),
        },
        _ => String::new(),
    };
    let mut chars = detail.chars();
    let out: String = chars
        .by_ref()
        .take(600)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if chars.next().is_some() {
        format!("{out}…")
    } else {
        out
    }
}
