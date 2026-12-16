//! Reading the session of one numbered step.

use crate::ids::{AgentId, IssueId, MachineId};
use crate::model::{Role, StepKind, StepRef, StepResult};
use crate::{Command, World};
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

impl World {
    pub fn point_source(&self, id: &AgentId, point: &str) -> Result<Source, String> {
        let (number, digest) = point.split_once('-').ok_or("invalid resume point")?;
        if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("invalid resume point".into());
        }
        let issue = self
            .agents
            .get(id)
            .and_then(|a| a.issue.clone())
            .ok_or("no issue for this agent")?;
        let step = StepRef {
            issue,
            step: number.parse().map_err(|_| "invalid resume point")?,
        };
        let s = self.step_on(&step.issue, step.step)?;
        if s.by_loop.as_ref().and_then(|l| l.agent.as_ref()) != Some(id) {
            return Err("the point does not belong to this agent".into());
        }
        self.session_source(&step)
    }

    pub fn session_source(&self, step: &StepRef) -> Result<Source, String> {
        step.validate()?;
        let s = self.step_on(&step.issue, step.step)?;
        if s.kind != StepKind::Session {
            return Err("a command step has no session".into());
        }
        let mut alternatives = Vec::new();
        let (role, runtime, session, machine, location) = if let Some(l) = &s.by_loop {
            let a = l
                .agent
                .as_ref()
                .and_then(|id| self.agents.get(id))
                .ok_or("the step's agent is unavailable")?;
            if a.machine != s.machine
                || l.not_started
                || l.role.is_some_and(|role| role != a.role)
                || (a.issue.as_ref() != Some(&step.issue)
                    && (s.ended_ms.is_none()
                        || a.issue
                            .as_ref()
                            .is_none_or(|i| i.project != step.issue.project)))
            {
                return Err("the step's session is unavailable".into());
            }
            let location = match &a.location {
                Some(place) => place.clone(),
                None => {
                    let cwd = if a.folder.is_none() {
                        self.issues.get(&step.issue).and_then(|issue| {
                            self.readers_folder(&self.folders_of(issue), &s.machine)
                        })
                    } else {
                        self.folder_of(a)
                    }
                    .ok_or("the original folder is unknown")?;
                    let variant =
                        self.variant_of(&crate::settings::Scope::Task(step.issue.clone()), a.role);
                    if a.variant.is_some()
                        && !Self::same_variant(a.variant.as_ref(), variant.as_ref())
                    {
                        return Err("the original config folder is unknown".into());
                    }
                    let home = a
                        .variant
                        .as_ref()
                        .and_then(|_| self.variant_folder_of(variant.as_ref(), &a.id))
                        .or_else(|| a.account.as_ref().map(|v| v.folder.clone().into()));
                    Location { cwd, home }
                }
            };
            (
                a.role,
                s.runtime.as_ref().or(a.runtime.as_ref()),
                s.session.as_ref().or(a.session_id.as_ref()),
                &s.machine,
                location,
            )
        } else {
            let hint = s
                .body
                .get("folder")
                .or_else(|| s.body.get("cwd"))
                .and_then(|v| v.as_str())
                .ok_or("the step has no recorded work folder")?;
            let f = self
                .folders
                .values()
                .find(|f| {
                    !f.leaving
                        && f.project == s.issue.project
                        && f.machine == s.machine
                        && f.work_path() == hint
                })
                .ok_or("the step's folder is unavailable on that machine")?;
            alternatives.extend(
                self.account_folders
                    .values()
                    .filter(|a| a.machine == s.machine && Some(&a.runtime) == s.runtime.as_ref())
                    .map(|a| PathBuf::from(&a.folder)),
            );
            (
                Role::Author,
                s.runtime.as_ref(),
                s.session.as_ref(),
                &s.machine,
                Location {
                    cwd: f.work_path().into(),
                    home: None,
                },
            )
        };
        if !self.machine_listed(machine) {
            return Err(format!("the machine {machine} is no longer listed"));
        }
        self.reached().host(machine)?;
        Ok(Source {
            step: step.clone(),
            machine: machine.clone(),
            role,
            runtime: runtime.cloned().ok_or("unknown runtime")?,
            session: session.cloned().ok_or("unknown session id")?,
            location,
            alternatives,
            started_ms: s.started_ms,
            ended_ms: s.ended_ms,
        })
    }

    pub(crate) fn step_result_line(
        &self,
        step: &StepRef,
        points: bool,
    ) -> Result<Option<Vec<Row>>, String> {
        step.validate()?;
        let s = self.step_on(&step.issue, step.step)?;
        if s.kind != StepKind::Command {
            return Ok(None);
        }
        if points {
            return Err("a command step has no session".into());
        }
        let note = s
            .by_loop
            .as_ref()
            .and_then(|l| l.note.as_ref())
            .or(match &s.result {
                Some(StepResult::Note(id)) => Some(id),
                _ => None,
            });
        let text = note
            .and_then(|id| self.notes.get(id))
            .filter(|n| n.issue == step.issue)
            .map(|n| line(&n.text))
            .filter(|s| !s.is_empty())
            .or_else(|| match &s.result {
                Some(StepResult::Failed(why)) => Some(line(why)),
                _ => None,
            });
        Ok(Some(
            text.filter(|s| !s.is_empty())
                .map(|text| Row::Result { text })
                .into_iter()
                .collect(),
        ))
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
