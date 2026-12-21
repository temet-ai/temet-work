//! PostgreSQL as the store part's [`Store`]: [`PgStore`] commits batches, loads
//! objects, reads events after a cursor, follows them through `LISTEN`, and takes,
//! renews and checks claims, over three connection pools.

mod follow;
pub mod migrate;
mod rows;
pub mod sql;
#[doc(hidden)]
pub mod testdb;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use ::store::contract::{
    Claim, Cursor, Followed, Follower, Held, Holders, Page, Pruned, Retention, Unread,
    checked_claims, expected, held_by_another, loaded_at, lost_claim, saw, stale, written,
};
use ::store::contract::{Happened, PAGE_ROWS, Paged};
use ::store::core::cases::{CaseRow, CaseWhole};
use ::store::core::follow::CommandProgress;
use ::store::core::ids::{IssueId, ProjectId};
use ::store::core::model::{Decision, Note, NoteKind};
use ::store::core::objects::HeldOut;
use ::store::core::records::{RECORDS_PAGE, Record, Text};
use ::store::core::{Object, ObjectKey, Stream};
use ::store::{Batch, Call, Event, Loaded, RecordsPage, Store, StoreError};
pub use sqlx::postgres::PgConnectOptions;
use sqlx::postgres::{PgPool, PgPoolOptions, PgRow};
use sqlx::{Connection, Row};

/// How long a claim lasts unless renewed, in seconds: twice the time between
/// the claimer's renewals, so each renewal rewrites a claim's row once per
/// half term.
pub const LEASE_SECS: f64 = 60.0;

/// How the kinds of the parts' kept answers start in `facts`, apart from the
/// world's own facts.
const KEPT: &str = "kept ";

/// The most claims one listing gives: far more than the open issues and
/// projects of any one store.
const CLAIMS_LISTED: i64 = 10_000;

/// The channel each commit notifies on, once per stream it wrote.
pub const CHANNEL: &str = "temet_work_events";

/// The pools a store uses, with their sizes and timeouts.
#[derive(Clone)]
pub(crate) struct Pools {
    /// Commits, claims and renewals.
    pub write: PgPool,
    /// Loads and reads.
    pub read: PgPool,
}

fn with_timeouts(base: &PgConnectOptions, statement: &str, transaction: &str) -> PgConnectOptions {
    base.clone().options([
        ("statement_timeout", statement),
        ("transaction_timeout", transaction),
    ])
}

impl Pools {
    /// The pools for the database at `base`. They connect when first used.
    pub fn new(base: &PgConnectOptions) -> Self {
        Self {
            write: PgPoolOptions::new()
                .max_connections(2)
                .acquire_timeout(Duration::from_secs(5))
                .connect_lazy_with(with_timeouts(base, "5s", "5s")),
            read: PgPoolOptions::new()
                .max_connections(4)
                .acquire_timeout(Duration::from_secs(3))
                .connect_lazy_with(with_timeouts(base, "15s", "15s")),
        }
    }

    /// A pool of one connection for one listener. A listener dropped on a dead
    /// connection keeps its connection until the system gives up on it.
    fn listener(base: &PgConnectOptions) -> PgPool {
        PgPoolOptions::new()
            .max_connections(1)
            .acquire_timeout(Duration::from_secs(5))
            .connect_lazy_with(base.clone())
    }
}

/// A daemon's handle on the PostgreSQL store. Clones share it.
#[derive(Clone)]
pub struct PgStore(Arc<Inner>);

struct Inner {
    pools: Pools,
    /// The daemon this handle works for, as claims and events name it.
    daemon: String,
    /// The claims this handle holds, with their epochs.
    held: Mutex<BTreeMap<Stream, u64>>,
    /// Each stream's last number as this handle's loads gave it and its
    /// commits wrote it ([`expected`]).
    seen: Mutex<BTreeMap<Stream, u64>>,
    runtime: tokio::runtime::Handle,
    /// How many statements this handle has sent.
    statements: AtomicU64,
    /// Whether the next commit runs and is then rolled back: for tests.
    fail: AtomicBool,
    /// How long, in milliseconds, a follower waits on a silent listener.
    silent_ms: AtomicU64,
    /// The database's address, for a connection an import or a follower has to itself.
    options: PgConnectOptions,
    /// What each statement had cost, sampled over the last hour, oldest
    /// first.
    samples: Mutex<VecDeque<(Instant, Costs)>>,
}

/// How many rows one run of a prune deletes at most, as `prune_*.sql` say.
const PRUNE_ROWS: usize = 1000;

fn db(what: &str) -> impl Fn(sqlx::Error) -> StoreError + '_ {
    move |e| StoreError(format!("the database: {what}: {e}"))
}

/// A stream as the `stream` column holds it: its kind and key.
fn stream_text(s: &Stream) -> String {
    format!("{}:{}", s.kind(), s.key())
}

fn stream_of(text: &str) -> Result<Stream, StoreError> {
    text.split_once(':')
        .and_then(|(kind, key)| Stream::parse(kind, key))
        .ok_or_else(|| StoreError(format!("the database holds a stream named {text:?}")))
}

/// The agent an event names, when it names one.
fn agent_of(e: &Event) -> Option<String> {
    match e {
        Event::AgentStarted { agent, .. }
        | Event::AgentChanged { agent, .. }
        | Event::AgentUsed { agent, .. }
        | Event::AgentNotStarted { agent, .. }
        | Event::Continued { agent, .. }
        | Event::QuotaTurnRan { agent }
        | Event::AgentStoppedByPerson { agent }
        | Event::Assigned { agent, .. }
        | Event::Unassigned { agent, .. }
        | Event::Briefed { agent, .. }
        | Event::InvestigationStarted { agent, .. }
        | Event::IssueFiled { agent, .. }
        | Event::Investigated { agent, .. } => Some(agent.to_string()),
        _ => None,
    }
}

/// The parameters of `commit.sql` for a run of batches: every event in order,
/// and each object's last version or its removal, once.
#[derive(Default)]
struct Params {
    streams: Vec<String>,
    at_ms: Vec<i64>,
    kinds: Vec<String>,
    projects: Vec<Option<String>>,
    issues: Vec<Option<String>>,
    agents: Vec<Option<String>>,
    bodies: Vec<String>,
    put: BTreeMap<ObjectKey, (Object, i64)>,
    removed: BTreeSet<ObjectKey>,
}

