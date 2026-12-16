//! The writer task, the one caller of the store's commit: it commits the loop's
//! batches in order, then publishes each batch's view, sends its replies and starts
//! its work. A failed commit answers each request with why ([`Input::CommitFailed`]).

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use temet_work_core::host::Job;
use temet_work_core::notice::Change;
use temet_work_core::{Batch, Loaded, Reply, Work};
use tokio::sync::{Semaphore, mpsc, watch};

use crate::daemon::{Input, answer};
use crate::retry::Retry;
use crate::socket::Pending;

/// A store's answer, for a task of its own.
pub type Kept<T> = Pin<Box<dyn Future<Output = Result<T, String>> + Send>>;

/// Reads each prompt piece once and returns its result excerpts in delivery order.
pub async fn as_read(
    reads: Vec<(String, std::ops::Range<usize>)>,
    mut fetch: impl FnMut(String) -> Kept<Option<Reply>>,
) -> Result<String, String> {
    let mut saved = std::collections::BTreeMap::new();
    let mut results = Vec::new();
    for (key, range) in reads {
        let missing = || format!("saved result text {key} is unavailable");
        if !saved.contains_key(&key) {
            let Some(Reply::Text {
                text: Some(text), ..
            }) = fetch(key.clone()).await?
            else {
                return Err(missing());
            };
            saved.insert(key.clone(), text);
        }
        results.push(saved[&key].get(range).ok_or_else(missing)?.to_owned());
    }
    Ok(results.join("\n"))
}

/// What starts one round trip to the store: [`Keep::pinger`].
pub type Pinger = Arc<dyn Fn() -> Kept<()> + Send + Sync>;

/// Where the daemon keeps what it applied: the store the build has, or none,
/// for a build without one, which keeps nothing between runs.
#[derive(Clone, Default)]
pub struct Keep {
    #[cfg(feature = "store")]
    store: Option<Arc<dyn store::Store>>,
    /// The settings `keep_agent_changes` and `keep_writes`, in days, as the
    /// loop last read them: the windows the daily prune keeps.
    retention: Arc<std::sync::Mutex<Option<(u64, u64)>>>,
    /// The answers to history reads the store gave, until a commit or a
    /// prune may have changed them.
    history: Arc<std::sync::Mutex<crate::history::Cache>>,
}

/// What a read leaves out for its sender: for an analyst, the
/// holdout cases' issues ([`temet_work_core::offering::scores_hidden`]) and every
/// holdout case and hidden test; for anyone else, nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Hidden {
    /// The holdout cases' issues, whose notes and steps are left out.
    pub issues: std::collections::BTreeSet<temet_work_core::ids::IssueId>,
    /// Whether the sender is an analyst: its `cases` reads list the working
    /// set alone and print a case without its hidden tests.
    pub analyst: bool,
}

impl Hidden {
    /// What `world` keeps from `by`.
    pub fn of(world: &temet_work_core::World, by: Option<&temet_work_core::ids::AgentId>) -> Self {
        Self {
            issues: temet_work_core::offering::scores_hidden(world, by),
            analyst: temet_work_core::offering::is_analyst(world, by),
        }
    }

    /// Whether nothing is left out.
    pub fn is_empty(&self) -> bool {
        self.issues.is_empty() && !self.analyst
    }
}

/// The history cache, whatever a panic left in it.
fn cache(
    history: &std::sync::Mutex<crate::history::Cache>,
) -> std::sync::MutexGuard<'_, crate::history::Cache> {
    history.lock().unwrap_or_else(|e| e.into_inner())
}

/// How often the writer turns its claimer, between commits: it takes new
/// claims each turn and renews the ones it holds every third.
pub const RENEW_EVERY: std::time::Duration = std::time::Duration::from_secs(10);

/// How many renewals pass between two samples of what the store's statements
/// cost, for `temet-work status`: five minutes.
const SAMPLE_EVERY: u64 = 30;

/// How many events a page of the log `scores` reads holds.
#[cfg(feature = "store")]
const SCORES_PAGE: usize = 1000;

/// How long between two prunes.
const PRUNE_EVERY_MS: u64 = 24 * 60 * 60 * 1000;

/// Each maintenance operation has its own failure history.
#[cfg_attr(not(feature = "store"), allow(dead_code))]
#[derive(Default)]
struct Upkeep {
    renewal: Retry,
    sample: Retry,
    prune: Retry,
}

#[cfg(feature = "store")]
async fn report_retry(
    retry: &mut Retry,
    inbox: &mpsc::Sender<Input>,
    key: &'static str,
    result: Result<(), String>,
    base_ms: u64,
    max_ms: u64,
    healthy_wait_ms: u64,
) {
    let now = crate::daemon::now_ms();
    let why = match result {
        Ok(()) => {
            if !retry.succeeded(now, healthy_wait_ms) {
                return;
            }
            None
        }
        Err(why) => {
            let why = retry.failed(now, base_ms, max_ms, &why);
            eprintln!("temet-workd: {key}: {why}");
            Some(why)
        }
    };
    let _ = inbox.send(Input::Problem { key, why }).await;
}

