//! A store in memory for tests, whose commits a test can hold or fail. Handles
//! made with [`Fake::daemon`] share it as daemons share a database, each with
//! its own claims, whose leases lapse on the fake's own clock.

use std::collections::{BTreeMap, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll, Waker};

use temet_work_core::follow::CommandProgress;
use temet_work_core::ids::{IssueId, ProjectId};
use temet_work_core::model::Stage;
use temet_work_core::{Batch, Event, Loaded, Object, ObjectKey, Stream};

use crate::contract::{
    Claim, Cursor, Followed, Follower, Held, Holders, Page, Pruned, Retention, Unread, Update,
    checked_claims, expected, held_by_another, loaded_at, lost_claim, saw, stale, written,
};
use crate::{Call, Store, StoreError};

/// How long a claim lasts unless renewed, in milliseconds.
pub const LEASE_MS: u64 = 60_000;

/// A store in memory. Clones share it and its claims, so a test keeps one
/// and gives the daemon another; [`Fake::daemon`] gives another daemon's
/// handle on it.
#[derive(Clone)]
pub struct Fake {
    inner: Arc<Mutex<Inner>>,
    /// The daemon this handle works for.
    daemon: String,
    /// The claims this handle holds, with their epochs.
    held: Arc<Mutex<BTreeMap<Stream, u64>>>,
    /// Each stream's last number as this handle's loads gave it and its
    /// commits wrote it ([`expected`]).
    seen: Arc<Mutex<BTreeMap<Stream, u64>>>,
}

impl Default for Fake {
    fn default() -> Self {
        Self {
            inner: Arc::default(),
            daemon: "fake".into(),
            held: Arc::default(),
            seen: Arc::default(),
        }
    }
}

/// A claim as the fake keeps it.
#[derive(Clone, Debug)]
struct Lease {
    daemon: String,
    epoch: u64,
    until_ms: u64,
}

#[derive(Default)]
struct Inner {
    events: Vec<Followed>,
    change_pages: usize,
    /// Events a newer build wrote, which this one cannot read.
    unread: Vec<Unread>,
    /// The last position given out.
    position: u64,
    objects: Loaded,
    /// Each stream's last number.
    seqs: BTreeMap<Stream, u64>,
    /// The parts' kept answers, by kind and key.
    facts: BTreeMap<(String, String), temet_work_core::Fact>,
    /// How many commits have kept something: the fake's transaction numbers.
    xid: u64,
    claims: BTreeMap<Stream, Lease>,
    /// The fake's clock, in milliseconds since 1970.
    now_ms: u64,
    /// How many batches each commit carried, in the order they were called.
    commits: Vec<usize>,
    /// How many loads each daemon's handles called.
    loads: BTreeMap<String, usize>,
    /// Whether commits wait until [`Fake::release`].
    held: bool,
    /// The commits waiting while it is held.
    waiting: Vec<Waker>,
    /// The followers waiting for a commit.
    following: Vec<Waker>,
    notice_subscribers: BTreeMap<u64, VecDeque<(String, Vec<CommandProgress>)>>,
    next_subscriber: u64,
    progress_calls: usize,
    progress_failures: usize,
    /// Why the next commit fails, when a test said it should.
    fail: Option<String>,
    /// Whether pings wait until [`Fake::unhang`].
    hung: bool,
    /// The pings waiting while it hangs.
    pinging: Vec<Waker>,
    /// How many pings have been called.
    pings: usize,
    /// How many claims were asked for, and how many releases.
    claim_calls: (usize, usize),
    runs_reads: usize,
    agent_reads: usize,
}

impl Fake {
    /// A store that already holds `objects`, as one a daemon starts from.
    pub fn holding(objects: Loaded) -> Self {
        let fake = Self::default();
        fake.inner().objects = objects;
        fake
    }

