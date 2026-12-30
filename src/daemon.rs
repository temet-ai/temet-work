//! The daemon's event loop: one task owns the state, does no I/O, and takes every
//! input from one inbox. Each batch ends with [`Host::flush`] and goes to the writer
//! task ([`crate::writer`]), which commits it before sending its replies and work.

use temet_work_core::Commands as _;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use temet_work_core::follow::{CommandProgress, Snapshot};
use temet_work_core::host::{Finished, Flushed, Ticket};
use temet_work_core::model::Stage;
use temet_work_core::{Host, PublicView, Reply, Wake, World};
use tokio::sync::{Semaphore, broadcast, mpsc, watch};

use crate::socket::{self, Answered, Pending, Then};
use crate::writer::{Keep, Sent, Starter, Writer};

/// What comes into the loop.
pub enum Input {
    ScheduleZones {
        request: temet_work_core::schedule::ZoneRequest,
        zones: temet_work_core::schedule::Resolved,
    },
    /// A socket released its interest in a project list.
    ListClosed,
    /// A request from the socket, with where its reply goes.
    Request(Box<Pending>),
    StepLoaded {
        archive: temet_work_core::ids::IssueId,
        pending: Box<Pending>,
        rows: Result<Option<temet_work_core::Loaded>, String>,
    },
    /// The stored issue needed to resume an archived agent, read away from the loop.
    ResumeLoaded {
        pending: Box<Pending>,
        rows: Result<Option<(temet_work_core::ids::IssueId, temet_work_core::Loaded)>, String>,
    },
    /// A part's work came back.
    Finished(Finished),
    /// A part's service has news: the parts are asked what is due.
    Wake(&'static str),
    /// The configuration file was saved, or the watch on it began: its text,
    /// read away from the loop, or why it could not be read or watched. The
    /// loop applies what changed.
    Config(Result<String, String>),
    /// A commit of the batches of `generation` failed, for `why`: none of
    /// them is kept, and the loop loads the store again.
    CommitFailed {
        /// How many reloads came before the world those batches were made on.
        generation: u64,
        /// The store's reason.
        why: String,
    },
    /// An I/O task's current failure, or recovery, for the public Problems view.
    #[cfg(feature = "store")]
    Problem {
        key: &'static str,
        why: Option<String>,
    },
    /// The socket stopped listening.
    Closed,
    /// The per-issue scores, folded from the stored log for the
    /// experiments that were due (`Daemon::score_experiments`), or why they
    /// could not be read. None without a store.
    ExperimentScores(Result<Option<Vec<temet_work_core::scores::IssueScore>>, String>),
    /// The daily trend read, folded from the stored log
    /// ([`Daemon::read_trends`]), or why it could not be read. None without a
    /// store.
    TrendsRead(Result<Option<temet_work_core::trend::TrendsRead>, String>),
    /// The claims the daemon holds in the store it shares, as the writer's
    /// claimer last renewed and took them ([`crate::claimer`]).
    #[cfg(feature = "store")]
    Claims(temet_work_core::Claims),
    /// Events other daemons committed to the store it shares.
    #[cfg(feature = "store")]
    Followed(store::contract::Page),
    /// Progress relayed by the store listener.
    #[cfg(feature = "store")]
    Progress {
        origin: String,
        transitions: Vec<CommandProgress>,
    },
    /// The notices a batch this daemon committed began, for the parts that deliver them.
    Announce(Vec<temet_work_core::notice::Record>),
    /// A guarded write's baseline read completed off the loop.
    MirrorRead { pending: Box<Pending>, reply: Reply },
}

/// Where the loop lists a configuration file it refused on a reload.
pub const CONFIG_PROBLEM: &str = "config";

/// Where the daemon lists a person-token file it could not make or use at
/// start. The first request that proves it came from the person clears it.
pub const PERSON_TOKEN_PROBLEM: &str = "person-token";

/// The configuration file the loop applies again when it is saved, with the
/// text it last applied.
struct Watched {
    path: PathBuf,
    applied: String,
    /// Whether it was applied again because the store did not keep what it changed.
    again: bool,
}

/// Where the loop reads and writes the machine file when a command changes it.
pub trait MachineFiles: Send {
    /// The file's text; none when there is no such file.
    fn read(&self, path: &std::path::Path) -> Result<Option<String>, String>;
    /// Replaces the file with `text`, whole or not at all.
    fn write(&self, path: &std::path::Path, text: &str) -> Result<(), String>;
}

/// [`MachineFiles`] on the disk: a write is a temporary file renamed into place, with the
/// mode the file had.
pub struct DiskFiles;

impl MachineFiles for DiskFiles {
    fn read(&self, path: &std::path::Path) -> Result<Option<String>, String> {
        match std::fs::read_to_string(path) {
            Ok(text) => Ok(Some(text)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("{}: cannot read it: {e}", path.display())),
        }
    }

    fn write(&self, path: &std::path::Path, text: &str) -> Result<(), String> {
        let at = |e: std::io::Error| format!("{}: cannot write it: {e}", path.display());
        let mode = std::fs::metadata(path).ok().map(|m| m.permissions());
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(at)?;
        }
        let mut name = path.as_os_str().to_owned();
        name.push(format!(".{}.tmp", std::process::id()));
        let temporary = PathBuf::from(name);
        std::fs::write(&temporary, text).map_err(at)?;
        if let Some(mode) = mode {
            let _ = std::fs::set_permissions(&temporary, mode);
        }
        std::fs::rename(&temporary, path).map_err(|e| {
            let _ = std::fs::remove_file(&temporary);
            at(e)
        })
    }
}

/// How often, at least, a loop that shares its store looks at its renewals.
#[cfg(feature = "store")]
const PAUSE_CHECK_MS: u64 = 1_000;

/// How many inputs wait in the inbox before their senders wait too.
const INBOX: usize = 1024;

/// The most inputs one batch takes, so a flood still ends in a sync.
const BATCH: usize = 256;

/// How many pieces of blocking work run at once, across every part and the
/// reads of code that socket requests ask for.
const BLOCKING: usize = 32;

/// Where a connection that follows the view subscribes to it: the latest view as a
/// reply line, `None` until one is built, and each kept event a client may want
/// ([`temet_work_core::reply::news`]).
#[derive(Clone)]
pub struct Views {
    inbox: mpsc::WeakSender<Input>,
    views: Arc<watch::Sender<Option<Arc<str>>>>,
    snapshots: Arc<watch::Sender<Option<Arc<Snapshot>>>>,
    news: News,
    progress: crate::progress::Feed,
}

/// How many news lines a follower may fall behind before it is let go: its
/// connection closes and it follows again from a new view.
pub const NEWS: usize = 1024;

impl Views {
    /// A follower of the view from now on: any view built after this is sent
    /// to it, even one built before the follower's first reply is written.
    pub fn follow(&self) -> watch::Receiver<Option<Arc<str>>> {
        self.views.subscribe()
    }

    /// A follower of the summary from now on: each snapshot built and kept after this.
    pub fn summary(&self) -> watch::Receiver<Option<Arc<Snapshot>>> {
        self.snapshots.subscribe()
    }

    /// The committed notices shown now, and each change after them.
    pub(crate) fn notices(&self) -> crate::notices::Listening {
        self.news.notices.listen()
    }

    /// Ordered command progress from now on.
    pub fn progress(&self) -> broadcast::Receiver<Option<Arc<str>>> {
        self.progress.listen()
    }

    /// A follower of the news from now on: each line kept after this.
    pub fn news(&self) -> broadcast::Receiver<Arc<str>> {
        self.news.lines.subscribe()
    }

    pub(crate) fn lists(
        &self,
        disconnect: crate::listeners::Disconnect,
    ) -> crate::listeners::Listener {
        self.news.lists.connect(self.inbox.clone(), disconnect)
    }

    pub(crate) fn repository_changes(&self) -> broadcast::Receiver<ProjectLine> {
        self.news.projects.subscribe()
    }
}

#[derive(Clone)]
pub(crate) struct News {
    pub(crate) notices: crate::notices::Hub,
    pub(crate) lists: crate::listeners::Hub,
    lines: broadcast::Sender<Arc<str>>,
    projects: broadcast::Sender<ProjectLine>,
}

pub(crate) type ProjectLine = (temet_work_core::ids::ProjectId, Arc<str>);

/// Sends the news `events` make to every follower that hears it.
pub(crate) fn tell<'a>(news: &News, events: impl IntoIterator<Item = &'a temet_work_core::Event>) {
    let lines = news.lines.receiver_count() != 0;
    let projects = news.projects.receiver_count() != 0;
    if !lines && !projects {
        return;
    }
    for event in events {
        let project = matches!(event, temet_work_core::Event::RepositoryChanged { .. });
        if (project && !projects) || (!project && !lines) {
            continue;
        }
        let Some(reply) = temet_work_core::reply::news(event) else {
            continue;
        };
        if let Ok(line) = serde_json::to_string(&reply) {
            if let Reply::RepositoryChange { change } = reply {
                let _ = news.projects.send((change.project, Arc::from(line)));
            } else {
                let _ = news.lines.send(Arc::from(line));
            }
        }
    }
}

/// The least time, in milliseconds, between two builds of the view.
pub const VIEW_EVERY_MS: u64 = 1_000;

/// What a view was built from: the events applied that the view shows, the problems,
/// the web addresses and each live agent's latest reading of its session.
type Viewed = (
    u64,
    BTreeMap<String, String>,
    BTreeMap<temet_work_core::ids::ProjectId, temet_work_core::model::Addresses>,
    BTreeMap<temet_work_core::ids::AgentId, String>,
    BTreeMap<temet_work_core::ids::AgentId, temet_work_core::model::Reading>,
    BTreeMap<temet_work_core::ids::FolderId, temet_work_core::work_health::TreeSample>,
    BTreeMap<temet_work_core::ids::ProjectId, temet_work_core::view::TrackerState>,
    BTreeMap<temet_work_core::ids::MachineId, temet_work_core::model::DiskReading>,
    BTreeMap<temet_work_core::ids::MachineId, temet_work_core::disk::Limits>,
    u64,
);

/// The loop, with its host and inbox.
pub struct Daemon {
    reading_zones: bool,
    host: Host,
    tx: mpsc::Sender<Input>,
    rx: mpsc::Receiver<Input>,
    /// Commands waiting on a part's work, by the ticket that answers them.
    waiting: BTreeMap<Ticket, (Pending, Then)>,
    list_requests: Vec<(temet_work_core::ids::ProjectId, Pending)>,
    mirror_reads: BTreeMap<String, (String, temet_work_core::write::Write)>,
    /// Per part, whether a wake is already in the inbox.
    woken: BTreeMap<&'static str, Arc<AtomicBool>>,
    views: Arc<watch::Sender<Option<Arc<str>>>>,
    /// The newest snapshot of the state, for the connections that follow the summary
    /// ([`Views::summary`]).
    snapshots: Arc<watch::Sender<Option<Arc<Snapshot>>>>,
    /// The snapshot built since the last batch was handed to the writer.
    snapshot_out: Option<Arc<Snapshot>>,
    /// What the last snapshot was built from.
    snapshot_viewed: Option<Viewed>,
    /// The news every follower hears ([`Views::news`]).
    news: News,
    /// The notice changes other daemons committed, for the writer to publish in order.
    followed_notices: Vec<temet_work_core::notice::Change>,
    progress: crate::progress::Feed,
    /// What the last view was built from: the events applied and the problems.
    viewed: Option<Viewed>,
    /// The status page's view: what anyone with the page's token sees.
    public: watch::Sender<Option<Arc<PublicView>>>,
    /// What the last public view was built from.
    public_viewed: Option<Viewed>,
    /// When a view or a public view was last built, on the loop's clock.
    view_built_ms: Option<u64>,
    /// When a change held back by [`VIEW_EVERY_MS`] is to be built: the loop
    /// wakes then even when nothing comes in.
    view_owed: Option<u64>,
    /// How many times the view has been built.
    view_builds: u64,
    /// The clock [`VIEW_EVERY_MS`] is measured on: one that only goes
    /// forward, apart from the loop's own, which a test may hold still.
    view_clock: fn() -> u64,
    /// The least time between two builds of the view: [`VIEW_EVERY_MS`],
    /// unless a test sets another ([`Daemon::view_every`]).
    view_every_ms: u64,
    /// The work done on the loop since [`Daemon::load_since`].
    load: Load,
    /// When [`Daemon::load`] began counting, on the view's clock.
    load_since: Option<u64>,
    /// Whether the last pass took only requests that change nothing, or nothing.
    quiet: bool,
    /// When a part asked to be called next, as the last flush said.
    due_ms: Option<u64>,
    /// The problems last printed.
    shown: BTreeMap<String, String>,
    /// Starts work under the limit on blocking work: the writer's, and the
    /// loop's own reads.
    starter: Starter,
    /// Where the writer commits.
    keep: Keep,
    /// How many times the loop has loaded the store again after a failed
    /// commit: each batch carries it, so the writer drops one made before.
    generation: u64,
    clock: fn() -> u64,
    /// The configuration file, once [`Daemon::watch_config`] names it.
    config: Option<Watched>,
    /// Whether each save is held to this machine ([`true_here`]): outside the
    /// test sandbox, or when a test asks ([`Daemon::check_here`]).
    check_here: bool,
    /// Where a command that changes the machine file reads and writes it.
    files: Box<dyn MachineFiles>,
    /// The store it shares with other daemons, when it does
    /// ([`Daemon::share`]).
    #[cfg(feature = "store")]
    shared: Option<crate::shared::Shared>,
    /// Where the fold of the log for due experiments is: none, running, or
    /// failed at a time, after which it waits [`SCORES_RETRY_MS`]; a daemon
    /// with no store never folds.
    scoring: Scoring,
    /// The loop's health readings and the problems they open.
    health: crate::health::Watch,
    /// Where the fold for the daily trend read is ([`Daemon::read_trends`]).
    trending: Scoring,
}

