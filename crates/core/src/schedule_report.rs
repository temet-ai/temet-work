//! What a schedule's run reports, the comment that carries the report, and the
//! issues and pull requests the run made.

use crate::ids::ProjectId;
use crate::notice::RunOutcome;
use crate::schedule::{Change, Diagnostic, ResultOfRun};
use crate::schedule_run::{Execution, Phase};
use crate::{Due, Event, Outcome, Stream, Work, World};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub mod fake;
pub use fake::FakeThreads;

/// How long after its end a run's issues and pull requests are still looked for.
pub const WINDOW_MS: u64 = 86_400_000;
/// How far a service's clock may be from the daemon's.
pub(crate) const SKEW_MS: u64 = 300_000;
/// The most bytes of a comment.
pub const COMMENT_BYTES: usize = 16 * 1024;
/// How long after it is asked for a delivery may still begin a write.
pub const WRITE_MS: u64 = 60_000;
/// When a delivery's last write has ended, whatever became of its answer.
pub const SENT_MS: u64 = 180_000;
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
    fn digest(&self) -> String {
        let s = &self.source;
        crate::corpus::hash_of(
            format!("{}\0{}\0{}\0{}", s.pull, s.service, s.name, self.key).as_bytes(),
        )
    }
    fn word(&self) -> &'static str {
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
    sources: Vec<Source>,
    runs: Vec<(String, u64, u64)>,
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

