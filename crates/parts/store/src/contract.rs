//! What a store does, whichever service keeps it.

use std::future::Future;
use std::pin::Pin;

use temet_work_core::cases::{Case, CaseBody, CaseRow, CaseWhole};
use temet_work_core::ids::{IssueId, ProjectId};
use temet_work_core::model::{Decision, DecisionKind, Note, NoteKind};
use temet_work_core::records::{RECORDS_PAGE, Record, Text};
use temet_work_core::{Batch, Event, Loaded, Object, ObjectKey, Stream};

/// A call to a store: a future the daemon runs away from its loop.
pub type Call<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Why a store could not load or commit, in a line a person reads: under
/// Problems, and in the reply to each request whose batch was not kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoreError(pub String);

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for StoreError {}

/// Where a reader stands in the kept events: past every event before it in
/// the order a store delivers them: by the transaction that wrote them, then
/// by position, counting only transactions that have finished.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Cursor {
    /// The transaction that wrote the event, as the store numbers them.
    pub xid: u64,
    /// The event's position in the store, unique and growing.
    pub position: u64,
}

/// One kept event, as a reader gets it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Followed {
    /// Where a reader stands once it has this event.
    pub cursor: Cursor,
    /// When it was applied, in milliseconds since 1970.
    pub at_ms: u64,
    /// The stream it belongs to.
    pub stream: Stream,
    /// Its number in its stream, from 1, with no gaps.
    pub seq: u64,
    /// The daemon that committed it, as the store names it, so a daemon
    /// passes over its own events read back.
    pub daemon: String,
    /// The event.
    pub event: Event,
}

/// A kept event this build cannot read: one a newer build wrote. A reader
/// stops in front of it and never passes it, so the daemon pauses the work
/// of its project until it is upgraded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unread {
    /// Where it is in the kept events.
    pub cursor: Cursor,
    /// The stream it belongs to.
    pub stream: Stream,
    /// Its kind, as the build that wrote it names it.
    pub kind: String,
    /// Why this build cannot read it.
    pub why: String,
}

/// A page of events after a cursor.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Page {
    /// The events, in the order the store delivers them.
    pub events: Vec<Followed>,
    /// Where to ask from for the next page: the cursor of the last event, or
    /// the one asked from when the page is empty.
    pub next: Cursor,
    /// Whether the page stopped at its limit, so more may follow at once.
    pub more: bool,
    /// The event the page stopped in front of because this build cannot
    /// read it; `next` stays before it.
    pub unread: Option<Unread>,
}

/// A lease on a stream, under which one daemon alone writes it (a project's
/// claim covers its issues too). It lapses at `until_ms` unless renewed; a
/// takeover moves its epoch, so a commit under the old epoch writes nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Claim {
    /// What it is a claim on.
    pub on: Stream,
    /// How many times the claim has changed hands, from 1.
    pub epoch: u64,
    /// When it lapses unless renewed, in milliseconds since 1970, by the
    /// store's clock.
    pub until_ms: u64,
}

/// A claim and the daemon that holds it, as [`Store::claims`] lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Held {
    /// The daemon, as the store names it.
    pub daemon: String,
    /// Its claim.
    pub claim: Claim,
}

/// Every claim a store holds, with the store's time, so a daemon can tell a
/// lapsed one by the same clock that lapses it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Holders {
    /// The store's time, in milliseconds since 1970.
    pub now_ms: u64,
    /// The claims, each with its daemon.
    pub held: Vec<Held>,
}

pub(crate) async fn read_runs(
    store: &(impl Store + ?Sized),
    issue: IssueId,
) -> Result<Vec<Happened>, StoreError> {
    let all = every_event(store).await?;
    let on = Stream::Issue(issue);
    Ok(all
        .into_iter()
        .filter(|f| f.stream == on && temet_work_core::runs::is_read(&f.event))
        .map(|f| Happened {
            at_ms: f.at_ms,
            event: f.event,
        })
        .collect())
}

/// How long a store keeps what it may let go, counted back from `now_ms`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Retention {
    /// The time now, in milliseconds since 1970.
    pub now_ms: u64,
    /// How long after its issue is done an agent's state changes are kept.
    pub agent_changes_ms: u64,
    /// How long after it finished an outside client's write is kept.
    pub writes_ms: u64,
}

/// One day, in milliseconds.
pub const DAY_MS: u64 = 24 * 60 * 60 * 1000;

