//! The event log as the store part's [`Store`]: every event the daemon applies is
//! appended as one JSON line, and a load replays the whole log. Opening the log
//! cuts off a line without its newline, and a failed commit cuts the file back.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use ::store::contract::{Cursor, Followed, Page};
use ::store::core::settings::Choice;
use ::store::{Batch, Call, Event, Loaded, Store, StoreError, World};
use serde::{Deserialize, Serialize};

/// One logged event.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// Its number, from 1, with no gaps.
    pub seq: u64,
    /// When the daemon applied it, in milliseconds since the Unix epoch.
    pub at_ms: u64,
    /// The event.
    pub event: Event,
}

/// Why the log could not be read or written.
#[derive(Debug)]
pub enum LogError {
    /// The file system refused.
    Io(std::io::Error),
    /// Another process has the log open for writing.
    Busy(PathBuf),
    /// A line other than the last is not a valid entry; the log is damaged.
    Damaged {
        /// The line's number, from 1.
        line: usize,
        /// What was wrong with it.
        why: String,
    },
}

impl std::fmt::Display for LogError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "event log: {e}"),
            Self::Busy(path) => write!(
                f,
                "another temet-workd is using the event log at {}",
                path.display()
            ),
            Self::Damaged { line, why } => write!(f, "event log line {line} is damaged: {why}"),
        }
    }
}

impl std::error::Error for LogError {}

impl From<std::io::Error> for LogError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

impl From<LogError> for StoreError {
    fn from(e: LogError) -> Self {
        StoreError(e.to_string())
    }
}

/// The event log in one file.
pub struct Log {
    path: PathBuf,
    file: File,
    next: u64,
    /// Whether an entry was written since the last sync.
    unsynced: bool,
}

/// Whether a sync puts the log on disk. Under `TEMET_WORK_SANDBOX`, which the
/// tests run with (`.cargo/config.toml`), it does not: no test checks what a
/// crash leaves, and the flushes were much of the root package's test time.
fn durable() -> bool {
    static DURABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *DURABLE.get_or_init(|| std::env::var_os("TEMET_WORK_SANDBOX").is_none_or(|v| v.is_empty()))
}

impl Log {
    /// Opens the log at `path`, making it if it does not exist, and returns it
    /// with the entries already in it.
    pub fn open(path: &Path) -> Result<(Self, Vec<Entry>), LogError> {
        let file = OpenOptions::new().create(true).append(true).open(path)?;
        file.try_lock().map_err(|e| match e {
            std::fs::TryLockError::WouldBlock => LogError::Busy(path.to_path_buf()),
            std::fs::TryLockError::Error(e) => LogError::Io(e),
        })?;
        let (entries, complete) = Self::scan(path)?;
        if file.metadata()?.len() > complete {
            file.set_len(complete)?;
            file.sync_data()?;
        }
        let next = entries.last().map_or(1, |e| e.seq + 1);
        Ok((
            Self {
                path: path.to_path_buf(),
                file,
                next,
                unsynced: false,
            },
            entries,
        ))
    }

    /// The entries in the log at `path`. A missing file is an empty log; a
    /// last line without its newline is left out.
    pub fn read(path: &Path) -> Result<Vec<Entry>, LogError> {
        Self::scan(path).map(|(entries, _)| entries)
    }