/// Where the problems list a trend read that could not be read, until one is.
pub const TRENDS_PROBLEM: &str = "trend read";

/// How long the loop waits to fold the log for due experiments again after a
/// fold failed.
const SCORES_RETRY_MS: u64 = 60_000;

/// Where the fold for due experiments is ([`Daemon::score_experiments`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Scoring {
    /// None runs.
    #[default]
    Idle,
    /// One runs.
    Running,
    /// The last failed at this time.
    Failed(u64),
    /// There is no store to fold.
    NoStore,
}

/// The time now, in milliseconds since the Unix epoch.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// How often, in milliseconds, the loop prints what it spent its time on.
pub const LOAD_EVERY_MS: u64 = 10 * 60 * 1000;

/// How many times one kind of work ran on the loop, and the microseconds it took.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Spent {
    times: u64,
    micros: u64,
}

impl Spent {
    /// Counts one run that began at `started`.
    fn count(&mut self, started: std::time::Instant) {
        self.times += 1;
        self.micros += u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
    }
}

/// The view builds and the requests, by command, answered on the loop.
#[derive(Clone, Debug, Default)]
struct Load {
    views: Spent,
    requests: BTreeMap<&'static str, Spent>,
    flushes: Spent,
    skipped: u64,
    diffs: temet_work_core::host::Diffs,
}

impl Load {
    /// One log line of what the loop spent its time on over the last `over_ms`:
    /// its flushes and their comparisons, the view, and requests by time taken.
    fn line(&self, over_ms: u64) -> String {
        let ms = |s: &Spent| s.micros / 1000;
        let mut requests: Vec<(&&str, &Spent)> = self.requests.iter().collect();
        requests.sort_by_key(|(name, s)| (std::cmp::Reverse(s.micros), **name));
        let each: Vec<String> = requests
            .iter()
            .map(|(name, s)| format!("{name} {} in {} ms", s.times, ms(s)))
            .collect();
        format!(
            "load over {} s: flushed {} times in {} ms ({} whole and {} narrow comparisons), {} \
             passes of reads only not flushed; the view built {} times in {} ms; requests on the \
             loop: {}",
            over_ms / 1000,
            self.flushes.times,
            ms(&self.flushes),
            self.diffs.whole,
            self.diffs.narrow,
            self.skipped,
            self.views.times,
            ms(&self.views),
            if each.is_empty() {
                "none".into()
            } else {
                each.join(", ")
            }
        )
    }
}

/// Milliseconds since the first call, on a clock that only goes forward.
fn steady_ms() -> u64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    let start = START.get_or_init(std::time::Instant::now);
    u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX)
}

impl Daemon {
    /// The loop over `host`, which it makes defer its work, committing each
    /// batch to `keep` and reading the time from `clock`.
    pub fn new(host: Host, keep: Keep, clock: fn() -> u64) -> Self {
        let (tx, rx) = mpsc::channel(INBOX);
        let mut host = host.defer();
        let mut woken = BTreeMap::new();
        host.wake_with(|part| {
            let flag = Arc::new(AtomicBool::new(false));
            woken.insert(part, Arc::clone(&flag));
            let tx = tx.clone();
            Wake::new(move || {
                if !flag.swap(true, Ordering::SeqCst) && tx.try_send(Input::Wake(part)).is_err() {
                    flag.store(false, Ordering::SeqCst);
                }
            })
        });
        let views = Arc::new(watch::Sender::new(None));
        let starter = Starter {
            inbox: tx.clone(),
            blocking: Arc::new(Semaphore::new(BLOCKING)),
        };
        Self {
            host,
            tx,
            rx,
            waiting: BTreeMap::new(),
            list_requests: Vec::new(),
            mirror_reads: BTreeMap::new(),
            woken,
            views,
            snapshots: Arc::new(watch::Sender::new(None)),
            snapshot_out: None,
            snapshot_viewed: None,
            news: News {
                notices: crate::notices::Hub::new(),
                lists: crate::listeners::Hub::default(),
                lines: broadcast::Sender::new(NEWS),
                projects: broadcast::Sender::new(NEWS),
            },
            followed_notices: Vec::new(),
            progress: crate::progress::Feed::default(),
            viewed: None,
            public: watch::Sender::new(None),
            public_viewed: None,
            view_built_ms: None,
            view_owed: None,
            view_builds: 0,
            view_clock: steady_ms,
            view_every_ms: VIEW_EVERY_MS,
            load: Load::default(),
            load_since: None,
            quiet: false,
            due_ms: None,
            reading_zones: false,
            shown: BTreeMap::new(),
            starter,
            keep,
            generation: 0,
            clock,
            config: None,
            check_here: crate::check::checks_here(),
            files: Box::new(DiskFiles),
            #[cfg(feature = "store")]
            shared: None,
            scoring: Scoring::Idle,
            health: crate::health::Watch::default(),
            trending: Scoring::Idle,
        }
    }

    /// The loop's health readings, to set their budgets and the start records.
    pub fn health(&mut self) -> &mut crate::health::Watch {
        &mut self.health
    }

