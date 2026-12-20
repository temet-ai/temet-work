//! What the milestone list keeps and how it picks what to show, without a window: the records it
//! reads and writes at the daemon (TemeT's `order` and `view` kinds), the status an issue is
//! listed under, what a search matches, and which rows are built.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use serde_json::{Value, json};
use temet_work_view::Command;
use temet_work_view::ids::ProjectId;
use temet_work_view::records::Record;

/// The kind of the records that keep an order: key `milestones`, and `issues/ID` per milestone.
pub const ORDER: &str = "order";
/// The kind of the records that keep folds and hidden statuses.
pub const VIEW: &str = "view";
/// The key of the order of the milestones.
pub const MILESTONES: &str = "milestones";
/// The key of the hidden statuses: the names of the statuses the list leaves out.
pub const HIDDEN: &str = "status/hidden";

/// What an issue is listed under in the status filter.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum IssueStatus {
    /// All projects lists it as needing a person, or a decision of it waits for one.
    NeedsYou,
    /// An agent works on it.
    Busy,
    /// No agent works on it and its next stage can start.
    Between,
    /// It waits for another issue.
    Waits,
    /// It is new or ready, and nothing waits for it.
    NotStarted,
    /// It closed this week.
    Done,
}

impl IssueStatus {
    /// Every status, in the order the status panel lists them.
    pub const ALL: [IssueStatus; 6] = [
        Self::NeedsYou,
        Self::Busy,
        Self::Between,
        Self::Waits,
        Self::NotStarted,
        Self::Done,
    ];

    /// The name a record keeps it under.
    pub fn name(self) -> &'static str {
        match self {
            Self::NeedsYou => "needs_you",
            Self::Busy => "busy",
            Self::Between => "between",
            Self::Waits => "waits",
            Self::NotStarted => "not_started",
            Self::Done => "done",
        }
    }

    /// What the status panel calls it.
    pub fn label(self) -> &'static str {
        match self {
            Self::NeedsYou => "Needs you",
            Self::Busy => "Busy",
            Self::Between => "Between stages",
            Self::Waits => "Waits for an issue",
            Self::NotStarted => "Not started",
            Self::Done => "Done",
        }
    }

    /// The status a record's name says.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.name() == name)
    }
}

/// What decides an issue's status.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StatusFacts {
    /// A decision of it waits for a person, or an agent on it is blocked or failed.
    pub needs_you: bool,
    /// A live agent works on it.
    pub agent: bool,
    /// It names an issue it waits for, or an open one it depends on.
    pub waits: bool,
    /// Its stage is new or ready.
    pub not_started: bool,
}

/// The status an issue is listed under: the first of Needs you, Busy, Waits for an issue, Not
/// started that fits, else Between stages.
pub fn status_of(f: StatusFacts) -> IssueStatus {
    if f.needs_you {
        IssueStatus::NeedsYou
    } else if f.agent {
        IssueStatus::Busy
    } else if f.waits {
        IssueStatus::Waits
    } else if f.not_started {
        IssueStatus::NotStarted
    } else {
        IssueStatus::Between
    }
}

/// The id a record keeps a milestone under: its number when the repository state gave one, else
/// its title with each character outside `A-Za-z0-9._-` as `_`; `none` for no milestone.
pub fn record_id(title: &str, number: Option<u64>) -> String {
    if let Some(n) = number {
        return n.to_string();
    }
    if title.is_empty() {
        return "none".into();
    }
    title
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "._-".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// The number at the end of an issue's key, such as 12 for `ankh-morpork/watch#12`.
pub fn number_of(key: &str) -> Option<u64> {
    key.rsplit_once('#')?.1.parse().ok()
}

/// Whether the search `query` matches an issue: a word of digits, with or without `#`, matches
/// the issue's number only; any other text matches its title, whatever the case.
pub fn matches(query: &str, key: &str, title: &str) -> bool {
    let query = query.trim();
    if query.is_empty() {
        return true;
    }
    let digits = query.strip_prefix('#').unwrap_or(query);
    if !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) {
        return number_of(key).is_some() && number_of(key) == digits.parse().ok();
    }
    title.to_lowercase().contains(&query.to_lowercase())
}

/// The rows to build of `count` rows that are `row_h` tall and start `rows_top` below the top of
/// the viewport (negative once scrolled past it): those that meet the viewport, which is
/// `viewport_h` tall, and half a viewport on each side of it.
pub fn rows_in_reach(rows_top: f32, row_h: f32, count: usize, viewport_h: f32) -> Range<usize> {
    if count == 0 || row_h <= 0. {
        return 0..0;
    }
    let from = ((-viewport_h / 2. - rows_top) / row_h).floor().max(0.) as usize;
    let to = ((viewport_h * 1.5 - rows_top) / row_h).ceil().max(0.) as usize;
    let from = from.min(count);
    from..to.clamp(from, count)
}

/// `items` with those whose id is in `stored` first, in the stored order, then the rest in their
/// own order; a stored id nothing has is skipped.
pub fn order_apply<T: Clone>(items: &[T], id: impl Fn(&T) -> String, stored: &[String]) -> Vec<T> {
    let mut out: Vec<T> = Vec::with_capacity(items.len());
    let mut left: Vec<Option<&T>> = items.iter().map(Some).collect();
    for want in stored {
        if let Some(slot) = left
            .iter_mut()
            .find(|slot| slot.is_some_and(|item| &id(item) == want))
        {
            out.extend(slot.take().cloned());
        }
    }
    out.extend(left.into_iter().flatten().cloned());
    out
}

