//! Reading the session of one numbered step.

use crate::Command;
use crate::ids::{IssueId, MachineId};
use crate::model::{Role, StepRef};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Location {
    pub cwd: PathBuf,
    pub home: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    pub step: StepRef,
    pub machine: MachineId,
    pub role: Role,
    pub runtime: String,
    pub session: String,
    pub location: Location,
    pub alternatives: Vec<PathBuf>,
    pub started_ms: u64,
    pub ended_ms: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Row {
    Result {
        text: String,
    },
    Called {
        agent_type: String,
        text: String,
    },
    Point {
        id: String,
        event: Kind,
        time: String,
        text: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Prompt,
    Agent,
    File,
}

/// `text` without terminal escapes and control characters, its line breaks kept. A
/// credential right after one of them is masked, whatever came before it.
fn unescaped(text: &str) -> String {
    static DROPPED: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"(?:\x1b\[|\x{9b})[0-?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b[ -/]+[0-~]",
            r"|[\x00-\x08\x0b\x0c\x0e-\x1f\x7f-\x{84}\x{86}-\x{9f}]",
        ))
        .unwrap()
    });
    let (mut plain, mut breaks, mut from) = (String::new(), Vec::new(), 0);
    for dropped in DROPPED.find_iter(text) {
        plain.push_str(&text[from..dropped.start()]);
        breaks.push(plain.len());
        from = dropped.end();
        let last = from - 1;
        if dropped.as_str() == "\x1b" {
            if text[from..].starts_with(|c: char| c.is_ascii_graphic()) {
                breaks.push(plain.len() + 1);
            }
        } else if dropped.as_str().ends_with(|c: char| c.is_ascii_graphic())
            && crate::redact::at_start(&text[last..]).is_some()
        {
            from = last;
        }
    }
    plain.push_str(&text[from..]);
    let (mut out, mut from) = (String::new(), 0);
    for at in breaks {
        if at >= from
            && let Some((len, kind)) = crate::redact::at_start(&plain[at..])
        {
            out.push_str(&plain[from..at]);
            out.push_str(&format!("[redacted:{kind}]"));
            from = at + len;
        }
    }
    out.push_str(&plain[from..]);
    out
}

/// The first line of `text` that is not blank, without escapes and control characters.
pub fn first_line(text: &str) -> String {
    crate::text::clean(&unescaped(text))
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or_default()
        .to_owned()
}

pub fn line(text: &str) -> String {
    first_line(text).chars().take(240).collect()
}

pub fn display(rows: &[Row]) -> String {
    if rows.is_empty() {
        return "No matching records.".into();
    }
    rows.iter()
        .map(|row| match row {
            Row::Result { text } => line(text),
            Row::Called { agent_type, text } => format!("{}  {}", line(agent_type), line(text)),
            Row::Point {
                id,
                event,
                time,
                text,
            } => format!(
                "{}  {}  {}  {}",
                line(id),
                line(time),
                match event {
                    Kind::Prompt => "prompt",
                    Kind::Agent => "agent",
                    Kind::File => "file",
                },
                line(text)
            ),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

impl std::str::FromStr for StepRef {
    type Err = String;
    fn from_str(value: &str) -> Result<Self, String> {
        let bad = "write the step as PROJECT#KEY:N";
        let (issue, n) = value.rsplit_once(':').ok_or(bad)?;
        if !n.bytes().all(|b| b.is_ascii_digit()) {
            return Err(bad.into());
        }
        let step = Self {
            issue: IssueId::parse(issue).ok_or(bad)?,
            step: n.parse().map_err(|_| bad)?,
        };
        step.validate()?;
        Ok(step)
    }
}

impl StepRef {
    pub fn validate(&self) -> Result<(), String> {
        if self.step == 0
            || [&self.issue.project.0, &self.issue.key].iter().any(|s| {
                s.is_empty() || s.contains(['#', ':']) || s.chars().any(char::is_whitespace)
            })
        {
            return Err("write the step as PROJECT#KEY:N with N starting at 1".into());
        }
        Ok(())
    }
}

impl Command {
    pub fn transcript(&self) -> Option<(&StepRef, bool)> {
        match self {
            Self::Called { step } => Some((step, false)),
            Self::Points { step } => Some((step, true)),
            _ => None,
        }
    }
}

impl Source {
    pub fn time(&self, value: &str) -> Option<String> {
        let timestamp = value.parse::<jiff::Timestamp>().ok()?;
        let ms = u64::try_from(timestamp.as_millisecond()).ok()?;
        (ms >= self.started_ms && self.ended_ms.is_none_or(|end| ms <= end))
            .then(|| timestamp.to_string())
    }
}