impl Retention {
    /// The windows the settings `keep_agent_changes` and `keep_writes` give,
    /// in days.
    pub fn days(now_ms: u64, agent_changes: u64, writes: u64) -> Self {
        Self {
            now_ms,
            agent_changes_ms: agent_changes.saturating_mul(DAY_MS),
            writes_ms: writes.saturating_mul(DAY_MS),
        }
    }
}

/// What a prune let go.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pruned {
    /// Agent state changes ([`Event::AgentChanged`]) deleted.
    pub agent_changes: u64,
    /// Finished writes deleted; the events that asked for and finished them
    /// stay.
    pub writes: u64,
}

/// The most rows one history read gives.
pub const PAGE_ROWS: usize = 50;

/// The most bytes of text one history read gives: the rows after the one that
/// passes it wait for the next page.
pub const PAGE_BYTES: usize = 64 * 1024;

/// A page of a history read: at most [`PAGE_ROWS`] rows and about
/// [`PAGE_BYTES`] bytes of their text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paged<T> {
    /// The rows, in the read's order.
    pub rows: Vec<T>,
    /// Where the next page starts, when there is one: the position to give as
    /// `after`.
    pub next: Option<u64>,
}

impl<T> Default for Paged<T> {
    fn default() -> Self {
        Self {
            rows: Vec::new(),
            next: None,
        }
    }
}

impl<T> Paged<T> {
    /// The first rows of `rows` (each with its position and size in bytes, in
    /// the read's order) that fit a page; `next` is the position of the last
    /// one kept when more follow. One row is always kept, however large.
    pub fn of(rows: impl IntoIterator<Item = (u64, T, usize)>) -> Self {
        let mut out = Self::default();
        let mut bytes = 0;
        let mut last = None;
        for (position, row, size) in rows {
            if out.rows.len() == PAGE_ROWS || (!out.rows.is_empty() && bytes + size > PAGE_BYTES) {
                out.next = last;
                break;
            }
            bytes += size;
            last = Some(position);
            out.rows.push(row);
        }
        out
    }
}

/// An event as an issue's timeline shows it: when, and what.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Happened {
    /// When it was applied, in milliseconds since 1970.
    pub at_ms: u64,
    /// The event.
    pub event: Event,
}

/// Every kept event of `store`, oldest first, read a thousand at a time: what
/// the history reads of a store with no queries of its own scan.
async fn every_event(store: &(impl Store + ?Sized)) -> Result<Vec<Followed>, StoreError> {
    let mut out = Vec::new();
    let mut after = Cursor::default();
    loop {
        let page = store.events_after(after, Vec::new(), 1000).await?;
        after = page.next;
        let more = page.more;
        out.extend(page.events);
        if !more {
            return Ok(out);
        }
    }
}

/// The note a kept event records, with its time, when it records one.
fn noted(f: &Followed) -> Option<Note> {
    match &f.event {
        Event::NoteWritten { note } => {
            let mut n = note.clone();
            n.at = f.cursor.position;
            n.at_ms = f.at_ms;
            Some(n)
        }
        _ => None,
    }
}

/// Whether `text` holds every word of `words`, ignoring case: how a store
/// with no text index searches notes.
pub fn matches_words(text: &str, words: &str) -> bool {
    let text = text.to_lowercase();
    words
        .split_whitespace()
        .all(|w| text.contains(&w.to_lowercase()))
}

/// The next update from a shared store.
pub enum Update {
    Events(Page),
    Progress {
        origin: String,
        transitions: Vec<temet_work_core::follow::CommandProgress>,
    },
}

/// A reader that follows the kept events of some kinds as they are committed.
pub trait Follower: Send {
    /// The next events of its kinds after its cursor, waiting until there is
    /// at least one; its cursor moves past them.
    fn next(&mut self) -> Call<'_, Result<Page, StoreError>>;

    /// The next event page or transient notice, without moving the event cursor for notices.
    fn next_update(&mut self) -> Call<'_, Result<Update, StoreError>> {
        Box::pin(async { self.next().await.map(Update::Events) })
    }
}

/// Where temet-work keeps its events and objects; the daemon's writer task is
/// the only caller of [`Store::commit`]. By default, for a store one daemon keeps
/// alone, every claim is granted, none is taken over and nothing follows events.
pub trait Store: Send + Sync {
    /// The name this handle's daemon goes by in the store, which its claims
    /// and the events it commits carry ([`Followed::daemon`]); empty for a
    /// store one daemon keeps alone.
    fn daemon(&self) -> String {
        String::new()
    }

