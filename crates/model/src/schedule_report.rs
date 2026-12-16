//! What a schedule's run reports, the comment that carries the report, and the
//! issues and pull requests the run made.

use crate::Event;
use crate::ids::ProjectId;
use crate::schedule::{Change, Diagnostic, ResultOfRun};
use crate::schedule_run::Execution;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

pub mod fake;
pub use fake::FakeThreads;
/// How far a service's clock may be from the daemon's.
pub const SKEW_MS: u64 = 300_000;
/// The most bytes of a comment.
pub const COMMENT_BYTES: usize = 16 * 1024;
/// The most pages of [`PAGE`] entries one look at a source or a conversation reads.
pub const PAGES: usize = 4;
pub const PAGE: usize = 100;

/// Reads a kept text of a project by its key, off the loop.
pub type TextOf = Arc<dyn Fn(&ProjectId, &str) -> Result<Option<String>, String> + Send + Sync>;

/// Reads a source's recent entries, off the loop; none for a source it does not serve.
pub type Finder = Arc<dyn Fn(&Source, u64) -> Option<Result<Recent, String>> + Send + Sync>;

/// The tracker or the code host of a project, with the name it has for the project.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Source {
    pub pull: bool,
    pub service: String,
    pub name: String,
}

/// An issue or a pull request of a source.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Place {
    pub source: Source,
    pub key: String,
}

impl Place {
    pub fn digest(&self) -> String {
        let s = &self.source;
        crate::corpus::hash_of(
            format!("{}\0{}\0{}\0{}", s.pull, s.service, s.name, self.key).as_bytes(),
        )
    }
    pub fn word(&self) -> &'static str {
        if self.source.pull {
            "pull request"
        } else {
            "issue"
        }
    }
}

/// An entry a source lists, as a look for markers reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub key: String,
    pub created_ms: Option<u64>,
    pub body: String,
}

/// The entries of a source made since a time, open and closed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Recent {
    pub items: Vec<Item>,
    /// Whether the source has more than was read.
    pub more: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    pub place: Place,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

impl Link {
    fn shown(&self) -> String {
        let key = &self.place.key;
        let name = if key.bytes().all(|b| b.is_ascii_digit()) {
            format!("{} #{key}", self.place.word())
        } else {
            format!("{} {key}", self.place.word())
        };
        match &self.url {
            Some(url) => format!("{name} ({url})"),
            None => name,
        }
    }
}

/// What a look for markers found, and why it may have missed some.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Made {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<Link>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missed: Vec<Diagnostic>,
}

impl Made {
    pub fn shown(&self) -> String {
        self.links
            .iter()
            .map(Link::shown)
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// A run whose issues and pull requests a later run looks for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Past {
    pub name: String,
    pub run: String,
    pub from_ms: u64,
    pub to_ms: u64,
}

/// One look for what some runs of a schedule made.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Look {
    pub sources: Vec<Source>,
    pub runs: Vec<(String, u64, u64)>,
}

impl Look {
    pub fn is_empty(&self) -> bool {
        self.runs.is_empty()
    }

    /// Reads each source once and keeps the entries that carry a run's marker.
    pub fn read(&self, finders: &[Finder]) -> Made {
        let mut made = Made::default();
        let Some(since) = self.runs.iter().map(|(_, from, _)| *from).min() else {
            return made;
        };
        for source in &self.sources {
            let what = if source.pull {
                "pull requests"
            } else {
                "issues"
            };
            let answer = finders
                .iter()
                .find_map(|f| f(source, since.saturating_sub(SKEW_MS)))
                .unwrap_or_else(|| Err("not offered".into()));
            let recent = match answer {
                Ok(recent) => recent,
                Err(why) => {
                    made.missed.push(
                        format!("the recent {what} of {} were not read: {why}", source.name).into(),
                    );
                    continue;
                }
            };
            if recent.more {
                made.missed.push(
                    format!(
                        "{} has more recent {what} than the {} read",
                        source.name,
                        recent.items.len()
                    )
                    .into(),
                );
            }
            let keys: BTreeSet<_> = recent
                .items
                .iter()
                .filter(|i| self.carries(i))
                .map(|i| i.key.clone())
                .collect();
            made.links.extend(keys.into_iter().map(|key| Link {
                place: Place {
                    source: source.clone(),
                    key,
                },
                url: None,
            }));
        }
        made
    }