impl Keep {
    pub fn schedule_history(&self) -> temet_work_core::schedule_run::Read {
        #[cfg(feature = "store")]
        let store = self.store.clone();
        std::sync::Arc::new(move |window| {
            schedule_pages(window, |_after| {
                #[cfg(feature = "store")]
                if let Some(store) = &store {
                    return temet_work_core::work::block_on(store.repository_changes(
                        window.project.clone(),
                        _after,
                        None,
                    ))
                    .map_err(|e| e.to_string());
                }
                Err("no history store".into())
            })
        })
    }

    /// The way a part reads a kept text, such as a run's report, off the loop.
    pub fn schedule_texts(&self) -> temet_work_core::schedule_report::TextOf {
        #[cfg(feature = "store")]
        let store = self.store.clone();
        std::sync::Arc::new(move |_project, _key| {
            #[cfg(feature = "store")]
            if let Some(store) = &store {
                return temet_work_core::work::block_on(
                    store.text(_project.clone(), _key.to_owned()),
                )
                .map(|t| t.and_then(|t| t.text))
                .map_err(|e| e.to_string());
            }
            Err("no store keeps the report".into())
        })
    }

    /// Recover the steps of issues this daemon owns after it has its claims.
    #[cfg(feature = "store")]
    pub(crate) fn fold_steps(
        &self,
        host: &mut temet_work_core::Host,
        now: u64,
    ) -> Result<(), String> {
        let Some(store) = &self.store else {
            return Ok(());
        };
        for issue in host.world().unfolded_issues() {
            match temet_work_core::work::block_on(store.runs(issue.clone())) {
                Ok(rows) => {
                    let mut fold = temet_work_core::runs::Fold::default();
                    for row in rows {
                        fold.apply(row.at_ms, &row.event);
                    }
                    host.handle(now, host.world().folded_steps(issue, fold))?;
                }
                Err(why) => host.set_problem(
                    &format!("steps of {issue}"),
                    Some(format!("steps of {issue} not folded: {why}")),
                ),
            }
        }
        Ok(())
    }

    /// Keeps nothing: every commit succeeds, and a start begins empty.
    pub fn nothing() -> Self {
        Self::default()
    }

    /// Keeps everything in `store`.
    #[cfg(feature = "store")]
    pub fn store(store: Arc<dyn store::Store>) -> Self {
        Self {
            store: Some(store),
            ..Self::default()
        }
    }

    /// Whether there is a store, so status has figures and a done issue's
    /// plan may be held back.
    pub fn has_store(&self) -> bool {
        #[cfg(feature = "store")]
        return self.store.is_some();
        #[cfg(not(feature = "store"))]
        false
    }

    /// Sets the windows, in days, the next prune keeps.
    pub fn set_retention(&self, agent_changes: u64, writes: u64) {
        *self.retention.lock().unwrap_or_else(|e| e.into_inner()) = Some((agent_changes, writes));
    }

    /// The stored issue and its objects for an agent absent from the live world.
    pub fn agent_rows(
        &self,
        agent: temet_work_core::ids::AgentId,
    ) -> Kept<Option<(temet_work_core::ids::IssueId, Loaded)>> {
        #[cfg(feature = "store")]
        if let Some(store) = self.store.clone() {
            return Box::pin(async move {
                let Some(issue) = store.agent_issue(agent).await.map_err(|e| e.to_string())? else {
                    return Ok(None);
                };
                let rows = store
                    .issue(issue.clone())
                    .await
                    .map_err(|e| e.to_string())?;
                Ok(Some((issue, rows)))
            });
        }
        let _ = agent;
        Box::pin(async { Ok(None) })
    }

    /// The issue `id`'s objects, its plan and rounds included, as the store
    /// keeps them; none without a store.
    pub fn issue(&self, id: temet_work_core::ids::IssueId) -> Kept<Option<Loaded>> {
        #[cfg(feature = "store")]
        if let Some(store) = self.store.clone() {
            return Box::pin(
                async move { store.issue(id).await.map(Some).map_err(|e| e.to_string()) },
            );
        }
        let _ = id;
        Box::pin(async { Ok(None) })
    }

    /// The answer to a history read the world cannot give alone, read from the store
    /// or the history cache ([`crate::history`]), leaving out what `hidden` keeps from
    /// the sender. None without a store, or for another command.
    pub fn history(
        &self,
        command: temet_work_core::Command,
        hidden: Hidden,
    ) -> Kept<Option<String>> {
        #[cfg(feature = "store")]
        if let Some(store) = self.store.clone() {
            let history = self.history.clone();
            return Box::pin(async move {
                if !hidden.is_empty() {
                    return read_history(&*store, command, &hidden).await;
                }
                let key = crate::history::key(&command);
                let (kept, drops) = {
                    let mut c = cache(&history);
                    (c.get(&key), c.drops())
                };
                if kept.is_some() {
                    return Ok(kept);
                }
                let about = crate::history::About::of(&command);
                let read = read_history(&*store, command, &hidden).await?;
                if let (Some(text), Some(about)) = (&read, about) {
                    cache(&history).put(key, about, text.clone(), drops);
                }
                Ok(read)
            });
        }
        let _ = (command, hidden);
        Box::pin(async { Ok(None) })
    }