    /// The entries, and how many bytes of the file hold complete lines.
    fn scan(path: &Path) -> Result<(Vec<Entry>, u64), LogError> {
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((Vec::new(), 0)),
            Err(e) => return Err(e.into()),
        };
        let mut entries = Vec::new();
        let mut complete = 0;
        for (n, line) in bytes.split_inclusive(|b| *b == b'\n').enumerate() {
            let Some(body) = line.strip_suffix(b"\n") else {
                break;
            };
            if !body.iter().all(u8::is_ascii_whitespace) {
                let entry =
                    serde_json::from_slice::<Entry>(body).map_err(|e| LogError::Damaged {
                        line: n + 1,
                        why: e.to_string(),
                    })?;
                entries.push(entry);
            }
            complete += line.len() as u64;
        }
        Ok((entries, complete))
    }

    /// Appends an event stamped `at_ms` and returns its entry once it is on disk.
    pub fn append(&mut self, at_ms: u64, event: &Event) -> Result<Entry, LogError> {
        let entry = self.write(at_ms, event)?;
        self.sync()?;
        Ok(entry)
    }

    /// Appends an event stamped `at_ms` and returns its entry, written to the
    /// file but on disk only after the next [`Log::sync`]: a commit syncs its
    /// batches once.
    pub fn write(&mut self, at_ms: u64, event: &Event) -> Result<Entry, LogError> {
        let entry = Entry {
            seq: self.next,
            at_ms,
            event: event.clone(),
        };
        let mut line = serde_json::to_string(&entry).map_err(|e| LogError::Damaged {
            line: 0,
            why: e.to_string(),
        })?;
        line.push('\n');
        self.file.write_all(line.as_bytes())?;
        self.next += 1;
        self.unsynced = true;
        Ok(entry)
    }

    /// Puts every entry written so far on disk. Nothing to sync costs nothing.
    pub fn sync(&mut self) -> Result<(), LogError> {
        if self.unsynced {
            if durable() {
                self.file.sync_data()?;
            }
            self.unsynced = false;
        }
        Ok(())
    }

    /// Writes the events of `batches` and syncs once, all or none: when a
    /// write or the sync fails, or `fail` asks it to, the file is cut back to
    /// where it began. `fail` is for tests of a failed commit.
    fn commit(&mut self, batches: &[Batch], fail: bool) -> Result<(), LogError> {
        let (len, next) = (self.file.metadata()?.len(), self.next);
        let written = (|| {
            for (at_ms, event) in batches.iter().flat_map(|b| &b.events) {
                self.write(*at_ms, event)?;
            }
            if fail {
                return Err(LogError::Io(std::io::Error::other(
                    "the commit was made to fail",
                )));
            }
            self.sync()
        })();
        if written.is_err() {
            let _ = self.file.set_len(len);
            let _ = self.file.sync_data();
            self.next = next;
            self.unsynced = false;
        }
        written
    }

    /// The file the log is in.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// Rebuilds the loop's state from logged entries, in order, each applied at the
/// time it was logged with, so each issue keeps the time it last changed.
pub fn replay(entries: &[Entry]) -> World {
    replay_onto(World::default(), entries)
}

/// Rebuilds the loop's state from logged entries onto `world`, in order, each
/// applied at the time it was logged with.
pub fn replay_onto(world: World, entries: &[Entry]) -> World {
    world
        .replay_at(entries.iter().map(|e| (e.at_ms, &e.event)))
        .0
}

/// The log at a path as the daemon's [`Store`]. It holds the file open, and
/// so locked, from [`LogStore::open`] on.
pub struct LogStore(Arc<Inner>);

struct Inner {
    path: PathBuf,
    /// The log; none for a moment while a load opens it again.
    log: Mutex<Option<Log>>,
    /// What the build offers for the settings that name a service: a log is
    /// replayed onto a world that holds it, so an older log's plain model is
    /// bound to the build's default runtime.
    catalog: std::collections::BTreeMap<String, Choice>,
    /// Whether the next commit fails after it has written: for tests.
    fail: AtomicBool,
}

impl LogStore {
    /// The log at `path`, made if it is not there, replayed onto a world
    /// holding `catalog` at each load. It fails when another process holds
    /// it or a line other than the last is damaged.
    pub fn open(
        path: &Path,
        catalog: std::collections::BTreeMap<String, Choice>,
    ) -> Result<Self, LogError> {
        let (log, _) = Log::open(path)?;
        Ok(Self(Arc::new(Inner {
            path: path.to_path_buf(),
            log: Mutex::new(Some(log)),
            catalog,
            fail: AtomicBool::new(false),
        })))
    }

    /// Makes the next commit write its lines and then fail, as a full disk
    /// would at its sync: for tests of a failed commit.
    pub fn fail_next_commit(&self) {
        self.0.fail.store(true, Ordering::SeqCst);
    }
}

impl Inner {
    /// Opens the file again and replays it.
    fn load(&self) -> Result<Loaded, LogError> {
        let mut held = self.log.lock().unwrap_or_else(|e| e.into_inner());
        held.take();
        let (log, entries) = Log::open(&self.path)?;
        *held = Some(log);
        let world = World {
            catalog: self.catalog.clone(),
            ..World::default()
        };
        Ok(replay_onto(world, &entries).objects())
    }

    fn ping(&self) {
        drop(self.log.lock().unwrap_or_else(|e| e.into_inner()));
    }