    /// Folds the stored log for the daily trend read away from the loop, when
    /// the host wants one ([`Host::trends_wanted`]). The read comes back as
    /// [`Input::TrendsRead`], one fold at a time.
    fn read_trends(&mut self, now_ms: u64) {
        if matches!(self.trending, Scoring::Running | Scoring::NoStore) {
            return;
        }
        let Some((since_ms, measure)) = self.host.trends_wanted(now_ms) else {
            return;
        };
        self.trending = Scoring::Running;
        let read = self
            .keep
            .trends(self.host.world().catalog.clone(), since_ms, measure, now_ms);
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let _ = tx.send(Input::TrendsRead(read.await)).await;
        });
    }

    /// Logs a trend read in the global stream while this daemon still decides
    /// it; a read that failed is listed under [`TRENDS_PROBLEM`] until one works.
    fn trends_read(
        &mut self,
        now_ms: u64,
        read: Result<Option<temet_work_core::trend::TrendsRead>, String>,
    ) -> Result<(), String> {
        let read = match read {
            Ok(Some(read)) => read,
            Ok(None) => {
                self.trending = Scoring::NoStore;
                eprintln!(
                    "a trend read is due, but this daemon keeps no store to fold the scores \
                     from, so no analysis starts"
                );
                return Ok(());
            }
            Err(why) => {
                self.trending = Scoring::Failed(now_ms);
                self.host.set_problem(
                    TRENDS_PROBLEM,
                    Some(format!("the daily trend read could not be read: {why}")),
                );
                return Ok(());
            }
        };
        self.trending = Scoring::Idle;
        self.host.set_problem(TRENDS_PROBLEM, None);
        if !self.host.world().decides(&temet_work_core::Stream::Global) {
            return Ok(());
        }
        self.host.handle(
            now_ms,
            temet_work_core::Event::TrendsRead {
                read: Box::new(read),
            },
        )
    }

    fn score_experiments(&mut self, now_ms: u64) {
        match self.scoring {
            Scoring::Running | Scoring::NoStore => return,
            Scoring::Failed(at) if now_ms < at + SCORES_RETRY_MS => return,
            _ => {}
        }
        let world = self.host.world();
        if !world.decides(&temet_work_core::Stream::Global) || world.experiments_due().is_empty() {
            return;
        }
        self.scoring = Scoring::Running;
        let read = self.keep.issue_scores(world.catalog.clone());
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let _ = tx.send(Input::ExperimentScores(read.await)).await;
        });
    }

    /// Ends each due experiment from `scores` ([`temet_work_core::experiment::experiment_end`]):
    /// its end and its outcome decision are logged in the global stream.
    fn experiments_scored(
        &mut self,
        now_ms: u64,
        scores: Result<Option<Vec<temet_work_core::scores::IssueScore>>, String>,
    ) -> Result<(), String> {
        let scores = match scores {
            Ok(Some(scores)) => scores,
            Ok(None) => {
                self.scoring = Scoring::NoStore;
                eprintln!(
                    "an experiment is due, but this daemon keeps no store to fold its scores \
                     from, so it is not ended"
                );
                return Ok(());
            }
            Err(why) => {
                self.scoring = Scoring::Failed(now_ms);
                eprintln!("the scores for the due experiments could not be read: {why}");
                return Ok(());
            }
        };
        self.scoring = Scoring::Idle;
        if !self.host.world().decides(&temet_work_core::Stream::Global) {
            return Ok(());
        }
        for id in self.host.world().experiments_due() {
            for event in temet_work_core::experiment::experiment_end(self.host.world(), id, &scores)
            {
                self.host.handle(now_ms, event)?;
            }
        }
        Ok(())
    }

    /// The answer to `experiments`: the page with each running experiment's
    /// arms scored so far, from the per-issue scores folded from the stored log, or
    /// `text`, the page without them, when the store has none to give.
    fn experiments_answer(&self, text: String) -> Answered {
        let read = self.keep.issue_scores(self.host.world().catalog.clone());
        let world = self.host.world().experiments_part();
        Answered::Future(Box::pin(async move {
            match read.await {
                Ok(Some(scores)) => Reply::Done {
                    text: temet_work_core::text::experiments_page(&world, Some(&scores)),
                },
                Ok(None) => Reply::Done { text },
                Err(why) => Reply::Refused {
                    conflict: None,
                    why: format!("the store could not be read: {why}"),
                },
            }
        }))
    }

    /// Works a store shared with other daemons: decides only under the
    /// claims `shared` holds, which the writer's claimer keeps up, and
    /// applies what the other daemons commit.
    #[cfg(feature = "store")]
    pub fn share(&mut self, shared: crate::shared::Shared) {
        self.host.set_claims(Some(shared.claims().clone()));
        self.shared = Some(shared);
    }

    /// Sets the least time between two builds of the view, in milliseconds,
    /// in place of [`VIEW_EVERY_MS`]: 0 for a test that follows each change.
    pub fn view_every(&mut self, ms: u64) {
        self.view_every_ms = ms;
    }

    /// Holds each save of the configuration to this machine, or not, whatever
    /// the sandbox says: for a test of the refusal.
    pub fn check_here(&mut self, on: bool) {
        self.check_here = on;
    }

    /// Applies the configuration at `path` again each time it is saved; `applied` is
    /// the text the start applied. A thread reads the file and sends its text through
    /// the inbox ([`Input::Config`]). Without inotify or kqueue the error says why.
    pub fn watch_config(&mut self, path: PathBuf, applied: String) -> std::io::Result<()> {
        let tx = self.tx.clone();
        let file = path.clone();
        let check_here = self.check_here;
        crate::watch::watch(&path, move |heard| {
            let read = match heard {
                Ok(()) => std::fs::read_to_string(&file)
                    .map_err(|e| format!("{}: cannot read it: {e}", file.display()))
                    .and_then(|text| true_here(&file, text, check_here)),
                Err(why) => Err(format!(
                    "{}: the daemon stopped watching it, so a save is not applied until it \
                     starts again: {why}",
                    file.display()
                )),
            };
            tx.blocking_send(Input::Config(read)).is_ok()
        })?;
        self.config_applied(path, applied);
        Ok(())
    }

    /// Makes the loop read and write the machine file through `files`, for a test that counts
    /// them.
    pub fn machine_files(&mut self, files: Box<dyn MachineFiles>) {
        self.files = files;
    }

    /// Names the configuration file an [`Input::Config`] comes from, with the
    /// text already applied, without watching it: [`Daemon::watch_config`]'s
    /// second half, for a test that sends the inputs itself.
    pub fn config_applied(&mut self, path: PathBuf, applied: String) {
        self.config = Some(Watched {
            path,
            applied,
            again: false,
        });
    }

    /// Applies the configuration file's text `read` when it differs from the text last
    /// applied. A file that cannot be read or is refused changes nothing and is listed
    /// under [`CONFIG_PROBLEM`]. Only an event that cannot be logged is an error.
    fn reload(&mut self, now_ms: u64, read: Result<String, String>) -> Result<(), String> {
        let Some(watched) = &self.config else {
            return Ok(());
        };
        let text = match read {
            Ok(text) if text == watched.applied => {
                self.host.set_problem(CONFIG_PROBLEM, None);
                return Ok(());
            }
            Ok(text) => text,
            Err(why) => {
                let why = format!("{why}; the daemon keeps the file it last read");
                self.host.set_problem(CONFIG_PROBLEM, Some(why));
                return Ok(());
            }
        };
        let path = watched.path.clone();
        match crate::config::prepare(self.host.world(), &path, &text) {
            Ok(prepared) => self.apply_config(now_ms, path, prepared, text)?,
            Err(why) => {
                let why = format!("{why}; the daemon keeps the file it last read");
                self.host.set_problem(CONFIG_PROBLEM, Some(why));
            }
        }
        Ok(())
    }

    /// Applies the machine file `text` at `path`, checked as `prepared`, and keeps it as the
    /// text last applied. What only a start reads (`listen`, extensions, the database) is
    /// named when it changed.
    fn apply_config(
        &mut self,
        now_ms: u64,
        path: PathBuf,
        prepared: crate::config::Prepared,
        text: String,
    ) -> Result<(), String> {
        let before = self
            .config
            .as_ref()
            .and_then(|w| crate::config::Config::parse(&w.applied).ok());
        if let Some(before) = before {
            let now = prepared.config();
            for (what, changed) in [
                ("listen", now.listen != before.listen),
                ("extension", now.extensions != before.extensions),
                (
                    "[store] database",
                    now.store_database != before.store_database,
                ),
            ] {
                if changed {
                    eprintln!(
                        "temet-workd: {what} changed in {}; it applies when the daemon starts \
                         again",
                        path.display()
                    );
                }
            }
        }
        self.health.set_budgets(prepared.config().health.clone());
        prepared.apply(&mut self.host, &path, now_ms)?;
        self.host.set_problem(CONFIG_PROBLEM, None);
        self.config = Some(Watched {
            path,
            applied: text,
            again: false,
        });
        Ok(())
    }

    /// Applies the machine file once more when a refused commit lost what it changed. Losing
    /// it twice lists why under [`CONFIG_PROBLEM`] and waits for the next save.
    fn apply_lost_config(&mut self, now_ms: u64, why: &str) -> Result<(), String> {
        let Some(watched) = &mut self.config else {
            return Ok(());
        };
        let world = self.host.world();
        if !world.decides(&world.origin()) {
            return Ok(());
        }
        let (path, text) = (watched.path.clone(), watched.applied.clone());
        let prepared = match crate::config::prepare(world, &path, &text) {
            Ok(prepared) => prepared,
            Err(why) => {
                let why = format!("{why}; a refused commit lost what the file changes");
                self.host.set_problem(CONFIG_PROBLEM, Some(why));
                return Ok(());
            }
        };
        let lost = |e| world.writes(&world.stream(e));
        if !prepared.events().iter().any(lost) {
            return Ok(());
        }
        if watched.again {
            watched.applied.clear();
            let why = format!(
                "{}: the store did not keep what it changes ({why}); save it again to apply it",
                path.display()
            );
            self.host.set_problem(CONFIG_PROBLEM, Some(why));
            return Ok(());
        }
        self.apply_config(now_ms, path, prepared, text)?;
        if let Some(watched) = &mut self.config {
            watched.again = true;
        }
        Ok(())
    }

    /// The reply to a person's command that changes the machine file: refused for a sender
    /// that may not send it or a change the world refuses, else [`Daemon::manage`]'s answer.
    fn machine_reply(
        &mut self,
        now_ms: u64,
        pending: &Pending,
        change: &temet_work_core::machine::MachineChange,
    ) -> Result<Reply, String> {
        let request = match socket::admitted(&self.host, &pending.request, &pending.peer) {
            Ok(request) => request,
            Err(why) => {
                return Ok(Reply::Refused {
                    conflict: None,
                    why,
                });
            }
        };
        if let Err(refusal) = self
            .host
            .world()
            .versioned_events(request.by.as_ref(), &request.command)
        {
            return Ok(Reply::version_refused(refusal));
        }
        Ok(match self.manage(now_ms, change)? {
            Ok(text) => match request.command.version_target() {
                Some(target) => Reply::Applied {
                    text,
                    version: temet_work_core::version::version(
                        self.host.world(),
                        request.by.as_ref(),
                        &target,
                    )?,
                },
                None => Reply::Done { text },
            },
            Err(why) => Reply::Refused {
                conflict: None,
                why,
            },
        })
    }

    /// Edits the text last applied ([`crate::manage::edit`]), checks it as a save, writes it,
    /// then applies it. A refusal or a failed write changes nothing; a save not yet applied
    /// refuses it, and a file that is gone is written again.
    pub fn manage(
        &mut self,
        now_ms: u64,
        change: &temet_work_core::machine::MachineChange,
    ) -> Result<Result<String, String>, String> {
        let Some(watched) = &self.config else {
            return Ok(Err(
                "this daemon applies no machine file, so it cannot change one".into(),
            ));
        };
        let (path, applied) = (watched.path.clone(), watched.applied.clone());
        let on_disk = match self.files.read(&path) {
            Ok(on_disk) => on_disk,
            Err(why) => return Ok(Err(why)),
        };
        if on_disk.as_ref().is_some_and(|text| *text != applied) {
            return Ok(Err(format!(
                "{} was saved and the daemon has not applied it yet{}; send this again once it \
                 has, or when it is refused, once the file is put right",
                path.display(),
                self.host
                    .problems()
                    .get(CONFIG_PROBLEM)
                    .map_or_else(String::new, |why| format!(" ({why})"))
            )));
        }
        let here = self.host.world().here();
        let change = match change {
            temet_work_core::machine::MachineChange::MachineSet {
                id,
                key,
                value,
                guard,
            } if *id == here.0 => &temet_work_core::machine::MachineChange::MachineSet {
                id: temet_work_core::world::LOCAL.into(),
                key: key.clone(),
                value: value.clone(),
                guard: guard.clone(),
            },
            other => other,
        };
        let edited = match crate::manage::edit(&applied, change) {
            Ok(edited) => edited,
            Err(why) => return Ok(Err(why)),
        };
        let text = match true_here(&path, edited.text, self.check_here) {
            Ok(text) => text,
            Err(why) => return Ok(Err(why)),
        };
        let prepared = match crate::config::prepare(self.host.world(), &path, &text) {
            Ok(prepared) => prepared,
            Err(why) => return Ok(Err(why)),
        };
        if let Err(why) = self.files.write(&path, &text) {
            return Ok(Err(why));
        }
        self.apply_config(now_ms, path.clone(), prepared, text)?;
        Ok(Ok(format!("{}; wrote {}", edited.done, path.display())))
    }

    /// Where inputs go: the socket's requests and every part's work.
    pub fn inbox(&self) -> mpsc::Sender<Input> {
        self.tx.clone()
    }

    /// The latest view, for a connection that follows it (`watch`).
    pub fn views(&self) -> Views {
        Views {
            inbox: self.tx.downgrade(),
            views: Arc::clone(&self.views),
            snapshots: Arc::clone(&self.snapshots),
            news: self.news.clone(),
            progress: self.progress.clone(),
        }
    }

    /// The latest public view, for the status page ([`crate::web`]): it is
    /// built after each batch that changed it while this receiver, or a clone,
    /// is held. The receiver can send nothing to the loop.
    pub fn public_views(&self) -> crate::web::Views {
        self.public.subscribe()
    }

    /// What the status page asks `/health` of: a round trip to the store that
    /// writes nothing, and no way to commit.
    pub fn store_check(&self) -> crate::web::Health {
        crate::web::Health::new(self.keep.pinger())
    }

    /// The state, before the loop starts.
    pub fn host(&mut self) -> &mut Host {
        &mut self.host
    }

    /// Hands every request from `requests` to the loop, from a thread of its
    /// own, and says when the socket stops listening.
    pub fn take_requests(&self, requests: std::sync::mpsc::Receiver<Pending>) {
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            for pending in requests {
                if tx.blocking_send(Input::Request(Box::new(pending))).is_err() {
                    return;
                }
            }
            let _ = tx.blocking_send(Input::Closed);
        });
    }

    /// Runs the loop until the socket stops, the host fails or the store
    /// cannot be loaded after a failed commit. Before it returns, the last
    /// batch goes to the writer without its work, and the writer is let finish.
    pub async fn run(mut self) -> Result<(), String> {
        #[cfg(feature = "store")]
        if self.shared.is_some()
            && let Some(store) = self.keep.handle()
        {
            self.progress.share(store, self.tx.clone());
        }
        self.news
            .notices
            .reset(temet_work_core::notice::Board::of(self.host.world()));
        let (to_writer, batches) = mpsc::unbounded_channel();
        let writer = tokio::spawn(
            Writer {
                keep: self.keep.clone(),
                batches,
                starter: self.starter.clone(),
                views: Arc::clone(&self.views),
                snapshots: Arc::clone(&self.snapshots),
                news: self.news.clone(),
                announces: self.host.announces(),
                progress: self.progress.clone(),
                dead: None,
                #[cfg(feature = "store")]
                claimer: self.shared.as_mut().and_then(|s| s.take_claimer()),
            }
            .run(),
        );
        #[cfg(feature = "store")]
        if let Some(shared) = &self.shared {
            self.follow(shared.from())?;
        }
        let mut replies: Vec<(Pending, Reply)> = Vec::new();
        let ended = self.serve(&to_writer, &mut replies).await;
        if let Ok(Flushed { batch, .. }) = self.host.flush((self.clock)()) {
            let view = self.view_line();
            self.send(&to_writer, batch, &mut replies, Vec::new(), view);
        }
        self.rx.close();
        drop(to_writer);
        let _ = writer.await;
        ended.map(|never| match never {})
    }

    /// Reads the events other daemons commit from `from` on, away from the
    /// loop, and hands each page to it ([`Input::Followed`]). A page that
    /// stops at an event this build cannot read is the last.
    #[cfg(feature = "store")]
    fn follow(&self, from: store::contract::Cursor) -> Result<(), String> {
        crate::follow::start(self.keep.clone(), from, self.tx.clone())
    }

    /// Hands a batch, with what waits on it, to the writer: on a shared store, with the
    /// last number the loop applied of each stream it writes.
    fn send(
        &mut self,
        to_writer: &mpsc::UnboundedSender<Sent>,
        #[cfg_attr(not(feature = "store"), allow(unused_mut))] mut batch: temet_work_core::Batch,
        replies: &mut Vec<(Pending, Reply)>,
        jobs: Vec<temet_work_core::host::Job>,
        view: Option<Arc<str>>,
    ) {
        #[cfg(feature = "store")]
        if let Some(shared) = &self.shared {
            shared.mark(&mut batch);
        }
        for (project, pending) in std::mem::take(&mut self.list_requests) {
            let reply = match self.host.listing_pending(&project) {
                Some(true) => {
                    self.list_requests.push((project, pending));
                    continue;
                }
                Some(false) => self.host.follow_listing(&project, (self.clock)()),
                None => Err(format!("no complete local listing for {project}")),
            };
            self.answered(
                pending,
                Answered::now(reply.unwrap_or_else(|why| Reply::Refused {
                    why,
                    conflict: None,
                })),
                replies,
            );
        }
        let sent = Sent {
            generation: self.generation,
            batch,
            replies: std::mem::take(replies),
            jobs,
            view,
            snapshot: self.snapshot_out.take(),
            lists: self.host.take_listing_changes(),
            notices: std::mem::take(&mut self.followed_notices),
        };
        if !sent.is_empty() {
            let _ = to_writer.send(sent);
        }
    }

    /// The loop itself: it ends only with why.
    async fn serve(
        &mut self,
        to_writer: &mpsc::UnboundedSender<Sent>,
        replies: &mut Vec<(Pending, Reply)>,
    ) -> Result<std::convert::Infallible, String> {
        #[cfg(feature = "store")]
        if let Some(shared) = &mut self.shared {
            shared.catch_up(&mut self.host);
        }
        loop {
            #[cfg(feature = "store")]
            if let Some(shared) = &mut self.shared {
                shared.check_pause(&mut self.host);
            }
            let next_ms = if self.reads_only() {
                self.load.skipped += 1;
                self.health.update((self.clock)(), &mut self.host);
                let view = self.view_line();
                self.send(
                    to_writer,
                    temet_work_core::Batch::default(),
                    replies,
                    Vec::new(),
                    view,
                );
                self.print_problems();
                self.report_load();
                self.due_ms
            } else {
                let started = std::time::Instant::now();
                #[cfg_attr(not(feature = "store"), allow(unused_mut))]
                let Flushed {
                    jobs,
                    next_ms,
                    mut batch,
                } = self.host.flush((self.clock)())?;
                self.load.flushes.count(started);
                self.due_ms = next_ms;
                self.read_schedule_zones(|name| {
                    jiff::tz::TimeZone::get(name).map_err(|_| "Unknown time zone.".to_owned())
                });
                #[cfg(feature = "store")]
                if let Some(shared) = &mut self.shared {
                    shared.want(self.host.world());
                    shared.stamp(&mut batch.facts);
                }
                self.health.events((self.clock)(), &batch.events);
                self.health.update((self.clock)(), &mut self.host);
                let view = self.view_line();
                self.send(to_writer, batch, replies, jobs, view);
                self.print_problems();
                self.report_load();
                self.score_experiments((self.clock)());
                self.read_trends((self.clock)());
                next_ms
            };
            let wanted = self.host.wanted_rows();
            if !wanted.is_empty() {
                for id in wanted {
                    let rows = self.keep.issue(id.clone()).await.unwrap_or_else(|e| {
                        eprintln!("reading {id} from the store failed, so it is worked again without its earlier notes: {e}");
                        None
                    });
                    self.host.rows_read((self.clock)(), &id, rows)?;
                }
                continue;
            }
            let global = temet_work_core::settings::Scope::Global;
            let world = self.host.world();
            self.keep.set_retention(
                world.number_at(&global, None, "keep_agent_changes"),
                world.number_at(&global, None, "keep_writes"),
            );
            #[cfg(feature = "store")]
            let next_ms = match &self.shared {
                Some(_) => Some(
                    next_ms
                        .unwrap_or(u64::MAX)
                        .min((self.clock)() + PAUSE_CHECK_MS),
                ),
                None => next_ms,
            };
            let owed = self
                .view_owed
                .map(|at| (self.clock)().saturating_add(at.saturating_sub((self.view_clock)())));
            let next_ms = match (next_ms, owed) {
                (Some(at), Some(owed)) => Some(at.min(owed)),
                (at, owed) => at.or(owed),
            };
            self.health.sleeps((self.clock)());
            let first = match next_ms {
                Some(at) => {
                    let wait = Duration::from_millis(at.saturating_sub((self.clock)()).max(1));
                    tokio::select! {
                        input = self.rx.recv() => input,
                        () = tokio::time::sleep(wait) => None,
                    }
                }
                None => self.rx.recv().await,
            };
            self.health.woke();
            let mut batch: Vec<Input> = first.into_iter().collect();
            while batch.len() < BATCH {
                match self.rx.try_recv() {
                    Ok(input) => batch.push(input),
                    Err(_) => break,
                }
            }
            let now = (self.clock)();
            self.quiet = batch.iter().all(|input| match input {
                Input::ListClosed => true,
                Input::Request(pending) => !pending.request.command.changes(),
                #[cfg(feature = "store")]
                Input::Progress { .. } => true,
                _ => false,
            });
            for input in batch {
                match input {
                    Input::CommitFailed { generation, why } => {
                        self.recover(now, generation, &why, replies).await?;
                    }
                    input => self.take(now, input, replies)?,
                }
            }
        }
    }

    /// Goes on from what the store holds after the commit of the batches of
    /// `generation` failed for `why`. Each reply held is answered with the reason, and
    /// the work decided on is settled as lost.
    async fn recover(
        &mut self,
        now_ms: u64,
        generation: u64,
        why: &str,
        replies: &mut Vec<(Pending, Reply)>,
    ) -> Result<(), String> {
        if generation < self.generation {
            return Ok(());
        }
        for mut pending in replies
            .drain(..)
            .map(|(pending, _)| pending)
            .chain(self.list_requests.drain(..).map(|(_, pending)| pending))
        {
            self.progress.discard(pending.progress_id.take());
            answer(
                pending,
                Reply::Refused {
                    conflict: None,
                    why: format!("not done, because the store did not keep it: {why}"),
                },
            );
        }
        let loaded = self
            .keep
            .load()
            .await
            .map_err(|e| {
                format!("a commit failed ({why}), and loading the store again failed: {e}")
            })?
            .ok_or_else(|| format!("a commit failed ({why}), and there is no store to load"))?;
        #[cfg(feature = "store")]
        let last = self.shared.as_mut().and_then(|shared| {
            shared.loaded(&loaded.after);
            crate::shared::Shared::last_followed(&shared.claims().daemon, &loaded.after.facts)
        });
        let world = World::from_loaded(loaded, self.host.world().catalog.clone());
        self.news.lists.invalidate();
        self.followed_notices.clear();
        self.news
            .notices
            .reset(temet_work_core::notice::Board::of(&world));
        let jobs = self.host.reload(world);
        self.host.rows_left_in_store();
        #[cfg(feature = "store")]
        if let Some(shared) = &mut self.shared {
            shared.refused(&mut self.host, why);
            if let (Some(mut from), Some(store)) = (last, self.keep.handle()) {
                loop {
                    let Ok(page) = store
                        .events_after(from, vec!["IssueSynced".into()], 1_000)
                        .await
                    else {
                        break;
                    };
                    let more = page.more && page.unread.is_none();
                    from = page.next;
                    shared.missed(self.host.world(), page);
                    if !more {
                        break;
                    }
                }
                shared.catch_up(&mut self.host);
            }
        }
        self.generation = generation + 1;
        self.viewed = None;
        self.public_viewed = None;
        for job in jobs {
            let (work, back) = job.split();
            let part = back.part();
            let note = work.lose(format!(
                "the work of {part} was not started, because the store did not keep the change \
                 it rests on: {why}"
            ));
            self.take(now_ms, Input::Finished(back.with(note)), replies)?;
        }
        self.apply_lost_config(now_ms, why)
    }

    fn read_schedule_zones(
        &mut self,
        lookup: impl Fn(&str) -> Result<jiff::tz::TimeZone, String> + Send + 'static,
    ) {
        if self.reading_zones {
            return;
        }
        let request = self.host.pending_schedule_zones().clone();
        if request.is_empty() {
            return;
        }
        self.reading_zones = true;
        let tx = self.tx.clone();
        let permits = Arc::clone(&self.starter.blocking);
        tokio::spawn(async move {
            let Ok(permit) = permits.acquire_owned().await else {
                return;
            };
            let names: Vec<_> = request.keys().cloned().collect();
            let zones = tokio::task::spawn_blocking(move || {
                let _permit = permit;
                names
                    .into_iter()
                    .map(|name| {
                        let result = lookup(&name);
                        (name, result)
                    })
                    .collect()
            })
            .await
            .unwrap_or_else(|_| {
                request
                    .keys()
                    .map(|name| (name.clone(), Err("Time zone lookup failed.".to_owned())))
                    .collect()
            });
            let _ = tx.send(Input::ScheduleZones { request, zones }).await;
        });
    }

    /// Applies one input, keeping the replies it makes for after the sync.
    fn take(
        &mut self,
        now_ms: u64,
        input: Input,
        replies: &mut Vec<(Pending, Reply)>,
    ) -> Result<(), String> {
        match input {
            Input::ListClosed => {
                self.news.lists.sweep();
                self.host.retain_listings(|p| self.news.lists.active(p));
            }
            Input::Request(pending) => {
                let mut pending = *pending;
                if let Some(refused) = socket::read_only_refusal(&pending.request) {
                    self.answered(pending, Answered::now(refused), replies);
                    return Ok(());
                }
                temet_work_core::schedule::name_repository(
                    self.host.world(),
                    &mut pending.request.command,
                );
                let changes = pending.request.command.changes();
                let admitted = changes
                    && socket::admitted(&self.host, &pending.request, &pending.peer).is_ok();
                if admitted
                    && let temet_work_core::Command::Write {
                        repo, id, write, ..
                    } = &pending.request.command
                    && let Some((reading_repo, reading_write)) = self.mirror_reads.get(id)
                {
                    let reply = if temet_work_core::version::same_repository(reading_repo, repo)
                        && reading_write == write
                    {
                        Reply::Write {
                            id: id.clone(),
                            progress: temet_work_core::write::Progress::Pending,
                        }
                    } else {
                        Reply::Refused {
                            why: "the id already names a different mirror write".into(),
                            conflict: None,
                        }
                    };
                    self.answered(pending, Answered::now(reply), replies);
                    return Ok(());
                }
                if admitted && pending.progress_id.is_none() {
                    let id = match &pending.request.command {
                        temet_work_core::Command::Write { id, .. }
                            if self.host.world().writes.contains_key(id) =>
                        {
                            None
                        }
                        temet_work_core::Command::Write { id, .. } => Some(id.clone()),
                        _ => pending.request.client_id.clone(),
                    };
                    if pending
                        .request
                        .client_id
                        .as_deref()
                        .and_then(temet_work_core::write::id_refusal)
                        .is_some()
                        || id
                            .as_deref()
                            .and_then(temet_work_core::write::id_refusal)
                            .is_some()
                    {
                        self.answered(
                            pending,
                            Answered::now(Reply::Refused {
                                why: "invalid client id".into(),
                                conflict: None,
                            }),
                            replies,
                        );
                        return Ok(());
                    }
                    if let Some(id) = id {
                        self.progress.publish(CommandProgress::pending(id.clone()));
                        pending.progress_id = Some(id);
                    }
                }
                if pending.peer == temet_work_core::Peer::Person {
                    self.host.set_problem(PERSON_TOKEN_PROBLEM, None);
                }
                if let Some((step, _)) = pending.request.command.transcript()
                    && socket::admitted(&self.host, &pending.request, &pending.peer).is_ok()
                    && step.validate().is_ok()
                    && let Some(archive) = self.host.step_archive(step)
                {
                    let read = self.keep.issue(archive.clone());
                    let tx = self.tx.clone();
                    tokio::spawn(async move {
                        let _ = tx
                            .send(Input::StepLoaded {
                                archive,
                                pending: Box::new(pending),
                                rows: read.await,
                            })
                            .await;
                    });
                    return Ok(());
                }
                if let temet_work_core::Command::ResumeAgent { agent, .. } =
                    &pending.request.command
                    && !self.host.world().agents.contains_key(agent)
                    && socket::admitted(&self.host, &pending.request, &pending.peer).is_ok()
                {
                    let read = self.keep.agent_rows(agent.clone());
                    let tx = self.tx.clone();
                    tokio::spawn(async move {
                        let _ = tx
                            .send(Input::ResumeLoaded {
                                pending: Box::new(pending),
                                rows: read.await,
                            })
                            .await;
                    });
                    return Ok(());
                }
                #[cfg(feature = "store")]
                if let Some(why) = self.shared.as_ref().and_then(|s| {
                    let sender = socket::sender_of(&pending.request, &pending.peer);
                    s.refusal(self.host.world(), &sender, &pending.request.command)
                }) {
                    self.answered(
                        pending,
                        Answered::now(Reply::Refused {
                            conflict: None,
                            why,
                        }),
                        replies,
                    );
                    return Ok(());
                }
                if admitted
                    && pending.request.by.is_none()
                    && let temet_work_core::Command::Write {
                        repo,
                        id,
                        write,
                        guard,
                    } = &pending.request.command
                    && temet_work_core::write::id_refusal(id).is_none()
                    && temet_work_core::write::repo_refusal(repo).is_none()
                    && write.refusal().is_none()
                    && !guard.force
                {
                    let (repo, id, write) = (repo.clone(), id.clone(), write.clone());
                    if !self.host.mirror_guard(&mut pending.request.command) {
                        let mut read = pending.request.clone();
                        read.command = temet_work_core::Command::Repo { repo: repo.clone() };
                        let task =
                            socket::answer_or_defer(&mut self.host, now_ms, &read, &pending.peer)?;
                        self.mirror_reads.insert(id, (repo, write));
                        let tx = self.tx.clone();
                        tokio::spawn(async move {
                            let reply = match task {
                                Answered::Future(future) => future.await,
                                other => other.wait(),
                            };
                            let _ = tx
                                .send(Input::MirrorRead {
                                    pending: Box::new(pending),
                                    reply,
                                })
                                .await;
                        });
                        return Ok(());
                    }
                }
                if let temet_work_core::Command::Follow {
                    what: temet_work_core::follow::Followed::List(project),
                } = &pending.request.command
                    && self.host.listing_pending(project).is_some()
                    && self.news.lists.active(project)
                    && socket::admitted(&self.host, &pending.request, &pending.peer).is_ok()
                {
                    self.list_requests.push((project.clone(), pending));
                    return Ok(());
                }
                if let Some(reply) = self.health_answer(now_ms, &pending) {
                    self.answered(pending, Answered::now(reply), replies);
                    return Ok(());
                }
                if let Some(answered) = self.client_records(&pending) {
                    self.answered(pending, answered, replies);
                    return Ok(());
                }
                let started = std::time::Instant::now();
                let answered = if let temet_work_core::Command::Machine { change } =
                    &pending.request.command
                {
                    Answered::now(self.machine_reply(now_ms, &pending, change)?)
                } else if let temet_work_core::Command::Schedule { project, verb } =
                    &pending.request.command
                    && admitted
                    && let Ok(change) = temet_work_core::schedule::schedule_addition(
                        self.host.world(),
                        project,
                        verb,
                    )
                {
                    Answered::now(self.machine_reply(now_ms, &pending, &change)?)
                } else {
                    socket::answer_or_defer(
                        &mut self.host,
                        now_ms,
                        &pending.request,
                        &pending.peer,
                    )?
                };
                let by = pending.request.by.as_ref();
                let hidden = crate::writer::Hidden::of(self.host.world(), by);
                let answered = self.with_the_store(&pending.request.command, answered, hidden);
                self.load
                    .requests
                    .entry(pending.request.command.name())
                    .or_default()
                    .count(started);
                self.answered(pending, answered, replies);
            }
            Input::MirrorRead { pending, reply } => {
                let pending = *pending;
                if let temet_work_core::Command::Write { id, .. } = &pending.request.command {
                    self.mirror_reads.remove(id);
                }
                if let Reply::Refused { .. } = reply {
                    self.answered(pending, Answered::now(reply), replies);
                } else if self.host.mirror_guard(&mut pending.request.command.clone()) {
                    self.take(now_ms, Input::Request(Box::new(pending)), replies)?;
                } else {
                    self.answered(
                        pending,
                        Answered::now(Reply::Refused {
                            why: "the repository observation expired during the read".into(),
                            conflict: None,
                        }),
                        replies,
                    );
                }
            }
            Input::StepLoaded {
                archive,
                pending,
                rows,
            } => {
                let command = &pending.request.command;
                let (step, points) = command.transcript().expect("step request");
                let answer = rows.and_then(|rows| {
                    let mut world = self.host.world().clone();
                    if let Some(rows) = rows {
                        world.with_held_out(&archive, rows);
                    }
                    socket::reading(&pending.request, &mut self.host, |host| {
                        host.read_step(&world, step, points)
                    })
                });
                let answered = socket::read_answer(command, answer);
                self.answered(*pending, answered, replies);
            }
            Input::ResumeLoaded { pending, rows } => {
                if let temet_work_core::Command::ResumeAgent { agent, .. } =
                    &pending.request.command
                    && self.host.world().agents.contains_key(agent)
                {
                    return self.take(now_ms, Input::Request(pending), replies);
                }
                match rows {
                    Ok(Some((issue, rows))) => {
                        self.host.rows_read(now_ms, &issue, Some(rows))?;
                        if let temet_work_core::Command::ResumeAgent { agent, .. } =
                            &pending.request.command
                            && self.host.world().agents.contains_key(agent)
                        {
                            return self.take(now_ms, Input::Request(pending), replies);
                        }
                        self.answered(
                            *pending,
                            Answered::now(Reply::Refused {
                                conflict: None,
                                why: "the stored issue no longer contains that agent".into(),
                            }),
                            replies,
                        );
                    }
                    result => {
                        let why = result
                            .err()
                            .unwrap_or_else(|| "there is no such stored agent".into());
                        self.answered(
                            *pending,
                            Answered::now(Reply::Refused {
                                conflict: None,
                                why,
                            }),
                            replies,
                        );
                    }
                }
            }
            Input::Finished(finished) => {
                for (ticket, result) in self.host.settle(now_ms, finished)? {
                    if let Some((pending, then)) = self.waiting.remove(&ticket) {
                        let answered = then(&mut self.host, now_ms, result)?;
                        self.answered(pending, answered, replies);
                    }
                }
            }
            Input::Announce(records) => self.host.announce(now_ms, &records)?,
            Input::ExperimentScores(scores) => self.experiments_scored(now_ms, scores)?,
            Input::ScheduleZones { request, zones } => {
                self.reading_zones = false;
                self.host.accept_schedule_zones(&request, zones);
            }
            Input::TrendsRead(read) => self.trends_read(now_ms, read)?,
            Input::Wake(part) => {
                if let Some(flag) = self.woken.get(part) {
                    flag.store(false, Ordering::SeqCst);
                }
            }
            Input::Config(read) => self.reload(now_ms, read)?,
            Input::CommitFailed { why, .. } => {
                return Err(format!("a failed commit was not recovered from: {why}"));
            }
            Input::Closed => return Err("the socket stopped listening".into()),
            #[cfg(feature = "store")]
            Input::Problem { key, why } => {
                if key == "store-follow" && why.is_some() {
                    self.progress.invalidate();
                }
                self.host.set_problem(key, why);
            }
            #[cfg(feature = "store")]
            Input::Progress {
                origin,
                transitions,
            } => {
                if self
                    .shared
                    .as_ref()
                    .is_some_and(|s| s.claims().daemon != origin)
                {
                    if transitions.is_empty() {
                        self.progress.invalidate();
                    }
                    for progress in transitions {
                        self.progress.local(progress);
                    }
                }
            }
            #[cfg(feature = "store")]
            Input::Claims(claims) => {
                if let Some(shared) = &mut self.shared {
                    shared.claimed(&mut self.host, claims);
                }
            }
            #[cfg(feature = "store")]
            Input::Followed(page) => {
                self.keep.followed(&page);
                if let Some(shared) = &mut self.shared {
                    let applied = shared.followed(&mut self.host, page);
                    tell(&self.news, &applied);
                    self.followed_notices
                        .extend(applied.into_iter().filter_map(|e| match e {
                            temet_work_core::Event::NoticeChanged { change, .. } => Some(*change),
                            _ => None,
                        }));
                }
            }
        }
        Ok(())
    }

    /// The reply to `health` or `report_problem`, once the sender is admitted; none for another
    /// command.
    fn health_answer(&mut self, now_ms: u64, pending: &Pending) -> Option<Reply> {
        let command = &pending.request.command;
        if !matches!(
            command,
            temet_work_core::Command::Health | temet_work_core::Command::ReportProblem { .. }
        ) {
            return None;
        }
        let sender = socket::sender_of(&pending.request, &pending.peer);
        if let Err(why) = temet_work_core::sender::admit(self.host.world(), &sender, command) {
            return Some(Reply::Refused {
                conflict: None,
                why,
            });
        }
        self.health.answer(now_ms, &self.host, command)
    }

    fn client_records(&self, pending: &Pending) -> Option<Answered> {
        use temet_work_core::Command;
        let command = &pending.request.command;
        let read = matches!(
            command,
            Command::NotesAsRead { .. } | Command::Records { .. } | Command::Text { .. }
        );
        let write = matches!(
            command,
            Command::Order { .. }
                | Command::SetRecord { .. }
                | Command::RemoveRecord { .. }
                | Command::KeepText { .. }
        );
        if !(read || (write && !self.keep.has_store())) {
            return None;
        }
        let refused = |why: String| {
            Some(Answered::now(Reply::Refused {
                conflict: None,
                why,
            }))
        };
        let sender = socket::sender_of(&pending.request, &pending.peer);
        let world = self.host.world();
        if let Err(why) = temet_work_core::sender::admit(world, &sender, command) {
            return refused(why);
        }
        let command =
            temet_work_core::offering::narrowed(world, sender.by.as_ref(), command.clone());
        if let Err(why) = temet_work_core::records::read_refusal(&command) {
            return refused(why);
        }
        if !self.keep.has_store() {
            return refused(socket::NO_RECORD_STORE.into());
        }
        let reading = if let Command::NotesAsRead { issue, step } = command {
            let Some(saved) = world.steps.get(&(issue.clone(), step)) else {
                return refused(format!("there is no step {step} on {issue}"));
            };
            let mut reads = vec![];
            for (key, result) in saved.first_reads() {
                if let Err(why) = temet_work_core::offering::hidden_from(
                    world,
                    sender.by.as_ref(),
                    &Command::Text {
                        project: issue.project.clone(),
                        key: key.into(),
                    },
                ) {
                    return refused(why);
                }
                reads.push((key.to_string(), result.bytes.clone()));
            }
            if reads.is_empty() {
                return refused(format!("step {step} on {issue} has no captured results"));
            }
            let keep = self.keep.clone();
            Box::pin(async move {
                crate::writer::as_read(reads, |key| {
                    keep.records(Command::Text {
                        project: issue.project.clone(),
                        key,
                    })
                })
                .await
                .map(|text| Some(Reply::Done { text }))
            }) as crate::writer::Kept<Option<Reply>>
        } else {
            self.keep.records(command)
        };
        Some(Answered::Future(Box::pin(async move {
            match reading.await {
                Ok(Some(reply)) => reply,
                Ok(None) => Reply::Refused {
                    conflict: None,
                    why: socket::NO_RECORD_STORE.into(),
                },
                Err(why) => Reply::Refused {
                    conflict: None,
                    why: format!("the store could not be read: {why}"),
                },
            }
        })))
    }

    /// An answer that also reads the store, away from the loop: `status` with the
    /// store's figures, and `issue` on a done issue with its plan and rounds read back,
    /// leaving out what `hidden` keeps from the sender. Every other answer is as it was.
    fn with_the_store(
        &self,
        command: &temet_work_core::Command,
        answered: Answered,
        hidden: crate::writer::Hidden,
    ) -> Answered {
        use temet_work_core::Command;
        let Answered::Now(reply) = answered else {
            return answered;
        };
        let Reply::Done { text } = *reply else {
            return Answered::Now(reply);
        };
        if let Command::Schedule { project, verb } = command
            && let temet_work_core::schedule::Verb::Report { name, run } = verb
        {
            return self.report_answer(project, name, *run, text);
        }
        if let Command::Schedule {
            verb: temet_work_core::schedule::Verb::Match { .. },
            ..
        } = command
        {
            return self.history_answer(command, text, hidden);
        }
        if !self.keep.has_store() {
            return Answered::now(Reply::Done { text });
        }
        let keep = self.keep.clone();
        match command {
            Command::Status => Answered::Future(Box::pin(async move {
                let lines = match keep.figures().await {
                    Ok(lines) if lines.is_empty() => return Reply::Done { text },
                    Ok(lines) => lines,
                    Err(why) => vec![format!("not available: {why}")],
                };
                let mut out = text;
                out.push_str("Database\n");
                for line in lines {
                    out.push_str("  ");
                    out.push_str(&line);
                    out.push('\n');
                }
                Reply::Done { text: out }
            })),
            Command::Notes {
                issue: Some(issue), ..
            } if !self
                .host
                .world()
                .issues
                .get(issue)
                .is_some_and(|i| i.stage != Stage::Done) =>
            {
                self.history_answer(command, text, hidden)
            }
            Command::Notes { issue: None, .. }
            | Command::Changes { .. }
            | Command::Timeline { .. }
            | Command::Decisions { .. }
            | Command::Cases { .. } => self.history_answer(command, text, hidden),
            Command::Scores { by, since } => {
                self.scores_answer(*by, since.as_deref(), text, hidden.issues)
            }
            Command::Experiments => self.experiments_answer(text),
            Command::Issue { issue, json: false }
                if self
                    .host
                    .world()
                    .issues
                    .get(issue)
                    .is_some_and(|i| i.stage == Stage::Done) =>
            {
                let mut world = self.host.world().clone();
                let read = self.host.issue_text(issue);
                let id = issue.clone();
                Answered::Future(Box::pin(async move {
                    match keep.issue(id.clone()).await {
                        Ok(Some(rows)) => world.with_held_out(&id, rows),
                        Ok(None) => {}
                        Err(why) => {
                            return Reply::Done {
                                text: format!(
                                    "{text}(its plan and review rounds could not be read from the \
                                     store: {why})\n"
                                ),
                            };
                        }
                    }
                    Reply::Done {
                        text: temet_work_core::text::issue(&world, &id, &read).unwrap_or(text),
                    }
                }))
            }
            _ => Answered::now(Reply::Done { text }),
        }
    }

    /// `text`, what the world holds of a schedule's run, with the log the store keeps of it.
    fn report_answer(
        &self,
        project: &temet_work_core::ids::ProjectId,
        name: &str,
        run: u64,
        text: String,
    ) -> Answered {
        use temet_work_core::schedule::with_log;
        let Ok(execution) =
            temet_work_core::schedule::schedule_run_of(self.host.world(), project, name, run)
        else {
            return Answered::now(Reply::Done { text });
        };
        let Some(key) = execution.shown_text().cloned() else {
            return Answered::now(Reply::Done { text });
        };
        if !self.keep.has_store() {
            return Answered::now(Reply::Done {
                text: with_log(&text, Err(socket::NO_RECORD_STORE.into())),
            });
        }
        let read = self.keep.records(temet_work_core::Command::Text {
            project: project.clone(),
            key,
        });
        Answered::Future(Box::pin(async move {
            let log = match read.await {
                Ok(Some(Reply::Text { text, .. })) => Ok(text),
                Ok(_) => Ok(None),
                Err(why) => Err(why),
            };
            Reply::Done {
                text: with_log(&text, log),
            }
        }))
    }

    /// The answer to `scores`, from the whole stored log folded with the build's catalog
    /// and without the issues in `hidden`, or `text` when the store has none to give.
    /// `since` is the start of that day in the daemon's time zone.
    fn scores_answer(
        &self,
        by: Option<temet_work_core::scores::By>,
        since: Option<&str>,
        text: String,
        hidden: std::collections::BTreeSet<temet_work_core::ids::IssueId>,
    ) -> Answered {
        use temet_work_core::scores;
        let world = self.host.world();
        let since_ms = match since.map(|d| scores::since_ms(d, world.clock.offset_s)) {
            Some(Err(why)) => {
                return Answered::now(Reply::Refused {
                    conflict: None,
                    why,
                });
            }
            Some(Ok(ms)) => Some(ms),
            None => None,
        };
        let read = self.keep.scores(
            world.catalog.clone(),
            by.unwrap_or_default(),
            since_ms,
            hidden,
        );
        Answered::Future(Box::pin(async move {
            match read.await {
                Ok(Some(text)) => Reply::Done { text },
                Ok(None) => Reply::Done { text },
                Err(why) => Reply::Refused {
                    conflict: None,
                    why: format!("the store could not be read: {why}"),
                },
            }
        }))
    }

    /// The answer to a history read, from the store, or `text`, the world's
    /// answer, when the store has none to give. It leaves out what `hidden`
    /// keeps from the sender.
    fn history_answer(
        &self,
        command: &temet_work_core::Command,
        text: String,
        hidden: crate::writer::Hidden,
    ) -> Answered {
        let changes = matches!(
            command,
            temet_work_core::Command::Changes { .. } | temet_work_core::Command::Schedule { .. }
        );
        let read = self.keep.history(command.clone(), hidden);
        Answered::Future(Box::pin(async move {
            match read.await {
                Ok(Some(text)) => Reply::Done { text },
                Ok(None) if changes => Reply::Refused {
                    conflict: None,
                    why: "a store is needed to read repository changes".into(),
                },
                Ok(None) => Reply::Done { text },
                Err(why) => Reply::Refused {
                    conflict: None,
                    why: format!("the store could not be read: {why}"),
                },
            }
        }))
    }

    /// Files an answer: a reply for after the sync, a read of code to run as a task of
    /// its own, one that blocks under the parts' blocking limit, or a command that
    /// waits on a part's work.
    fn answered(
        &mut self,
        pending: Pending,
        answered: Answered,
        replies: &mut Vec<(Pending, Reply)>,
    ) {
        let reply = match &answered {
            Answered::Now(reply) => Some(reply.as_ref()),
            _ => None,
        };
        self.health
            .answered((self.clock)(), &pending.request.command, reply);
        match answered {
            Answered::Now(reply) => replies.push((pending, *reply)),
            Answered::Later(work) => {
                let permits = Arc::clone(&self.starter.blocking);
                let progress = self.progress.clone();
                tokio::spawn(async move {
                    let _permit = permits.acquire_owned().await;
                    let reply = tokio::task::spawn_blocking(work).await.unwrap_or_else(|e| {
                        Reply::Refused {
                            conflict: None,
                            why: format!("the read ended without an answer: {e}"),
                        }
                    });
                    progress.finish(pending.progress_id.clone(), &reply);
                    answer(pending, reply);
                });
            }
            Answered::Future(future) => {
                let progress = self.progress.clone();
                tokio::spawn(async move {
                    let reply = temet_work_core::work::caught(future)
                        .await
                        .unwrap_or_else(|why| Reply::Refused {
                            conflict: None,
                            why: format!("the read ended without an answer: {why}"),
                        });
                    progress.finish(pending.progress_id.clone(), &reply);
                    answer(pending, reply);
                });
            }
            Answered::Waiting { ticket, then } => {
                self.waiting.insert(ticket, (pending, then));
            }
        }
    }

    /// Whether `last` is what the view would be built from now, compared in place.
    fn current(&self, last: Option<&Viewed>) -> bool {
        let world = self.host.world();
        last.is_some_and(
            |(
                shown,
                problems,
                addresses,
                terminals,
                readings,
                trees,
                trackers,
                disks,
                limits,
                when,
            )| {
                *shown == self.host.shown()
                    && problems == self.host.problems()
                    && addresses == &world.addresses
                    && terminals == &world.terminals
                    && readings == &world.readings
                    && trees == &world.tree_sizes
                    && trackers == self.host.tracker_reads()
                    && disks == &world.disk_free
                    && limits == &world.disk_limits
                    && disks.values().all(|disk| {
                        use temet_work_core::view::reached;
                        reached(disk.read_ms, *when) == reached(disk.read_ms, world.clock.now_ms)
                    })
            },
        )
    }

    /// What the view would be built from now.
    fn view_key(&self) -> Viewed {
        let world = self.host.world();
        (
            self.host.shown(),
            self.host.problems().clone(),
            world.addresses.clone(),
            world.terminals.clone(),
            world.readings.clone(),
            world.tree_sizes.clone(),
            self.host.tracker_reads().clone(),
            world.disk_free.clone(),
            world.disk_limits.clone(),
            world.clock.now_ms,
        )
    }

    /// Builds the view and the public view, at most once each [`VIEW_EVERY_MS`], when
    /// something follows it and what it was built from changed.
    fn view_line(&mut self) -> Option<Arc<str>> {
        let public = self.public.receiver_count() > 0 && !self.current(self.public_viewed.as_ref());
        let follow = self.views.receiver_count() > 0 && !self.current(self.viewed.as_ref());
        let summary =
            self.snapshots.receiver_count() > 0 && !self.current(self.snapshot_viewed.as_ref());
        let listings = self.host.changed_listings(|p| self.news.lists.active(p));
        if !public && !follow && !summary && listings.is_empty() {
            self.view_owed = None;
            return None;
        }
        let now = (self.view_clock)();
        if let Some(at) = self.view_built_ms
            && now < at.saturating_add(self.view_every_ms)
        {
            self.view_owed = Some(at.saturating_add(self.view_every_ms));
            return None;
        }
        self.view_owed = None;
        self.view_built_ms = Some(now);
        for project in listings {
            let _ = self.host.refresh_listing(&project, (self.clock)());
        }
        if public {
            let view = PublicView::new(self.host.world(), self.host.problems().keys());
            self.public.send_if_modified(|last| {
                if last.as_deref() == Some(&view) {
                    return false;
                }
                *last = Some(Arc::new(view));
                true
            });
            self.public_viewed = Some(self.view_key());
        }
        if !follow && !summary {
            return None;
        }
        let started = std::time::Instant::now();
        let view = self.host.view();
        if summary {
            self.snapshot_out = Some(Arc::new(Snapshot::for_followers(
                &view,
                self.host.world(),
                self.view_builds + 1,
            )));
            self.snapshot_viewed = Some(self.view_key());
        }
        let line = if follow {
            self.viewed = Some(self.view_key());
            serde_json::to_string(&Reply::View { view })
                .ok()
                .map(Arc::from)
        } else {
            None
        };
        self.view_builds += 1;
        self.load.views.count(started);
        self.health.view_built((self.clock)(), started);
        line
    }

    /// Whether this pass needs no flush: the last took only requests that change
    /// nothing, or nothing, the host holds nothing for a batch and no part is due.
    fn reads_only(&self) -> bool {
        self.quiet && self.host.settled() && self.due_ms.is_none_or(|at| (self.clock)() < at)
    }

    /// Prints [`Load::line`] once each [`LOAD_EVERY_MS`], and starts counting again.
    fn report_load(&mut self) {
        let now = (self.view_clock)();
        let since = *self.load_since.get_or_insert(now);
        if now.saturating_sub(since) < LOAD_EVERY_MS {
            return;
        }
        self.load.diffs = self.host.take_diffs();
        eprintln!("{}", self.load.line(now - since));
        self.load = Load::default();
        self.load_since = Some(now);
    }

    /// Prints each problem that is new or changed since the last batch.
    fn print_problems(&mut self) {
        if self.host.problems() == &self.shown {
            return;
        }
        for (from, what) in self.host.problems() {
            if self.shown.get(from) != Some(what) {
                eprintln!("problem: {from}: {what}");
            }
        }
        self.shown = self.host.problems().clone();
    }
}