    /// Another daemon's handle on the same store, holding no claim.
    pub fn daemon(&self, name: &str) -> Self {
        Self {
            inner: self.inner.clone(),
            daemon: name.to_string(),
            held: Arc::default(),
            seen: Arc::default(),
        }
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn held(&self) -> MutexGuard<'_, BTreeMap<Stream, u64>> {
        self.held.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn seen(&self) -> MutexGuard<'_, BTreeMap<Stream, u64>> {
        self.seen.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Holds every commit from now on: each waits until [`Fake::release`].
    pub fn hold(&self) {
        self.inner().held = true;
    }

    /// Makes every ping from now on wait, and never answer, until [`Fake::unhang`].
    pub fn hang(&self) {
        self.inner().hung = true;
    }

    /// Lets every waiting ping answer, and those after it.
    pub fn unhang(&self) {
        let waiting = {
            let mut inner = self.inner();
            inner.hung = false;
            std::mem::take(&mut inner.pinging)
        };
        for w in waiting {
            w.wake();
        }
    }

    /// How many pings have been called, answered or not.
    pub fn pings(&self) -> usize {
        self.inner().pings
    }

    /// How many claims were asked for across this fake's handles, and how many releases.
    pub fn claim_calls(&self) -> (usize, usize) {
        self.inner().claim_calls
    }

    /// How many runs reads have been called across this fake's handles.
    pub fn runs_reads(&self) -> usize {
        self.inner().runs_reads
    }

    /// Lets every held commit go on, and those after it.
    pub fn release(&self) {
        let waiting = {
            let mut inner = self.inner();
            inner.held = false;
            std::mem::take(&mut inner.waiting)
        };
        for w in waiting {
            w.wake();
        }
    }

    /// Makes the next commit fail with `why`, keeping nothing of it.
    pub fn fail_next(&self, why: &str) {
        self.inner().fail = Some(why.to_string());
    }

    /// Fails this many progress publishes without notifying listeners.
    pub fn fail_progress(&self, count: usize) {
        self.inner().progress_failures = count;
    }

    /// How many progress publishes were attempted across this fake's handles.
    pub fn progress_calls(&self) -> usize {
        self.inner().progress_calls
    }

    /// How many batches each commit called so far carried, in order: a held
    /// commit counts once it is called.
    pub fn commits(&self) -> Vec<usize> {
        self.inner().commits.clone()
    }

    /// How many lookups of an agent's issue were made across this fake's handles.
    pub fn agent_reads(&self) -> usize {
        self.inner().agent_reads
    }

    /// How many loads the handles of this one's daemon called: a daemon
    /// loads at its start and again after each commit that fails.
    pub fn loads(&self) -> usize {
        self.inner()
            .loads
            .get(&self.daemon)
            .copied()
            .unwrap_or_default()
    }

    /// The number of explicit repository history reads.
    pub fn change_pages(&self) -> usize {
        self.inner().change_pages
    }

    /// Every event committed, with its time, in order.
    pub fn events(&self) -> Vec<(u64, Event)> {
        self.inner()
            .events
            .iter()
            .map(|f| (f.at_ms, f.event.clone()))
            .collect()
    }

    /// Deletes the last event of `kind` and leaves its stream's number, as a damaged
    /// store would.
    pub fn lose(&self, kind: &str) {
        let mut inner = self.inner();
        if let Some(at) = inner.events.iter().rposition(|f| f.event.kind() == kind) {
            inner.events.remove(at);
        }
    }

    /// Moves the fake's clock on by `ms`.
    pub fn advance(&self, ms: u64) {
        self.inner().now_ms += ms;
    }

    /// Keeps an event of `kind` on `stream` that this build cannot read, as
    /// a newer build's daemon would.
    pub fn write_unread(&self, stream: &Stream, kind: &str) {
        let mut inner = self.inner();
        inner.xid += 1;
        inner.position += 1;
        let cursor = Cursor {
            xid: inner.xid,
            position: inner.position,
        };
        inner.unread.push(Unread {
            cursor,
            stream: stream.clone(),
            kind: kind.to_string(),
            why: format!("this build has no event {kind}"),
        });
        let followers = std::mem::take(&mut inner.following);
        drop(inner);
        for w in followers {
            w.wake();
        }
    }

    /// Makes the claim on `on` lapse now, as if its daemon stopped renewing.
    pub fn expire(&self, on: &Stream) {
        let mut inner = self.inner();
        let now = inner.now_ms;
        if let Some(lease) = inner.claims.get_mut(on) {
            lease.until_ms = now;
        }
    }

    /// Takes `on` for this handle when it is free or this daemon's, or, with
    /// `seen`, when it is still as seen and has lapsed.
    fn take(&self, inner: &mut Inner, on: &Stream, seen: Option<&Claim>) -> Option<Claim> {
        let now = inner.now_ms;
        let until_ms = now + LEASE_MS;
        let epoch = match (inner.claims.get(on), seen) {
            (None, None) => 1,
            (Some(l), None) if l.daemon == self.daemon => l.epoch,
            (Some(l), Some(seen))
                if l.epoch == seen.epoch && l.until_ms == seen.until_ms && l.until_ms <= now =>
            {
                l.epoch + 1
            }
            _ => return None,
        };
        inner.claims.insert(
            on.clone(),
            Lease {
                daemon: self.daemon.clone(),
                epoch,
                until_ms,
            },
        );
        self.held().insert(on.clone(), epoch);
        Some(Claim {
            on: on.clone(),
            epoch,
            until_ms,
        })
    }
}

fn wanted(kinds: &[String], event: &Event) -> bool {
    kinds.is_empty() || kinds.iter().any(|k| k == event.kind())
}

fn page(inner: &Inner, after: Cursor, kinds: &[String], limit: usize) -> Page {
    let unread = inner.unread.iter().find(|u| u.cursor > after).cloned();
    let before = |c: Cursor| unread.as_ref().is_none_or(|u| c < u.cursor);
    let mut events: Vec<Followed> = inner
        .events
        .iter()
        .filter(|f| f.cursor > after && before(f.cursor) && wanted(kinds, &f.event))
        .take(limit.saturating_add(1))
        .cloned()
        .collect();
    let more = events.len() > limit;
    events.truncate(limit);
    let next = events.last().map_or(after, |f| f.cursor);
    Page {
        events,
        next,
        more,
        unread: unread.filter(|_| !more),
    }
}

impl Store for Fake {
    fn daemon(&self) -> String {
        self.daemon.clone()
    }

