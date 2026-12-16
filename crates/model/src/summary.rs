//! Tracker input, pending issue summaries and the shared rolling allowance.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::ids::IssueId;
use serde::{Deserialize, Serialize};

const HOUR: u64 = 3_600_000;
pub const START_WINDOW_MS: u64 = 30_000;
const CALL_WINDOW_MS: u64 = START_WINDOW_MS + 30_000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Body {
    pub hash: String,
    pub excerpt: String,
    pub observed_ms: u64,
}

/// `text` with the user and password of each web address masked.
fn without_logins(text: &str) -> std::borrow::Cow<'_, str> {
    static LOGIN: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"://(?:[^\s/?#:@]*:\S*|[^\s/?#]+)@").unwrap()
    });
    LOGIN.replace_all(text, "://[redacted:login]@")
}

pub fn bounded(text: &str, bytes: usize) -> String {
    let clean = crate::redact::text(text);
    clean[..clean.floor_char_boundary(bytes)].to_owned()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Input {
    pub fingerprint: String,
    pub changed_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Summary {
    pub line: String,
    pub sentences: Vec<String>,
    #[serde(default)]
    pub stages: BTreeMap<String, String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Failure {
    NotOffered,
    Timeout,
    Exit,
    Invalid,
    Lost,
}

impl Failure {
    pub fn reason(self) -> &'static str {
        match self {
            Self::NotOffered => "runtime does not offer one-shot prompts",
            Self::Timeout => "model timed out",
            Self::Exit => "model process failed",
            Self::Invalid => "invalid model response",
            Self::Lost => "call lost before completion",
        }
    }
}

/// A call that gave no answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failed {
    pub why: Failure,
    /// What its program wrote, as it wrote it.
    pub said: Option<String>,
    /// Whether it is known not to have reached the model.
    pub unsent: bool,
}

impl From<Failure> for Failed {
    fn from(why: Failure) -> Self {
        Self {
            why,
            said: None,
            unsent: false,
        }
    }
}

impl Failed {
    /// The text an event keeps: one masked line of at most 240 bytes, empty for an
    /// [`Failure::Exit`] that left none.
    pub fn kept(&self) -> Option<String> {
        let line = crate::transcript::first_line(self.said.as_deref().unwrap_or_default());
        let text = bounded(&without_logins(&line.replace('\t', " ")), 240);
        (self.why == Failure::Exit || !text.is_empty()).then_some(text)
    }
}

/// The line Problems shows for a failed call.
pub fn problem(issue: &IssueId, why: Failure, said: Option<&str>) -> String {
    match said {
        Some(said) if !said.is_empty() => format!("{issue} {}: {said}", why.reason()),
        _ => format!("{issue} {}", why.reason()),
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct History {
    pub attempted: BTreeSet<String>,
    pub latest: Option<Summary>,
    pub failure: Option<Failure>,
    /// What the call behind `failure` wrote; none on an [`Failure::Exit`] marks a row
    /// written before texts were kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub said: Option<String>,
    /// The fingerprint whose last call did not reach the model and may be tried again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unsent: Option<String>,
}

impl History {
    pub fn may_retry(&self, fingerprint: &str) -> bool {
        self.unsent.as_deref() == Some(fingerprint)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reservation {
    pub issue: IssueId,
    pub fingerprint: String,
    pub started_ms: u64,
    /// Whether this is the second call for the fingerprint.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub retry: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Budget {
    pub active: Option<Reservation>,
    charged: VecDeque<u64>,
}

impl Budget {
    pub fn deadline(&self, limit: usize, now: u64) -> Option<u64> {
        if let Some(call) = &self.active {
            return Some(call.started_ms.saturating_add(CALL_WINDOW_MS));
        }
        let index = self.charged.len().checked_sub(limit)?;
        self.charged
            .get(index)
            .map(|at| at.saturating_add(HOUR))
            .filter(|at| *at > now)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Summaries {
    pub bodies: BTreeMap<IssueId, Body>,
    pub inputs: BTreeMap<IssueId, Input>,
    pub history: BTreeMap<IssueId, History>,
    pub budget: Budget,
    pub pending: BTreeSet<(u64, IssueId)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub reservation: Reservation,
    pub runtime: String,
    pub model: String,
    pub prompt: String,
    pub stages: Vec<String>,
}

fn valid_line(text: &str, bytes: usize) -> bool {
    !text.trim().is_empty()
        && text.len() <= bytes
        && !text.contains(char::is_control)
        && crate::redact::text(text) == text
}

impl Request {
    pub fn parse(&self, text: &str) -> Result<Summary, Failure> {
        if text.len() > 32 * 1024 {
            return Err(Failure::Invalid);
        }
        let answer: Summary = serde_json::from_str(text).map_err(|_| Failure::Invalid)?;
        if valid_line(&answer.line, 160)
            && (2..=4).contains(&answer.sentences.len())
            && answer.sentences.iter().all(|s| valid_line(s, 512))
            && answer.stages.len() == self.stages.len()
            && self
                .stages
                .iter()
                .all(|s| answer.stages.get(s).is_some_and(|v| valid_line(v, 240)))
        {
            Ok(answer)
        } else {
            Err(Failure::Invalid)
        }
    }
}

impl Summaries {
    pub fn current(&self, r: &Reservation) -> bool {
        self.inputs
            .get(&r.issue)
            .is_some_and(|i| i.fingerprint == r.fingerprint)
    }

    pub fn remove_pending(&mut self, id: &IssueId) {
        if let Some(input) = self.inputs.get(id) {
            self.pending.remove(&(input.changed_ms, id.clone()));
        }
    }

    pub fn enqueue(&mut self, id: &IssueId) {
        if let Some(input) = self.inputs.get(id)
            && !self
                .history
                .get(id)
                .is_some_and(|h| h.attempted.contains(&input.fingerprint))
        {
            self.pending.insert((input.changed_ms, id.clone()));
        }
    }

    pub fn reserve(&mut self, r: &Reservation) {
        if self.budget.active.is_some() {
            return;
        }
        let history = self.history.entry(r.issue.clone()).or_default();
        let again = r.retry && history.may_retry(&r.fingerprint);
        if !history.attempted.insert(r.fingerprint.clone()) && !again {
            return;
        }
        history.unsent = None;
        if self.current(r) {
            self.remove_pending(&r.issue);
        }
        self.budget.active = Some(r.clone());
    }

    pub fn settle(
        &mut self,
        at: u64,
        r: &Reservation,
        result: &Option<Result<Summary, Failure>>,
        said: &Option<String>,
        unsent: bool,
    ) {
        if self.budget.active.as_ref() != Some(r) {
            return;
        }
        self.budget.active = None;
        let charges = &mut self.budget.charged;
        let at = at
            .max(r.started_ms)
            .max(charges.back().copied().unwrap_or_default());
        while charges
            .front()
            .is_some_and(|t| t.saturating_add(HOUR) <= at)
        {
            charges.pop_front();
        }
        charges.push_back(at);
        let history = self.history.entry(r.issue.clone()).or_default();
        match result {
            Some(Ok(value)) => {
                history.latest = Some(value.clone());
                history.failure = None;
                history.said = None;
            }
            Some(Err(why)) => {
                history.failure = Some(*why);
                history.said.clone_from(said);
                history.unsent = (unsent && !r.retry).then(|| r.fingerprint.clone());
            }
            None => {}
        }
    }
}