impl Params {
    fn of(batches: &[Batch]) -> Result<Self, StoreError> {
        let mut p = Self::default();
        for b in batches {
            for (n, (at, e)) in b.events.iter().enumerate() {
                let s = b.stream_of(n);
                p.streams.push(stream_text(&s));
                p.at_ms.push(i64::try_from(*at).unwrap_or(i64::MAX));
                p.kinds.push(e.kind().to_string());
                let (project, issue) = match &s {
                    Stream::Global | Stream::Origin(_) => (None, None),
                    Stream::Project(id) => (Some(id.to_string()), None),
                    Stream::Issue(id) => (Some(id.project.to_string()), Some(id.to_string())),
                };
                p.projects.push(project);
                p.issues.push(issue);
                p.agents.push(agent_of(e));
                p.bodies.push(
                    serde_json::to_string(e)
                        .map_err(|e| StoreError(format!("an event did not encode: {e}")))?,
                );
            }
            let last = i64::try_from(p.bodies.len()).unwrap_or(i64::MAX);
            for key in &b.changes.removed {
                p.put.remove(key);
                p.removed.insert(key.clone());
            }
            for (key, object) in &b.changes.put {
                p.removed.remove(key);
                let object = match (object, p.put.get(key)) {
                    (Object::CaseBody(b), Some((Object::CaseBody(held), _))) => {
                        Object::CaseBody(store::core::cases::CaseBody {
                            diff: b.diff.clone().or_else(|| held.diff.clone()),
                            text: b.text.clone().or_else(|| held.text.clone()),
                        })
                    }
                    _ => object.clone(),
                };
                p.put.insert(key.clone(), (object, last));
            }
        }
        Ok(p)
    }
}

/// The database's address read as connection options. The error never repeats
/// the address, which carries a password.
pub fn options(url: &str) -> Result<PgConnectOptions, StoreError> {
    PgConnectOptions::from_str(url).map_err(|_| {
        StoreError(
            "the database's address does not read as postgres://USER:PASSWORD@HOST:PORT/DATABASE"
                .into(),
        )
    })
}

impl PgStore {
    /// The store at `url`, for `daemon`, on the tokio runtime this is called
    /// on. It connects when first used, and applies no migration.
    pub fn open(url: &str, daemon: &str) -> Result<Self, StoreError> {
        Self::open_with(&options(url)?, daemon)
    }

    /// [`PgStore::open`] with the address already read.
    pub fn open_with(options: &PgConnectOptions, daemon: &str) -> Result<Self, StoreError> {
        let runtime = tokio::runtime::Handle::try_current().map_err(|_| {
            StoreError("the database store needs the daemon's tokio runtime".into())
        })?;
        Ok(Self(Arc::new(Inner {
            pools: Pools::new(options),
            daemon: daemon.to_string(),
            held: Mutex::default(),
            seen: Mutex::default(),
            runtime,
            statements: AtomicU64::new(0),
            fail: AtomicBool::new(false),
            silent_ms: AtomicU64::new(
                u64::try_from(follow::SILENT.as_millis()).unwrap_or(u64::MAX),
            ),
            options: options.clone(),
            samples: Mutex::default(),
        })))
    }

    /// What each statement has cost so far, from `pg_stat_statements`.
    async fn costs(&self) -> Result<Costs, StoreError> {
        self.sent();
        let rows = sqlx::query(sql::STATEMENTS)
            .fetch_all(&self.0.pools.read)
            .await
            .map_err(db("reading pg_stat_statements"))?;
        let mut out = Costs::new();
        for r in rows {
            let id: String = r.try_get("id").map_err(db("reading pg_stat_statements"))?;
            let calls: i64 = r
                .try_get("calls")
                .map_err(db("reading pg_stat_statements"))?;
            let ms: f64 = r
                .try_get("total_ms")
                .map_err(db("reading pg_stat_statements"))?;
            let query: String = r
                .try_get("query")
                .map_err(db("reading pg_stat_statements"))?;
            out.insert(id, (calls, ms, query));
        }
        Ok(out)
    }

    /// Keeps `now` as a sample, drops those an hour old but the newest, and gives the
    /// oldest kept and how many minutes ago it was taken; with no earlier sample, an
    /// empty one and no minutes.
    fn base(&self, now: &Costs) -> (Costs, Option<u64>) {
        let at = Instant::now();
        let mut samples = self.0.samples.lock().unwrap_or_else(|e| e.into_inner());
        while samples.len() > 1
            && samples
                .get(1)
                .is_some_and(|(t, _)| at.duration_since(*t) >= FIGURES_OVER)
        {
            samples.pop_front();
        }
        let base = samples
            .front()
            .map(|(t, c)| (c.clone(), Some(at.duration_since(*t).as_secs() / 60)));
        samples.push_back((at, now.clone()));
        base.unwrap_or_else(|| (Costs::new(), None))
    }

    /// How many statements this handle has sent.
    pub fn statements(&self) -> u64 {
        self.0.statements.load(Ordering::SeqCst)
    }

    /// Makes the next commit run its statement and then roll it back, failing:
    /// for tests of a commit that fails once it has begun.
    #[doc(hidden)]
    pub fn fail_next_commit(&self) {
        self.0.fail.store(true, Ordering::SeqCst);
    }

    /// Sets how long a follower waits on a silent listener: for tests.
    #[doc(hidden)]
    pub fn silent_after(&self, wait: Duration) {
        let ms = u64::try_from(wait.as_millis()).unwrap_or(u64::MAX);
        self.0.silent_ms.store(ms, Ordering::SeqCst);
    }

    /// The pools, for this crate's tests and measurements.
    #[doc(hidden)]
    pub fn read_pool(&self) -> PgPool {
        self.0.pools.read.clone()
    }

    /// The write pool, for this crate's tests and measurements.
    #[doc(hidden)]
    pub fn write_pool(&self) -> PgPool {
        self.0.pools.write.clone()
    }

    fn held(&self) -> MutexGuard<'_, BTreeMap<Stream, u64>> {
        self.0.held.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn seen(&self) -> MutexGuard<'_, BTreeMap<Stream, u64>> {
        self.0.seen.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Runs `work` on the store's runtime.
    fn spawn<T: Send + 'static>(
        &self,
        work: impl Future<Output = Result<T, StoreError>> + Send + 'static,
    ) -> Call<'static, Result<T, StoreError>> {
        let task = self.0.runtime.spawn(work);
        Box::pin(async move {
            task.await
                .unwrap_or_else(|e| Err(StoreError(format!("the database call ended: {e}"))))
        })
    }

    fn sent(&self) {
        self.0.statements.fetch_add(1, Ordering::SeqCst);
    }

    /// One page of events after `after`, and the transaction below which every
    /// event was considered.
    pub(crate) async fn page(
        &self,
        after: Cursor,
        kinds: &[String],
        limit: usize,
    ) -> Result<(Page, u64), StoreError> {
        let limit = limit.max(1);
        let fetch = i64::try_from(limit).unwrap_or(i64::MAX).saturating_add(1);
        let after_position = i64::try_from(after.position).unwrap_or(i64::MAX);
        let query = if kinds.is_empty() {
            sqlx::query(sql::EVENTS_AFTER)
                .bind(after.xid.to_string())
                .bind(after_position)
                .bind(fetch)
        } else {
            sqlx::query(sql::EVENTS_AFTER_KINDS)
                .bind(after.xid.to_string())
                .bind(after_position)
                .bind(fetch)
                .bind(kinds.to_vec())
        };
        self.sent();
        let rows = query
            .fetch_all(&self.0.pools.read)
            .await
            .map_err(db("reading events"))?;
        let mut below = 0;
        let mut events = Vec::new();
        let mut unread = None;
        for r in rows {
            let b: String = r.try_get("below").map_err(db("reading events"))?;
            below = b.parse().unwrap_or(0);
            let Some(position) = r
                .try_get::<Option<i64>, _>("position")
                .map_err(db("reading events"))?
            else {
                continue;
            };
            if unread.is_some() {
                continue;
            }
            match followed(&r, position)? {
                Ok(f) => events.push(f),
                Err(u) => unread = Some(u),
            }
        }
        let more = unread.is_none() && events.len() > limit;
        events.truncate(limit);
        let next = events.last().map_or(after, |f: &Followed| f.cursor);
        Ok((
            Page {
                events,
                next,
                more,
                unread,
            },
            below,
        ))
    }
}

