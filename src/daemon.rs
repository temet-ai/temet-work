//! The daemon's event loop. One task owns the state and does no I/O.
//! Everything comes to it through one inbox: a request from the socket, a
//! part's work coming back, or a part's service saying it has news. The loop
//! takes whatever is queued, applies it, and ends the batch with
//! [`Host::flush`], which hands out the batch: its events, the objects they
//! changed, and the work it decided on. The loop sends the batch, its replies
//! and its view to the writer task ([`crate::writer`]) and goes on without
//! waiting; the writer commits it to the store, and only then sends the
//! replies and starts the work. With nothing queued the loop sleeps until the
//! earliest time a part asked for, and with nothing due it sleeps until
//! something comes in.
//!
//! A commit that fails comes back as [`Input::CommitFailed`]: the loop answers
//! the replies it holds with the reason, loads the store again, and goes on
//! from what the store holds, taking no other input until the load returns.
//!
//! The view a front end draws is built once per batch that changed something,
//! and only while something follows it, and sent to every follower at once
//! ([`Daemon::views`]) once its batch is kept. The status page's public view
//! is built at the same point, while the page's listener holds its receiver
//! ([`Daemon::public_views`]), and handed to it at once.
//!
//! The configuration file is read again each time it is saved
//! ([`Daemon::watch_config`]): the kernel says it was, a thread of the watch's
//! own reads it, and the loop applies what changed
//! ([`crate::config::prepare`]).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use temet_work_core::host::{Finished, Flushed, Ticket};
use temet_work_core::model::Stage;
use temet_work_core::{Host, PublicView, Reply, View, Wake, World};
use tokio::sync::{Semaphore, broadcast, mpsc, watch};

use crate::socket::{self, Answered, Pending, Then};
use crate::writer::{Keep, Sent, Starter, Writer};

/// What comes into the loop.
pub enum Input {
    /// A request from the socket, with where its reply goes.
    Request(Box<Pending>),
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
    /// #387's per-issue scores, folded from the stored log for the
    /// experiments that were due ([`Daemon::score_experiments`]), or why they
    /// could not be read. None without a store.
    ExperimentScores(Result<Option<Vec<temet_work_core::scores::IssueScore>>, String>),
    /// The claims the daemon holds in the store it shares, as the writer's
    /// claimer last renewed and took them ([`crate::claimer`]).
    #[cfg(feature = "store")]
    Claims(temet_work_core::Claims),
    /// Events other daemons committed to the store it shares.
    #[cfg(feature = "store")]
    Followed(store::contract::Page),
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

/// Where a connection that follows the view subscribes to it: the latest view
/// as a reply line, for every follower at once; `None` until one is built.
/// Besides the views, each follower hears every kept event that a client may
/// want as it happened ([`temet_work_core::reply::news`]), as a reply line.
#[derive(Clone)]
pub struct Views {
    views: Arc<watch::Sender<Option<Arc<str>>>>,
    news: broadcast::Sender<Arc<str>>,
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

    /// A follower of the news from now on: each line kept after this.
    pub fn news(&self) -> broadcast::Receiver<Arc<str>> {
        self.news.subscribe()
    }
}

/// Sends the news `events` make to every follower that hears it.
pub(crate) fn tell<'a>(
    news: &broadcast::Sender<Arc<str>>,
    events: impl IntoIterator<Item = &'a temet_work_core::Event>,
) {
    if news.receiver_count() == 0 {
        return;
    }
    for reply in events.into_iter().filter_map(temet_work_core::reply::news) {
        if let Ok(line) = serde_json::to_string(&reply) {
            // No follower left since the count is no failure.
            let _ = news.send(Arc::from(line));
        }
    }
}

/// What a view was built from: the events applied, the problems, and what the
/// parts gave that no event carries: the web addresses, and each live agent's
/// latest reading of its session, so a new reading sends a new view with no
/// event.
type Viewed = (
    u64,
    BTreeMap<String, String>,
    BTreeMap<temet_work_core::ids::ProjectId, temet_work_core::model::Addresses>,
    BTreeMap<temet_work_core::ids::AgentId, temet_work_core::model::Reading>,
);