    /// The answer to `scores`: every kept event, oldest first, folded with `catalog`
    /// and grouped by `by` from `since_ms` ([`temet_work_core::scores`]), without the
    /// issues of `hidden`. None without a store.
    pub fn scores(
        &self,
        catalog: std::collections::BTreeMap<String, temet_work_core::settings::Choice>,
        by: temet_work_core::scores::By,
        since_ms: Option<u64>,
        hidden: std::collections::BTreeSet<temet_work_core::ids::IssueId>,
    ) -> Kept<Option<String>> {
        let folded = self.fold_scores(catalog);
        Box::pin(async move {
            use temet_work_core::scores;
            Ok(folded.await?.map(|(mut issues, mut steps)| {
                issues.retain(|i| !hidden.contains(&i.issue));
                steps.retain(|s| !hidden.contains(&s.issue));
                scores::text(&scores::group(&issues, &steps, by, since_ms))
            }))
        })
    }

    /// The daily trend read: every kept event folded with `catalog` as [`Keep::scores`]
    /// folds it, and the steps started from `since_ms` read for `measure` at `now_ms`
    /// ([`temet_work_core::trend::read`]). None without a store.
    pub fn trends(
        &self,
        catalog: std::collections::BTreeMap<String, temet_work_core::settings::Choice>,
        since_ms: u64,
        measure: String,
        now_ms: u64,
    ) -> Kept<Option<temet_work_core::trend::TrendsRead>> {
        let folded = self.fold_scores(catalog);
        Box::pin(async move {
            Ok(folded.await?.map(|(_, mut steps)| {
                steps.retain(|s| s.started_ms >= since_ms);
                temet_work_core::trend::read(&steps, &measure, now_ms)
            }))
        })
    }

    /// The per-issue scores, from every kept event folded with `catalog`
    /// ([`temet_work_core::scores::Scorer`]): what an experiment is judged by.
    /// None without a store.
    pub fn issue_scores(
        &self,
        catalog: std::collections::BTreeMap<String, temet_work_core::settings::Choice>,
    ) -> Kept<Option<Vec<temet_work_core::scores::IssueScore>>> {
        let folded = self.fold_scores(catalog);
        Box::pin(async move { Ok(folded.await?.map(|(issues, _)| issues)) })
    }

    /// Every kept event, oldest first, folded with `catalog`: the issues' and
    /// the steps' scores. None without a store.
    #[allow(clippy::type_complexity)]
    fn fold_scores(
        &self,
        catalog: std::collections::BTreeMap<String, temet_work_core::settings::Choice>,
    ) -> Kept<
        Option<(
            Vec<temet_work_core::scores::IssueScore>,
            Vec<temet_work_core::scores::StepScore>,
        )>,
    > {
        #[cfg(feature = "store")]
        if let Some(store) = self.store.clone() {
            return Box::pin(async move {
                use temet_work_core::scores;
                let mut scorer = scores::Scorer::new(catalog);
                let mut after = store::contract::Cursor::default();
                loop {
                    let page = store
                        .events_after(after, Vec::new(), SCORES_PAGE)
                        .await
                        .map_err(|e| e.to_string())?;
                    for f in &page.events {
                        scorer.apply(f.at_ms, &f.event);
                    }
                    if page.events.is_empty() || !page.more {
                        break;
                    }
                    after = page.next;
                }
                Ok(Some(scorer.score()))
            });
        }
        let _ = catalog;
        Box::pin(async { Ok(None) })
    }

    /// The answer to `records` or `text`, read from the store: a client's
    /// records and texts keep their bodies and texts there, not in the world.
    /// None without a store, or for another command.
    pub fn records(&self, command: temet_work_core::Command) -> Kept<Option<Reply>> {
        #[cfg(feature = "store")]
        if let Some(store) = self.store.clone() {
            use temet_work_core::Command;
            return Box::pin(async move {
                Ok(match command {
                    Command::Records {
                        project,
                        kind,
                        prefix,
                        after,
                    } => {
                        let page = store
                            .records(project, kind, prefix, after)
                            .await
                            .map_err(|e| e.to_string())?;
                        Some(Reply::Records {
                            records: page.records,
                            next: page.next,
                        })
                    }
                    Command::Text { project, key } => {
                        let kept = store
                            .text(project.clone(), key.clone())
                            .await
                            .map_err(|e| e.to_string())?;
                        Some(match kept {
                            Some(t) => Reply::Text {
                                project: t.project,
                                key: t.key,
                                version: t.version,
                                at_ms: t.at_ms,
                                text: t.text,
                            },
                            None => Reply::Text {
                                project,
                                key,
                                version: 0,
                                at_ms: 0,
                                text: None,
                            },
                        })
                    }
                    _ => None,
                })
            });
        }
        let _ = command;
        Box::pin(async { Ok(None) })
    }

    /// The store's lines for `temet-work status`.
    pub fn figures(&self) -> Kept<Vec<String>> {
        #[cfg(feature = "store")]
        if let Some(store) = self.store.clone() {
            return Box::pin(async move { store.figures().await.map_err(|e| e.to_string()) });
        }
        Box::pin(async { Ok(Vec::new()) })
    }

    /// A round trip to the store that writes nothing; Ok at once without a store.
    pub fn pinger(&self) -> Pinger {
        #[cfg(feature = "store")]
        if let Some(store) = self.store.clone() {
            return Arc::new(move || {
                let store = Arc::clone(&store);
                Box::pin(async move { store.ping().await.map_err(|e| e.to_string()) })
            });
        }
        Arc::new(|| Box::pin(async { Ok(()) }))
    }