/// The event of a row `events_after.sql` gives, or, for one this build
/// cannot read, what a reader stops in front of.
fn followed(r: &PgRow, position: i64) -> Result<Result<Followed, Unread>, StoreError> {
    let xid: String = r.try_get("xid").map_err(db("reading events"))?;
    let at_ms: i64 = r.try_get("at_ms").map_err(db("reading events"))?;
    let stream: String = r.try_get("stream").map_err(db("reading events"))?;
    let seq: i64 = r.try_get("seq").map_err(db("reading events"))?;
    let daemon: String = r.try_get("daemon").map_err(db("reading events"))?;
    let body: String = r.try_get("body").map_err(db("reading events"))?;
    let cursor = Cursor {
        xid: xid.parse().unwrap_or(0),
        position: u64::try_from(position).unwrap_or(0),
    };
    let stream = stream_of(&stream)?;
    let event: Event = match serde_json::from_str(&body) {
        Ok(event) => event,
        Err(e) => {
            return Ok(Err(Unread {
                cursor,
                stream,
                kind: kind_of(&body),
                why: format!("this build cannot read it, at position {position}: {e}"),
            }));
        }
    };
    Ok(Ok(Followed {
        cursor,
        at_ms: u64::try_from(at_ms).unwrap_or(0),
        stream,
        seq: u64::try_from(seq).unwrap_or(0),
        daemon,
        event,
    }))
}

/// The kind an event's body names: its one key, or the string it is.
fn kind_of(body: &str) -> String {
    match serde_json::from_str::<serde_json::Value>(body) {
        Ok(serde_json::Value::String(kind)) => kind,
        Ok(serde_json::Value::Object(o)) => o.keys().next().cloned().unwrap_or_default(),
        _ => String::from("(unreadable)"),
    }
}

type Query = sqlx::query::Query<'static, sqlx::Postgres, sqlx::postgres::PgArguments>;

/// `commit.sql` for `batches`, written by `daemon` under the claims `checked`,
/// with the expected version of each guarded stream.
fn commit_query(
    daemon: &str,
    checked: &BTreeMap<Stream, u64>,
    versions: &BTreeMap<Stream, u64>,
    batches: &[Batch],
) -> Result<Query, StoreError> {
    let p = Params::of(batches)?;
    let mut put = (vec![], vec![], vec![], vec![], vec![], vec![]);
    for (key, (object, ev)) in &p.put {
        let (at, body) = rows::put(key, object)
            .map_err(|e| StoreError(format!("an object did not encode: {e}")))?;
        put.0.push(at.table.to_string());
        put.1.push(at.kind);
        put.2.push(at.key);
        put.3.push(at.round);
        put.4.push(body);
        put.5.push(*ev);
    }
    let mut del = (vec![], vec![], vec![], vec![]);
    let mut facts = std::collections::BTreeMap::new();
    for f in batches.iter().flat_map(|b| &b.facts) {
        facts.insert((format!("{KEPT}{}", f.kind), f.key.clone()), f.body.clone());
    }
    for ((kind, key), body) in facts {
        let Some(body) = body else {
            del.0.push("facts".to_string());
            del.1.push(kind);
            del.2.push(key);
            del.3.push(None);
            continue;
        };
        put.0.push("facts".to_string());
        put.1.push(kind);
        put.2.push(key);
        put.3.push(None);
        put.4.push(body);
        put.5.push(0);
    }
    for key in &p.removed {
        let at = rows::place(key);
        del.0.push(at.table.to_string());
        del.1.push(at.kind);
        del.2.push(at.key);
        del.3.push(at.round);
    }
    let writes = written(batches);
    Ok(sqlx::query(sql::COMMIT)
        .bind(daemon.to_string())
        .bind(
            checked
                .keys()
                .map(|s| s.kind().to_string())
                .collect::<Vec<_>>(),
        )
        .bind(checked.keys().map(Stream::key).collect::<Vec<_>>())
        .bind(
            checked
                .values()
                .map(|e| i64::try_from(*e).unwrap_or(i64::MAX))
                .collect::<Vec<_>>(),
        )
        .bind(p.streams)
        .bind(p.at_ms)
        .bind(p.kinds)
        .bind(p.projects)
        .bind(p.issues)
        .bind(p.agents)
        .bind(p.bodies)
        .bind(put.0)
        .bind(put.1)
        .bind(put.2)
        .bind(put.3)
        .bind(put.4)
        .bind(put.5)
        .bind(del.0)
        .bind(del.1)
        .bind(del.2)
        .bind(del.3)
        .bind(
            versions
                .keys()
                .map(|s| s.kind().to_string())
                .collect::<Vec<_>>(),
        )
        .bind(versions.keys().map(Stream::key).collect::<Vec<_>>())
        .bind(
            versions
                .values()
                .map(|n| i64::try_from(*n).unwrap_or(i64::MAX))
                .collect::<Vec<_>>(),
        )
        .bind(
            versions
                .keys()
                .map(|s| writes.contains(s))
                .collect::<Vec<_>>(),
        ))
}

/// Each stream's last number as a commit left it, from its `seqs` column,
/// each written as `kind:key n`; one it cannot read is left out.
fn last_seqs(row: &sqlx::postgres::PgRow) -> Vec<(Stream, u64)> {
    let seqs: Option<Vec<String>> = row.try_get("seqs").unwrap_or_default();
    seqs.unwrap_or_default()
        .iter()
        .filter_map(|t| {
            let (stream, n) = t.rsplit_once(' ')?;
            Some((stream_of(stream).ok()?, n.parse().ok()?))
        })
        .collect()
}

/// A stream and a number from a row's text, `kind key n`, the number last.
fn numbered(text: &str) -> Option<(Stream, u64)> {
    let (head, n) = text.rsplit_once(' ')?;
    let (kind, key) = head.split_once(' ')?;
    Some((Stream::parse(kind, key)?, n.parse().ok()?))
}

/// The rows a history read asks for: one more than a page holds, so
/// [`Paged::of`] knows whether another follows.
const PAGE_LIMIT: i64 = PAGE_ROWS as i64 + 1;

/// A count the database keeps as a bigint, never below 0.
fn count(n: i64) -> u64 {
    u64::try_from(n).unwrap_or(0)
}

