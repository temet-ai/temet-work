//! Credential markers for the text of agents' events.

use crate::event::{Event, Verdict};
use crate::model::{AgentState, Check, Decision, Message, Note, Plan, Question};
use std::borrow::Cow;
use std::sync::LazyLock;

/// Prefix, minimum suffix length and marker, with more specific prefixes first.
static TOKENS: LazyLock<Vec<(&str, usize, &str)>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("credentials.json")).expect("credential patterns")
});

fn word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')
}

fn private_key(s: &str) -> Option<usize> {
    let head = s.strip_prefix("-----BEGIN ")?;
    let width = head
        .bytes()
        .take_while(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || *b == b' ')
        .count();
    let label = &head[..width];
    let rest = head[width..].strip_prefix("-----")?;
    if label != "PRIVATE KEY" && !label.ends_with(" PRIVATE KEY") {
        return None;
    }
    let end = format!("-----END {label}-----");
    Some(
        rest.find(&end)
            .map_or(s.len(), |i| s.len() - rest.len() + i + end.len()),
    )
}

fn token(word: &str) -> Option<&'static str> {
    if let Some(key) = word.strip_prefix("AKIA") {
        return (key.len() == 16
            && key
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()))
        .then_some("aws");
    }
    let &(prefix, min, kind) = TOKENS
        .iter()
        .find(|(prefix, _, _)| word.starts_with(prefix))?;
    (word.len() >= prefix.len() + min).then_some(kind)
}

/// The length and kind of the credential `s` starts with.
pub(crate) fn at_start(s: &str) -> Option<(usize, &'static str)> {
    let words = |from: usize, most: usize| {
        let rest = s.as_bytes()[from..].iter().take(most);
        rest.take_while(|b| word(**b)).count()
    };
    let head = words(0, 128);
    let kind = token(&s[..head])?;
    Some((head + words(head, usize::MAX), kind))
}

fn first(s: &str) -> Option<(usize, usize, &'static str)> {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'-'
            && let Some(len) = private_key(&s[i..])
        {
            return Some((i, i + len, "private-key"));
        }
        if matches!(bytes[i], b'g' | b's' | b'A' | b'x') && (i == 0 || !word(bytes[i - 1])) {
            let len = bytes[i..].iter().take_while(|b| word(**b)).count();
            if let Some(kind) = token(&s[i..i + len]) {
                return Some((i, i + len, kind));
            }
        }
        i += 1;
    }
    None
}

/// Leaves text without a credential shape borrowed.
pub fn text(mut s: &str) -> Cow<'_, str> {
    let mut out = String::new();
    while let Some((start, end, kind)) = first(s) {
        out.push_str(&s[..start]);
        out.push_str("[redacted:");
        out.push_str(kind);
        out.push(']');
        s = &s[end..];
    }
    if out.is_empty() {
        return Cow::Borrowed(s);
    }
    out.push_str(s);
    Cow::Owned(out)
}

macro_rules! fields {
    ($event:expr, $visit:ident) => {
        match $event {
            Event::NoteWritten {
                note: Note { text, .. },
            }
            | Event::MessageSent {
                message: Message { text, .. },
            }
            | Event::AgentChanged {
                state:
                    AgentState::Working { doing: text }
                    | AgentState::Blocked { reason: text }
                    | AgentState::Errored { line: text, .. },
                ..
            }
            | Event::DecisionOverturned { reason: text, .. }
            | Event::DiscussionFailed { why: text, .. }
            | Event::AgentNotStarted { why: text, .. }
            | Event::SessionNotResumed { why: text, .. }
            | Event::MessageNotHeard { why: text, .. } => $visit(text),
            Event::ReviewFinished {
                verdict: Verdict::Block { points },
                ..
            }
            | Event::SeatReviewRecorded {
                verdict: Verdict::Block { points },
                ..
            }
            | Event::PullRequestReady {
                replies: points, ..
            } => {
                for point in points {
                    $visit(point);
                }
            }
            Event::QuestionAsked {
                question: Question { text, options, .. },
                ..
            } => {
                $visit(text);
                for option in options {
                    $visit(option);
                }
            }
            Event::DecisionMade {
                decision:
                    Decision {
                        question,
                        options,
                        reason,
                        overturn_reason,
                        ..
                    },
            } => {
                $visit(question);
                for option in options {
                    $visit(option);
                }
                $visit(reason);
                $visit(overturn_reason);
            }
            Event::FindingProgress {
                closing:
                    crate::finding::Closing {
                        problem: Some(text),
                        ..
                    },
                ..
            } => $visit(text),
            Event::PlanWritten {
                plan: Plan {
                    checks, finding, ..
                },
                ..
            } => {
                if let Some(finding) = finding {
                    $visit(finding);
                }
                for Check {
                    done_when,
                    proven_by,
                    ..
                } in checks
                {
                    $visit(done_when);
                    $visit(proven_by);
                }
            }
            _ => {}
        }
    };
}

/// Scrubs an owned event before the host parks or logs it.
pub(crate) fn in_place(e: &mut Event) {
    let replace = |s: &mut String| {
        if let Cow::Owned(clean) = text(s) {
            *s = clean;
        }
    };
    fields!(e, replace);
}

/// A replay can borrow every event except those whose text changes.
pub(crate) fn event(e: &Event) -> Cow<'_, Event> {
    let mut dirty = false;
    let mut inspect = |s: &String| dirty = dirty || first(s).is_some();
    fields!(e, inspect);
    if !dirty {
        return Cow::Borrowed(e);
    }
    let mut copy = e.clone();
    in_place(&mut copy);
    Cow::Owned(copy)
}

#[cfg(test)]
pub(crate) static EXAMPLES: LazyLock<std::collections::BTreeMap<&str, &str>> =
    LazyLock::new(|| serde_json::from_str(include_str!("../tests/fixtures/redact.json")).unwrap());