    /// The store, for the claimer of a daemon that shares it.
    #[cfg(feature = "store")]
    pub fn handle(&self) -> Option<Arc<dyn store::Store>> {
        self.store.clone()
    }

    /// A reader of the events committed after `after`.
    #[cfg(feature = "store")]
    pub fn follow(
        &self,
        after: store::contract::Cursor,
    ) -> Result<Box<dyn store::contract::Follower>, String> {
        match &self.store {
            Some(store) => store.follow(after, Vec::new()).map_err(|e| e.to_string()),
            None => Err("there is no store to follow".into()),
        }
    }

    /// Takes the claim on `on`: whether this daemon holds it now.
    pub fn claim(&self, on: temet_work_core::Stream) -> Kept<bool> {
        #[cfg(feature = "store")]
        if let Some(store) = self.store.clone() {
            return Box::pin(async move {
                store
                    .claim(on)
                    .await
                    .map(|c| c.is_some())
                    .map_err(|e| e.to_string())
            });
        }
        let _ = on;
        Box::pin(async { Ok(true) })
    }

    /// Independent maintenance retries; each failure stays visible until recovery.
    async fn upkeep(
        &self,
        turn: u64,
        retry: &mut Upkeep,
        renew: bool,
        inbox: &mpsc::Sender<Input>,
    ) {
        #[cfg(feature = "store")]
        if let Some(store) = self.store.clone() {
            if renew && retry.renewal.due(crate::daemon::now_ms()) {
                let result = store.renew().await.map(|_| ()).map_err(|e| e.to_string());
                report_retry(
                    &mut retry.renewal,
                    inbox,
                    "store-claims",
                    result,
                    10_000,
                    300_000,
                    crate::claimer::RENEW_AFTER_MS,
                )
                .await;
            }
            if turn.is_multiple_of(SAMPLE_EVERY) && retry.sample.due(crate::daemon::now_ms()) {
                let result = store.sample().await.map_err(|e| e.to_string());
                report_retry(
                    &mut retry.sample,
                    inbox,
                    "store-sample",
                    result,
                    300_000,
                    1_800_000,
                    0,
                )
                .await;
            }
            let now = crate::daemon::now_ms();
            let windows = *self.retention.lock().unwrap_or_else(|e| e.into_inner());
            if let (true, Some((agents, writes))) = (retry.prune.due(now), windows) {
                let result = store
                    .prune(store::Retention::days(now, agents, writes))
                    .await;
                if let Ok(p) = &result
                    && *p != store::Pruned::default()
                {
                    cache(&self.history).clear();
                    eprintln!(
                        "temet-workd: the store let go of {} agent state changes and {} finished writes past their windows",
                        p.agent_changes, p.writes
                    );
                }
                report_retry(
                    &mut retry.prune,
                    inbox,
                    "store-prune",
                    result.map(|_| ()).map_err(|e| e.to_string()),
                    PRUNE_EVERY_MS,
                    7 * PRUNE_EVERY_MS,
                    PRUNE_EVERY_MS,
                )
                .await;
            }
        }
        let _ = (turn, retry, renew, inbox);
    }

    /// Everything kept, or none when nothing is.
    pub fn load(&self) -> Kept<Option<Loaded>> {
        #[cfg(feature = "store")]
        if let Some(store) = self.store.clone() {
            return Box::pin(
                async move { store.load().await.map(Some).map_err(|e| e.to_string()) },
            );
        }
        Box::pin(async { Ok(None) })
    }

    /// Invalidate history read before another daemon's commit was followed.
    /// An unread newer event may affect any cached search, so drop all then.
    #[cfg(feature = "store")]
    pub fn followed(&self, page: &store::contract::Page) {
        let mut history = cache(&self.history);
        if page.unread.is_some() {
            history.clear();
        } else {
            history.committed(&crate::history::Changed::followed(page));
        }
    }

    /// Keeps `batches`, in order, all or none.
    pub fn commit(&self, batches: Vec<Batch>) -> Kept<()> {
        #[cfg(feature = "store")]
        if let Some(store) = self.store.clone() {
            let history = self.history.clone();
            let changed = crate::history::Changed::of(&batches);
            return Box::pin(async move {
                let kept = store.commit(batches).await;
                cache(&history).committed(&changed);
                kept.map_err(|e| e.to_string())
            });
        }
        let _ = batches;
        Box::pin(async { Ok(()) })
    }
}

/// One batch the loop ended, and what waits on it.
pub struct Sent {
    /// The store the loop's world was loaded from: the count of reloads
    /// before it. A batch of an older one rests on batches that were not kept.
    pub generation: u64,
    /// Its events and the objects they changed.
    pub batch: Batch,
    /// The replies to send once it is kept.
    pub replies: Vec<(Pending, Reply)>,
    /// The work to start once it is kept.
    pub jobs: Vec<Job>,
    /// The view to publish once it is kept, when it changed.
    pub view: Option<Arc<str>>,
    /// Project rows to deliver in the order of the kept writes that changed them.
    pub lists: Vec<temet_work_core::list::Frame>,
    /// Notice changes other daemons committed before this batch.
    pub notices: Vec<temet_work_core::notice::Change>,
    /// The snapshot of the state to publish once it is kept, when it changed.
    pub snapshot: Option<Arc<temet_work_core::follow::Snapshot>>,
}