/// `ids` with `moved` taken out and put before `before`, or last for none; the ids as they are
/// when `moved` is not among them.
pub fn moved_before(ids: &[String], moved: &str, before: Option<&str>) -> Vec<String> {
    if !ids.iter().any(|i| i == moved) || before == Some(moved) {
        return ids.to_vec();
    }
    let mut out: Vec<String> = ids.iter().filter(|i| *i != moved).cloned().collect();
    let at = before
        .and_then(|b| out.iter().position(|i| i == b))
        .unwrap_or(out.len());
    out.insert(at, moved.to_string());
    out
}

/// The records of a project the list reads, each with the version it was read at.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Kept {
    records: BTreeMap<(String, String), (u64, Value)>,
}

impl Kept {
    /// Takes a record the daemon sent, or forgets it when the news is a removal. A record of
    /// another kind than the list's own is left out.
    pub fn apply(&mut self, record: &Record) {
        if record.kind != ORDER && record.kind != VIEW {
            return;
        }
        let at = (record.kind.clone(), record.key.clone());
        match &record.body {
            Some(body) => {
                self.records.insert(at, (record.version, body.clone()));
            }
            None => {
                self.records.remove(&at);
            }
        }
    }

    /// The body kept under `kind` and `key`.
    pub fn body(&self, kind: &str, key: &str) -> Option<&Value> {
        self.records
            .get(&(kind.to_string(), key.to_string()))
            .map(|(_, body)| body)
    }

    /// The version to send for a write of `kind` and `key`: the one read, 0 for none.
    pub fn version(&self, kind: &str, key: &str) -> u64 {
        self.records
            .get(&(kind.to_string(), key.to_string()))
            .map_or(0, |(v, _)| *v)
    }

    /// Puts `body` under `kind` and `key` at the version it has, or takes it out for `None`:
    /// what the list shows while the daemon answers.
    pub fn show(&mut self, kind: &str, key: &str, body: Option<Value>) {
        let at = (kind.to_string(), key.to_string());
        match body {
            Some(body) => {
                let version = self.records.get(&at).map_or(0, |(v, _)| *v);
                self.records.insert(at, (version, body));
            }
            None => {
                self.records.remove(&at);
            }
        }
    }

    fn ids(&self, kind: &str, key: &str) -> Vec<String> {
        self.body(kind, key)
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|v| match v {
                        Value::Number(n) => Some(n.to_string()),
                        Value::String(s) => Some(s.clone()),
                        _ => None,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The stored order of the milestones, by id.
    pub fn milestone_order(&self) -> Vec<String> {
        self.ids(ORDER, MILESTONES)
    }

    /// The stored order of the issues of a milestone, by number.
    pub fn issue_order(&self, milestone: &str) -> Vec<String> {
        self.ids(ORDER, &format!("issues/{milestone}"))
    }

    /// Whether the milestone's card is folded.
    pub fn folded(&self, milestone: &str) -> bool {
        self.body(VIEW, &format!("folded/{milestone}")) == Some(&Value::Bool(true))
    }

    /// Whether the person chose which statuses the list leaves out.
    pub fn filters(&self) -> bool {
        self.body(VIEW, HIDDEN).is_some_and(Value::is_array)
    }

    /// The statuses the list leaves out: those the person chose, else the done.
    pub fn hidden(&self) -> BTreeSet<IssueStatus> {
        self.body(VIEW, HIDDEN)
            .and_then(Value::as_array)
            .map(|names| {
                names
                    .iter()
                    .filter_map(Value::as_str)
                    .filter_map(IssueStatus::from_name)
                    .collect()
            })
            .unwrap_or_else(|| BTreeSet::from([IssueStatus::Done]))
    }

    /// The command that sets `kind` and `key` to `body`, at the version read.
    pub fn set(&self, project: &ProjectId, kind: &str, key: &str, body: Value) -> Command {
        Command::SetRecord {
            project: project.clone(),
            kind: kind.to_string(),
            key: key.to_string(),
            body,
            version: Some(self.version(kind, key)),
        }
    }

    /// The command that removes `kind` and `key`, at the version read.
    pub fn remove(&self, project: &ProjectId, kind: &str, key: &str) -> Command {
        Command::RemoveRecord {
            project: project.clone(),
            kind: kind.to_string(),
            key: key.to_string(),
            version: Some(self.version(kind, key)),
        }
    }
}

/// The body that keeps an order: the ids as numbers where they are numbers, else as text.
pub fn order_body(ids: &[String]) -> Value {
    Value::Array(
        ids.iter()
            .map(|id| match id.parse::<u64>() {
                Ok(n) => json!(n),
                Err(_) => json!(id),
            })
            .collect(),
    )
}

/// The body that keeps the hidden statuses: their names, in the panel's order.
pub fn hidden_body(hidden: &BTreeSet<IssueStatus>) -> Value {
    Value::Array(hidden.iter().map(|s| json!(s.name())).collect())
}