    fn commit(&self, batches: &[Batch]) -> Result<(), LogError> {
        let fail = self.fail.swap(false, Ordering::SeqCst);
        let mut held = self.log.lock().unwrap_or_else(|e| e.into_inner());
        let log = match held.as_mut() {
            Some(log) => log,
            None => {
                let (log, _) = Log::open(&self.path)?;
                held.insert(log)
            }
        };
        log.commit(batches, fail)
    }
}

/// Runs `f` on a blocking thread of the daemon's runtime, or here when there
/// is none, as in a test.
fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, StoreError> + Send + 'static,
) -> Call<'static, Result<T, StoreError>> {
    match tokio::runtime::Handle::try_current() {
        Ok(runtime) => Box::pin(async move {
            runtime.spawn_blocking(f).await.unwrap_or_else(|e| {
                Err(StoreError(format!(
                    "the event log's work ended without an answer: {e}"
                )))
            })
        }),
        Err(_) => Box::pin(async move { f() }),
    }
}

impl Store for LogStore {
    fn load(&self) -> Call<'_, Result<Loaded, StoreError>> {
        let inner = Arc::clone(&self.0);
        blocking(move || inner.load().map_err(StoreError::from))
    }

    fn recent_changes(
        &self,
        project: ::store::core::ids::ProjectId,
        kind: ::store::core::repository_change::Kind,
        limit: usize,
    ) -> Call<'_, Result<Vec<::store::core::repository_change::Change>, StoreError>> {
        let path = self.0.path.clone();
        blocking(move || {
            let entries = Log::read(&path)?;
            Ok(::store::history::recent_changes(
                entries.iter().map(|entry| &entry.event),
                &project,
                kind,
                limit,
            ))
        })
    }

    fn repository_changes(
        &self,
        project: ::store::core::ids::ProjectId,
        after: Option<String>,
        kind: Option<::store::core::repository_change::Kind>,
    ) -> Call<'_, Result<::store::core::repository_change::Page, StoreError>> {
        let path = self.0.path.clone();
        blocking(move || {
            let entries = Log::read(&path)?;
            ::store::history::repository_changes(
                entries.iter().map(|entry| &entry.event),
                &project,
                after.as_deref(),
                kind,
            )
        })
    }

    fn ping(&self) -> Call<'_, Result<(), StoreError>> {
        let inner = Arc::clone(&self.0);
        blocking(move || {
            inner.ping();
            Ok(())
        })
    }

    fn commit(&self, batches: Vec<Batch>) -> Call<'_, Result<(), StoreError>> {
        if batches.iter().all(|b| b.events.is_empty()) {
            return Box::pin(async { Ok(()) });
        }
        let inner = Arc::clone(&self.0);
        blocking(move || inner.commit(&batches).map_err(StoreError::from))
    }

    /// Reads the whole log and replays it, to find each event's stream; the
    /// log is one daemon's, so its lines are in commit order and each line's
    /// number is both its transaction and its position.
    fn events_after(
        &self,
        after: Cursor,
        kinds: Vec<String>,
        limit: usize,
    ) -> Call<'_, Result<Page, StoreError>> {
        let path = self.0.path.clone();
        blocking(move || {
            let entries = Log::read(&path)?;
            let mut world = World::default();
            let mut seqs = std::collections::BTreeMap::new();
            let mut events = Vec::new();
            let mut more = false;
            for (n, e) in entries.into_iter().enumerate() {
                world.replay_event_at(e.at_ms, &e.event);
                let stream = world.stream(&e.event);
                let seq = seqs.entry(stream.clone()).or_insert(0u64);
                *seq += 1;
                let position = n as u64 + 1;
                let cursor = Cursor {
                    xid: position,
                    position,
                };
                if cursor <= after
                    || !(kinds.is_empty() || kinds.iter().any(|k| k == e.event.kind()))
                {
                    continue;
                }
                if events.len() == limit {
                    more = true;
                    break;
                }
                events.push(Followed {
                    cursor,
                    at_ms: e.at_ms,
                    stream,
                    seq: *seq,
                    daemon: String::new(),
                    event: e.event,
                });
            }
            let next = events.last().map_or(after, |f: &Followed| f.cursor);
            Ok(Page {
                events,
                next,
                more,
                unread: None,
            })
        })
    }
}