impl Sent {
    /// Whether there is nothing to commit and nothing waiting on it.
    pub fn is_empty(&self) -> bool {
        self.batch.is_empty()
            && self.replies.is_empty()
            && self.jobs.is_empty()
            && self.view.is_none()
            && self.snapshot.is_none()
            && self.lists.is_empty()
            && self.notices.is_empty()
    }
}

/// Starts each piece of work as a task of its own, under the limit on blocking
/// work; what it brings back comes in through the inbox.
#[derive(Clone)]
pub struct Starter {
    pub(crate) inbox: mpsc::Sender<Input>,
    pub(crate) blocking: Arc<Semaphore>,
}

impl Starter {
    /// Starts `job`'s work.
    pub fn start(&self, job: Job) {
        let tx = self.inbox.clone();
        let (work, back) = job.split();
        match work {
            Work::Blocking(f) => {
                let permits = Arc::clone(&self.blocking);
                tokio::spawn(async move {
                    let _permit = permits.acquire_owned().await;
                    let part = back.part();
                    let note = match tokio::task::spawn_blocking(move || f.run()).await {
                        Ok(note) => note,
                        Err(e) => Box::new(temet_work_core::work::Lost(format!(
                            "the work of {part} ended without an answer: {e}"
                        ))),
                    };
                    let _ = tx.send(Input::Finished(back.with(note))).await;
                });
            }
            Work::Future(f) => {
                tokio::spawn(async move {
                    let part = back.part();
                    let note = match temet_work_core::work::caught(f).await {
                        Ok(note) => note,
                        Err(why) => Box::new(temet_work_core::work::Lost(format!(
                            "the work of {part} ended without an answer: {why}"
                        ))),
                    };
                    let _ = tx.send(Input::Finished(back.with(note))).await;
                });
            }
        }
    }

    /// Settles `job` as lost for `why`, without starting it: its part hears
    /// that it never ran, through its work's own fallback when it has one
    /// ([`temet_work_core::Work::lose`]).
    pub async fn lose(&self, job: Job, why: &str) {
        let (work, back) = job.split();
        let part = back.part();
        let note = work.lose(format!(
            "the work of {part} was not started, because the store did not keep the change it \
             rests on: {why}"
        ));
        let _ = self.inbox.send(Input::Finished(back.with(note))).await;
    }
}

/// The writer task's half: the batches coming in, and where their results go.
pub struct Writer {
    pub(crate) keep: Keep,
    pub(crate) batches: mpsc::UnboundedReceiver<Sent>,
    pub(crate) starter: Starter,
    pub(crate) views: Arc<watch::Sender<Option<Arc<str>>>>,
    /// Where each kept batch's snapshot goes.
    pub(crate) snapshots: Arc<watch::Sender<Option<Arc<temet_work_core::follow::Snapshot>>>>,
    /// The news every follower hears of a kept batch's events.
    pub(crate) news: crate::daemon::News,
    /// Whether the loop has a part that delivers the notices a kept batch began.
    pub(crate) announces: bool,
    pub(crate) progress: crate::progress::Feed,
    /// The newest generation whose commit failed, with why: its batches, and
    /// older ones, are dropped.
    pub(crate) dead: Option<(u64, String)>,
    /// The claimer of a daemon that shares its store, with what the loop
    /// says it could claim: it renews and takes claims on the timer.
    #[cfg(feature = "store")]
    pub(crate) claimer: Option<(
        crate::claimer::Claimer,
        watch::Receiver<crate::claimer::Wants>,
    )>,
}

impl Writer {
    /// Commits each run of queued batches until the loop stops sending, and
    /// between them keeps the store up on a timer (`Keep::upkeep`).
    pub async fn run(mut self) {
        let mut timer = tokio::time::interval(RENEW_EVERY);
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        timer.tick().await;
        let (mut turn, mut retry) = (0u64, Upkeep::default());
        loop {
            let first = tokio::select! {
                got = self.batches.recv() => match got {
                    Some(first) => first,
                    None => return,
                },
                _ = timer.tick() => {
                    turn += 1;
                    let renew = !self.claim(&mut retry.renewal).await;
                    self.keep.upkeep(turn, &mut retry, renew, &self.starter.inbox).await;
                    continue;
                }
            };
            let mut sent = vec![first];
            while let Ok(more) = self.batches.try_recv() {
                sent.push(more);
            }
            let (live, stale): (Vec<Sent>, Vec<Sent>) = sent.into_iter().partition(|s| {
                self.dead
                    .as_ref()
                    .is_none_or(|(dead, _)| s.generation > *dead)
            });
            if let Some((_, why)) = self.dead.clone() {
                for s in stale {
                    self.refuse(
                        s,
                        &format!("an earlier change it rests on was not kept: {why}"),
                    )
                    .await;
                }
            }
            if live.is_empty() {
                continue;
            }
            let batches: Vec<Batch> = live
                .iter()
                .filter(|s| !s.batch.is_empty())
                .map(|s| s.batch.clone())
                .collect();
            let kept = if batches.is_empty() {
                Ok(())
            } else {
                self.keep.commit(batches).await
            };
            match kept {
                Ok(()) => {
                    for s in live {
                        self.deliver(s).await;
                    }
                }
                Err(why) => {
                    let generation = live.iter().map(|s| s.generation).max().unwrap_or(0);
                    self.dead = Some((generation, why.clone()));
                    eprintln!(
                        "temet-workd: a commit failed, so the daemon loads the store again: {why}"
                    );
                    let _ = self
                        .starter
                        .inbox
                        .send(Input::CommitFailed {
                            generation,
                            why: why.clone(),
                        })
                        .await;
                    for s in live {
                        self.refuse(s, &why).await;
                    }
                }
            }
        }
    }

