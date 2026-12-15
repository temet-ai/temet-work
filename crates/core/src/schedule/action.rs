//! The work a schedule leaves to the daemon: opening an issue, and running or pausing milestones.

use super::trigger::Pattern;
use super::{Timing, Trigger};
use crate::ids::MilestoneId;
use crate::model::OpenMilestone;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use toml::{Table, Value};

/// The open milestones of one project, by title.
pub type Catalog = BTreeMap<MilestoneId, OpenMilestone>;

/// Milestones named by the tracker's number or by a pattern for the title.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum Selector {
    Number(u64),
    Title(Pattern),
}

/// The number `text` writes, as `12` or `#12`.
pub(crate) fn number(text: &str) -> Option<u64> {
    let digits = text.strip_prefix('#').unwrap_or(text);
    (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
        .then(|| digits.parse().unwrap_or_default())
}

impl TryFrom<String> for Selector {
    type Error = String;

    fn try_from(source: String) -> Result<Self, String> {
        let text = source.trim();
        match number(text) {
            Some(0) => Err("a milestone number is positive".into()),
            Some(n) => Ok(Self::Number(n)),
            None if text.starts_with('!') => Err("a milestone pattern cannot exclude".into()),
            None => Pattern::try_from(text.to_owned()).map(Self::Title),
        }
    }
}

impl From<Selector> for String {
    fn from(selector: Selector) -> Self {
        selector.to_string()
    }
}

impl fmt::Display for Selector {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Number(n) => write!(f, "{n}"),
            Self::Title(p) => f.write_str(p.source()),
        }
    }
}

/// The one open milestone numbered `n`.
fn numbered(open: &Catalog, n: u64) -> Result<Option<&MilestoneId>, String> {
    let mut found = open.iter().filter(|(_, m)| m.number == Some(n));
    let first = found.next().map(|(id, _)| id);
    match found.next() {
        Some(_) => Err(format!(
            "milestone number {n} names more than one milestone"
        )),
        None => Ok(first),
    }
}

impl Selector {
    fn read(value: &Value) -> Result<Self, String> {
        match value {
            Value::Integer(n) if *n > 0 => Ok(Self::Number(*n as u64)),
            Value::String(s) if !s.trim().is_empty() => Self::try_from(s.clone()),
            _ => Err("needs a milestone number or title pattern".into()),
        }
    }

    /// The open milestones it names.
    pub fn pick<'a>(&self, open: &'a Catalog) -> Result<Vec<&'a MilestoneId>, String> {
        Ok(match self {
            Self::Number(n) => numbered(open, *n)?.into_iter().collect(),
            Self::Title(p) => open.keys().filter(|id| p.accepts(&id.0)).collect(),
        })
    }
}

/// Runs or pauses each open milestone `which` names.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Handover {
    pub pause: bool,
    pub which: Selector,
    /// The last stage of a run. None runs to the end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
    /// The milestones that must have no open issues first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when_empty: Option<Selector>,
}

impl Handover {
    /// What a run does, in words.
    pub(super) fn words(&self) -> String {
        let mut out = if self.pause { "pause" } else { "run" }.to_owned();
        out.push_str(&format!(" each open milestone that matches {}", self.which));
        if let Some(until) = &self.until {
            out.push_str(&format!(" up to {until}"));
        }
        if let Some(before) = &self.when_empty {
            out.push_str(&format!(", once {before} has no open issues"));
        }
        out
    }

    pub(super) fn read(t: &Table) -> Result<Self, String> {
        if let Some(key) = t
            .keys()
            .find(|k| !matches!(k.as_str(), "run" | "pause" | "until" | "when_empty"))
        {
            return Err(format!("unknown milestone key {key}"));
        }
        let pick = |key: &str| {
            t.get(key)
                .map(|v| Selector::read(v).map_err(|e| format!("milestone.{key} {e}")))
                .transpose()
        };
        let (pause, which) = match (pick("run")?, pick("pause")?) {
            (Some(which), None) => (false, which),
            (None, Some(which)) => (true, which),
            _ => return Err("milestone needs run or pause".into()),
        };
        let until = text(t, "until", "milestone")?;
        if pause && until.is_some() {
            return Err("milestone.until goes with run".into());
        }
        Ok(Self {
            pause,
            which,
            until,
            when_empty: pick("when_empty")?,
        })
    }
}

fn text(t: &Table, key: &str, of: &str) -> Result<Option<String>, String> {
    t.get(key)
        .map(|v| {
            v.as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from)
                .ok_or_else(|| format!("{of}.{key} needs nonempty text"))
        })
        .transpose()
}

/// The issue a schedule opens, with its references unfilled.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Template {
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub body: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
    /// A milestone's number or exact title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub milestone: Option<String>,
}

/// An issue to create, every field filled.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Draft {
    pub title: String,
    pub body: String,
    /// The labels to give it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
    /// The open milestone to put it in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub milestone: Option<DraftMilestone>,
}