/// Sends `reply` to whoever asked, and logs it when it says something changed.
pub(crate) fn answer(pending: Pending, reply: Reply) {
    if let Some(line) = socket::request_line(&pending.request, &reply) {
        eprintln!("{line}");
    }
    pending.answer(reply);
}

/// `text`, the machine file at `file`, when every value in it is true of this
/// machine; else why not, as `temet-work check` names it. Run where the file is
/// read, away from the loop, since it asks git and each runtime's program.
fn true_here(file: &std::path::Path, text: String, check_here: bool) -> Result<String, String> {
    if !check_here {
        return Ok(text);
    }
    let Ok(config) = crate::config::Config::parse(&text) else {
        return Ok(text);
    };
    let untrue = crate::check::untrue(
        &config,
        &crate::check::Local::default(),
        &crate::agent_program,
    );
    if untrue.is_empty() {
        Ok(text)
    } else {
        Err(format!(
            "{}: not true of this machine: {}",
            file.display(),
            untrue.join("; ")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use temet_work_core::ids::{FolderId, GroupId};
    use temet_work_core::model::FolderKind;
    use temet_work_core::{Event, World};

    /// One project worked in one worktree, and a group that refines it. The
    /// group comes last.
    const WATCH: &str = r#"
[[project]]
id = "ankh"
repo = "fake:city/ankh"
path = "/srv/ankh"

[[agent]]
id = "clerk"
runtime = "fake"
model = "hex"

[[group]]
id = "watch"
projects = ["ankh"]
does = ["refine"]
agent = "clerk"
"#;

    /// [`WATCH`] without its group.
    fn without_group() -> String {
        WATCH
            .split("[[group]]")
            .next()
            .expect("the file before its group")
            .to_string()
    }

    const PATH: &str = "config.toml";

    /// A loop over `text`, applied.
    fn daemon(text: &str) -> Daemon {
        let path = PathBuf::from(PATH);
        let world = World {
            worktrees: Some("/srv/worktrees".into()),
            ..World::default()
        };
        let mut host = Host::new(world, Vec::new());
        crate::config::prepare(host.world(), &path, text)
            .expect("prepared")
            .apply(&mut host, &path, 0)
            .expect("applied");
        let mut daemon = Daemon::new(host, Keep::nothing(), || 0);
        daemon.config_applied(path, text.into());
        daemon
    }

    thread_local! {
        /// The time the view's wait is measured on, in a test.
        static VIEW_NOW: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    }

    fn view_now() -> u64 {
        VIEW_NOW.with(std::cell::Cell::get)
    }

    /// [`daemon`] over [`WATCH`] whose view's wait is on [`view_now`], with a
    /// follower of its view, which the caller keeps.
    fn followed() -> (Daemon, watch::Receiver<Option<Arc<str>>>) {
        VIEW_NOW.with(|now| now.set(10_000));
        let mut d = daemon(WATCH);
        d.view_clock = view_now;
        let follower = d.views().follow();
        (d, follower)
    }

    /// The loop's own end of a batch: the flush, then the view line.
    fn batch_ends(d: &mut Daemon) -> Option<Arc<str>> {
        d.host.flush(0).expect("flushed");
        d.view_line()
    }

    fn lease(epoch: u64, held: bool) -> temet_work_core::model::ClientLease {
        temet_work_core::model::ClientLease {
            project: temet_work_core::ids::ProjectId::new("ankh"),
            kind: "drive".into(),
            key: "vimes".into(),
            holder: held.then(|| temet_work_core::model::LeaseHolder {
                machine: temet_work_core::ids::MachineId::new("pseudopolis"),
                pid: 12,
            }),
            epoch,
            until_ms: 1_000,
        }
    }

    #[test]
    fn the_view_is_built_once_per_burst_and_a_saved_file_is_applied_or_named_a_problem() {
        cases![
            a_burst_of_lease_writes_builds_the_view_once,
            the_loop_counts_its_view_builds_and_requests_and_reports_them_each_period,
            changes_within_a_second_of_a_build_are_built_once_when_it_has_passed,
            followers_of_the_summary_and_of_the_view_share_one_build_each_interval,
            a_list_is_projected_once_per_burst_and_stops_with_its_last_listener,
            a_saved_file_is_applied,
            a_saved_daemon_host_is_the_one_agents_get_without_a_restart,
            a_bad_file_is_a_problem_until_a_good_one_is_saved,
            the_same_text_again_applies_nothing,
            a_file_it_cannot_read_is_a_problem_and_changes_nothing,
            a_command_reads_and_writes_the_file_once_and_a_refusal_or_the_written_text_writes_none,
        ];
    }

    fn a_burst_of_lease_writes_builds_the_view_once() {
        let (mut d, _follower) = followed();
        assert!(batch_ends(&mut d).is_some(), "the first view");
        for epoch in 1..=200 {
            VIEW_NOW.with(|now| now.set(now.get() + 2 * VIEW_EVERY_MS));
            d.host
                .handle(
                    0,
                    Event::LeaseTaken {
                        lease: lease(epoch, true),
                    },
                )
                .expect("taken");
            d.host
                .handle(
                    0,
                    Event::LeaseGiven {
                        lease: lease(epoch, false),
                    },
                )
                .expect("given");
            assert_eq!(batch_ends(&mut d), None, "a lease write built the view");
        }
        assert_eq!(d.view_builds, 1);
        assert_eq!(d.view_owed, None);
    }

    fn the_loop_counts_its_view_builds_and_requests_and_reports_them_each_period() {
        let (mut d, _follower) = followed();
        d.report_load();
        assert!(batch_ends(&mut d).is_some(), "the first view");
        assert_eq!(d.load.views.times, 1);
        let started = std::time::Instant::now();
        for name in ["view", "view", "status"] {
            d.load.requests.entry(name).or_default().count(started);
        }
        d.load.flushes.count(started);
        d.load.skipped = 4;
        d.load.diffs = temet_work_core::host::Diffs {
            whole: 1,
            narrow: 2,
        };
        let line = d.load.line(600_000);
        assert!(
            line.starts_with("load over 600 s: flushed 1 times in "),
            "{line}"
        );
        assert!(
            line.contains("(1 whole and 2 narrow comparisons), 4 passes of reads only")
                && line.contains("the view built 1 times in "),
            "{line}"
        );
        assert!(
            line.contains("view 2 in ") && line.contains("status 1 in "),
            "{line}"
        );
        VIEW_NOW.with(|now| now.set(now.get() + LOAD_EVERY_MS - 1));
        d.report_load();
        assert_eq!(d.load.views.times, 1, "reported before the period passed");
        VIEW_NOW.with(|now| now.set(now.get() + 1));
        d.report_load();
        assert_eq!(d.load.views.times, 0);
        assert!(d.load.requests.is_empty());
    }

    fn changes_within_a_second_of_a_build_are_built_once_when_it_has_passed() {
        let (mut d, _follower) = followed();
        assert!(batch_ends(&mut d).is_some(), "the first view");
        let built = VIEW_NOW.with(std::cell::Cell::get);
        for step in 1..=20 {
            VIEW_NOW.with(|now| now.set(built + step * 10));
            d.host.handle(0, Event::Held).expect("held");
            assert_eq!(batch_ends(&mut d), None, "built within the second");
        }
        assert_eq!(d.view_owed, Some(built + VIEW_EVERY_MS));
        VIEW_NOW.with(|now| now.set(built + VIEW_EVERY_MS));
        let line = batch_ends(&mut d).expect("built once the second passed");
        assert!(line.contains("\"held\":true"), "{line}");
        assert_eq!(d.view_builds, 2);
        assert_eq!(d.view_owed, None);
        VIEW_NOW.with(|now| now.set(built + 5 * VIEW_EVERY_MS));
        assert_eq!(batch_ends(&mut d), None);
    }

    fn followers_of_the_summary_and_of_the_view_share_one_build_each_interval() {
        VIEW_NOW.with(|now| now.set(10_000));
        let mut d = daemon(WATCH);
        d.view_clock = view_now;
        assert_eq!(batch_ends(&mut d), None, "nothing follows");
        assert!(d.snapshot_out.is_none());
        assert_eq!(d.view_builds, 0, "no follower, no build");
        let _summary = d.views().summary();
        assert_eq!(batch_ends(&mut d), None, "no whole view for a summary");
        let first = d.snapshot_out.take().expect("the summary's first snapshot");
        assert_eq!(first.version, 1);
        assert_eq!(d.view_builds, 1);
        let built = VIEW_NOW.with(std::cell::Cell::get);
        for step in 1..=20 {
            VIEW_NOW.with(|now| now.set(built + step * 10));
            d.host.handle(0, Event::Held).expect("held");
            assert_eq!(batch_ends(&mut d), None);
            assert!(d.snapshot_out.is_none(), "built within the interval");
        }
        assert_eq!(d.view_builds, 1, "twenty changes in one interval");
        let _whole = d.views().follow();
        VIEW_NOW.with(|now| now.set(built + VIEW_EVERY_MS));
        assert!(
            batch_ends(&mut d).is_some(),
            "the whole view, from the same build"
        );
        let second = d.snapshot_out.take().expect("and the snapshot");
        assert_eq!(second.version, 2);
        assert_eq!(d.view_builds, 2, "one build serves both followers");
        assert!(
            first.diff(&second).iter().any(|c| matches!(
                c,
                temet_work_core::follow::Change::Put(temet_work_core::follow::Item::Daemon(l)) if l.held
            )),
            "the hold is the change"
        );
        VIEW_NOW.with(|now| now.set(built + 5 * VIEW_EVERY_MS));
        assert_eq!(batch_ends(&mut d), None, "nothing changed");
        assert!(d.snapshot_out.is_none());
        assert_eq!(d.view_builds, 2);
        d.host.set_disk_limits(
            [(
                temet_work_core::ids::MachineId::new("ankh"),
                temet_work_core::disk::Limits::new(8, None),
            )]
            .into(),
        );
        assert!(d.view_line().is_some());
        let third = d.snapshot_out.take().unwrap();
        assert_eq!(
            second
                .diff(&third)
                .iter()
                .map(|c| c.key())
                .collect::<Vec<_>>(),
            [temet_work_core::follow::Key::Machines]
        );
        assert_eq!(d.view_builds, 3);
    }

    fn a_list_is_projected_once_per_burst_and_stops_with_its_last_listener() {
        use std::sync::atomic::{AtomicU64, Ordering};
        use temet_work_core::ids::ProjectId;
        use temet_work_core::list::{OpenRows, Source};
        use temet_work_core::write::{Write, Written};

        #[derive(Clone, Default)]
        struct Lamps {
            generation: Arc<AtomicU64>,
            builds: Arc<AtomicU64>,
            probes: Arc<AtomicU64>,
        }
        impl temet_work_core::Part for Lamps {
            fn id(&self) -> &'static str {
                "lamps"
            }
            fn listing_source(
                &mut self,
                _: &World,
                project: &ProjectId,
                rows: bool,
            ) -> Option<Result<Source, String>> {
                assert_eq!(project, &ProjectId::new("ankh"));
                self.probes.fetch_add(1, Ordering::Relaxed);
                let generation = self.generation.load(Ordering::Relaxed);
                Some(Ok(Source {
                    repository: "fake:city/ankh".into(),
                    default_service: true,
                    history: None,
                    generation,
                    recent_ms: 100_000,
                    rows: rows.then(|| {
                        self.builds.fetch_add(1, Ordering::Relaxed);
                        OpenRows {
                            generation,
                            issues: vec![],
                            milestones: vec![],
                        }
                    }),
                }))
            }
        }
        let lamps = Lamps::default();
        let builds = || lamps.builds.load(Ordering::Relaxed);
        let mut d = Daemon::new(
            Host::new(World::default(), vec![Box::new(lamps.clone())]),
            Keep::nothing(),
            view_now,
        );
        VIEW_NOW.with(|t| t.set(20_000));
        d.view_clock = view_now;
        let project = ProjectId::new("ankh");
        let connect = |d: &mut Daemon| {
            let mut listener = d.views().lists(Arc::new(|| panic!("disconnected")));
            let slot = listener.register(&project);
            let Reply::Changed { version, changes } =
                d.host.follow_listing(&project, view_now()).unwrap()
            else {
                panic!()
            };
            assert!(changes.is_empty());
            listener.accept(project.clone(), slot, version);
            listener
        };
        let mut first = connect(&mut d);
        let mut second = connect(&mut d);
        assert_eq!(builds(), 1);
        assert!(d.view_line().is_none());
        assert_eq!(d.view_owed, None);
        lamps.generation.store(1, Ordering::Relaxed);
        d.view_line();
        assert_eq!(builds(), 2);
        for n in 2..12 {
            lamps.generation.store(n, Ordering::Relaxed);
            d.view_line();
        }
        assert_eq!(builds(), 2);
        assert_eq!(d.view_owed, Some(20_000 + VIEW_EVERY_MS));
        let (pending, _reply) = Pending::new(
            temet_work_core::Request::new(
                None,
                temet_work_core::Command::Follow {
                    what: temet_work_core::follow::Followed::List(project.clone()),
                },
            ),
            temet_work_core::Peer::Person,
        );
        let mut replies = Vec::new();
        let (tx, mut batches) = mpsc::unbounded_channel();
        d.take(view_now(), Input::Request(Box::new(pending)), &mut replies)
            .unwrap();
        d.view_line();
        d.send(&tx, Default::default(), &mut replies, Vec::new(), None);
        assert!(batches.try_recv().is_err());
        assert_eq!(d.list_requests.len(), 1);
        VIEW_NOW.with(|t| t.set(20_000 + VIEW_EVERY_MS));
        d.view_line();
        d.send(&tx, Default::default(), &mut replies, Vec::new(), None);
        let ready = batches.try_recv().unwrap();
        assert_eq!(ready.replies.len(), 1);
        assert!(
            matches!(&ready.replies[0].1, Reply::Changed { changes, .. } if changes.is_empty())
        );
        assert!(ready.lists.is_empty());
        assert_eq!(builds(), 3);
        assert!(d.host.take_listing_changes().is_empty());
        let repo = "fake:city/ankh";
        for event in [
            Event::WriteAsked {
                id: "vimes".into(),
                repo: repo.into(),
                write: Write::Issue {
                    depends_on: Vec::new(),
                    workflow: None,
                    title: "Lamp".into(),
                    body: "private oil".into(),
                    labels: Vec::new(),
                    milestone: None,
                    milestone_name: None,
                },
            },
            Event::WriteDone {
                id: "vimes".into(),
                repo: repo.into(),
                done: Written::Issue {
                    issue: 12,
                    url: "private link".into(),
                },
            },
        ] {
            d.host.follow(view_now(), &event).unwrap();
        }
        let frames = d.host.take_listing_changes();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].changes.as_ref().unwrap().len(), 1);
        assert_eq!(frames[1].changes.as_ref().unwrap().len(), 2);
        for frame in frames {
            let version = frame.version;
            d.news.lists.publish(frame);
            for listener in [&mut first, &mut second] {
                let received = temet_work_core::work::block_on(listener.recv()).unwrap();
                assert_eq!(received.version, version);
            }
        }
        d.view_line();
        assert_eq!(d.view_owed, None);
        assert_eq!(builds(), 3);
        first.remove(&project);
        VIEW_NOW.with(|t| t.set(20_000 + 2 * VIEW_EVERY_MS));
        lamps.generation.store(12, Ordering::Relaxed);
        d.view_line();
        assert_eq!(builds(), 4);
        assert!(d.host.take_listing_changes().is_empty());
        drop(second);
        let probes = lamps.probes.load(Ordering::Relaxed);
        lamps.generation.store(13, Ordering::Relaxed);
        VIEW_NOW.with(|t| t.set(20_000 + 3 * VIEW_EVERY_MS));
        d.view_line();
        assert_eq!(builds(), 4);
        assert_eq!(probes, lamps.probes.load(Ordering::Relaxed));
        assert_eq!(d.view_owed, None);
    }

    /// The loop takes one read of the saved file.
    fn saved(daemon: &mut Daemon, read: Result<&str, &str>) {
        let read = read.map(String::from).map_err(String::from);
        daemon
            .take(0, Input::Config(read), &mut Vec::new())
            .expect("taken");
    }

    #[tokio::test]
    async fn the_loop_resolves_a_zone_once_and_keeps_the_personal_file_until_edited() {
        let mut text = without_group();
        for name in ["morning", "evening"] {
            text.push_str(&format!("\n[[schedule]]\nproject='ankh'\nname='{name}'\nevery='day'\nat='06:30'\nzone='Africa/Johannesburg'\nrun='ring'\n"));
        }
        let mut d = daemon(&text);
        let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
        let lookup = {
            let calls = Arc::clone(&calls);
            move |name: &str| {
                calls.lock().unwrap().push(name.to_string());
                match name {
                    "Africa/Johannesburg" => Ok(jiff::tz::TimeZone::fixed(jiff::tz::offset(2))),
                    _ => Err("Unknown time zone.".into()),
                }
            }
        };
        let changes = |d: &mut Daemon| {
            d.host
                .flush(0)
                .unwrap()
                .batch
                .events
                .into_iter()
                .filter(|(_, e)| matches!(e, Event::PersonalSchedulesSet { .. }))
                .count()
        };
        assert_eq!(changes(&mut d), 1);
        for (zone, count) in [("Africa/Johannesburg", 1), ("Watch/Unknown", 2)] {
            let updated = text.replace("Africa/Johannesburg", zone);
            saved(&mut d, Ok(&updated));
            assert_eq!(changes(&mut d), count - 1);
            let need = d.host.pending_schedule_zones();
            assert_eq!(need.len(), 1);
            assert_eq!(need[zone].len(), 2);
            d.read_schedule_zones(lookup.clone());
            d.read_schedule_zones(lookup.clone());
            assert!(d.reading_zones);
            let message = tokio::time::timeout(Duration::from_secs(1), d.rx.recv())
                .await
                .unwrap()
                .unwrap();
            assert!(matches!(message, Input::ScheduleZones { .. }));
            d.take(0, message, &mut Vec::new()).unwrap();
            assert_eq!(changes(&mut d), 0);
            assert!(d.host.pending_schedule_zones().is_empty());
            saved(&mut d, Ok(&updated));
            assert_eq!(changes(&mut d), 0);
            d.read_schedule_zones(lookup.clone());
            assert!(!d.reading_zones);
            assert!(d.rx.try_recv().is_err());
            assert_eq!(calls.lock().unwrap().len(), count);
            assert_eq!(
                d.host.world().schedule_due_ms(),
                (count == 1).then_some(16_200_000)
            );
            assert_eq!(
                d.host
                    .problems()
                    .values()
                    .filter(|v| v.contains("Unknown time zone"))
                    .count(),
                if count == 1 { 0 } else { 2 }
            );
        }
        let accepted = d.host.world().personal_schedules.clone();
        saved(
            &mut d,
            Ok(&text.replace("project='ankh'", "project='lancre'")),
        );
        assert_eq!(changes(&mut d), 0);
        assert_eq!(d.host.world().personal_schedules, accepted);
        assert!(d.host.problems()[CONFIG_PROBLEM].contains("lancre"));
        let plain = without_group();
        let listed =
            crate::config::prepare_listed(d.host.world(), std::path::Path::new(PATH), &plain)
                .unwrap();
        assert!(
            !listed
                .events()
                .iter()
                .any(|e| matches!(e, Event::PersonalSchedulesSet { .. }))
        );
        saved(&mut d, Ok(&plain));
        assert_eq!(changes(&mut d), 1);
        assert!(!d.host.problems().contains_key(CONFIG_PROBLEM));
        assert!(d.host.world().personal_schedules.is_empty());
        assert_eq!(d.host.world().schedule_due_ms(), None);
    }

    fn a_saved_file_is_applied() {
        let mut d = daemon(WATCH);
        assert!(d.host.world().groups.contains_key(&GroupId::new("watch")));
        saved(&mut d, Ok(&without_group()));
        assert!(!d.host.world().groups.contains_key(&GroupId::new("watch")));
    }

    fn a_saved_daemon_host_is_the_one_agents_get_without_a_restart() {
        let mut d = daemon(WATCH);
        assert_eq!(d.host.world().daemon_host, None);
        saved(&mut d, Ok(&format!("daemon_host = \"omit\"\n{WATCH}")));
        assert_eq!(d.host.world().daemon_host.as_deref(), Some("omit"));
        assert_eq!(d.host.problems().get(CONFIG_PROBLEM), None);
    }

    fn a_bad_file_is_a_problem_until_a_good_one_is_saved() {
        let mut d = daemon(WATCH);
        let applied = d.host.world().applied;
        saved(&mut d, Ok(&format!("{WATCH}\nnight_shift = true\n")));
        let problem = d
            .host
            .problems()
            .get(CONFIG_PROBLEM)
            .cloned()
            .unwrap_or_default();
        assert!(
            problem.starts_with("config.toml: ")
                && problem.contains("night_shift")
                && problem.ends_with("the daemon keeps the file it last read"),
            "{problem}"
        );
        assert_eq!(d.host.world().applied, applied, "nothing applied");
        let good = WATCH.replace("path = \"/srv/ankh\"", "path = \"/srv/ankh-morpork\"");
        saved(&mut d, Ok(&good));
        assert_eq!(d.host.problems().get(CONFIG_PROBLEM), None);
        assert_eq!(
            d.host.world().folders[&FolderId::new("ankh/1")].kind,
            FolderKind::Worktree {
                checkout: "/srv/ankh-morpork".into()
            }
        );
    }

    fn the_same_text_again_applies_nothing() {
        let mut d = daemon(WATCH);
        let more = WATCH.replace(
            "path = \"/srv/ankh\"\n",
            "path = \"/srv/ankh\"\nauthors = 2\n",
        );
        saved(&mut d, Ok(&more));
        let applied = d.host.world().applied;
        assert!(
            d.host
                .world()
                .folders
                .contains_key(&FolderId::new("ankh/2"))
        );
        saved(&mut d, Ok(&more));
        assert_eq!(d.host.world().applied, applied);
    }

    /// A machine file kept in memory, counting each read and write.
    #[derive(Clone, Default)]
    struct Counting {
        file: Arc<std::sync::Mutex<Option<String>>>,
        reads: Arc<std::sync::atomic::AtomicUsize>,
        writes: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl Counting {
        fn holding(text: &str) -> Self {
            let files = Self::default();
            *files.file.lock().expect("file") = Some(text.into());
            files
        }

        /// How many reads and writes there were since the last call.
        fn counted(&self) -> (usize, usize) {
            let take = |n: &std::sync::atomic::AtomicUsize| n.swap(0, Ordering::SeqCst);
            (take(&self.reads), take(&self.writes))
        }

        fn text(&self) -> Option<String> {
            self.file.lock().expect("file").clone()
        }
    }

    impl MachineFiles for Counting {
        fn read(&self, _: &std::path::Path) -> Result<Option<String>, String> {
            self.reads.fetch_add(1, Ordering::SeqCst);
            Ok(self.text())
        }

        fn write(&self, _: &std::path::Path, text: &str) -> Result<(), String> {
            self.writes.fetch_add(1, Ordering::SeqCst);
            *self.file.lock().expect("file") = Some(text.into());
            Ok(())
        }
    }

    fn a_command_reads_and_writes_the_file_once_and_a_refusal_or_the_written_text_writes_none() {
        use temet_work_core::machine::MachineChange;
        {
            use temet_work_core::{Command, Peer, Request};
            let text = format!(
                "{WATCH}\n[[machine]]\nid='pseudopolis'\nslots=3\n[[machine.checkout]]\nproject='ankh'\npath='/srv/ankh'\n"
            );
            let files = Counting::holding(&text);
            let mut d = daemon(&text);
            d.machine_files(Box::new(files.clone()));
            let args = "machine set pseudopolis sessions 4"
                .split_whitespace()
                .map(String::from)
                .collect::<Vec<_>>();
            let request = crate::cli::request(&args, None, |_| unreachable!()).unwrap();
            let mut calls = 0;
            let mut sent: Option<Request> = None;
            for (flag, force) in [("--force", true), ("--expect tok", false)] {
                let mut explicit = args.clone();
                explicit.extend(flag.split_whitespace().map(String::from));
                let guarded = crate::cli::request(&explicit, None, |_| unreachable!()).unwrap();
                let guard = guarded.command.guard().unwrap();
                assert_eq!(guard.force, force);
                assert_eq!(guard.expect.is_some(), !force);
            }
            let reply = socket::send_prepared(&request, |r| {
                calls += 1;
                if let Command::Version { target } = &r.command {
                    return Ok(Reply::Version {
                        version: temet_work_core::version::version(d.host.world(), None, target)?,
                    });
                }
                let Command::Machine { change } = &r.command else {
                    panic!("unexpected change")
                };
                sent = Some(r.clone());
                assert!(r.client_id.is_some());
                let (pending, _) = Pending::new(r.clone(), Peer::Person);
                d.machine_reply(1, &pending, change)
            })
            .unwrap();
            assert!(matches!(reply, Reply::Applied { .. }), "{reply:?}");
            assert_eq!(calls, 2);
            assert_eq!(files.counted(), (1, 1));
            let written = files.text().unwrap();
            assert_eq!(
                d.host.world().slots[&temet_work_core::ids::MachineId::new("pseudopolis")].sessions,
                Some(4)
            );
            let (pending, _) = Pending::new(sent.unwrap(), Peer::Person);
            let Command::Machine { change } = &pending.request.command else {
                unreachable!()
            };
            let stale = d.machine_reply(2, &pending, change).unwrap();
            assert!(
                matches!(
                    stale,
                    Reply::Refused {
                        conflict: Some(_),
                        ..
                    }
                ),
                "{stale:?}"
            );
            saved(&mut d, Ok(&written));
            assert_eq!(files.counted(), (0, 0));
            assert_eq!(files.text().as_ref(), Some(&written));
        }
        let files = Counting::holding(WATCH);
        let mut d = daemon(WATCH);
        d.machine_files(Box::new(files.clone()));
        let rename = |name: &str| MachineChange::GroupSet {
            id: "watch".into(),
            name: Some(name.into()),
            projects: None,
            milestones: None,
            does: None,
            agent: None,
        };
        let said = d.manage(0, &rename("Day watch")).expect("taken");
        assert!(said.is_ok(), "{said:?}");
        assert_eq!(files.counted(), (1, 1));
        assert_eq!(
            d.host.world().groups[&GroupId::new("watch")].name,
            "Day watch"
        );
        let written = files.text().expect("written");
        assert!(written.contains("name = \"Day watch\""), "{written}");
        saved(&mut d, Ok(&written));
        assert_eq!(files.counted(), (0, 0), "the save of what it wrote");
        let applied = d.host.world().applied;
        saved(&mut d, Ok(&written));
        assert_eq!(d.host.world().applied, applied, "and no event");
        for refused in [
            MachineChange::GroupRemove {
                id: "nobody".into(),
            },
            MachineChange::AgentRemove { id: "clerk".into() },
            MachineChange::GroupSet {
                id: "watch".into(),
                name: None,
                projects: Some(vec!["ghost".into()]),
                milestones: None,
                does: None,
                agent: None,
            },
        ] {
            let said = d.manage(0, &refused).expect("taken");
            assert!(said.is_err(), "{refused:?}: {said:?}");
            assert_eq!(files.counted(), (1, 0), "{refused:?}");
        }
        *files.file.lock().expect("file") = Some(format!("{written}\nnight_shift = true\n"));
        let said = d.manage(0, &rename("Dusk")).expect("taken");
        assert!(
            said.as_ref()
                .is_err_and(|why| why.contains("has not applied it yet")),
            "{said:?}"
        );
        assert_eq!(files.counted(), (1, 0), "a save not yet applied");
        *files.file.lock().expect("file") = None;
        saved(&mut d, Err("config.toml: cannot read it: gone"));
        assert!(d.host.problems().contains_key(CONFIG_PROBLEM));
        let said = d.manage(0, &rename("Dusk")).expect("taken");
        assert!(said.is_ok(), "{said:?}");
        assert_eq!(files.counted(), (1, 1), "a missing file is written again");
        assert_eq!(d.host.problems().get(CONFIG_PROBLEM), None);
        let again = files.text().expect("the file is back");
        assert!(again.contains("name = \"Dusk\"") && again.contains("[[agent]]"));
    }

    fn a_file_it_cannot_read_is_a_problem_and_changes_nothing() {
        let mut d = daemon(WATCH);
        let applied = d.host.world().applied;
        saved(
            &mut d,
            Err("config.toml: cannot read it: No such file or directory"),
        );
        let problem = d.host.problems().get(CONFIG_PROBLEM).cloned();
        assert_eq!(
            problem.as_deref(),
            Some(
                "config.toml: cannot read it: No such file or directory; the daemon keeps the \
                 file it last read"
            )
        );
        assert_eq!(d.host.world().applied, applied);
        assert!(
            d.host
                .world()
                .folders
                .contains_key(&FolderId::new("ankh/1"))
        );
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn the_first_read_after_the_watch_begins_applies_a_save_made_during_the_start() {
        let dir = std::env::temp_dir().join(format!(
            "temet-work-daemon-config-{}-start",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("test folder");
        let path = dir.join(PATH);
        let mut d = daemon(WATCH);
        let later = format!("daemon_host = \"omit\"\n{WATCH}");
        std::fs::write(&path, &later).expect("write");
        d.watch_config(path, WATCH.into()).expect("watched");
        let input = d.rx.blocking_recv().expect("the first read");
        d.take(0, input, &mut Vec::new()).expect("taken");
        assert_eq!(d.host.world().daemon_host.as_deref(), Some("omit"));
    }
}