    fn load(&self) -> Call<'_, Result<Loaded, StoreError>> {
        let mut inner = self.inner();
        *inner.loads.entry(self.daemon.clone()).or_default() += 1;
        let mut objects = inner.objects.clone().without_done_plans();
        objects.after = temet_work_core::AfterLoad {
            seqs: inner.seqs.clone(),
            xid: inner.xid + 1,
            last_ms: inner.events.last().map(|f| f.at_ms),
            facts: inner.facts.values().cloned().collect(),
        };
        drop(inner);
        loaded_at(&mut self.seen(), &objects.after.seqs);
        Box::pin(async move { Ok(objects) })
    }

    fn agent_issue(
        &self,
        agent: temet_work_core::ids::AgentId,
    ) -> Call<'_, Result<Option<IssueId>, StoreError>> {
        let mut inner = self.inner();
        inner.agent_reads += 1;
        let issue = inner.objects.objects.iter().find_map(|(_, o)| match o {
            Object::Agent(a) if a.id == agent => a.issue.clone(),
            _ => None,
        });
        Box::pin(async move { Ok(issue) })
    }

    fn issue(&self, id: IssueId) -> Call<'_, Result<Loaded, StoreError>> {
        let objects = self
            .inner()
            .objects
            .objects
            .iter()
            .filter(|(k, o)| crate::contract::of_issue(k, o, &id))
            .map(|(k, o)| (k.clone(), o.clone()))
            .collect();
        Box::pin(async move {
            Ok(Loaded {
                objects,
                held_out: Default::default(),
                after: Default::default(),
            })
        })
    }

    fn runs(&self, issue: IssueId) -> Call<'_, Result<Vec<crate::contract::Happened>, StoreError>> {
        self.inner().runs_reads += 1;
        Box::pin(crate::contract::read_runs(self, issue))
    }

    fn prune(&self, keep: Retention) -> Call<'_, Result<Pruned, StoreError>> {
        let mut inner = self.inner();
        let gone_by = |at: Option<u64>, window: u64| {
            at.is_some_and(|at| at.saturating_add(window) <= keep.now_ms)
        };
        let done_long_ago: Vec<IssueId> = inner
            .objects
            .objects
            .iter()
            .filter_map(|(k, o)| match (k, o) {
                (ObjectKey::Issue(id), Object::Issue { issue, updated, .. })
                    if issue.stage == Stage::Done && gone_by(*updated, keep.agent_changes_ms) =>
                {
                    Some(id.clone())
                }
                _ => None,
            })
            .collect();
        let before = inner.events.len();
        inner.events.retain(|f| {
            !(matches!(f.event, Event::AgentChanged { .. })
                && matches!(&f.stream, Stream::Issue(id) if done_long_ago.contains(id)))
        });
        let agent_changes = (before - inner.events.len()) as u64;
        let writes: Vec<ObjectKey> = inner
            .objects
            .objects
            .iter()
            .filter(
                |(_, o)| matches!(o, Object::Write(w) if gone_by(w.finished_ms, keep.writes_ms)),
            )
            .map(|(k, _)| k.clone())
            .collect();
        for k in &writes {
            inner.objects.objects.remove(k);
        }
        let pruned = Pruned {
            agent_changes,
            writes: writes.len() as u64,
        };
        Box::pin(async move { Ok(pruned) })
    }

    fn ping(&self) -> Call<'_, Result<(), StoreError>> {
        self.inner().pings += 1;
        let store = self.clone();
        Box::pin(async move {
            Unhung(store).await;
            Ok(())
        })
    }

    fn commit(&self, batches: Vec<Batch>) -> Call<'_, Result<(), StoreError>> {
        self.inner().commits.push(batches.len());
        let store = self.clone();
        Box::pin(async move {
            Released(store.clone()).await;
            let checked = checked_claims(&batches, &store.held());
            let expected = expected(&batches, &store.seen());
            let followers = {
                let mut inner = store.inner();
                if let Some(why) = inner.fail.take() {
                    return Err(StoreError(why));
                }
                for on in written(&batches) {
                    if let Some(l) = inner.claims.get(&on)
                        && l.daemon != store.daemon
                    {
                        return Err(held_by_another(&on, &l.daemon));
                    }
                }
                for (on, epoch) in &checked {
                    let ours = inner
                        .claims
                        .get(on)
                        .is_some_and(|l| l.daemon == store.daemon && l.epoch == *epoch);
                    if !ours {
                        return Err(lost_claim(on, *epoch));
                    }
                }
                let behind: Vec<(Stream, u64, u64)> = expected
                    .iter()
                    .map(|(on, want)| {
                        let at = inner.seqs.get(on).copied().unwrap_or_default();
                        (on.clone(), at, *want)
                    })
                    .filter(|(_, at, want)| at != want)
                    .collect();
                if !behind.is_empty() {
                    return Err(stale(&behind));
                }
                if batches.iter().any(|b| !b.events.is_empty()) {
                    inner.xid += 1;
                }
                let xid = inner.xid;
                for batch in batches {
                    inner.objects.apply(&batch.changes);
                    for f in &batch.facts {
                        let at = (f.kind.clone(), f.key.clone());
                        if f.body.is_some() {
                            inner.facts.insert(at, f.clone());
                        } else {
                            inner.facts.remove(&at);
                        }
                    }
                    for (n, (at_ms, event)) in batch.events.iter().enumerate() {
                        let stream = batch.stream_of(n);
                        let seq = inner.seqs.entry(stream.clone()).or_default();
                        *seq += 1;
                        let seq = *seq;
                        inner.position += 1;
                        let position = inner.position;
                        inner.events.push(Followed {
                            cursor: Cursor { xid, position },
                            at_ms: *at_ms,
                            stream,
                            seq,
                            daemon: store.daemon.clone(),
                            event: event.clone(),
                        });
                    }
                }
                saw(
                    &mut store.seen(),
                    expected
                        .keys()
                        .map(|s| (s.clone(), inner.seqs.get(s).copied().unwrap_or_default())),
                );
                std::mem::take(&mut inner.following)
            };
            for w in followers {
                w.wake();
            }
            Ok(())
        })
    }

    fn recent_changes(
        &self,
        project: ProjectId,
        kind: temet_work_core::repository_change::Kind,
        limit: usize,
    ) -> Call<'_, Result<Vec<temet_work_core::repository_change::Change>, StoreError>> {
        Box::pin(async move {
            let mut inner = self.inner();
            inner.change_pages += 1;
            Ok(crate::history::recent_changes(
                inner.events.iter().map(|record| &record.event),
                &project,
                kind,
                limit,
            ))
        })
    }

    fn repository_changes(
        &self,
        project: ProjectId,
        after: Option<String>,
        kind: Option<temet_work_core::repository_change::Kind>,
    ) -> Call<'_, Result<temet_work_core::repository_change::Page, StoreError>> {
        Box::pin(async move {
            let mut inner = self.inner();
            inner.change_pages += 1;
            crate::history::repository_changes(
                inner.events.iter().map(|record| &record.event),
                &project,
                after.as_deref(),
                kind,
            )
        })
    }

    fn events_after(
        &self,
        after: Cursor,
        kinds: Vec<String>,
        limit: usize,
    ) -> Call<'_, Result<Page, StoreError>> {
        let page = page(&self.inner(), after, &kinds, limit);
        Box::pin(async move { Ok(page) })
    }

    fn follow(&self, after: Cursor, kinds: Vec<String>) -> Result<Box<dyn Follower>, StoreError> {
        let mut inner = self.inner();
        inner.next_subscriber += 1;
        let subscriber = inner.next_subscriber;
        inner.notice_subscribers.insert(subscriber, VecDeque::new());
        Ok(Box::new(FakeFollower {
            fake: self.clone(),
            cursor: after,
            kinds,
            subscriber,
        }))
    }

    fn notify_progress(&self, progress: Vec<CommandProgress>) -> Call<'_, Result<(), StoreError>> {
        let mut inner = self.inner();
        inner.progress_calls += 1;
        if inner.progress_failures > 0 {
            inner.progress_failures -= 1;
            return Box::pin(async { Err(StoreError("the clacks are down".into())) });
        }
        for queue in inner.notice_subscribers.values_mut() {
            if queue.len() <= 1024 {
                queue.push_back((self.daemon.clone(), progress.clone()));
            }
        }
        let wakes = std::mem::take(&mut inner.following);
        drop(inner);
        for wake in wakes {
            wake.wake();
        }
        Box::pin(async { Ok(()) })
    }

    fn claim(&self, on: Stream) -> Call<'_, Result<Option<Claim>, StoreError>> {
        let mut inner = self.inner();
        inner.claim_calls.0 += 1;
        let got = self.take(&mut inner, &on, None);
        Box::pin(async move { Ok(got) })
    }

    fn take_over(&self, seen: Claim) -> Call<'_, Result<Option<Claim>, StoreError>> {
        let got = self.take(&mut self.inner(), &seen.on, Some(&seen));
        Box::pin(async move { Ok(got) })
    }

    fn claims(&self) -> Call<'_, Result<Holders, StoreError>> {
        let inner = self.inner();
        let holders = Holders {
            now_ms: inner.now_ms,
            held: inner
                .claims
                .iter()
                .map(|(on, l)| Held {
                    daemon: l.daemon.clone(),
                    claim: Claim {
                        on: on.clone(),
                        epoch: l.epoch,
                        until_ms: l.until_ms,
                    },
                })
                .collect(),
        };
        Box::pin(async move { Ok(holders) })
    }

    fn claim_next(&self, projects: Vec<ProjectId>) -> Call<'_, Result<Option<Claim>, StoreError>> {
        let got = {
            let mut inner = self.inner();
            let mut ready: Vec<(u64, Stream)> = inner
                .objects
                .objects
                .iter()
                .filter_map(|(k, v)| match (k, v) {
                    (ObjectKey::Issue(id), Object::Issue { issue, .. })
                        if issue.stage == Stage::Ready && projects.contains(&id.project) =>
                    {
                        Some((issue.order, Stream::Issue(id.clone())))
                    }
                    _ => None,
                })
                .filter(|(_, s)| !inner.claims.contains_key(s))
                .collect();
            ready.sort();
            match ready.into_iter().next() {
                Some((_, on)) => self.take(&mut inner, &on, None),
                None => None,
            }
        };
        Box::pin(async move { Ok(got) })
    }

    fn renew(&self) -> Call<'_, Result<Vec<Claim>, StoreError>> {
        let kept = {
            let mut inner = self.inner();
            let until_ms = inner.now_ms + LEASE_MS;
            let mut held = self.held();
            let mut kept = Vec::new();
            held.retain(|on, epoch| match inner.claims.get_mut(on) {
                Some(l) if l.daemon == self.daemon && l.epoch == *epoch => {
                    l.until_ms = until_ms;
                    kept.push(Claim {
                        on: on.clone(),
                        epoch: *epoch,
                        until_ms,
                    });
                    true
                }
                _ => false,
            });
            kept
        };
        Box::pin(async move { Ok(kept) })
    }

    fn release(&self, streams: Vec<Stream>) -> Call<'_, Result<(), StoreError>> {
        let mut inner = self.inner();
        inner.claim_calls.1 += 1;
        let now = inner.now_ms;
        for on in streams {
            let epoch = self.held().remove(&on);
            if let Some(l) = inner.claims.get_mut(&on)
                && l.daemon == self.daemon
                && Some(l.epoch) == epoch
            {
                l.until_ms = l.until_ms.min(now);
            }
        }
        Box::pin(async { Ok(()) })
    }
}