/// An open milestone by its title and the tracker's number for it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct DraftMilestone {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<u64>,
}

impl DraftMilestone {
    /// The open milestone `text` names by number or exact title.
    fn of(text: &str, open: &Catalog) -> Result<Self, String> {
        let id = match number(text) {
            Some(n) => numbered(open, n)?,
            None => open.keys().find(|id| id.0 == text),
        }
        .ok_or_else(|| format!("no open milestone {text}"))?;
        Ok(Self {
            title: id.0.clone(),
            number: open[id].number,
        })
    }
}

/// Fills each `{name}` of `text` once. A name `value` does not know stays as written.
pub(crate) fn fill(text: &str, mut value: impl FnMut(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, tail)) = rest.split_once('{') {
        out.push_str(before);
        match tail.split_once('}').map(|(key, after)| (value(key), after)) {
            Some((Some(filled), after)) => {
                out.push_str(&filled);
                rest = after;
            }
            _ => {
                out.push('{');
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    out
}

/// The start of a change list, up to 16 KiB.
pub(crate) fn shortened(changes: &str, rest: &str) -> String {
    let last = changes.floor_char_boundary(16_384.min(changes.len()));
    let mut out = changes[..last].to_owned();
    if last < changes.len() {
        out.push_str(rest);
    }
    out
}

impl Template {
    pub(super) fn read(t: &Table) -> Result<Self, String> {
        if let Some(key) = t
            .keys()
            .find(|k| !matches!(k.as_str(), "title" | "body" | "labels" | "milestone"))
        {
            return Err(format!("unknown issue key {key}"));
        }
        let labels = match t.get("labels") {
            None => Vec::new(),
            Some(v) => v
                .as_array()
                .and_then(|list| {
                    list.iter()
                        .map(|v| {
                            let label = v.as_str()?.trim();
                            (!label.is_empty()).then(|| label.to_owned())
                        })
                        .collect::<Option<Vec<_>>>()
                })
                .ok_or("issue.labels needs a list of names")?,
        };
        let milestone = match t.get("milestone") {
            Some(Value::Integer(n)) if *n > 0 => Some(n.to_string()),
            Some(Value::Integer(_)) => return Err("issue.milestone needs a positive number".into()),
            _ => text(t, "milestone", "issue")?,
        };
        let body = match t.get("body") {
            None => String::new(),
            Some(v) => v.as_str().ok_or("issue.body needs text")?.to_owned(),
        };
        Ok(Self {
            title: text(t, "title", "issue")?.ok_or("issue needs a title")?,
            body,
            labels,
            milestone,
        })
    }

    /// Refuses a reference that no run of `timing` can fill.
    pub(super) fn check(&self, timing: &Timing) -> Result<(), String> {
        let trigger = match timing {
            Timing::On(trigger) => Some(trigger),
            _ => None,
        };
        let mut bad = None;
        let one_line = self.labels.iter().chain(&self.milestone);
        for (text, body) in std::iter::once((&self.title, false))
            .chain(one_line.map(|s| (s, false)))
            .chain([(&self.body, true)])
        {
            fill(text, |key| {
                let word = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '.');
                if key.is_empty() || !key.chars().all(word) {
                    return None;
                }
                let known = match key.split_once('.') {
                    Some(("match", name)) => trigger.is_some_and(|t: &Trigger| t.captures(name)),
                    Some(("event", name)) => trigger.is_some_and(|t| t.carries(name)),
                    _ => matches!(key, "date" | "repo") || (key == "changes" && body),
                };
                if !known && bad.is_none() {
                    bad = Some(format!("issue cannot fill {{{key}}}"));
                }
                None
            });
        }
        bad.map_or(Ok(()), Err)
    }

    pub fn reads_changes(&self) -> bool {
        self.body.contains("{changes}")
    }

    /// The issue with each reference filled once by `value` and the body's changes by `changes`.
    pub fn draft(
        &self,
        value: impl Fn(&str) -> Option<String>,
        changes: &str,
        open: &Catalog,
    ) -> Result<Draft, String> {
        let title = fill(&self.title, &value).trim().to_owned();
        if title.is_empty() {
            return Err("the issue's title is empty once filled".into());
        }
        let mut labels: Vec<String> = Vec::new();
        for label in &self.labels {
            let label = fill(label, &value).trim().to_owned();
            if !label.is_empty() && !labels.contains(&label) {
                labels.push(label);
            }
        }
        let milestone = self
            .milestone
            .as_ref()
            .map(|m| fill(m, &value).trim().to_owned())
            .filter(|m| !m.is_empty())
            .map(|m| DraftMilestone::of(&m, open))
            .transpose()?;
        let body = fill(&self.body, |key| match key {
            "changes" => Some(shortened(changes, "\n[The rest of the list is left out]")),
            _ => value(key),
        });
        Ok(Draft {
            title,
            body,
            labels,
            milestone,
        })
    }
}