fn escaped(name: &str) -> String {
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

fn report_marker(project: &ProjectId, name: &str) -> String {
    format!(
        "<!-- temet-work:report project={} schedule={} -->",
        escaped(&project.0),
        escaped(name)
    )
}

fn run_marker(run: &str) -> String {
    format!("<!-- temet-work:run {run} -->")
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
    fn pending(&self, run: u64) -> bool {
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
    comment: Option<String>,
    unsure: bool,
    absent: bool,
    text_key: String,
    head: String,
    marker: String,
    run_marker: String,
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

/// What is next for a project's comments.
#[derive(Debug, Default)]
pub struct Orders {
    pub orders: Vec<Order>,
    /// The end of each delivery that cannot begin.
    pub events: Vec<Event>,
    pub next_ms: Option<u64>,
}

/// A part's deliveries under way.
#[derive(Default)]
pub struct Deliveries {
    pub texts: Option<TextOf>,
    live: BTreeMap<ReportKey, Arc<AtomicBool>>,
}

/// What the work of a delivery brings back.
pub struct Ended {
    order: Order,
    outcome: Delivered,
    /// The delivery it is of, as [`Deliveries`] holds it.
    live: Arc<AtomicBool>,
}

impl Deliveries {
    /// Adds the deliveries that begin now to `due`. `reach` gives the conversations of a
    /// service by its id.
    pub fn due(
        &mut self,
        world: &World,
        pull: bool,
        now: u64,
        reach: impl Fn(&str) -> Option<Arc<dyn Conversation>>,
        due: &mut Due,
    ) {
        let Orders {
            orders,
            events,
            next_ms,
        } = world.report_orders(pull, now);
        due.events.extend(events);
        due.next_ms = due.next_ms.into_iter().chain(next_ms).min();
        for order in orders {
            due.events.push(order.event());
            let Some(on) = reach(&order.place.source.service) else {
                let why = format!("no {} in this build", order.place.source.service);
                due.events.push(order.ended(Delivered::Refused(why.into())));
                continue;
            };
            let live = Arc::new(AtomicBool::new(true));
            self.live.insert(order.key.clone(), Arc::clone(&live));
            let (texts, lost) = (self.texts.clone(), (order.clone(), Arc::clone(&live)));
            let asked = std::time::Instant::now();
            due.work.push(Work::blocking_or(
                move || {
                    let may = || {
                        live.load(Ordering::Acquire)
                            && asked.elapsed() < std::time::Duration::from_millis(WRITE_MS)
                    };
                    let outcome = crate::work::block_on(order.deliver(&*on, texts.as_ref(), &may));
                    Ended {
                        order,
                        outcome,
                        live,
                    }
                },
                move |why| Ended {
                    order: lost.0,
                    outcome: Delivered::Unsure(why.into()),
                    live: lost.1,
                },
            ));
        }
    }

    /// Takes the end of a delivery, unless another has begun in its place.
    pub fn settled(&mut self, ended: Ended, world: &World) -> Outcome {
        let key = &ended.order.key;
        let current = self
            .live
            .get(key)
            .is_some_and(|live| Arc::ptr_eq(live, &ended.live));
        let event = if current {
            self.live.remove(key);
            world.report_ended(&ended.order, ended.outcome)
        } else {
            None
        };
        Outcome::Done {
            events: event.into_iter().collect(),
            effects: Vec::new(),
        }
    }

    /// Stops the deliveries of projects this daemon no longer decides for.
    pub fn claims_changed(&mut self, world: &World) {
        self.live.retain(|key, live| {
            let held = world.decides(&Stream::Project(key.0.clone()));
            if !held {
                live.store(false, Ordering::Release);
            }
            held
        });
    }
}

impl Execution {
    pub fn report_key(&self) -> String {
        format!("schedule/{}/report", self.id)
    }
    pub fn marker(&self) -> String {
        made_marker(&self.window.project, &self.run.name, &self.id)
    }

    /// Whether a session wrote the report itself.
    pub(crate) fn noted(&self) -> bool {
        self.session() && self.result == Some(ResultOfRun::Passed)
    }

    /// The report of a run that wrote none.
    pub(crate) fn summary(&self) -> String {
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

    fn head(&self) -> String {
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
    pub(crate) fn texts(&self) -> impl Iterator<Item = &String> {
        self.log.iter().chain(&self.report)
    }
}

impl World {
    /// The project's source of issues, or of pull requests, when it has one.
    pub fn schedule_source(&self, p: &ProjectId, pull: bool) -> Option<Source> {
        let project = self.projects.get(p)?;
        let (service, name) = if pull {
            (&project.code_host, &project.repo)
        } else {
            (&project.tracker, &project.name)
        };
        (!service.is_empty() && !name.is_empty()).then(|| Source {
            pull,
            service: service.clone(),
            name: name.clone(),
        })
    }

    /// Where the run's report goes: the issue its schedule names, or the issue or
    /// pull request of the last change that started it.
    pub(crate) fn report_place(&self, p: &ProjectId, run: &crate::schedule::Run) -> Option<Place> {
        let (pull, key) = match run.work.option("report_on")? {
            "event" => run.input.payload.as_ref()?.event.detail.subject()?,
            named => (false, named.strip_prefix("issue:")?),
        };
        Some(Place {
            source: self.schedule_source(p, pull)?,
            key: key.to_owned(),
        })
    }

    fn look(&self, p: &ProjectId, runs: Vec<(String, u64, u64)>) -> Look {
        Look {
            sources: [false, true]
                .into_iter()
                .filter_map(|pull| self.schedule_source(p, pull))
                .collect(),
            runs,
        }
    }

    /// The look for what earlier runs of the schedule of `e` made, empty with no such run.
    pub fn look_before(&self, e: &Execution, now: u64) -> Look {
        let p = &e.window.project;
        let runs = self
            .schedule_queues
            .get(p)
            .into_iter()
            .flat_map(|q| q.recent.values())
            .filter(|r| r.name == e.run.name && now < r.to_ms.saturating_add(WINDOW_MS))
            .map(|r| (made_marker(p, &r.name, &r.run), r.from_ms, r.to_ms))
            .chain(
                self.schedule_runs
                    .values()
                    .filter(|r| {
                        &r.window.project == p
                            && r.run.name == e.run.name
                            && r.run.id < e.run.id
                            && r.result.is_none()
                    })
                    .filter_map(|r| Some((r.marker(), r.started_ms?, now))),
            )
            .collect();
        self.look(p, runs)
    }

    /// The look for what the ended run `e` made.
    pub fn look_after(&self, e: &Execution) -> Look {
        let runs = e
            .started_ms
            .zip(e.ended_ms)
            .map(|(from, to)| (e.marker(), from, to));
        self.look(&e.window.project, runs.into_iter().collect())
    }

    /// `made` with the address of each entry, for those of a source the project still has.
    pub fn linked(&self, p: &ProjectId, mut made: Made) -> Made {
        let at = self.addresses.get(p);
        for link in &mut made.links {
            let place = &link.place;
            if self.schedule_source(p, place.source.pull).as_ref() == Some(&place.source) {
                let template = at.and_then(|a| {
                    if place.source.pull {
                        a.pull.as_ref()
                    } else {
                        a.issue.as_ref()
                    }
                });
                link.url = template
                    .filter(|t| t.starts_with("https://") || t.starts_with("http://"))
                    .map(|t| t.replace("{}", &place.key));
            }
        }
        made
    }

    /// The deliveries this daemon begins now for issues, or for pull requests.
    pub fn report_orders(&self, pull: bool, now: u64) -> Orders {
        let mut out = Orders::default();
        for (key, d) in &self.schedule_reports {
            if d.place.source.pull != pull
                || (d.sent.is_none() && !d.pending(d.wanted))
                || !self.decides(&Stream::Project(key.0.clone()))
                || self.projects.get(&key.0).is_none_or(|p| p.leaving)
            {
                continue;
            }
            if let Some(sent) = d.sent.as_ref().filter(|s| now < s.until_ms) {
                out.next_ms = Some(out.next_ms.map_or(sent.until_ms, |n| n.min(sent.until_ms)));
                continue;
            }
            let Some(e) = self.schedule_runs.get(&(key.0.clone(), d.wanted)) else {
                continue;
            };
            let order = Order {
                key: key.clone(),
                sent: Sent {
                    run: d.wanted,
                    until_ms: now.saturating_add(SENT_MS),
                    again: d.sent.is_some(),
                },
                place: d.place.clone(),
                comment: d.comment.clone(),
                unsure: d.unsure,
                absent: d.absent,
                text_key: e.report_key(),
                head: e.head(),
                marker: report_marker(&key.0, &key.1),
                run_marker: run_marker(&e.id),
            };
            if self.schedule_source(&key.0, pull).as_ref() == Some(&d.place.source) {
                out.orders.push(order);
            } else {
                out.events.push(order.event());
                out.events.push(
                    order.ended(Delivered::Refused(
                        format!(
                            "{} {} is of a source {} no longer has",
                            d.place.word(),
                            d.place.key,
                            key.0
                        )
                        .into(),
                    )),
                );
            }
        }
        out
    }

    /// The event for how a delivery ended, when this daemon still waits for it.
    pub fn report_ended(&self, order: &Order, outcome: Delivered) -> Option<Event> {
        (self.decides(&Stream::Project(order.key.0.clone()))
            && self
                .schedule_reports
                .get(&order.key)
                .is_some_and(|d| d.sent.as_ref() == Some(&order.sent)))
        .then(|| order.ended(outcome))
    }

    fn want_report(&mut self, p: &ProjectId, run: u64) {
        let Some(e) = self.schedule_runs.get(&(p.clone(), run)) else {
            return;
        };
        let (
            Some(place),
            Some(ResultOfRun::Passed | ResultOfRun::Skipped(_) | ResultOfRun::Failed(_)),
        ) = (&e.report_on, &e.result)
        else {
            return;
        };
        let d = self
            .schedule_reports
            .entry((p.clone(), e.run.name.clone(), place.digest()))
            .or_insert_with(|| Delivery {
                place: place.clone(),
                comment: None,
                wanted: run,
                settled: 0,
                failed: 0,
                sent: None,
                unsure: false,
                absent: false,
                problem: None,
            });
        d.wanted = d.wanted.max(run);
    }

    /// Applies what a schedule's reports and kept runs change, before its queue does.
    pub(crate) fn apply_report(&mut self, p: &ProjectId, name: &str, at: u64, change: &Change) {
        match change {
            Change::Finished { id, .. } => {
                let Some(e) = self.schedule_runs.get(&(p.clone(), *id)) else {
                    return;
                };
                let (looking, past) = (
                    e.looking,
                    e.started_ms.map(|from_ms| Past {
                        name: name.to_owned(),
                        run: e.id.clone(),
                        from_ms,
                        to_ms: e.ended_ms.unwrap_or(at),
                    }),
                );
                if let Some(q) = self.schedule_queues.get_mut(p) {
                    q.recent
                        .retain(|_, r| at < r.to_ms.saturating_add(WINDOW_MS));
                    q.recent.extend(past.map(|r| (*id, r)));
                }
                if !looking {
                    self.want_report(p, *id);
                }
            }
            Change::Made { id, made } => {
                let Some(e) = self.schedule_runs.get_mut(&(p.clone(), *id)) else {
                    return;
                };
                if std::mem::take(&mut e.looking) {
                    e.made = Some(made.clone());
                    self.want_report(p, *id);
                }
            }
            Change::Sending { to, sent } => {
                let key = (p.clone(), name.to_owned(), to.clone());
                if let Some(d) = self.schedule_reports.get_mut(&key)
                    && d.wanted == sent.run
                {
                    d.unsure |= d.comment.is_none() && d.sent.is_some();
                    d.sent = Some(sent.clone());
                }
            }
            Change::Sent { to, sent, outcome } => {
                let key = (p.clone(), name.to_owned(), to.clone());
                let Some(d) = self
                    .schedule_reports
                    .get_mut(&key)
                    .filter(|d| d.sent.as_ref() == Some(sent))
                else {
                    return;
                };
                let problem = match outcome {
                    Delivered::Kept(id) => {
                        d.comment = Some(id.clone());
                        (d.settled, d.sent) = (sent.run, None);
                        (d.unsure, d.absent) = (false, false);
                        None
                    }
                    Delivered::Unsure(why) => {
                        d.unsure |= d.comment.is_none();
                        if sent.again {
                            (d.failed, d.sent) = (sent.run, None);
                        }
                        Some(why.clone())
                    }
                    Delivered::Refused(why) => {
                        (d.failed, d.sent) = (sent.run, None);
                        Some(why.clone())
                    }
                    Delivered::Absent => {
                        (d.failed, d.sent, d.absent) = (sent.run, None, true);
                        Some(
                            format!(
                                "a comment on {} {} may have been made, and none was found",
                                d.place.word(),
                                d.place.key
                            )
                            .into(),
                        )
                    }
                };
                d.problem = problem;
            }
            Change::Pruned { runs } => self.prune(p, name, runs),
            _ => {}
        }
    }

    fn prune(&mut self, p: &ProjectId, name: &str, runs: &[u64]) {
        for id in runs {
            let Some(e) = self.schedule_runs.remove(&(p.clone(), *id)) else {
                continue;
            };
            for key in e.texts() {
                self.texts.remove(&(p.clone(), key.clone()));
            }
            if let Some(entry) = self
                .schedule_queues
                .get_mut(p)
                .and_then(|q| q.entries.get_mut(name))
            {
                entry.keep_place(&e);
                entry.went_wrong.remove(id);
            }
        }
    }

    /// The runs of `p`, or of every project, that went wrong and that none has set right.
    pub(crate) fn runs_gone_wrong(&self, p: Option<&ProjectId>) -> BTreeSet<(ProjectId, u64)> {
        let entries = |(p, q): (&ProjectId, &crate::schedule::Queue)| {
            let runs = q.entries.values().flat_map(|e| &e.went_wrong);
            runs.map(|run| (p.clone(), *run)).collect::<Vec<_>>()
        };
        self.schedule_queues
            .iter()
            .filter(|(of, _)| p.is_none_or(|p| p == *of))
            .flat_map(entries)
            .collect()
    }

    /// The run that went wrong by `change`, now applied, and what its notice says.
    pub(crate) fn run_gone_wrong(
        &self,
        p: &ProjectId,
        name: &str,
        change: &Change,
    ) -> Option<(u64, RunOutcome, String)> {
        let queue = self.schedule_queues.get(p)?;
        let wrong = &queue.entries.get(name)?.went_wrong;
        let (id, outcome, text) = match change {
            Change::Finished { id, result } => {
                let text = match result {
                    ResultOfRun::Passed | ResultOfRun::Skipped(_) => return None,
                    ResultOfRun::Failed(why) => format!("failed: {}", why.text()),
                    ResultOfRun::Refused(why) => format!("could not start: {}", why.text()),
                    ResultOfRun::Unavailable => "could not start: no part runs it".into(),
                };
                (*id, RunOutcome::Failed, text)
            }
            Change::Elapsed {
                missed: Some(missed),
                ..
            } => (
                queue.serial,
                RunOutcome::Missed,
                format!("missed {}", missed.words()),
            ),
            _ => return None,
        };
        wrong
            .contains(&id)
            .then(|| (id, outcome, format!("schedule {name} of {p} {text}")))
    }

    /// The text keys of the runs a prune takes away.
    pub(crate) fn pruned_texts(&self, p: &ProjectId, runs: &[u64]) -> Vec<String> {
        runs.iter()
            .filter_map(|id| self.schedule_runs.get(&(p.clone(), *id)))
            .flat_map(|e| e.texts().cloned())
            .collect()
    }

    /// The event that removes a schedule's oldest ended runs past the number it keeps.
    pub(crate) fn schedule_prune(&self, p: &ProjectId, name: &str) -> Option<Event> {
        if !self.decides(&Stream::Project(p.clone())) {
            return None;
        }
        let keep = self
            .schedule_plans
            .get(p)
            .and_then(|plan| plan.entries.get(name))
            .map(|d| d.schedule.work.keep())?;
        let entry = self
            .schedule_queues
            .get(p)
            .and_then(|q| q.entries.get(name));
        let awaited = |id: u64| {
            entry
                .and_then(|e| e.waiting.as_ref())
                .is_some_and(|w| w.causes.contains(&crate::schedule::Cause::Retry(id)))
                || self
                    .schedule_reports
                    .iter()
                    .any(|((of, n, _), d)| of == p && n == name && d.pending(id))
        };
        let runs: Vec<u64> = self
            .schedule_runs
            .range((p.clone(), 0)..=(p.clone(), u64::MAX))
            .map(|(_, e)| e)
            .filter(|e| e.run.name == name && e.result.is_some())
            .rev()
            .skip(keep)
            .filter(|e| e.phase == Phase::Ended && e.cleaned && !e.looking && !awaited(e.run.id))
            .map(|e| e.run.id)
            .collect();
        (!runs.is_empty()).then(|| Event::ScheduleChanged {
            project: p.clone(),
            name: name.to_owned(),
            change: Box::new(Change::Pruned { runs }),
        })
    }

    pub(crate) fn schedule_prunes(&self) -> Vec<Event> {
        self.schedule_plans
            .iter()
            .flat_map(|(p, plan)| plan.entries.keys().map(move |name| (p, name)))
            .filter_map(|(p, name)| self.schedule_prune(p, name))
            .collect()
    }

    pub(crate) fn report_problems(&self) -> Vec<(String, String)> {
        let comments = self
            .schedule_reports
            .iter()
            .filter_map(|((p, name, _), d)| {
                let why = d.problem.as_ref()?;
                Some((
                    format!(
                        "schedules of {p}, {name} report on {} {}",
                        d.place.word(),
                        d.place.key
                    ),
                    why.text().to_owned(),
                ))
            });
        let mut newest = BTreeMap::new();
        for e in self.schedule_runs.values() {
            if let Some(made) = e.made.as_ref().or(e.found.as_ref()) {
                newest.insert((&e.window.project, &e.run.name), made);
            }
        }
        let looks = newest
            .into_iter()
            .filter(|(_, made)| !made.missed.is_empty())
            .map(|((p, name), made)| {
                let why: Vec<_> = made.missed.iter().map(Diagnostic::text).collect();
                (
                    format!("schedules of {p}, what {name} made"),
                    why.join("; "),
                )
            });
        comments.chain(looks).collect()
    }
}

#[cfg(test)]
#[path = "schedule_report_tests.rs"]
mod tests;