    /// A failed claim turn backs off. The loop still pauses after
    /// [`crate::claimer::PAUSE_AFTER_MS`] without renewal, before its claims lapse.
    async fn claim(&mut self, retry: &mut Retry) -> bool {
        #[cfg(feature = "store")]
        if let Some((claimer, wants)) = &mut self.claimer {
            if !retry.due(crate::daemon::now_ms()) {
                return true;
            }
            let now = wants.borrow().clone();
            let result = match claimer.turn_when_due(&now).await {
                Ok(claims) => {
                    let _ = self.starter.inbox.send(Input::Claims(claims)).await;
                    Ok(())
                }
                Err(e) => Err(e),
            };
            report_retry(
                retry,
                &self.starter.inbox,
                "store-claims",
                result,
                10_000,
                300_000,
                0,
            )
            .await;
            return true;
        }
        let _ = retry;
        false
    }

    /// Publishes a kept batch's view, sends its replies and starts its work.
    async fn deliver(&self, s: Sent) {
        let own: Vec<&Change> = s
            .batch
            .events
            .iter()
            .filter_map(|(_, e)| match e {
                temet_work_core::Event::NoticeChanged { change, .. } => Some(&**change),
                _ => None,
            })
            .collect();
        self.news
            .notices
            .publish(s.notices.iter().chain(own.iter().copied()));
        let began: Vec<_> = own
            .into_iter()
            .filter_map(|c| match c {
                Change::Began { notice, .. } if self.announces => Some(notice.clone()),
                _ => None,
            })
            .collect();
        if !began.is_empty() {
            let _ = self.starter.inbox.send(Input::Announce(began)).await;
        }
        for frame in s.lists {
            self.news.lists.publish(frame);
        }
        if let Some(line) = s.view {
            self.views.send_replace(Some(line));
        }
        if let Some(snapshot) = s.snapshot {
            self.snapshots.send_replace(Some(snapshot));
        }
        crate::daemon::tell(&self.news, s.batch.events.iter().map(|(_, e)| e));
        for (mut pending, reply) in s.replies {
            self.progress.finish(pending.progress_id.take(), &reply);
            answer(pending, reply);
        }
        for progress in s
            .batch
            .events
            .iter()
            .filter_map(|(_, event)| temet_work_core::follow::CommandProgress::mirror(event))
        {
            self.progress.publish(progress);
        }
        for job in s.jobs {
            self.starter.start(job);
        }
    }

    /// Answers a batch that was not kept: each request with `why`, and its
    /// work settled as lost.
    async fn refuse(&self, s: Sent, why: &str) {
        for (mut pending, _) in s.replies {
            self.progress.discard(pending.progress_id.take());
            answer(
                pending,
                Reply::Refused {
                    conflict: None,
                    why: format!("not done, because the store did not keep it: {why}"),
                },
            );
        }
        for job in s.jobs {
            self.starter.lose(job, why).await;
        }
    }
}

/// Where a page of a history read starts: the position the last page's line
/// gave, or the start.
#[cfg(feature = "store")]
fn after_of(after: Option<&String>) -> Result<Option<u64>, String> {
    after
        .map(|a| {
            a.parse::<u64>().map_err(|_| {
                format!("--after takes the number the last page ended with, not {a:?}")
            })
        })
        .transpose()
}

/// `data` as the JSON text a `json` read answers with.
#[cfg(feature = "store")]
fn as_json(data: &impl serde::Serialize) -> Result<String, String> {
    serde_json::to_string(data).map_err(|e| e.to_string())
}