/// A follower of the fake: it reads after its cursor, and waits for the next
/// commit when there is nothing.
struct FakeFollower {
    subscriber: u64,
    fake: Fake,
    cursor: Cursor,
    kinds: Vec<String>,
}

impl Drop for FakeFollower {
    fn drop(&mut self) {
        self.fake
            .inner()
            .notice_subscribers
            .remove(&self.subscriber);
    }
}

impl Follower for FakeFollower {
    fn next(&mut self) -> Call<'_, Result<Page, StoreError>> {
        Box::pin(async {
            loop {
                if let Update::Events(page) = self.next_update().await? {
                    return Ok(page);
                }
            }
        })
    }

    fn next_update(&mut self) -> Call<'_, Result<Update, StoreError>> {
        Box::pin(std::future::poll_fn(move |cx| {
            let mut inner = self.fake.inner();
            let notices = inner
                .notice_subscribers
                .get_mut(&self.subscriber)
                .expect("subscribed");
            if notices.len() > 1024 {
                return Poll::Ready(Err(StoreError("progress follower lagged".into())));
            }
            if let Some((origin, transitions)) = notices.pop_front() {
                return Poll::Ready(Ok(Update::Progress {
                    origin,
                    transitions,
                }));
            }
            let got = page(&inner, self.cursor, &self.kinds, 1_000);
            if got.events.is_empty() && got.unread.is_none() {
                if !inner
                    .following
                    .iter()
                    .any(|waker| waker.will_wake(cx.waker()))
                {
                    inner.following.push(cx.waker().clone());
                }
                return Poll::Pending;
            }
            self.cursor = got.next;
            Poll::Ready(Ok(Update::Events(got)))
        }))
    }
}