    fn carries(&self, item: &Item) -> bool {
        self.runs.iter().any(|(marker, from, to)| {
            item.created_ms.is_some_and(|at| {
                at.saturating_add(SKEW_MS) >= *from && at <= to.saturating_add(SKEW_MS)
            }) && item.body.lines().any(|l| l.trim() == marker)
        })
    }
}

pub fn escaped(name: &str) -> String {
    let mut out = String::new();
    for b in name.bytes() {
        if b.is_ascii_alphanumeric()
            || matches!(b, b'.' | b'_' | b'/')
            || (b == b'-' && !out.is_empty() && !out.ends_with('-'))
        {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    if out.ends_with('-') {
        out.pop();
        out.push_str("%2D");
    }
    out
}

/// The line that names the schedule and run in the text of what the run made.
pub fn made_marker(project: &ProjectId, name: &str, run: &str) -> String {
    format!(
        "<!-- temet-work:made project={} schedule={} run={run} -->",
        escaped(&project.0),
        escaped(name)
    )
}

/// Whether `text` has `line` as a line of its own.
pub fn has_line(text: &str, line: &str) -> bool {
    text.lines().any(|l| l.trim() == line)
}

/// A comment a schedule keeps on one issue or pull request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Delivery {
    pub place: Place,
    /// The service's id of the comment, once it is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    /// The newest run whose report belongs in the comment.
    pub wanted: u64,
    /// The run whose report the comment holds.
    #[serde(default)]
    pub settled: u64,
    /// The last run whose report was not delivered.
    #[serde(default)]
    pub failed: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent: Option<Sent>,
    /// Whether a comment may exist that the daemon has no id of.
    #[serde(default)]
    pub unsure: bool,
    /// Whether a whole look after an unsure write found no comment.
    #[serde(default)]
    pub absent: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<Diagnostic>,
}

impl Delivery {
    pub fn pending(&self, run: u64) -> bool {
        self.wanted == run && self.settled < run && self.failed < run
    }
}

/// A delivery under way, and when its last write has ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sent {
    pub run: u64,
    pub until_ms: u64,
    /// Whether it checks an earlier write whose answer never came.
    #[serde(default)]
    pub again: bool,
}

/// How a delivery ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Delivered {
    Kept(String),
    /// Nothing was written.
    Refused(Diagnostic),
    /// A write was made and its result is not known.
    Unsure(Diagnostic),
    /// An earlier write may have made a comment, and a whole look found none.
    Absent,
}

/// Which comment a delivery is, in [`World::schedule_reports`].
pub type ReportKey = (ProjectId, String, String);

/// One delivery for the part that reaches the source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Order {
    pub key: ReportKey,
    pub sent: Sent,
    pub place: Place,
    pub comment: Option<String>,
    pub unsure: bool,
    pub absent: bool,
    pub text_key: String,
    pub head: String,
    pub marker: String,
    pub run_marker: String,
}

impl Order {
    /// The event that records the delivery, committed before it begins.
    pub fn event(&self) -> Event {
        self.change(Change::Sending {
            to: self.key.2.clone(),
            sent: self.sent.clone(),
        })
    }

    pub fn ended(&self, outcome: Delivered) -> Event {
        self.change(Change::Sent {
            to: self.key.2.clone(),
            sent: self.sent.clone(),
            outcome,
        })
    }

    fn change(&self, change: Change) -> Event {
        Event::ScheduleChanged {
            project: self.key.0.clone(),
            name: self.key.1.clone(),
            change: Box::new(change),
        }
    }

    /// The comment with `report` in it, cut to [`COMMENT_BYTES`].
    pub fn text(&self, report: &str) -> String {
        const CUT: &str = "\n\n[The report is cut here.]";
        let mut out = format!("{}\n{}\n\n{}\n\n", self.marker, self.run_marker, self.head);
        let report = report.replace("<!-- temet-work:", "<!- - temet-work:");
        let report = report.trim_end();
        let room = COMMENT_BYTES.saturating_sub(out.len());
        if report.len() <= room {
            out.push_str(report);
        } else {
            let end = report.floor_char_boundary(room.saturating_sub(CUT.len()));
            out.push_str(&report[..end]);
            out.push_str(CUT);
        }
        out
    }