/// Reads `command`'s answer from `store`, as [`Keep::history`] gives it.
#[cfg(feature = "store")]
async fn read_history(
    store: &dyn store::Store,
    command: temet_work_core::Command,
    hidden: &Hidden,
) -> Result<Option<String>, String> {
    use temet_work_core::Command;
    use temet_work_core::model::NoteKind;
    use temet_work_core::text;
    let kind_of = |k: Option<&String>| k.map(|k| NoteKind::parse(k)).transpose();
    let err = |e: store::StoreError| e.to_string();
    Ok(Some(match &command {
        Command::Notes {
            issue: Some(issue),
            kind,
            stage,
            after,
            ..
        } => {
            let after = after_of(after.as_ref())?;
            let page = store
                .notes(issue.clone(), kind_of(kind.as_ref())?, stage.clone(), after)
                .await
                .map_err(err)?;
            let again = text::notes_command(issue, kind.as_ref(), stage.as_ref());
            text::issue_notes_page(&page.rows, &again, page.next, after)
        }
        Command::Notes {
            issue: None,
            search: Some(words),
            project,
            kind,
            after,
            ..
        } => {
            let mut page = store
                .search_notes(
                    words.clone(),
                    project.clone(),
                    kind_of(kind.as_ref())?,
                    after_of(after.as_ref())?,
                )
                .await
                .map_err(err)?;
            page.rows.retain(|n| !hidden.issues.contains(&n.issue));
            let mut again = format!("temet-work notes --search {words:?}");
            if let Some(p) = project {
                again.push_str(&format!(" --project {p}"));
            }
            if let Some(k) = kind {
                again.push_str(&format!(" --kind {k}"));
            }
            text::notes_page(&page.rows, &again, page.next)
        }
        Command::Schedule {
            project,
            verb:
                temet_work_core::schedule::Verb::Match {
                    kind,
                    key,
                    patterns,
                },
        } => {
            let newest = store
                .recent_changes(
                    project.clone(),
                    *kind,
                    temet_work_core::schedule::MATCH_PAGE,
                )
                .await
                .map_err(err)?;
            temet_work_core::schedule::match_text(*kind, key, patterns, &newest)?
        }
        Command::Changes {
            project,
            after,
            kind,
        } => as_json(
            &store
                .repository_changes(project.clone(), after.clone(), *kind)
                .await
                .map_err(err)?,
        )?,
        Command::Timeline {
            issue,
            before,
            json: true,
            after,
        } => {
            if after.is_some() {
                return Err("json uses before, not after".into());
            }
            let before = before
                .as_deref()
                .map(str::parse::<u64>)
                .transpose()
                .map_err(|_| "before must be a stream position".to_string())?;
            as_json(
                &store
                    .timeline_before(issue.clone(), before, 48)
                    .await
                    .map_err(err)?,
            )?
        }
        Command::Timeline { issue, after, .. } => {
            let page = store
                .timeline(issue.clone(), after_of(after.as_ref())?)
                .await
                .map_err(err)?;
            let rows: Vec<(u64, &temet_work_core::Event)> =
                page.rows.iter().map(|h| (h.at_ms, &h.event)).collect();
            text::timeline_page(issue, &rows, page.next)
        }
        Command::Decisions { issue, after } => {
            let page = store
                .decisions(issue.clone(), after_of(after.as_ref())?)
                .await
                .map_err(err)?;
            text::decisions_page(issue, &page.rows, page.next)
        }
        Command::Cases {
            project,
            holdout,
            case: None,
            json,
        } => {
            let mut rows = store.cases(project.clone()).await.map_err(err)?;
            rows.retain(|r| crate::socket::analyst_sees(hidden.analyst, &r.case));
            if *json {
                as_json(&temet_work_core::cases::listed(&rows, *holdout))?
            } else {
                temet_work_core::cases::list_text(project, &rows, *holdout)
            }
        }
        Command::Cases {
            project,
            holdout,
            case: Some(key),
            json,
        } => match store
            .case(project.clone(), key.clone())
            .await
            .map_err(err)?
        {
            Some(whole) if whole.case.side == temet_work_core::cases::Side::Holdout && !holdout => {
                return Err(format!(
                    "case {key} of {project} is in the holdout: add --holdout to print it"
                ));
            }
            Some(whole) => {
                let whole = if hidden.analyst {
                    without_hidden_tests(whole)
                } else {
                    whole
                };
                if *json {
                    as_json(&whole)?
                } else {
                    temet_work_core::cases::case_text(&whole)
                }
            }
            None => return Err(format!("{project} has no case {key}")),
        },
        _ => return Ok(None),
    }))
}

/// A case as an analyst may read it: no hidden test's path,
/// and no diff hunk of a file among them.
pub fn without_hidden_tests(
    mut whole: temet_work_core::cases::CaseWhole,
) -> temet_work_core::cases::CaseWhole {
    let tests = std::mem::take(&mut whole.case.tests);
    whole.diff = whole.diff.map(|d| without_files(&d, &tests));
    whole
}

/// `diff`, a unified diff, without the sections of the files in `paths`.
fn without_files(diff: &str, paths: &[String]) -> String {
    let hidden = |header: &str| {
        header
            .strip_prefix("diff --git ")
            .and_then(|rest| rest.split_once(" b/"))
            .is_some_and(|(a, b)| {
                let a = a.strip_prefix("a/").unwrap_or(a);
                paths.iter().any(|p| p == a || p == b)
            })
    };
    let mut out = String::new();
    let mut keep = true;
    for line in diff.split_inclusive('\n') {
        if line.starts_with("diff --git ") {
            keep = !hidden(line.trim_end());
        }
        if keep {
            out.push_str(line);
        }
    }
    out
}

fn schedule_pages(
    window: &temet_work_core::schedule_run::Window,
    mut page: impl FnMut(Option<String>) -> Result<temet_work_core::repository_change::Page, String>,
) -> Result<String, String> {
    const MAX: usize = 1_000_000;
    const GAP: &str = "[gap in repository history]\n";
    let mut after = window.after.clone();
    let mut lines = String::new();
    if window.through.is_none() || after == window.through {
        return Ok(lines);
    }
    let mut visited = std::collections::BTreeSet::new();
    while visited.insert(after.clone()) {
        let entries = page(after.clone())?;
        for change in entries.changes {
            if change.at_ms >= window.from_ms {
                let line = serde_json::to_string(&change).map_err(|e| e.to_string())?;
                if lines.len() + line.len() + 1 > MAX - GAP.len() {
                    lines.push_str(GAP);
                    return Ok(lines);
                }
                lines.push_str(&line);
                lines.push('\n');
            }
            if Some(&change.id) == window.through.as_ref() {
                return Ok(lines);
            }
        }
        after = entries.next;
        if after.is_none() {
            break;
        }
    }
    lines.push_str(GAP);
    Ok(lines)
}