    /// Everything kept, as the last commit that returned left it, but for
    /// the plan and review rounds of a done issue, which a store may keep back
    /// and name in [`Loaded::held_out`]: [`Store::issue`] gives them.
    fn load(&self) -> Call<'_, Result<Loaded, StoreError>>;

    /// The issue an agent belongs to, including an ended agent of a done issue.
    fn agent_issue(
        &self,
        agent: temet_work_core::ids::AgentId,
    ) -> Call<'_, Result<Option<IssueId>, StoreError>> {
        Box::pin(async move {
            let all = whole(self).await?;
            Ok(all.objects.iter().find_map(|(_, object)| match object {
                Object::Agent(a) if a.id == agent => a.issue.clone(),
                _ => None,
            }))
        })
    }

    /// Every object of the issue `id`: the issue, its plan and its rounds;
    /// none when the store holds no such issue. `temet-work issue` reads a
    /// done issue's through it.
    fn issue(&self, id: IssueId) -> Call<'_, Result<Loaded, StoreError>> {
        Box::pin(async move {
            let all = self.load().await?;
            Ok(Loaded {
                objects: all
                    .objects
                    .into_iter()
                    .filter(|(k, o)| of_issue(k, o, &id))
                    .collect(),
                held_out: Default::default(),
                after: Default::default(),
            })
        })
    }

    /// Deletes, a thousand rows at a time, the agent state changes of issues done
    /// longer ago than `keep`'s window, and the writes that finished longer ago.
    /// The agents themselves stay as they were. A store that keeps everything deletes nothing.
    fn prune(&self, keep: Retention) -> Call<'_, Result<Pruned, StoreError>> {
        let _ = keep;
        Box::pin(async { Ok(Pruned::default()) })
    }

    /// Keeps `batches`, the whole of an older store's history, in a store
    /// that holds no event yet, all or none. It refuses a store that holds
    /// one, so an import never runs twice.
    fn import(&self, batches: Vec<Batch>) -> Call<'_, Result<(), StoreError>> {
        Box::pin(async move {
            let first = self.events_after(Cursor::default(), Vec::new(), 1).await?;
            if !first.events.is_empty() {
                return Err(StoreError(
                    "the store already holds events: an import goes into an empty one".into(),
                ));
            }
            self.commit(batches).await
        })
    }

    /// The notes on `issue`, oldest first, of `kind` and written by `stage`
    /// when given, after the position `after`: a page of them.
    fn notes(
        &self,
        issue: IssueId,
        kind: Option<NoteKind>,
        stage: Option<String>,
        after: Option<u64>,
    ) -> Call<'_, Result<Paged<Note>, StoreError>> {
        Box::pin(async move {
            let all = every_event(self).await?;
            Ok(Paged::of(all.iter().filter_map(|f| {
                let n = noted(f)?;
                let wanted = n.issue == issue
                    && kind.is_none_or(|k| n.kind == k)
                    && stage.as_ref().is_none_or(|s| n.stage.as_ref() == Some(s))
                    && after.is_none_or(|a| f.cursor.position > a);
                let size = n.text.len();
                wanted.then_some((f.cursor.position, n, size))
            })))
        })
    }

    /// The notes on every issue whose text holds `words`, newest first, on
    /// `project`'s issues and of `kind` when given, before the position
    /// `after`: a page of them.
    fn search_notes(
        &self,
        words: String,
        project: Option<ProjectId>,
        kind: Option<NoteKind>,
        after: Option<u64>,
    ) -> Call<'_, Result<Paged<Note>, StoreError>> {
        Box::pin(async move {
            let all = every_event(self).await?;
            Ok(Paged::of(all.iter().rev().filter_map(|f| {
                let n = noted(f)?;
                let wanted = matches_words(&n.text, &words)
                    && project.as_ref().is_none_or(|p| n.issue.project == *p)
                    && kind.is_none_or(|k| n.kind == k)
                    && after.is_none_or(|a| f.cursor.position < a);
                let size = n.text.len();
                wanted.then_some((f.cursor.position, n, size))
            })))
        })
    }

    /// The events of `issue`'s stream that [`temet_work_core::runs`] reads,
    /// oldest first: its agents' ends and errors but none of their other
    /// state changes.
    fn runs(&self, issue: IssueId) -> Call<'_, Result<Vec<Happened>, StoreError>> {
        Box::pin(read_runs(self, issue))
    }

    /// The newest `limit` changes of one kind on a project's stream, newest first.
    fn recent_changes(
        &self,
        _project: ProjectId,
        _kind: temet_work_core::repository_change::Kind,
        _limit: usize,
    ) -> Call<'_, Result<Vec<temet_work_core::repository_change::Change>, StoreError>> {
        Box::pin(async {
            Err(StoreError(
                "this store does not offer repository changes".into(),
            ))
        })
    }

    /// One page after a public id on a project's stream, filtered after resolving the cursor.
    fn repository_changes(
        &self,
        _project: ProjectId,
        _after: Option<String>,
        _kind: Option<temet_work_core::repository_change::Kind>,
    ) -> Call<'_, Result<temet_work_core::repository_change::Page, StoreError>> {
        Box::pin(async {
            Err(StoreError(
                "this store does not offer repository changes".into(),
            ))
        })
    }

    /// What happened to `issue`, oldest first, after the position `after`: a
    /// page of its stream's events.
    fn timeline(
        &self,
        issue: IssueId,
        after: Option<u64>,
    ) -> Call<'_, Result<Paged<Happened>, StoreError>> {
        Box::pin(async move {
            let all = every_event(self).await?;
            let on = Stream::Issue(issue);
            Ok(Paged::of(all.into_iter().filter_map(|f| {
                let wanted = f.stream == on && after.is_none_or(|a| f.cursor.position > a);
                let size = format!("{:?}", f.event).len();
                wanted.then_some((
                    f.cursor.position,
                    Happened {
                        at_ms: f.at_ms,
                        event: f.event,
                    },
                    size,
                ))
            })))
        })
    }

    /// The newest events a person sees in Activity before a stream position, and how
    /// many such events precede the page.
    fn timeline_before(
        &self,
        issue: IssueId,
        before: Option<u64>,
        limit: usize,
    ) -> Call<'_, Result<temet_work_core::pane::TimelineRead, StoreError>> {
        Box::pin(async move {
            let on = Stream::Issue(issue);
            let mut rows: Vec<_> = every_event(self)
                .await?
                .into_iter()
                .filter(|f| {
                    f.stream == on
                        && before.is_none_or(|b| f.seq < b)
                        && temet_work_core::pane::shown(&f.event)
                })
                .collect();
            rows.sort_by_key(|f| std::cmp::Reverse(f.seq));
            let earlier = rows.len().saturating_sub(limit);
            rows.truncate(limit);
            Ok(temet_work_core::pane::TimelineRead {
                before: if earlier > 0 {
                    rows.last().map(|f| f.seq.to_string())
                } else {
                    None
                },
                earlier,
                entries: rows
                    .iter()
                    .map(|f| temet_work_core::pane::Entry::of(f.at_ms, &f.event))
                    .collect(),
            })
        })
    }

    /// The decisions made on `issue`, oldest first, each as it stands now
    /// (overturned or not), after the position `after`: a page of them.
    fn decisions(
        &self,
        issue: IssueId,
        after: Option<u64>,
    ) -> Call<'_, Result<Paged<Decision>, StoreError>> {
        Box::pin(async move {
            let all = every_event(self).await?;
            let mut made: Vec<(u64, Decision)> = Vec::new();
            for f in &all {
                match &f.event {
                    Event::DecisionMade { decision } if decision.issue == issue => {
                        made.push((f.cursor.position, decision.clone()));
                    }
                    Event::DecisionOverturned {
                        decision,
                        to,
                        reason,
                        ..
                    } => {
                        if let Some((_, d)) = made.iter_mut().find(|(_, d)| d.id == *decision) {
                            d.overturned_to = Some(*to);
                            d.overturn_reason.clone_from(reason);
                        }
                    }
                    _ => {}
                }
            }
            Ok(Paged::of(made.into_iter().filter_map(|(p, d)| {
                let size = d.reason.len() + d.question.len();
                after.is_none_or(|a| p > a).then_some((p, d, size))
            })))
        })
    }

    /// The records of `kind` under `project`, newest write first, whose key
    /// starts with `prefix` and whose version is below `after` when given: at
    /// most [`RECORDS_PAGE`], with the `after` for the next page if there are more.
    fn records(
        &self,
        project: ProjectId,
        kind: String,
        prefix: Option<String>,
        after: Option<u64>,
    ) -> Call<'_, Result<RecordsPage, StoreError>> {
        Box::pin(async move {
            let all = self.load().await?;
            let mut rows: Vec<Record> = all
                .objects
                .into_values()
                .filter_map(|o| match o {
                    Object::Record(r)
                        if r.project == project
                            && r.kind == kind
                            && prefix
                                .as_ref()
                                .is_none_or(|p| r.key.starts_with(p.as_str()))
                            && after.is_none_or(|a| r.version < a) =>
                    {
                        Some(r)
                    }
                    _ => None,
                })
                .collect();
            rows.sort_by_key(|r| std::cmp::Reverse(r.version));
            rows.truncate(RECORDS_PAGE + 1);
            Ok(RecordsPage::of(rows))
        })
    }

    /// The text kept under `project` and `key`, with its text; none when
    /// there is none.
    fn text(&self, project: ProjectId, key: String) -> Call<'_, Result<Option<Text>, StoreError>> {
        Box::pin(async move {
            let mut all = self.load().await?;
            Ok(all
                .objects
                .remove(&ObjectKey::Text(project, key))
                .and_then(|o| match o {
                    Object::Text(t) => Some(t),
                    _ => None,
                }))
        })
    }

    /// `project`'s eval cases, by key, each without its diff and text: whether the store
    /// holds its diff and its text, and whether its issue ([`case_issue`]) recorded review
    /// as a round with points or a note by one of the [`REVIEW_STAGES`].
    fn cases(&self, project: ProjectId) -> Call<'_, Result<Vec<CaseRow>, StoreError>> {
        Box::pin(async move {
            let all = self.load().await?;
            let mut rows = Vec::new();
            for (k, o) in &all.objects {
                let (ObjectKey::Case(p, key), Object::Case(case)) = (k, o) else {
                    continue;
                };
                if *p != project {
                    continue;
                }
                let body = match all
                    .objects
                    .get(&ObjectKey::CaseBody(p.clone(), key.clone()))
                {
                    Some(Object::CaseBody(b)) => b.clone(),
                    _ => CaseBody::default(),
                };
                let has_text = match (&body.text, &case.text_key) {
                    (Some(_), _) => true,
                    (None, Some(t)) => self
                        .text(p.clone(), t.clone())
                        .await?
                        .is_some_and(|t| t.text.is_some()),
                    (None, None) => false,
                };
                let issue = self.issue(case_issue(case)).await?;
                let review = issue.objects.values().any(|o| match o {
                    Object::Round(r) => !r.points.is_empty(),
                    Object::Note(n) => by_review(n),
                    _ => false,
                });
                rows.push(CaseRow {
                    case: case.clone(),
                    has_diff: body.diff.is_some(),
                    has_text,
                    review,
                });
            }
            Ok(rows)
        })
    }

    /// The eval case of `project` under `key`, whole: its diff and text, and its issue's
    /// ([`case_issue`]) plan, review rounds, rulings and the notes of its
    /// [`REVIEW_STAGES`] in order. None when there is no such case.
    fn case(
        &self,
        project: ProjectId,
        key: String,
    ) -> Call<'_, Result<Option<CaseWhole>, StoreError>> {
        Box::pin(async move {
            let mut all = self.load().await?;
            let Some(Object::Case(case)) = all
                .objects
                .remove(&ObjectKey::Case(project.clone(), key.clone()))
            else {
                return Ok(None);
            };
            let body = match all
                .objects
                .remove(&ObjectKey::CaseBody(project.clone(), key))
            {
                Some(Object::CaseBody(b)) => b,
                _ => CaseBody::default(),
            };
            let text = match (body.text, &case.text_key) {
                (Some(t), _) => Some(t),
                (None, Some(k)) => self.text(project, k.clone()).await?.and_then(|t| t.text),
                (None, None) => None,
            };
            let issue = self.issue(case_issue(&case)).await?;
            let mut whole = CaseWhole {
                case,
                diff: body.diff,
                text,
                plan: None,
                rounds: Vec::new(),
                rulings: Vec::new(),
                notes: Vec::new(),
            };
            let mut rounds = std::collections::BTreeMap::new();
            for (k, o) in issue.objects {
                match (k, o) {
                    (ObjectKey::Plan(_), Object::Plan(p)) => whole.plan = Some(p),
                    (ObjectKey::Round(_, n), Object::Round(r)) => {
                        rounds.insert(n, r);
                    }
                    (_, Object::Decision(d)) if matches!(d.kind, DecisionKind::Ruling { .. }) => {
                        whole.rulings.push(d);
                    }
                    (_, Object::Note(n)) if by_review(&n) => whole.notes.push(n),
                    _ => {}
                }
            }
            whole.rounds = rounds.into_values().collect();
            whole.rulings.sort_by_key(|d| d.id.0);
            whole.notes.sort_by_key(|n| n.at);
            Ok(Some(whole))
        })
    }

    /// Lines on how the store is doing, for `temet-work status`: how long a
    /// round trip takes, and what each statement cost lately. None for a
    /// store with nothing to say.
    fn figures(&self) -> Call<'_, Result<Vec<String>, StoreError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// Takes a sample of what the store has done so far, which
    /// [`Store::figures`] counts the last hour from. The daemon calls it every
    /// few minutes.
    fn sample(&self) -> Call<'_, Result<(), StoreError>> {
        Box::pin(async { Ok(()) })
    }

    /// A round trip to the store that reads and writes nothing: Ok when the
    /// store answered.
    fn ping(&self) -> Call<'_, Result<(), StoreError>> {
        Box::pin(async { Ok(()) })
    }

    /// Keeps `batches` in order, all or none, once durable. It keeps nothing when another daemon
    /// holds or took over a written stream's claim, or a stream's last number in a shared store is
    /// not [`expected`]; the refusal names that claim or stream, as [`refused_on`] reads it.
    fn commit(&self, batches: Vec<Batch>) -> Call<'_, Result<(), StoreError>>;

    /// Up to `limit` kept events after `after`, of `kinds` ([`Event::kind`]),
    /// or of every kind when `kinds` is empty.
    fn events_after(
        &self,
        after: Cursor,
        kinds: Vec<String>,
        limit: usize,
    ) -> Call<'_, Result<Page, StoreError>>;

    /// A reader of the events of `kinds` (every kind when empty) after
    /// `after`, which waits for each commit that keeps one.
    fn follow(&self, after: Cursor, kinds: Vec<String>) -> Result<Box<dyn Follower>, StoreError> {
        let _ = (after, kinds);
        Err(StoreError(
            "this store is one daemon's alone: nothing follows its events".into(),
        ))
    }

    /// Broadcasts transient command progress. An empty batch signals a gap.
    fn notify_progress(
        &self,
        transitions: Vec<temet_work_core::follow::CommandProgress>,
    ) -> Call<'_, Result<(), StoreError>> {
        let _ = transitions;
        Box::pin(async { Ok(()) })
    }

    /// Takes the claim on `on` for this handle's daemon when it is free or
    /// already this daemon's; none when another daemon holds it, even lapsed:
    /// a lapsed claim moves only by [`Store::take_over`]. It never waits on another daemon.
    fn claim(&self, on: Stream) -> Call<'_, Result<Option<Claim>, StoreError>> {
        Box::pin(async move {
            Ok(Some(Claim {
                on,
                epoch: 1,
                until_ms: u64::MAX,
            }))
        })
    }

    /// Takes the claim on the first ready issue of `projects`, in the tracker's order, that no
    /// daemon holds; none when there is none. An issue another daemon is claiming at the same
    /// moment is passed over, never waited for.
    fn claim_next(&self, projects: Vec<ProjectId>) -> Call<'_, Result<Option<Claim>, StoreError>> {
        let _ = projects;
        Box::pin(async { Ok(None) })
    }

    /// Takes over `seen`, a claim another daemon holds, when it is still as
    /// seen and has lapsed by the store's clock; none otherwise, and always none
    /// for a lone daemon's store. The old holder's later commits keep nothing.
    fn take_over(&self, seen: Claim) -> Call<'_, Result<Option<Claim>, StoreError>> {
        let _ = seen;
        Box::pin(async { Ok(None) })
    }

    /// Every claim the store holds, with its daemon, and the store's time.
    fn claims(&self) -> Call<'_, Result<Holders, StoreError>> {
        Box::pin(async { Ok(Holders::default()) })
    }

    /// Moves on the lapse of every claim this handle holds, and gives those it
    /// still holds; one another daemon took over is dropped from the handle.
    fn renew(&self) -> Call<'_, Result<Vec<Claim>, StoreError>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    /// Ends now the lease of each of `streams` this handle holds, and drops it from the
    /// handle. The claim stays the daemon's, lapsed, until [`Store::take_over`] moves it.
    fn release(&self, streams: Vec<Stream>) -> Call<'_, Result<(), StoreError>> {
        let _ = streams;
        Box::pin(async { Ok(()) })
    }
}