    /// Reads the report and puts it in the comment. `live` says whether a write may still begin.
    pub async fn deliver(
        &self,
        on: &dyn Conversation,
        texts: Option<&TextOf>,
        live: &(dyn Fn() -> bool + Send + Sync),
    ) -> Delivered {
        let read = texts.map_or_else(
            || Err("no store to read the report from".into()),
            |read| read(&self.key.0, &self.text_key),
        );
        match read {
            Ok(Some(report)) => self.write(on, &self.text(&report), live).await,
            Ok(None) => Delivered::Refused("the report is no longer kept".to_string().into()),
            Err(why) => Delivered::Refused(why.into()),
        }
    }

    async fn write(
        &self,
        on: &dyn Conversation,
        text: &str,
        live: &(dyn Fn() -> bool + Send + Sync),
    ) -> Delivered {
        let mut id = self.comment.clone();
        if self.sent.again || (id.is_none() && self.unsure) {
            let found = match self.look(on, id.as_deref()).await {
                Ok(None) if id.is_some() => self.look(on, None).await,
                answer => answer,
            };
            match found {
                Err(fault) => return self.unwritten(&fault),
                Ok(Some(c)) if has_line(&c.text, &self.run_marker) => {
                    return Delivered::Kept(c.id);
                }
                Ok(Some(c)) => id = Some(c.id),
                Ok(None) if id.is_none() && !self.absent => return Delivered::Absent,
                Ok(None) => id = None,
            }
        }
        if let Some(known) = id {
            if !live() {
                return self.late();
            }
            match on.edit(&self.place, &known, text).await {
                Ok(()) => return Delivered::Kept(known),
                Err(Fault::Missing(_)) => match self.look(on, None).await {
                    Err(fault) => return self.unwritten(&fault),
                    Ok(Some(c)) => {
                        if !live() {
                            return self.late();
                        }
                        return match on.edit(&self.place, &c.id, text).await {
                            Ok(()) => Delivered::Kept(c.id),
                            Err(fault) => self.written(&fault),
                        };
                    }
                    Ok(None) => {}
                },
                Err(fault) => return self.written(&fault),
            }
        }
        if !live() {
            return self.late();
        }
        match on.create(&self.place, text).await {
            Ok(id) => Delivered::Kept(id),
            Err(fault) => self.written(&fault),
        }
    }

    async fn look(
        &self,
        on: &dyn Conversation,
        id: Option<&str>,
    ) -> Result<Option<Comment>, Fault> {
        let mut found = on.find(&self.place, &self.marker, id).await?;
        found.retain(|c| has_line(&c.text, &self.marker));
        if found.len() > 1 {
            return Err(Fault::Refused(format!(
                "{} comments carry this schedule's marker",
                found.len()
            )));
        }
        Ok(found.pop())
    }

    fn late(&self) -> Delivered {
        self.unwritten(&Fault::Refused(
            "the time for the write passed before it began".into(),
        ))
    }

    /// Nothing was written now; an earlier write is as unsure as it was.
    fn unwritten(&self, fault: &Fault) -> Delivered {
        let why = fault.why(&self.place).into();
        if self.sent.again {
            Delivered::Unsure(why)
        } else {
            Delivered::Refused(why)
        }
    }

    fn written(&self, fault: &Fault) -> Delivered {
        let why = fault.why(&self.place).into();
        match fault {
            Fault::Unsure(_) => Delivered::Unsure(why),
            Fault::Missing(_) | Fault::Refused(_) => Delivered::Refused(why),
        }
    }
}

/// A comment as its service gives it back.
#[derive(
    Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
pub struct Comment {
    /// The service's id of the comment.
    pub id: String,
    /// Its text.
    pub text: String,
}

/// Why a call on a conversation failed, by what it says of the write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fault {
    /// The issue, pull request or comment does not exist.
    Missing(String),
    /// The service did not do it.
    Refused(String),
    /// The service may have done it.
    Unsure(String),
}

