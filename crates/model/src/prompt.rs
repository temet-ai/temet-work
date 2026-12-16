//! The parts of a stage prompt, its change read and its delivery record.

use crate::fit::{Entry, Part, Rank};
use crate::ids::{IssueId, ProjectId};
use crate::redact;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Prompt {
    pub parts: Vec<Piece>,
    pub bytes: usize,
    pub tokens: usize,
    #[serde(skip)]
    pub spans: Vec<crate::variants::Span>,
    #[serde(skip)]
    pub heads: Option<Heads>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Piece {
    #[serde(skip)]
    pub(crate) results: Vec<ResultRead>,
    pub source: String,
    pub text: String,
    pub bytes: usize,
    pub tokens: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Modes {
    pub fresh: Prompt,
    pub resume: Option<Prompt>,
    pub refusal: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResultRead {
    pub note: String,
    pub producer: Option<u32>,
    pub bytes: std::ops::Range<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reference {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub results: Vec<ResultRead>,
    pub source: String,
    pub key: String,
    pub bytes: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Revision {
    pub pull: String,
    pub head: String,
}

pub type Heads = BTreeMap<ProjectId, Revision>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Receipt {
    pub round: u8,
    pub heads: Heads,
    pub parts: Vec<Reference>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alternative: Option<Vec<Reference>>,
    pub delivered: bool,
}

impl Prompt {
    pub fn push(&mut self, source: &str, text: &str) {
        if text.is_empty() {
            return;
        }
        let source = redact::text(source);
        let text = redact::text(text);
        self.bytes += text.len();
        if let Some(last) = self.parts.last_mut().filter(|p| p.source == source) {
            last.text.push_str(&text);
            last.bytes = last.text.len();
            last.tokens = last.bytes.div_ceil(4);
        } else {
            self.parts.push(Piece {
                results: vec![],
                source: source.into_owned(),
                bytes: text.len(),
                tokens: text.len().div_ceil(4),
                text: text.into_owned(),
            });
        }
        self.tokens = self.bytes.div_ceil(4);
    }

    pub fn text(&self) -> String {
        self.parts.iter().map(|p| p.text.as_str()).collect()
    }

    pub fn refs(&self, texts: &mut Vec<(String, String)>) -> Vec<Reference> {
        self.parts
            .iter()
            .map(|p| {
                let key = crate::records::text_key(&p.text);
                texts.push((key.clone(), p.text.clone()));
                Reference {
                    results: p.results.clone(),
                    source: p.source.clone(),
                    key,
                    bytes: p.bytes,
                }
            })
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub issue: IssueId,
    pub stage: String,
    pub round: u8,
    pub pulls: BTreeMap<ProjectId, String>,
    pub heads: BTreeMap<ProjectId, String>,
    pub previous: Heads,
}

pub type Read = Box<dyn FnOnce() -> Vec<Change> + Send>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub files: Option<Vec<String>>,
    pub project: ProjectId,
    pub head: String,
    pub base: String,
    pub commits: Result<String, String>,
    pub patch: Result<String, String>,
    pub functions: Result<String, String>,
    pub delta: Option<Result<String, String>>,
}

impl Request {
    pub fn key(&self) -> (IssueId, String) {
        (self.issue.clone(), self.stage.clone())
    }
    pub fn previous_head(&self, project: &ProjectId) -> Option<&str> {
        let old = self.previous.get(project)?;
        (self.pulls.get(project)? == &old.pull).then_some(&old.head)
    }

    /// Whether the read makes the patch since the head `project` was last judged
    /// at: from round 2, and whenever `previous` names its pull request.
    pub fn wants_delta(&self, project: &ProjectId) -> bool {
        self.round > 1 || self.previous_head(project).is_some()
    }

    pub fn failed(&self, project: &ProjectId, why: &str) -> Change {
        let error = Err(redact::text(why).into_owned());
        Change {
            files: None,
            project: project.clone(),
            head: self
                .heads
                .get(project)
                .cloned()
                .unwrap_or_else(|| "unknown".into()),
            base: "unknown".into(),
            commits: error.clone(),
            patch: error.clone(),
            functions: error.clone(),
            delta: self.wants_delta(project).then(|| error.clone()),
        }
    }

    pub fn unavailable(&self, why: &str) -> Vec<Change> {
        self.pulls.keys().map(|p| self.failed(p, why)).collect()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gather {
    pub request: Request,
    pub changes: Option<std::sync::Arc<Vec<Change>>>,
}

pub fn labelled(parts: &mut Vec<Part>, source: &str, part: Part) {
    let tag = format!("@{}", redact::text(source));
    parts.extend([Part::Opens(tag.clone()), part, Part::Closes(tag)]);
}

pub fn section(parts: &mut Vec<Part>, source: &str, rank: Rank, content: Result<String, String>) {
    let body = match content {
        Ok(s) if s.is_empty() => "(empty)".into(),
        Ok(s) => s,
        Err(e) => format!("[unavailable: {e}]"),
    };
    let source = redact::text(source);
    let text = format!("\n{source}:\n{}\n", redact::text(&body));
    let line = format!("[{source} cut from {} bytes]\n", text.len());
    labelled(parts, &source, Part::Cut(rank, text, line));
}

pub fn entries(parts: &mut Vec<Part>, source: &str, rank: Rank, lines: Vec<String>) {
    if lines.is_empty() {
        return;
    }
    let label = redact::text(source).into_owned();
    let rows = lines
        .into_iter()
        .map(|s| -> Entry {
            let line = redact::text(&s).into_owned();
            Box::new(move |_| line.clone())
        })
        .collect();
    labelled(parts, source, Part::Whole(format!("\n{label}:\n")));
    labelled(
        parts,
        source,
        Part::latest(rank, rows, move |left| {
            format!("[{label}: {} older entries omitted]\n", left.len())
        }),
    );
}

impl Modes {
    pub fn new(
        fresh: Prompt,
        resumed: Option<Prompt>,
        resume: Option<&crate::launch::Resume>,
        limit: usize,
    ) -> Self {
        let resume = resume.map(|r| {
            let mut p = resumed.unwrap_or_default();
            if let Some(tail) = r.message.strip_prefix(&p.text()) {
                p.push("resume", tail);
            } else {
                p = Prompt::default();
                p.push("resume", &r.message);
            }
            p
        });
        let refusal = fresh
            .refusal(limit)
            .or_else(|| resume.as_ref()?.refusal(limit));
        Self {
            fresh,
            resume,
            refusal,
        }
    }
}

impl Prompt {
    pub fn refusal(&self, limit: usize) -> Option<String> {
        (self.bytes > limit).then(|| {
 format!("context_budget allows {limit} bytes. The commands and omission notices need at least {} bytes ({} estimated tokens). Raise context_budget.", self.bytes, self.tokens)
 })
    }
}

impl Change {
    pub fn problem(&self, request: &Request) -> Option<String> {
        [
            ("commits", Some(&self.commits)),
            ("patch", Some(&self.patch)),
            ("functions", Some(&self.functions)),
            ("delta", self.delta.as_ref()),
        ]
        .into_iter()
        .find_map(|(source, r)| {
            let why = r?.as_ref().err()?;
            Some(
                redact::text(&format!(
                    "{source} for {}#{} at {}: {why}",
                    self.project, request.pulls[&self.project], self.head
                ))
                .into_owned(),
            )
        })
    }
}