/// The loop, with its host and inbox.
pub struct Daemon {
    host: Host,
    tx: mpsc::Sender<Input>,
    rx: mpsc::Receiver<Input>,
    /// Commands waiting on a part's work, by the ticket that answers them.
    waiting: BTreeMap<Ticket, (Pending, Then)>,
    /// Per part, whether a wake is already in the inbox.
    woken: BTreeMap<&'static str, Arc<AtomicBool>>,
    views: Arc<watch::Sender<Option<Arc<str>>>>,
    /// The news every follower hears ([`Views::news`]).
    news: broadcast::Sender<Arc<str>>,
    /// What the last view was built from: the events applied and the problems.
    viewed: Option<Viewed>,
    /// The status page's view: what anyone with the page's token sees.
    public: watch::Sender<Option<Arc<PublicView>>>,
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
    /// The store it shares with other daemons, when it does
    /// ([`Daemon::share`]).
    #[cfg(feature = "store")]
    shared: Option<crate::shared::Shared>,
    /// Where the fold of the log for due experiments is: none, running, or
    /// failed at a time, after which it waits [`SCORES_RETRY_MS`]; a daemon
    /// with no store never folds.
    scoring: Scoring,
}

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
                // One wake in the inbox is enough; a full inbox means the loop is
                // busy and asks every part what is due at the end of its batch.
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
            woken,
            views,
            news: broadcast::Sender::new(NEWS),
            viewed: None,
            public: watch::Sender::new(None),
            shown: BTreeMap::new(),
            starter,
            keep,
            generation: 0,
            clock,
            config: None,
            check_here: crate::check::checks_here(),
            #[cfg(feature = "store")]
            shared: None,
            scoring: Scoring::Idle,
        }
    }

    /// Folds the stored log for #387's per-issue scores, away from the loop,
    /// when an experiment may end ([`World::experiments_due`]) and this daemon
    /// decides the global stream, where experiments end. The scores come back
    /// as [`Input::ExperimentScores`]. One fold at a time; after a failure the
    /// next waits [`SCORES_RETRY_MS`].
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

    /// Ends each due experiment from `scores` ([`World::experiment_end`]):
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
        if !self
            .host
            .world()
            .decides(&temet_work_core::Stream::Global)
        {
            return Ok(());
        }
        for id in self.host.world().experiments_due() {
            for event in self.host.world().experiment_end(id, &scores) {
                self.host.handle(now_ms, event)?;
            }
        }
        Ok(())
    }

    /// The answer to `experiments`: the page with each running experiment's
    /// arms scored so far, from #387's scores folded from the stored log, or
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

    /// Holds each save of the configuration to this machine, or not, whatever
    /// the sandbox says: for a test of the refusal.
    pub fn check_here(&mut self, on: bool) {
        self.check_here = on;
    }

    /// Applies the configuration at `path` again each time it is saved, from
    /// now on; `applied` is the text the start applied. A thread of the watch's
    /// own reads the file once the watch is in place, so a save made while the
    /// daemon started is not missed, and again on each save; its text comes in
    /// through the inbox ([`Input::Config`]). Without inotify or kqueue the file is not
    /// watched, and the error says why.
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

    /// Names the configuration file an [`Input::Config`] comes from, with the
    /// text already applied, without watching it: [`Daemon::watch_config`]'s
    /// second half, for a test that sends the inputs itself.
    pub fn config_applied(&mut self, path: PathBuf, applied: String) {
        self.config = Some(Watched { path, applied });
    }

    /// Applies the configuration file's text `read` when it differs from the
    /// text last applied. A file that could not be read, or that is refused
    /// ([`crate::config::prepare`]), changes nothing: the loop keeps what it has
    /// and lists why under [`CONFIG_PROBLEM`] until a good file is saved. Only
    /// an event that cannot be logged is an error.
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
        let before = crate::config::Config::parse(&watched.applied).ok();
        let listened = before.as_ref().and_then(|c| c.listen);
        let extended = before.as_ref().map(|c| c.extensions.clone());
        let stored = before.and_then(|c| c.store_database);
        match crate::config::prepare(self.host.world(), &path, &text) {
            Ok(prepared) => {
                if prepared.config().listen != listened {
                    eprintln!(
                        "temet-workd: listen changed in {}; it applies when the daemon starts again",
                        path.display()
                    );
                }
                if extended.is_some_and(|e| e != prepared.config().extensions) {
                    eprintln!(
                        "temet-workd: extension changed in {}; it applies when the daemon starts \
                         again",
                        path.display()
                    );
                }
                if prepared.config().store_database != stored {
                    eprintln!(
                        "temet-workd: [store] database changed in {}; it applies when the daemon \
                         starts again",
                        path.display()
                    );
                }
                prepared.apply(&mut self.host, &path, now_ms)?;
                self.host.set_problem(CONFIG_PROBLEM, None);
                self.config = Some(Watched {
                    path,
                    applied: text,
                });
            }
            Err(why) => {
                let why = format!("{why}; the daemon keeps the file it last read");
                self.host.set_problem(CONFIG_PROBLEM, Some(why));
            }
        }
        Ok(())
    }

    /// Where inputs go: the socket's requests and every part's work.
    pub fn inbox(&self) -> mpsc::Sender<Input> {
        self.tx.clone()
    }

    /// The latest view, for a connection that follows it (`watch`).
    pub fn views(&self) -> Views {
        Views {
            views: Arc::clone(&self.views),
            news: self.news.clone(),
        }
    }

    /// The latest public view, for the status page ([`crate::web`]): it is
    /// built after each batch that changed it while this receiver, or a clone,
    /// is held. The receiver can send nothing to the loop.
    pub fn public_views(&self) -> crate::web::Views {
        self.public.subscribe()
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
        let (to_writer, batches) = mpsc::unbounded_channel();
        let writer = tokio::spawn(
            Writer {
                keep: self.keep.clone(),
                batches,
                starter: self.starter.clone(),
                views: Arc::clone(&self.views),
                news: self.news.clone(),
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
        // The writer may send to the inbox while it ends: closed, it never waits.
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

    /// Hands a batch, with what waits on it, to the writer: on a shared
    /// store, with the last number of each stream it writes that the loop had
    /// applied, so a commit resting on a stream another daemon wrote since is
    /// refused.
    fn send(
        &self,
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
        let sent = Sent {
            generation: self.generation,
            batch,
            replies: std::mem::take(replies),
            jobs,
            view,
        };
        if !sent.is_empty() {
            // The writer outlives the loop, so it is there to take it.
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
            #[cfg_attr(not(feature = "store"), allow(unused_mut))]
            let Flushed {
                jobs,
                next_ms,
                mut batch,
            } = self.host.flush((self.clock)())?;
            #[cfg(feature = "store")]
            if let Some(shared) = &mut self.shared {
                shared.want(self.host.world());
                shared.stamp(&mut batch.facts);
            }
            let view = self.view_line();
            self.send(to_writer, batch, replies, jobs, view);
            self.print_problems();
            self.score_experiments((self.clock)());
            // A done issue reopened since the load is worked again with the
            // rows its store keeps: they are read before its events apply.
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
            // Sharing a store, the loop looks at its renewals at least this
            // often, so it pauses in time while nothing comes in.
            #[cfg(feature = "store")]
            let next_ms = match &self.shared {
                Some(_) => Some(
                    next_ms
                        .unwrap_or(u64::MAX)
                        .min((self.clock)() + PAUSE_CHECK_MS),
                ),
                None => next_ms,
            };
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
            let mut batch: Vec<Input> = first.into_iter().collect();
            while batch.len() < BATCH {
                match self.rx.try_recv() {
                    Ok(input) => batch.push(input),
                    Err(_) => break,
                }
            }
            let now = (self.clock)();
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
    /// `generation` failed for `why`. The replies held for the batch being
    /// built rest on those batches too, so each is answered with the reason;
    /// the work that batch decided on is settled as lost, without starting.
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
        for (pending, _) in replies.drain(..) {
            answer(
                pending,
                Reply::Refused {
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
        let jobs = self.host.reload(world);
        self.host.rows_left_in_store();
        // A claim another daemon took over is dropped now, so the next batch
        // does not carry its rows again.
        #[cfg(feature = "store")]
        if let Some(shared) = &mut self.shared {
            shared.refused(&mut self.host, why);
            // The syncs this daemon followed since its last commit that held,
            // whose rows the failed commit carried, are applied again.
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
        // The view is built again, even when the count of events comes back
        // to the same number.
        self.viewed = None;
        for job in jobs {
            // Its part hears through the work's own fallback when it has one,
            // so it frees what it held in flight.
            let (work, back) = job.split();
            let part = back.part();
            let note = work.lose(format!(
                "the work of {part} was not started, because the store did not keep the change \
                 it rests on: {why}"
            ));
            self.take(now_ms, Input::Finished(back.with(note)), replies)?;
        }
        Ok(())
    }

    /// Applies one input, keeping the replies it makes for after the sync.
    fn take(
        &mut self,
        now_ms: u64,
        input: Input,
        replies: &mut Vec<(Pending, Reply)>,
    ) -> Result<(), String> {
        match input {
            Input::Request(pending) => {
                let pending = *pending;
                // The file was read and matched, so whatever was wrong with it
                // at start is fixed.
                if pending.peer == temet_work_core::Peer::Person {
                    self.host.set_problem(PERSON_TOKEN_PROBLEM, None);
                }
                #[cfg(feature = "store")]
                if let Some(why) = self.shared.as_ref().and_then(|s| {
                    let sender = socket::sender_of(&pending.request, &pending.peer);
                    s.refusal(self.host.world(), &sender, &pending.request.command)
                }) {
                    self.answered(pending, Answered::now(Reply::Refused { why }), replies);
                    return Ok(());
                }
                if let Some(answered) = self.client_records(&pending) {
                    self.answered(pending, answered, replies);
                    return Ok(());
                }
                let answered = socket::answer_or_defer(
                    &mut self.host,
                    now_ms,
                    &pending.request,
                    &pending.peer,
                )?;
                let answered = self.with_the_store(&pending.request.command, answered);
                self.answered(pending, answered, replies);
            }
            Input::Finished(finished) => {
                for (ticket, result) in self.host.settle(now_ms, finished)? {
                    if let Some((pending, then)) = self.waiting.remove(&ticket) {
                        let answered = then(&mut self.host, now_ms, result)?;
                        self.answered(pending, answered, replies);
                    }
                }
            }
            Input::ExperimentScores(scores) => self.experiments_scored(now_ms, scores)?,
            Input::Wake(part) => {
                if let Some(flag) = self.woken.get(part) {
                    flag.store(false, Ordering::SeqCst);
                }
            }
            Input::Config(read) => self.reload(now_ms, read)?,
            // Taken by the loop itself, which awaits the load.
            Input::CommitFailed { why, .. } => {
                return Err(format!("a failed commit was not recovered from: {why}"));
            }
            Input::Closed => return Err("the socket stopped listening".into()),
            #[cfg(feature = "store")]
            Input::Problem { key, why } => self.host.set_problem(key, why),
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
                }
            }
        }
        Ok(())
    }

    /// The answer to a client's `records` or `text`, read from the store away
    /// from the loop, and the refusal of every record command by a daemon with
    /// no store, which could keep no body or text to read back. None for a
    /// write with a store, which the host answers
    /// ([`temet_work_core::Host::record_command`]), and for another command.
    fn client_records(&self, pending: &Pending) -> Option<Answered> {
        use temet_work_core::Command;
        let command = &pending.request.command;
        let read = matches!(command, Command::Records { .. } | Command::Text { .. });
        let write = matches!(
            command,
            Command::SetRecord { .. } | Command::RemoveRecord { .. } | Command::KeepText { .. }
        );
        if !(read || (write && !self.keep.has_store())) {
            return None;
        }
        let refused = |why: String| Some(Answered::now(Reply::Refused { why }));
        let sender = socket::sender_of(&pending.request, &pending.peer);
        if let Err(why) = self.host.world().admit(&sender, command) {
            return refused(why);
        }
        if let Err(why) = temet_work_core::records::read_refusal(command) {
            return refused(why);
        }
        if !self.keep.has_store() {
            return refused(socket::NO_RECORD_STORE.into());
        }
        let reading = self.keep.records(command.clone());
        Some(Answered::Future(Box::pin(async move {
            match reading.await {
                Ok(Some(reply)) => reply,
                Ok(None) => Reply::Refused {
                    why: socket::NO_RECORD_STORE.into(),
                },
                Err(why) => Reply::Refused {
                    why: format!("the store could not be read: {why}"),
                },
            }
        })))
    }

    /// An answer that also reads the store, away from the loop: `status` with
    /// the store's figures under it, and `issue` on a done issue whose plan and
    /// rounds the load held back, with them read back. Every other answer, and
    /// a refusal, is as it was.
    fn with_the_store(&self, command: &temet_work_core::Command, answered: Answered) -> Answered {
        use temet_work_core::Command;
        let Answered::Now(reply) = answered else {
            return answered;
        };
        let Reply::Done { text } = *reply else {
            return Answered::Now(reply);
        };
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
                self.history_answer(command, text)
            }
            Command::Notes { issue: None, .. }
            | Command::Timeline { .. }
            | Command::Decisions { .. } => self.history_answer(command, text),
            Command::Scores { by, since } => self.scores_answer(*by, since.as_deref(), text),
            Command::Experiments => self.experiments_answer(text),
            Command::Issue { issue }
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

    /// The answer to `scores`, from the whole stored log folded with the
    /// build's catalog, or `text` when the store has none to give. `since` is
    /// the start of that day in the daemon's time zone.
    fn scores_answer(
        &self,
        by: Option<temet_work_core::scores::By>,
        since: Option<&str>,
        text: String,
    ) -> Answered {
        use temet_work_core::scores;
        let world = self.host.world();
        let since_ms = match since.map(|d| scores::since_ms(d, world.clock.offset_s)) {
            Some(Err(why)) => return Answered::now(Reply::Refused { why }),
            Some(Ok(ms)) => Some(ms),
            None => None,
        };
        let read = self
            .keep
            .scores(world.catalog.clone(), by.unwrap_or_default(), since_ms);
        Answered::Future(Box::pin(async move {
            match read.await {
                Ok(Some(text)) => Reply::Done { text },
                Ok(None) => Reply::Done { text },
                Err(why) => Reply::Refused {
                    why: format!("the store could not be read: {why}"),
                },
            }
        }))
    }

    /// The answer to a history read, from the store, or `text`, the world's
    /// answer, when the store has none to give.
    fn history_answer(&self, command: &temet_work_core::Command, text: String) -> Answered {
        let read = self.keep.history(command.clone());
        Answered::Future(Box::pin(async move {
            match read.await {
                Ok(Some(text)) => Reply::Done { text },
                Ok(None) => Reply::Done { text },
                Err(why) => Reply::Refused {
                    why: format!("the store could not be read: {why}"),
                },
            }
        }))
    }

    /// Files an answer: a reply for after the sync, a read of code to run as a
    /// task of its own (it changes nothing, so it needs no sync), one that
    /// blocks under the same limit as the parts' blocking work, or a command
    /// that waits on a part's work.
    fn answered(
        &mut self,
        pending: Pending,
        answered: Answered,
        replies: &mut Vec<(Pending, Reply)>,
    ) {
        match answered {
            Answered::Now(reply) => replies.push((pending, *reply)),
            Answered::Later(work) => {
                let permits = Arc::clone(&self.starter.blocking);
                tokio::spawn(async move {
                    let _permit = permits.acquire_owned().await;
                    let reply = tokio::task::spawn_blocking(work).await.unwrap_or_else(|e| {
                        Reply::Refused {
                            why: format!("the read ended without an answer: {e}"),
                        }
                    });
                    answer(pending, reply);
                });
            }
            Answered::Future(future) => {
                tokio::spawn(async move {
                    // A read that panics still answers.
                    let reply = temet_work_core::work::caught(future)
                        .await
                        .unwrap_or_else(|why| Reply::Refused {
                            why: format!("the read ended without an answer: {why}"),
                        });
                    answer(pending, reply);
                });
            }
            Answered::Waiting { ticket, then } => {
                self.waiting.insert(ticket, (pending, then));
            }
        }
    }

    /// Builds the view, as the reply line every follower is sent once its
    /// batch is kept, when something follows it and the state, the problems,
    /// the addresses or the readings changed since the last one. Each follower
    /// holds one receiver, so the count is the followers'.
    fn view_line(&mut self) -> Option<Arc<str>> {
        if self.public.receiver_count() > 0 {
            let view = PublicView::new(self.host.world(), self.host.problems().keys());
            self.public.send_if_modified(|last| {
                if last.as_deref() == Some(&view) {
                    return false;
                }
                *last = Some(Arc::new(view));
                true
            });
        }
        if self.views.receiver_count() == 0 {
            return None;
        }
        let world = self.host.world();
        let key = (
            world.applied,
            self.host.problems().clone(),
            world.addresses.clone(),
            world.readings.clone(),
        );
        if self.viewed.as_ref() == Some(&key) {
            return None;
        }
        let reply = Reply::View {
            view: View::new(self.host.world(), self.host.problems()),
        };
        self.viewed = Some(key);
        serde_json::to_string(&reply).ok().map(Arc::from)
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
        // The loop's own check says why it does not parse.
        return Ok(text);
    };
    let untrue = crate::check::untrue(&config, &crate::check::Local, &crate::agent_program);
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
    use temet_work_core::World;
    use temet_work_core::ids::{FolderId, GroupId};
    use temet_work_core::model::FolderKind;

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

    /// The loop takes one read of the saved file.
    fn saved(daemon: &mut Daemon, read: Result<&str, &str>) {
        let read = read.map(String::from).map_err(String::from);
        daemon
            .take(0, Input::Config(read), &mut Vec::new())
            .expect("taken");
    }

    #[test]
    fn a_saved_file_is_applied() {
        let mut d = daemon(WATCH);
        assert!(d.host.world().groups.contains_key(&GroupId::new("watch")));
        saved(&mut d, Ok(&without_group()));
        assert!(!d.host.world().groups.contains_key(&GroupId::new("watch")));
    }

    #[test]
    fn a_saved_daemon_host_is_the_one_agents_get_without_a_restart() {
        let mut d = daemon(WATCH);
        assert_eq!(d.host.world().daemon_host, None);
        saved(&mut d, Ok(&format!("daemon_host = \"omit\"\n{WATCH}")));
        assert_eq!(d.host.world().daemon_host.as_deref(), Some("omit"));
        assert_eq!(d.host.problems().get(CONFIG_PROBLEM), None);
    }

    #[test]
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

    #[test]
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
        // An editor's save says so more than once.
        saved(&mut d, Ok(&more));
        assert_eq!(d.host.world().applied, applied);
    }

    #[test]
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
        // Saved after the start read the file, before the watch began.
        let later = format!("daemon_host = \"omit\"\n{WATCH}");
        std::fs::write(&path, &later).expect("write");
        d.watch_config(path, WATCH.into()).expect("watched");
        let input = d.rx.blocking_recv().expect("the first read");
        d.take(0, input, &mut Vec::new()).expect("taken");
        assert_eq!(d.host.world().daemon_host.as_deref(), Some("omit"));
    }
}