/// Ready once the fake does not hang.
struct Unhung(Fake);

impl Future for Unhung {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let mut inner = self.0.inner();
        if inner.hung {
            inner.pinging.push(cx.waker().clone());
            Poll::Pending
        } else {
            Poll::Ready(())
        }
    }
}

/// Ready once the fake is not held.
struct Released(Fake);

impl Future for Released {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let mut inner = self.0.inner();
        if inner.held {
            inner.waiting.push(cx.waker().clone());
            Poll::Pending
        } else {
            Poll::Ready(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Harness(Fake);

    impl crate::tests::Harness for Harness {
        fn empty(&mut self) -> Arc<dyn Store> {
            self.0 = Fake::default();
            Arc::new(self.0.clone())
        }
        fn again(&mut self) -> Arc<dyn Store> {
            Arc::new(self.0.clone())
        }
        fn fail_next(&mut self) {
            self.0.fail_next("the disk is full");
        }
        fn second(&mut self) -> Option<Arc<dyn Store>> {
            Some(Arc::new(self.0.daemon("lancre")))
        }
        fn expire(&mut self, on: &Stream) {
            self.0.expire(on);
        }
        fn write_unread(&mut self, on: &Stream, kind: &str) -> bool {
            self.0.write_unread(on, kind);
            true
        }
    }

    #[test]
    fn the_fake_keeps_the_contract() {
        assert_eq!(crate::tests::check(&mut Harness(Fake::default())), Ok(()));
    }

    #[test]
    fn the_fake_reads_an_issues_runs() {
        assert_eq!(crate::tests::runs(&mut Harness(Fake::default())), Ok(()));
    }

    #[test]
    fn the_fake_keeps_records_and_texts() {
        assert_eq!(crate::tests::records(&mut Harness(Fake::default())), Ok(()));
        assert_eq!(crate::tests::pruned(&mut Harness(Fake::default())), Ok(()));
    }

    #[test]
    fn the_fake_keeps_eval_cases() {
        assert_eq!(crate::tests::cases(&mut Harness(Fake::default())), Ok(()));
    }

    #[test]
    fn a_held_commit_waits_for_its_release() {
        let fake = Fake::default();
        fake.hold();
        let mut call = fake.commit(vec![Batch::default()]);
        let waker = Waker::noop();
        let mut cx = Context::from_waker(waker);
        assert!(call.as_mut().poll(&mut cx).is_pending());
        assert_eq!(fake.commits(), [1], "counted once called");
        fake.release();
        assert_eq!(call.as_mut().poll(&mut cx), Poll::Ready(Ok(())));
    }

    #[test]
    fn a_claim_lapses_on_the_fakes_clock_unless_renewed() {
        let a = Fake::default();
        let b = a.daemon("lancre");
        let on = Stream::Global;
        use temet_work_core::work::block_on as block;
        assert_eq!(
            block(a.claim(on.clone())).unwrap().map(|c| c.epoch),
            Some(1)
        );
        a.advance(LEASE_MS - 1);
        assert_eq!(block(a.renew()).unwrap().len(), 1, "renewed in time");
        a.advance(LEASE_MS - 1);
        assert_eq!(block(b.claim(on.clone())).unwrap(), None, "still a's");
        a.advance(2);
        assert_eq!(
            block(b.claim(on.clone())).unwrap(),
            None,
            "lapsed, not free"
        );
        let seen = block(b.claims()).unwrap().held[0].claim.clone();
        assert_eq!(block(b.take_over(seen)).unwrap().map(|c| c.epoch), Some(2));
        assert_eq!(block(a.renew()).unwrap(), [], "a lost it");
    }
}