/// A page of records, newest write first, as [`Store::records`] gives it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordsPage {
    /// The records, at most [`RECORDS_PAGE`].
    pub records: Vec<Record>,
    /// The version to pass as `after` for the next page; none on the last.
    pub next: Option<u64>,
}

impl RecordsPage {
    /// The page `rows` make, newest first, read with one more than a page
    /// so the last says whether more follow.
    pub fn of(mut rows: Vec<Record>) -> Self {
        let next = if rows.len() > RECORDS_PAGE {
            rows.truncate(RECORDS_PAGE);
            rows.last().map(|r| r.version)
        } else {
            None
        };
        Self {
            records: rows,
            next,
        }
    }
}

/// The stages whose notes on a case's issue are review: a case whose issue
/// has one is a review case, and `temet-work case` shows them.
pub const REVIEW_STAGES: [&str; 2] = ["review", "arbitrate"];

/// Whether a review stage ([`REVIEW_STAGES`]) wrote `note`.
pub fn by_review(note: &Note) -> bool {
    note.stage
        .as_deref()
        .is_some_and(|s| REVIEW_STAGES.contains(&s))
}

/// The issue whose plan and review a case is read with: its own, or for a
/// canary the kept case it copies.
pub fn case_issue(case: &Case) -> IssueId {
    IssueId {
        project: case.project.clone(),
        key: case.canary_of.clone().unwrap_or_else(|| case.key.clone()),
    }
}