/// Notes read as (position, body) rows, as a page.
fn noted(rows: Vec<PgRow>, what: &str) -> Result<Paged<Note>, StoreError> {
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let position: i64 = r.try_get("position").map_err(db(what))?;
        let body: String = r.try_get("body").map_err(db(what))?;
        let n: Note = serde_json::from_str(&body)
            .map_err(|e| StoreError(format!("the database: {what}: {e}")))?;
        let size = n.text.len();
        out.push((u64::try_from(position).unwrap_or(0), n, size));
    }
    Ok(Paged::of(out))
}

/// The kinds of fact an older build kept and this one reads past: an account's
/// usage limit and its usage windows.
const DROPPED_FACTS: [&str; 2] = ["limit", "usage"];

fn objects_of(rows: Vec<PgRow>, what: &str) -> Result<Loaded, StoreError> {
    let mut loaded = Loaded::default();
    for r in rows {
        let table: String = r.try_get("tbl").map_err(db(what))?;
        let kind: String = r.try_get("kind").map_err(db(what))?;
        let key: String = r.try_get("key").map_err(db(what))?;
        let n: Option<i64> = r.try_get("n").map_err(db(what))?;
        let body: String = r.try_get("body").map_err(db(what))?;
        if table == "streams" {
            loaded
                .after
                .seqs
                .insert(stream_of(&key)?, u64::try_from(n.unwrap_or(0)).unwrap_or(0));
            continue;
        }
        if table == "facts"
            && let Some(kind) = kind.strip_prefix(KEPT)
        {
            loaded.after.facts.push(store::core::Fact {
                kind: kind.to_string(),
                key,
                body: Some(body),
            });
            continue;
        }
        if table == "after" {
            loaded.after.xid = key.parse().unwrap_or(0);
            loaded.after.last_ms = n.and_then(|n| u64::try_from(n).ok());
            continue;
        }
        if table == "facts" && DROPPED_FACTS.contains(&kind.as_str()) {
            continue;
        }
        if table == "held_out" {
            let id = rows::issue_id(&key)
                .map_err(|e| StoreError(format!("the database: {what}: {e}")))?;
            let held = HeldOut {
                plan: body == "true",
                rounds: usize::try_from(n.unwrap_or(0)).unwrap_or(0),
            };
            loaded.held_out.insert(id, held);
            continue;
        }
        let (k, o) = rows::get(&table, &kind, &key, n, &body)
            .map_err(|e| StoreError(format!("the database: {what}: {e}")))?;
        loaded.objects.insert(k, o);
    }
    Ok(loaded)
}

/// What each statement had cost when sampled: by its id, its calls, its total
/// time in milliseconds and its text.
type Costs = BTreeMap<String, (i64, f64, String)>;

/// How long the statement figures look back.
const FIGURES_OVER: Duration = Duration::from_secs(3600);

/// How many statements `temet-work status` lists, the costliest first.
const FIGURES_LISTED: usize = 10;

/// A statement's text as a line: its comments left out, its spaces run
/// together, cut at 70 characters.
fn statement_line(query: &str) -> String {
    let words: Vec<&str> = query
        .lines()
        .filter(|l| !l.trim_start().starts_with("--"))
        .flat_map(str::split_whitespace)
        .collect();
    let line = words.join(" ");
    if line.chars().count() > 70 {
        format!("{}...", line.chars().take(67).collect::<String>())
    } else {
        line
    }
}

/// The lines of what each statement cost between `base` and `now`, `minutes`
/// apart (none: since PostgreSQL last reset its counts), the costliest first.
fn cost_lines(base: &Costs, now: &Costs, minutes: Option<u64>) -> Vec<String> {
    let mut spent: Vec<(f64, i64, &str)> = now
        .iter()
        .filter_map(|(id, (calls, ms, text))| {
            let (c0, m0) = base.get(id).map_or((0, 0.0), |(c, m, _)| (*c, *m));
            let (c, m) = if *calls < c0 {
                (*calls, *ms)
            } else {
                (calls - c0, ms - m0)
            };
            (c > 0).then_some((m, c, text.as_str()))
        })
        .collect();
    spent.sort_by(|a, b| b.0.total_cmp(&a.0));
    let over = match minutes {
        Some(m) => format!("over the last {m} minutes"),
        None => "since the database's counts were last reset".into(),
    };
    let mut out = vec![format!("statements {over}, the costliest first:")];
    if spent.is_empty() {
        out.push("  none".into());
    }
    for (ms, calls, text) in spent.into_iter().take(FIGURES_LISTED) {
        out.push(format!(
            "  {calls:>6} calls  {ms:>9.1} ms  {}",
            statement_line(text)
        ));
    }
    out
}

fn claim_row(r: &PgRow, on: Stream) -> Result<Claim, StoreError> {
    let epoch: i64 = r.try_get("epoch").map_err(db("reading a claim"))?;
    let until: i64 = r.try_get("until_ms").map_err(db("reading a claim"))?;
    Ok(Claim {
        on,
        epoch: u64::try_from(epoch).unwrap_or(0),
        until_ms: u64::try_from(until).unwrap_or(0),
    })
}

impl Store for PgStore {
    fn daemon(&self) -> String {
        self.0.daemon.clone()
    }