impl Fault {
    fn why(&self, place: &Place) -> String {
        let (Self::Missing(why) | Self::Refused(why) | Self::Unsure(why)) = self;
        format!(
            "the comment on {} {} was not confirmed: {why}",
            place.word(),
            place.key
        )
    }
}

pub type Call<'a, T> = Pin<Box<dyn Future<Output = Result<T, Fault>> + Send + 'a>>;

/// The comments of issues or of pull requests, as a part reaches them.
pub trait Conversation: Send + Sync {
    /// Adds a comment and gives its id.
    fn create<'a>(&'a self, place: &'a Place, text: &'a str) -> Call<'a, String>;
    /// The daemon's own comments with `marker`, or the one with `id`. It fails when it
    /// cannot read them all.
    fn find<'a>(
        &'a self,
        place: &'a Place,
        marker: &'a str,
        id: Option<&'a str>,
    ) -> Call<'a, Vec<Comment>>;
    fn edit<'a>(&'a self, place: &'a Place, id: &'a str, text: &'a str) -> Call<'a, ()>;
}

/// What the work of a delivery brings back.
pub struct Ended {
    pub order: Order,
    pub outcome: Delivered,
    /// The delivery it is of, as [`Deliveries`] holds it.
    pub live: Arc<AtomicBool>,
}

impl Execution {
    pub fn report_key(&self) -> String {
        format!("schedule/{}/report", self.id)
    }
    pub fn marker(&self) -> String {
        made_marker(&self.window.project, &self.run.name, &self.id)
    }

    /// Whether a session wrote the report itself.
    pub fn noted(&self) -> bool {
        self.session() && self.result == Some(ResultOfRun::Passed)
    }

    /// The report of a run that wrote none.
    pub fn summary(&self) -> String {
        let mut out = match &self.result {
            Some(ResultOfRun::Passed) => match &self.note {
                Some(note) => format!("The run passed: `{}`.", note.replace('`', "'")),
                None => "The run passed.".to_string(),
            },
            Some(ResultOfRun::Skipped(why)) => {
                format!("The run was skipped: `{}`.", why.text().replace('`', "'"))
            }
            Some(ResultOfRun::Failed(why)) => {
                format!("The run failed: `{}`.", why.text().replace('`', "'"))
            }
            Some(ResultOfRun::Refused(why)) => {
                format!("The run was refused: `{}`.", why.text().replace('`', "'"))
            }
            Some(ResultOfRun::Unavailable) | None => "The run did not start.".to_string(),
        };
        if let Some(v) = &self.verdict {
            if let Some(status) = v.status {
                out.push_str(&format!(" Its exit status was {status}."));
            }
            if let Some(ms) = v.cpu_ms {
                out.push_str(&format!(" It used {ms} ms of processor time."));
            }
            if let Some(bytes) = v.peak_bytes {
                out.push_str(&format!(" It held at most {bytes} bytes of memory."));
            }
        }
        out
    }

    pub fn head(&self) -> String {
        let word = match self.result {
            Some(ResultOfRun::Passed) => "passed",
            Some(ResultOfRun::Skipped(_)) => "was skipped",
            _ => "failed",
        };
        let mut out = format!(
            "Schedule `{}` {word} in run `{}`. temet-work keeps the whole report as `{}` of `{}`.",
            self.run.name,
            self.id.get(..12).unwrap_or(&self.id),
            self.report_key(),
            self.window.project.0.replace('`', "'"),
        );
        if let Some(made) = &self.made {
            if !made.links.is_empty() {
                out.push_str(&format!("\n\nThis run made {}.", made.shown()));
            }
            for why in &made.missed {
                out.push_str(&format!(
                    "\n\nWhat it made may be incomplete: `{}`.",
                    why.text().replace('`', "'")
                ));
            }
        }
        out
    }

    /// The key of the text a reader of the run is shown: a command's output, or else its report.
    pub fn shown_text(&self) -> Option<&String> {
        self.log
            .as_ref()
            .filter(|_| self.command())
            .or(self.report.as_ref())
    }

    /// The text keys kept for this run.
    pub fn texts(&self) -> impl Iterator<Item = &String> {
        self.log.iter().chain(&self.report)
    }
}