/// Whether `key` is one of the issue `id`'s objects: the issue, its plan or a
/// round.
pub fn of_issue(key: &ObjectKey, object: &Object, id: &IssueId) -> bool {
    match (key, object) {
        (ObjectKey::Issue(i) | ObjectKey::Plan(i) | ObjectKey::Round(i, _), _) => i == id,
        (_, Object::Note(n)) => n.issue == *id,
        (_, Object::Decision(d)) => d.issue == *id,
        (_, Object::Agent(a)) => a.issue.as_ref() == Some(id),
        _ => false,
    }
}

/// Everything `store` keeps: what it loads, with what it holds back of each
/// done issue (its plan, rounds, notes, decisions and agents) read through
/// [`Store::issue`].
pub async fn whole(store: &(impl Store + ?Sized)) -> Result<Loaded, StoreError> {
    let mut all = store.load().await?;
    let mut held: std::collections::BTreeSet<IssueId> =
        std::mem::take(&mut all.held_out).into_keys().collect();
    held.extend(all.objects.iter().filter_map(|(k, o)| match (k, o) {
        (ObjectKey::Issue(id), Object::Issue { issue, .. })
            if issue.stage == temet_work_core::model::Stage::Done =>
        {
            Some(id.clone())
        }
        _ => None,
    }));
    for id in held {
        all.objects.extend(store.issue(id).await?.objects);
    }
    Ok(all)
}