#[cfg(all(test, feature = "store"))]
mod retry_tests {
    use super::*;

    #[test]
    fn change_pages_use_the_committed_window_once() {
        use temet_work_core::{
            ids::ProjectId,
            repository_change::{Change, Detail, Page, Source},
            schedule_run::Window,
        };
        let project = ProjectId::new("watch");
        let change = |n: u64| Change {
            project: project.clone(),
            id: n.to_string(),
            at_ms: n,
            source: Source::Channel,
            detail: Detail::Merged {
                branch: None,
                number: n.to_string(),
            },
        };
        let mut window = Window {
            project: project.clone(),
            after: Some("8".into()),
            through: Some("12".into()),
            from_ms: 10,
            since: None,
            date: "1970-01-01".into(),
            repo: "ankh-morpork/watch".into(),
        };
        let mut reads = vec![];
        let text = schedule_pages(&window, |after| {
            let cursor = after.unwrap();
            reads.push(cursor.clone());
            Ok(if cursor == "8" {
                Page {
                    changes: vec![change(9), change(10)],
                    next: Some("10".into()),
                }
            } else {
                Page {
                    changes: vec![change(11), change(12), change(13)],
                    next: Some("13".into()),
                }
            })
        })
        .unwrap();
        assert_eq!(reads, ["8", "10"]);
        assert_eq!(
            text.lines()
                .map(|line| serde_json::from_str::<Change>(line).unwrap())
                .collect::<Vec<_>>(),
            [change(10), change(11), change(12)]
        );
        let mut count = 0;
        let limited = schedule_pages(&window, |_| {
            count += 1;
            let mut large = change(11);
            large.id = "x".repeat(1_000_000);
            Ok(Page {
                changes: vec![change(10), large],
                next: Some("11".into()),
            })
        })
        .unwrap();
        assert_eq!(count, 1);
        assert!(limited.len() <= 1_000_000 && limited.ends_with("[gap in repository history]\n"));
        assert_eq!(
            serde_json::from_str::<Change>(limited.lines().next().unwrap()).unwrap(),
            change(10)
        );
        window.after.clone_from(&window.through);
        assert_eq!(
            schedule_pages(&window, |_| panic!("read while idle")).unwrap(),
            ""
        );
        window.after = None;
        assert!(
            schedule_pages(&window, |_| Ok(Page::default()))
                .unwrap()
                .contains("gap")
        );
    }

    #[tokio::test]
    async fn renewals_report_failures_keep_their_tick_and_without_a_claimer_wait_renew_after() {
        renewal_failures_are_visible_and_recovery_preserves_the_normal_tick().await;
        a_renewal_without_a_claimer_waits_renew_after_and_a_failure_retries_on_its_backoff().await;
    }

    async fn renewal_failures_are_visible_and_recovery_preserves_the_normal_tick() {
        let (tx, mut rx) = mpsc::channel(4);
        let mut retry = Retry::default();
        for n in 1..=2 {
            report_retry(
                &mut retry,
                &tx,
                "store-claims",
                Err("the clacks are down".into()),
                10_000,
                300_000,
                0,
            )
            .await;
            let Some(Input::Problem {
                key,
                why: Some(why),
            }) = rx.recv().await
            else {
                panic!("failure is visible")
            };
            assert_eq!(key, "store-claims");
            assert!(why.contains(&format!("failed {n} time(s)")));
            assert!(!retry.due(crate::daemon::now_ms()));
        }
        report_retry(&mut retry, &tx, "store-claims", Ok(()), 10_000, 300_000, 0).await;
        assert!(matches!(
            rx.recv().await,
            Some(Input::Problem {
                key: "store-claims",
                why: None
            })
        ));
        assert_eq!(retry.failures, 0);
        assert!(
            retry.due(crate::daemon::now_ms()),
            "the next timer tick must renew even if it is slightly under ten seconds after completion"
        );
    }

    async fn a_renewal_without_a_claimer_waits_renew_after_and_a_failure_retries_on_its_backoff() {
        let (tx, mut rx) = mpsc::channel(4);
        let mut retry = Retry::default();
        let renew_after = crate::claimer::RENEW_AFTER_MS;
        let before = crate::daemon::now_ms();
        report_retry(
            &mut retry,
            &tx,
            "store-claims",
            Ok(()),
            10_000,
            300_000,
            renew_after,
        )
        .await;
        assert!(retry.next_ms >= before + renew_after);
        assert!(
            !retry.due(before + 20_000),
            "renewed again within a third turn"
        );
        report_retry(
            &mut retry,
            &tx,
            "store-claims",
            Err("the clacks are down".into()),
            10_000,
            300_000,
            renew_after,
        )
        .await;
        assert!(rx.recv().await.is_some());
        let after = crate::daemon::now_ms();
        assert!(
            retry.next_ms <= after + 10_000,
            "a failure waits its backoff"
        );
        assert!(retry.due(after + 10_000));
    }
}