    fn load(&self) -> Call<'_, Result<Loaded, StoreError>> {
        let me = self.clone();
        self.spawn(async move {
            me.sent();
            let rows = sqlx::query(sql::LOAD)
                .fetch_all(&me.0.pools.read)
                .await
                .map_err(db("loading"))?;
            let loaded = objects_of(rows, "loading")?;
            loaded_at(&mut me.seen(), &loaded.after.seqs);
            Ok(loaded)
        })
    }

    fn agent_issue(
        &self,
        agent: store::core::ids::AgentId,
    ) -> Call<'_, Result<Option<IssueId>, StoreError>> {
        let me = self.clone();
        self.spawn(async move {
            me.sent();
            let issue: Option<String> = sqlx::query_scalar(sql::AGENT_ISSUE)
                .bind(agent.0)
                .fetch_optional(&me.0.pools.read)
                .await
                .map_err(db("finding an agent's issue"))?
                .flatten();
            Ok(issue.and_then(|i| IssueId::parse(&i)))
        })
    }

    fn issue(&self, id: IssueId) -> Call<'_, Result<Loaded, StoreError>> {
        let me = self.clone();
        self.spawn(async move {
            me.sent();
            let rows = sqlx::query(sql::ISSUE)
                .bind(id.to_string())
                .fetch_all(&me.0.pools.read)
                .await
                .map_err(db("reading an issue"))?;
            objects_of(rows, "reading an issue")
        })
    }

    fn prune(&self, keep: Retention) -> Call<'_, Result<Pruned, StoreError>> {
        let me = self.clone();
        self.spawn(async move {
            let before =
                |window: u64| i64::try_from(keep.now_ms.saturating_sub(window)).unwrap_or(0);
            let mut pruned = Pruned::default();
            let mut streams = BTreeSet::new();
            loop {
                me.sent();
                let rows = sqlx::query(sql::PRUNE_AGENT_CHANGES)
                    .bind(before(keep.agent_changes_ms))
                    .fetch_all(&me.0.pools.write)
                    .await
                    .map_err(db("pruning agent changes"))?;
                pruned.agent_changes += rows.len() as u64;
                for r in &rows {
                    let s: String = r.try_get("stream").map_err(db("pruning agent changes"))?;
                    streams.insert(s);
                }
                if rows.len() < PRUNE_ROWS {
                    break;
                }
            }
            loop {
                me.sent();
                let rows = sqlx::query(sql::PRUNE_WRITES)
                    .bind(before(keep.writes_ms))
                    .fetch_all(&me.0.pools.write)
                    .await
                    .map_err(db("pruning writes"))?;
                pruned.writes += rows.len() as u64;
                if !rows.is_empty() {
                    streams.insert(stream_text(&Stream::Global));
                }
                if rows.len() < PRUNE_ROWS {
                    break;
                }
            }
            if !streams.is_empty() {
                let notes: Vec<String> = streams
                    .into_iter()
                    .map(|s| serde_json::json!({"stream": s, "pruned": true}).to_string())
                    .collect();
                me.sent();
                let _ = sqlx::query(sql::NOTIFY)
                    .bind(notes)
                    .execute(&me.0.pools.write)
                    .await;
            }
            Ok(pruned)
        })
    }

    fn import(&self, batches: Vec<Batch>) -> Call<'_, Result<(), StoreError>> {
        let me = self.clone();
        self.spawn(async move {
            let options = me.0.options.clone().options([
                ("statement_timeout", "10min"),
                ("transaction_timeout", "30min"),
            ]);
            let mut conn = sqlx::postgres::PgConnection::connect_with(&options)
                .await
                .map_err(db("importing"))?;
            let mut tx = conn.begin().await.map_err(db("importing"))?;
            me.sent();
            let any: bool = sqlx::query(sql::ANY_EVENT)
                .fetch_one(&mut *tx)
                .await
                .map_err(db("importing"))?
                .try_get("any")
                .map_err(db("importing"))?;
            if any {
                return Err(StoreError(
                    "the store already holds events: an import goes into an empty one".into(),
                ));
            }
            let none = BTreeMap::new();
            let mut seen = BTreeMap::new();
            for batch in batches {
                me.sent();
                let one = std::slice::from_ref(&batch);
                let wrote = expected(one, &seen);
                let row = commit_query(&me.0.daemon, &none, &wrote, one)?
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(db("importing"))?;
                let ok: bool = row.try_get("ok").map_err(db("importing"))?;
                if !ok {
                    return Err(StoreError(
                        "the database refused a batch of the import, so none of it was kept".into(),
                    ));
                }
                saw(&mut seen, last_seqs(&row));
            }
            tx.commit().await.map_err(db("importing"))?;
            Ok(())
        })
    }

    fn figures(&self) -> Call<'_, Result<Vec<String>, StoreError>> {
        let me = self.clone();
        self.spawn(async move {
            let started = std::time::Instant::now();
            me.sent();
            sqlx::query(sql::ROUND_TRIP)
                .execute(&me.0.pools.read)
                .await
                .map_err(db("timing a round trip"))?;
            let ms = started.elapsed().as_secs_f64() * 1000.0;
            let mut out = vec![format!("database round trip: {ms:.1} ms")];
            match me.costs().await {
                Err(e) => out.push(format!("statement figures: not available: {e}")),
                Ok(now) => {
                    let (base, minutes) = me.base(&now);
                    out.extend(cost_lines(&base, &now, minutes));
                }
            }
            Ok(out)
        })
    }

    fn sample(&self) -> Call<'_, Result<(), StoreError>> {
        let me = self.clone();
        self.spawn(async move {
            let now = me.costs().await?;
            me.base(&now);
            Ok(())
        })
    }

    fn ping(&self) -> Call<'_, Result<(), StoreError>> {
        let me = self.clone();
        self.spawn(async move {
            me.sent();
            sqlx::query("SELECT 1")
                .execute(&me.0.pools.read)
                .await
                .map(|_| ())
                .map_err(db("pinging"))
        })
    }

    fn commit(&self, batches: Vec<Batch>) -> Call<'_, Result<(), StoreError>> {
        if batches.iter().all(Batch::is_empty) {
            return Box::pin(async { Ok(()) });
        }
        let checked = checked_claims(&batches, &self.held());
        let wrote = expected(&batches, &self.seen());
        let me = self.clone();
        self.spawn(async move {
            let query = commit_query(&me.0.daemon, &checked, &wrote, &batches)?;
            me.sent();
            let row = if me.0.fail.swap(false, Ordering::SeqCst) {
                let mut conn = me.0.pools.write.acquire().await.map_err(db("committing"))?;
                let mut tx = conn.begin().await.map_err(db("committing"))?;
                query.fetch_one(&mut *tx).await.map_err(db("committing"))?;
                tx.rollback().await.map_err(db("committing"))?;
                return Err(StoreError(
                    "the database: committing: made to fail once it had begun".into(),
                ));
            } else {
                query
                    .fetch_one(&me.0.pools.write)
                    .await
                    .map_err(db("committing"))?
            };
            let ok: bool = row.try_get("ok").map_err(db("committing"))?;
            if ok {
                let notes: Option<Vec<String>> = row.try_get("notes").unwrap_or_default();
                if let Some(notes) = notes.filter(|n| !n.is_empty()) {
                    me.sent();
                    let _ = sqlx::query(sql::NOTIFY)
                        .bind(notes)
                        .execute(&me.0.pools.write)
                        .await;
                }
                saw(&mut me.seen(), last_seqs(&row));
                return Ok(());
            }
            let theirs: Option<Vec<String>> = row.try_get("theirs").map_err(db("committing"))?;
            if let Some(first) = theirs.unwrap_or_default().into_iter().next() {
                let mut parts = first.splitn(3, ' ');
                let (kind, key) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
                let on = Stream::parse(kind, key).unwrap_or(Stream::Global);
                return Err(held_by_another(&on, parts.next().unwrap_or("")));
            }
            let lost: Option<Vec<String>> = row.try_get("lost").map_err(db("committing"))?;
            let Some(first) = lost.unwrap_or_default().into_iter().next() else {
                let texts: Option<Vec<String>> = row.try_get("stale").map_err(db("committing"))?;
                let texts = texts.unwrap_or_default();
                let behind: Vec<(Stream, u64, u64)> = texts
                    .iter()
                    .filter_map(|t| {
                        let (rest, want) = t.rsplit_once(' ')?;
                        let (on, at) = numbered(rest)?;
                        Some((on, at, want.parse().ok()?))
                    })
                    .collect();
                if behind.is_empty() || behind.len() != texts.len() {
                    return Err(StoreError(format!(
                        "the database refused a commit and named no stream it could read: {texts:?}"
                    )));
                }
                return Err(stale(&behind));
            };
            let mut parts = first.splitn(3, ' ');
            let (kind, key) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
            let on = Stream::parse(kind, key).unwrap_or(Stream::Global);
            let epoch = checked.get(&on).copied().unwrap_or(0);
            me.held().remove(&on);
            Err(lost_claim(&on, epoch))
        })
    }

    fn events_after(
        &self,
        after: Cursor,
        kinds: Vec<String>,
        limit: usize,
    ) -> Call<'_, Result<Page, StoreError>> {
        let me = self.clone();
        self.spawn(async move { Ok(me.page(after, &kinds, limit).await?.0) })
    }

    fn notes(
        &self,
        issue: IssueId,
        kind: Option<NoteKind>,
        stage: Option<String>,
        after: Option<u64>,
    ) -> Call<'_, Result<Paged<Note>, StoreError>> {
        let me = self.clone();
        self.spawn(async move {
            me.sent();
            let rows = sqlx::query(sql::NOTES)
                .bind(issue.to_string())
                .bind(kind.map(NoteKind::name))
                .bind(stage)
                .bind(i64::try_from(after.unwrap_or(0)).unwrap_or(i64::MAX))
                .bind(PAGE_LIMIT)
                .fetch_all(&me.0.pools.read)
                .await
                .map_err(db("reading notes"))?;
            noted(rows, "reading notes")
        })
    }

    fn records(
        &self,
        project: ProjectId,
        kind: String,
        prefix: Option<String>,
        after: Option<u64>,
    ) -> Call<'_, Result<RecordsPage, StoreError>> {
        let me = self.clone();
        self.spawn(async move {
            me.sent();
            let what = "reading records";
            let rows = sqlx::query(sql::RECORDS)
                .bind(project.0.clone())
                .bind(kind.clone())
                .bind(prefix)
                .bind(after.map(|a| i64::try_from(a).unwrap_or(i64::MAX)))
                .bind(i64::try_from(RECORDS_PAGE + 1).unwrap_or(i64::MAX))
                .fetch_all(&me.0.pools.read)
                .await
                .map_err(db(what))?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                let body: Option<String> = r.try_get("body").map_err(db(what))?;
                let body = body
                    .map(|b| serde_json::from_str(&b))
                    .transpose()
                    .map_err(|e| StoreError(format!("the database: {what}: {e}")))?;
                out.push(Record {
                    project: project.clone(),
                    kind: kind.clone(),
                    key: r.try_get("key").map_err(db(what))?,
                    version: count(r.try_get("version").map_err(db(what))?),
                    at_ms: count(r.try_get("at_ms").map_err(db(what))?),
                    body,
                });
            }
            Ok(RecordsPage::of(out))
        })
    }

    fn text(&self, project: ProjectId, key: String) -> Call<'_, Result<Option<Text>, StoreError>> {
        let me = self.clone();
        self.spawn(async move {
            me.sent();
            let what = "reading a text";
            let row = sqlx::query(sql::TEXT)
                .bind(project.0.clone())
                .bind(key.clone())
                .fetch_optional(&me.0.pools.read)
                .await
                .map_err(db(what))?;
            row.map(|r| {
                Ok(Text {
                    project,
                    key,
                    version: count(r.try_get("version").map_err(db(what))?),
                    at_ms: count(r.try_get("at_ms").map_err(db(what))?),
                    text: r.try_get("text").map_err(db(what))?,
                })
            })
            .transpose()
        })
    }

    fn cases(&self, project: ProjectId) -> Call<'_, Result<Vec<CaseRow>, StoreError>> {
        let me = self.clone();
        self.spawn(async move {
            me.sent();
            let what = "reading eval cases";
            let rows = sqlx::query(sql::CASES)
                .bind(project.0.clone())
                .fetch_all(&me.0.pools.read)
                .await
                .map_err(db(what))?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                let body: String = r.try_get("body").map_err(db(what))?;
                out.push(CaseRow {
                    case: serde_json::from_str(&body)
                        .map_err(|e| StoreError(format!("the database: {what}: {e}")))?,
                    has_diff: r.try_get("has_diff").map_err(db(what))?,
                    has_text: r.try_get("has_text").map_err(db(what))?,
                    review: r.try_get("review").map_err(db(what))?,
                });
            }
            Ok(out)
        })
    }

    fn case(
        &self,
        project: ProjectId,
        key: String,
    ) -> Call<'_, Result<Option<CaseWhole>, StoreError>> {
        let me = self.clone();
        self.spawn(async move {
            me.sent();
            let what = "reading an eval case";
            let rows = sqlx::query(sql::CASE)
                .bind(project.0.clone())
                .bind(key)
                .fetch_all(&me.0.pools.read)
                .await
                .map_err(db(what))?;
            let bad = |e: serde_json::Error| StoreError(format!("the database: {what}: {e}"));
            let mut whole: Option<CaseWhole> = None;
            let mut plan = None;
            let (mut rounds, mut rulings, mut notes) = (Vec::new(), Vec::new(), Vec::new());
            for r in rows {
                let tbl: String = r.try_get("tbl").map_err(db(what))?;
                let n: Option<i64> = r.try_get("n").map_err(db(what))?;
                let n = n.unwrap_or(0);
                let body: String = r.try_get("body").map_err(db(what))?;
                match tbl.as_str() {
                    "case" => {
                        whole = Some(CaseWhole {
                            case: serde_json::from_str(&body).map_err(bad)?,
                            diff: r.try_get("diff").map_err(db(what))?,
                            text: r.try_get("text").map_err(db(what))?,
                            plan: None,
                            rounds: Vec::new(),
                            rulings: Vec::new(),
                            notes: Vec::new(),
                        });
                    }
                    "plan" => plan = Some(serde_json::from_str(&body).map_err(bad)?),
                    "round" => rounds.push((n, serde_json::from_str(&body).map_err(bad)?)),
                    "ruling" => rulings.push((n, serde_json::from_str(&body).map_err(bad)?)),
                    "note" => notes.push((n, serde_json::from_str(&body).map_err(bad)?)),
                    _ => {}
                }
            }
            let Some(mut whole) = whole else {
                return Ok(None);
            };
            rounds.sort_by_key(|(n, _)| *n);
            rulings.sort_by_key(|(n, _)| *n);
            notes.sort_by_key(|(n, _)| *n);
            whole.plan = plan;
            whole.rounds = rounds.into_iter().map(|(_, r)| r).collect();
            whole.rulings = rulings.into_iter().map(|(_, d)| d).collect();
            whole.notes = notes.into_iter().map(|(_, n)| n).collect();
            Ok(Some(whole))
        })
    }

    fn search_notes(
        &self,
        words: String,
        project: Option<ProjectId>,
        kind: Option<NoteKind>,
        after: Option<u64>,
    ) -> Call<'_, Result<Paged<Note>, StoreError>> {
        let me = self.clone();
        self.spawn(async move {
            me.sent();
            let rows = sqlx::query(sql::SEARCH_NOTES)
                .bind(words)
                .bind(project.map(|p| p.to_string()))
                .bind(kind.map(NoteKind::name))
                .bind(after.map_or(i64::MAX, |a| i64::try_from(a).unwrap_or(i64::MAX)))
                .bind(PAGE_LIMIT)
                .fetch_all(&me.0.pools.read)
                .await
                .map_err(db("searching notes"))?;
            noted(rows, "searching notes")
        })
    }

    fn recent_changes(
        &self,
        project: ProjectId,
        kind: ::store::core::repository_change::Kind,
        limit: usize,
    ) -> Call<'_, Result<Vec<::store::core::repository_change::Change>, StoreError>> {
        let me = self.clone();
        self.spawn(async move {
            me.sent();
            let what = "reading recent repository changes";
            let rows = sqlx::query(sql::RECENT_CHANGES)
                .bind(stream_text(&Stream::Project(project)))
                .bind(kind.name())
                .bind(i64::try_from(limit).unwrap_or(i64::MAX))
                .fetch_all(&me.0.pools.read)
                .await
                .map_err(db(what))?;
            rows.iter()
                .map(|row| {
                    let body: String = row.try_get("item").map_err(db(what))?;
                    serde_json::from_str(&body).map_err(|e| StoreError(format!("{what}: {e}")))
                })
                .collect()
        })
    }

    fn repository_changes(
        &self,
        project: ProjectId,
        after: Option<String>,
        kind: Option<::store::core::repository_change::Kind>,
    ) -> Call<'_, Result<::store::core::repository_change::Page, StoreError>> {
        use ::store::core::repository_change::{PAGE, Page as Changes};
        let me = self.clone();
        self.spawn(async move {
            me.sent();
            let what = "reading repository changes";
            let rows = sqlx::query(sql::REPOSITORY_CHANGES)
                .bind(stream_text(&Stream::Project(project.clone())))
                .bind(after.as_deref())
                .bind(kind.map(|k| k.name()))
                .bind(i64::try_from(PAGE + 1).expect("page bound"))
                .fetch_all(&me.0.pools.read)
                .await
                .map_err(db(what))?;
            let mut changes = Vec::new();
            for row in rows {
                let valid: bool = row.try_get("known").map_err(db(what))?;
                if !valid {
                    return Err(StoreError(format!(
                        "unknown change {} for {project}",
                        after.as_deref().unwrap_or_default()
                    )));
                }
                if let Some(body) = row.try_get::<Option<String>, _>("item").map_err(db(what))? {
                    changes.push(
                        serde_json::from_str(&body)
                            .map_err(|e| StoreError(format!("{what}: {e}")))?,
                    );
                }
            }
            Ok(Changes::from_changes(changes))
        })
    }

    fn timeline(
        &self,
        issue: IssueId,
        after: Option<u64>,
    ) -> Call<'_, Result<Paged<Happened>, StoreError>> {
        let me = self.clone();
        self.spawn(async move {
            me.sent();
            let what = "reading a timeline";
            let rows = sqlx::query(sql::TIMELINE)
                .bind(stream_text(&Stream::Issue(issue)))
                .bind(i64::try_from(after.unwrap_or(0)).unwrap_or(i64::MAX))
                .bind(PAGE_LIMIT)
                .fetch_all(&me.0.pools.read)
                .await
                .map_err(db(what))?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                let position: i64 = r.try_get("position").map_err(db(what))?;
                let at_ms: i64 = r.try_get("at_ms").map_err(db(what))?;
                let body: String = r.try_get("body").map_err(db(what))?;
                let event: Event = serde_json::from_str(&body)
                    .map_err(|e| StoreError(format!("the database: {what}: {e}")))?;
                out.push((
                    u64::try_from(position).unwrap_or(0),
                    Happened {
                        at_ms: u64::try_from(at_ms).unwrap_or(0),
                        event,
                    },
                    body.len(),
                ));
            }
            Ok(Paged::of(out))
        })
    }

    fn timeline_before(
        &self,
        issue: IssueId,
        before: Option<u64>,
        limit: usize,
    ) -> Call<'_, Result<store::TimelineRead, StoreError>> {
        let me = self.clone();
        self.spawn(async move {
            me.sent();
            let what = "reading newest activity";
            let rows = sqlx::query(sql::TIMELINE_BEFORE)
                .bind(stream_text(&Stream::Issue(issue)))
                .bind(
                    before
                        .and_then(|b| i64::try_from(b).ok())
                        .unwrap_or(i64::MAX),
                )
                .bind(i64::try_from(limit).unwrap_or(i64::MAX))
                .bind(::store::core::pane::SHOWN)
                .fetch_all(&me.0.pools.read)
                .await
                .map_err(db(what))?;
            let mut out = store::TimelineRead::default();
            for row in &rows {
                let total: i64 = row.try_get("total").map_err(db(what))?;
                out.earlier = usize::try_from(total)
                    .unwrap_or(0)
                    .saturating_sub(rows.len());
                let seq: i64 = row.try_get("seq").map_err(db(what))?;
                let at: i64 = row.try_get("at_ms").map_err(db(what))?;
                let body: String = row.try_get("body").map_err(db(what))?;
                let event: Event =
                    serde_json::from_str(&body).map_err(|e| StoreError(e.to_string()))?;
                out.entries
                    .push(store::Entry::of(u64::try_from(at).unwrap_or(0), &event));
                out.before = (out.earlier > 0).then(|| seq.to_string());
            }
            Ok(out)
        })
    }

    fn runs(&self, issue: IssueId) -> Call<'_, Result<Vec<Happened>, StoreError>> {
        let me = self.clone();
        self.spawn(async move {
            me.sent();
            let what = "reading an issue's runs";
            let kinds: Vec<String> = ::store::core::runs::KINDS
                .iter()
                .map(|k| (*k).to_string())
                .collect();
            let rows = sqlx::query(sql::RUNS)
                .bind(stream_text(&Stream::Issue(issue)))
                .bind(kinds)
                .fetch_all(&me.0.pools.read)
                .await
                .map_err(db(what))?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                let at_ms: i64 = r.try_get("at_ms").map_err(db(what))?;
                let body: String = r.try_get("body").map_err(db(what))?;
                let event: Event = serde_json::from_str(&body)
                    .map_err(|e| StoreError(format!("the database: {what}: {e}")))?;
                out.push(Happened {
                    at_ms: u64::try_from(at_ms).unwrap_or(0),
                    event,
                });
            }
            Ok(out)
        })
    }

    fn decisions(
        &self,
        issue: IssueId,
        after: Option<u64>,
    ) -> Call<'_, Result<Paged<Decision>, StoreError>> {
        let me = self.clone();
        self.spawn(async move {
            me.sent();
            let what = "reading decisions";
            let rows = sqlx::query(sql::DECISIONS)
                .bind(issue.to_string())
                .bind(i64::try_from(after.unwrap_or(0)).unwrap_or(i64::MAX))
                .bind(PAGE_LIMIT)
                .fetch_all(&me.0.pools.read)
                .await
                .map_err(db(what))?;
            let mut out = Vec::with_capacity(rows.len());
            for r in rows {
                let position: i64 = r.try_get("position").map_err(db(what))?;
                let body: String = r.try_get("body").map_err(db(what))?;
                let d: Decision = serde_json::from_str(&body)
                    .map_err(|e| StoreError(format!("the database: {what}: {e}")))?;
                out.push((u64::try_from(position).unwrap_or(0), d, body.len()));
            }
            Ok(Paged::of(out))
        })
    }

    fn follow(&self, after: Cursor, kinds: Vec<String>) -> Result<Box<dyn Follower>, StoreError> {
        Ok(Box::new(follow::PgFollower::new(
            self.clone(),
            after,
            kinds,
        )))
    }

    fn notify_progress(
        &self,
        transitions: Vec<CommandProgress>,
    ) -> Call<'_, Result<(), StoreError>> {
        let me = self.clone();
        self.spawn(async move {
            let mut notes = transitions
                .chunks(16)
                .map(|transitions| {
                    serde_json::json!({"origin": me.0.daemon, "progress": transitions}).to_string()
                })
                .collect::<Vec<_>>();
            if notes.is_empty() {
                notes.push(serde_json::json!({"origin": me.0.daemon, "progress": []}).to_string());
            }
            me.sent();
            sqlx::query(sql::NOTIFY)
                .bind(notes)
                .execute(&me.0.pools.write)
                .await
                .map_err(db("notifying progress"))?;
            Ok(())
        })
    }

    fn claim(&self, on: Stream) -> Call<'_, Result<Option<Claim>, StoreError>> {
        let me = self.clone();
        self.spawn(async move {
            me.sent();
            let row = sqlx::query(sql::CLAIM)
                .bind(on.kind())
                .bind(on.key())
                .bind(&me.0.daemon)
                .bind(LEASE_SECS)
                .fetch_optional(&me.0.pools.write)
                .await
                .map_err(db("claiming"))?;
            let Some(row) = row else { return Ok(None) };
            let claim = claim_row(&row, on.clone())?;
            me.held().insert(on, claim.epoch);
            Ok(Some(claim))
        })
    }

    fn take_over(&self, seen: Claim) -> Call<'_, Result<Option<Claim>, StoreError>> {
        let me = self.clone();
        self.spawn(async move {
            me.sent();
            let row = sqlx::query(sql::TAKE_OVER)
                .bind(seen.on.kind())
                .bind(seen.on.key())
                .bind(&me.0.daemon)
                .bind(LEASE_SECS)
                .bind(i64::try_from(seen.epoch).unwrap_or(i64::MAX))
                .bind(i64::try_from(seen.until_ms).unwrap_or(i64::MAX))
                .fetch_optional(&me.0.pools.write)
                .await
                .map_err(db("taking a claim over"))?;
            let Some(row) = row else { return Ok(None) };
            let claim = claim_row(&row, seen.on.clone())?;
            me.held().insert(seen.on, claim.epoch);
            Ok(Some(claim))
        })
    }

    fn claims(&self) -> Call<'_, Result<Holders, StoreError>> {
        let me = self.clone();
        self.spawn(async move {
            me.sent();
            let rows = sqlx::query(sql::CLAIMS)
                .bind(CLAIMS_LISTED)
                .fetch_all(&me.0.pools.read)
                .await
                .map_err(db("listing claims"))?;
            let mut out = Holders::default();
            for r in rows {
                let now: i64 = r.try_get("now_ms").map_err(db("listing claims"))?;
                out.now_ms = u64::try_from(now).unwrap_or(0);
                let Some(kind) = r
                    .try_get::<Option<String>, _>("kind")
                    .map_err(db("listing claims"))?
                else {
                    continue;
                };
                let key: String = r.try_get("key").map_err(db("listing claims"))?;
                let daemon: String = r.try_get("daemon").map_err(db("listing claims"))?;
                let on = Stream::parse(&kind, &key).ok_or_else(|| {
                    StoreError(format!("the database holds a claim {kind} {key}"))
                })?;
                out.held.push(Held {
                    daemon,
                    claim: claim_row(&r, on)?,
                });
            }
            Ok(out)
        })
    }

    fn claim_next(&self, projects: Vec<ProjectId>) -> Call<'_, Result<Option<Claim>, StoreError>> {
        let me = self.clone();
        self.spawn(async move {
            me.sent();
            let row = sqlx::query(sql::CLAIM_NEXT)
                .bind(projects.iter().map(ToString::to_string).collect::<Vec<_>>())
                .bind(&me.0.daemon)
                .bind(LEASE_SECS)
                .fetch_optional(&me.0.pools.write)
                .await
                .map_err(db("claiming the next issue"))?;
            let Some(row) = row else { return Ok(None) };
            let key: String = row.try_get("key").map_err(db("claiming the next issue"))?;
            let on = Stream::parse("issue", &key)
                .ok_or_else(|| StoreError(format!("the database holds an issue named {key:?}")))?;
            let claim = claim_row(&row, on.clone())?;
            me.held().insert(on, claim.epoch);
            Ok(Some(claim))
        })
    }

    fn renew(&self) -> Call<'_, Result<Vec<Claim>, StoreError>> {
        let held = self.held().clone();
        let me = self.clone();
        self.spawn(async move {
            if held.is_empty() {
                return Ok(Vec::new());
            }
            me.sent();
            let rows = sqlx::query(sql::RENEW)
                .bind(&me.0.daemon)
                .bind(
                    held.keys()
                        .map(|s| s.kind().to_string())
                        .collect::<Vec<_>>(),
                )
                .bind(held.keys().map(Stream::key).collect::<Vec<_>>())
                .bind(
                    held.values()
                        .map(|e| i64::try_from(*e).unwrap_or(i64::MAX))
                        .collect::<Vec<_>>(),
                )
                .bind(LEASE_SECS)
                .fetch_all(&me.0.pools.write)
                .await
                .map_err(db("renewing claims"))?;
            let mut kept = Vec::new();
            for r in rows {
                let kind: String = r.try_get("kind").map_err(db("renewing claims"))?;
                let key: String = r.try_get("key").map_err(db("renewing claims"))?;
                let on = Stream::parse(&kind, &key).ok_or_else(|| {
                    StoreError(format!("the database holds a claim {kind} {key}"))
                })?;
                kept.push(claim_row(&r, on)?);
            }
            let mut mine = me.held();
            mine.retain(|on, _| !held.contains_key(on) || kept.iter().any(|c| &c.on == on));
            Ok(kept)
        })
    }

    fn release(&self, streams: Vec<Stream>) -> Call<'_, Result<(), StoreError>> {
        let me = self.clone();
        let mut given: Vec<(Stream, u64)> = Vec::new();
        {
            let mut held = me.held();
            for on in streams {
                if let Some(epoch) = held.remove(&on) {
                    given.push((on, epoch));
                }
            }
        }
        self.spawn(async move {
            if given.is_empty() {
                return Ok(());
            }
            me.sent();
            sqlx::query(sql::RELEASE)
                .bind(&me.0.daemon)
                .bind(
                    given
                        .iter()
                        .map(|(s, _)| s.kind().to_string())
                        .collect::<Vec<_>>(),
                )
                .bind(given.iter().map(|(s, _)| s.key()).collect::<Vec<_>>())
                .bind(
                    given
                        .iter()
                        .map(|(_, e)| i64::try_from(*e).unwrap_or(i64::MAX))
                        .collect::<Vec<_>>(),
                )
                .execute(&me.0.pools.write)
                .await
                .map_err(db("releasing claims"))?;
            Ok(())
        })
    }
}