/// The claims a commit of `batches` is checked against: each of `held` on a
/// stream the batches write, or on such a stream's project, with its epoch.
pub fn checked_claims(
    batches: &[Batch],
    held: &std::collections::BTreeMap<Stream, u64>,
) -> std::collections::BTreeMap<Stream, u64> {
    let mut out = std::collections::BTreeMap::new();
    for s in written(batches) {
        {
            for on in std::iter::once(s.clone()).chain(s.covered_by()) {
                if let Some(epoch) = held.get(&on) {
                    out.insert(on, *epoch);
                }
            }
        }
    }
    out
}

/// Every stream `batches` write: their events' streams, and those whose rows
/// their changes write.
pub fn written(batches: &[Batch]) -> std::collections::BTreeSet<Stream> {
    batches.iter().flat_map(Batch::writes).collect()
}

/// The version each guarded stream must have at commit, from the first batch
/// that depends on it and the handle's last load or commit.
pub fn expected(
    batches: &[Batch],
    seen: &std::collections::BTreeMap<Stream, u64>,
) -> std::collections::BTreeMap<Stream, u64> {
    let mut out = std::collections::BTreeMap::new();
    for b in batches {
        for s in b.guarded_streams() {
            let applied = b.applied.get(&s).copied().unwrap_or_default();
            let mine = seen.get(&s).copied().unwrap_or_default();
            out.entry(s).or_insert(applied.max(mine));
        }
    }
    out
}

/// Takes `to` into `seen` wherever it is further on: the numbers a commit
/// wrote. A load sets `seen` to what it read instead ([`loaded_at`]).
pub fn saw(
    seen: &mut std::collections::BTreeMap<Stream, u64>,
    to: impl IntoIterator<Item = (Stream, u64)>,
) {
    for (s, n) in to {
        let last = seen.entry(s).or_default();
        *last = (*last).max(n);
    }
}

/// Sets `seen` to the numbers a load read, dropping what it held before: a
/// database restored to an earlier copy holds lower numbers, and a commit
/// expecting the higher ones would be refused at every try.
pub fn loaded_at(
    seen: &mut std::collections::BTreeMap<Stream, u64>,
    read: &std::collections::BTreeMap<Stream, u64>,
) {
    seen.clone_from(read);
}

/// The refusal of a commit whose written streams `behind` are stale: each
/// with its last number and the one this daemon last applied, which another
/// daemon has written past since.
pub fn stale(behind: &[(Stream, u64, u64)]) -> StoreError {
    let each: Vec<String> = behind
        .iter()
        .map(|(on, at, expected)| format!("{on} is at {at}, not at {expected}"))
        .collect();
    StoreError(format!(
        "stale: {} as this daemon last applied it; another daemon wrote it since, so nothing \
         of the commit was kept",
        each.join(", ")
    ))
}

/// The refusal of a commit that writes `on`, which `daemon` holds.
pub fn held_by_another(on: &Stream, daemon: &str) -> StoreError {
    StoreError(format!(
        "{on} is {daemon}'s: another daemon holds its claim, so nothing of the commit was kept"
    ))
}

/// The stream a commit was refused on because another daemon holds its
/// claim, read from the text [`held_by_another`] or [`lost_claim`] made.
/// None for any other failure.
pub fn refused_on(why: &str) -> Option<Stream> {
    let shown = |s: &str| {
        let (kind, key) = s.split_once(' ').unwrap_or((s, ""));
        Stream::parse(kind, key)
    };
    if let Some((_, rest)) = why.split_once("the claim on ") {
        let (on, _) = rest.split_once(" at epoch ")?;
        return shown(on);
    }
    let (head, _) = why.split_once("'s: another daemon holds its claim")?;
    let (on, _) = head.split_once(" is ")?;
    shown(on)
}

/// The refusal of a commit whose claim on `on`, at `epoch`, another daemon
/// has taken over.
pub fn lost_claim(on: &Stream, epoch: u64) -> StoreError {
    StoreError(format!(
        "the claim on {on} at epoch {epoch} is no longer this daemon's: another daemon took it over, so nothing of the commit was kept"
    ))
}

#[cfg(test)]
mod refused_tests {
    use super::*;

    #[test]
    fn each_refusal_for_another_daemons_claim_names_its_stream() {
        for on in [
            Stream::Global,
            Stream::Project(ProjectId::new("watch")),
            Stream::Issue(IssueId::new("watch", "12")),
        ] {
            assert_eq!(
                refused_on(&held_by_another(&on, "carrot").0),
                Some(on.clone())
            );
            assert_eq!(refused_on(&lost_claim(&on, 3).0), Some(on.clone()));
            assert_eq!(refused_on(&stale(&[(on.clone(), 5, 4)]).0), None);
        }
        assert_eq!(refused_on("the database is not reachable"), None);
    }

    #[test]
    fn a_commit_expects_each_stream_where_the_daemon_last_saw_or_applied_it() {
        use std::collections::BTreeMap;
        let on = Stream::Project(ProjectId::new("watch"));
        let mut first = Batch {
            events: vec![(1, Event::Held)],
            streams: vec![on.clone()],
            ..Batch::default()
        };
        first.applied.insert(on.clone(), 4);
        let mut second = first.clone();
        second.applied.insert(on.clone(), 9);
        let behind = BTreeMap::from([(on.clone(), 2)]);
        assert_eq!(expected(&[first.clone(), second], &behind)[&on], 4);
        let ahead = BTreeMap::from([(on.clone(), 7)]);
        assert_eq!(expected(&[first], &ahead)[&on], 7);
        assert!(expected(&[Batch::default()], &ahead).is_empty());
    }
}
