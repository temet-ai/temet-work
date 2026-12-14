//! The claims of a daemon that shares its store with other daemons: each turn it
//! renews what it holds once [`RENEW_AFTER_MS`] have passed, takes over lapsed claims,
//! the free global stream, its own origin stream and its share of open issues, and sends what it holds to the loop.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use store::contract::Holders;
use temet_work_core::ids::{IssueId, ProjectId};
use temet_work_core::model::Stage;
use temet_work_core::{Claims, Stream, World};

/// How long, in milliseconds, after its last renewal that succeeded a daemon stops
/// deciding, before its claims lapse.
pub const PAUSE_AFTER_MS: u64 = 45_000;

/// How long, in milliseconds, after its last renewal that succeeded the claimer renews
/// again, on the writer's next turn.
pub const RENEW_AFTER_MS: u64 = 25_000;

/// How long, in milliseconds on its own clock, a daemon watches a lapsed claim,
/// unchanged, before it takes it over.
pub const WATCH_LAPSE_MS: u64 = 30_000;

/// Milliseconds on a clock that keeps counting while the machine sleeps, from an
/// arbitrary start: `CLOCK_BOOTTIME` on Linux and `CLOCK_MONOTONIC` on macOS.
pub fn boot_ms() -> u64 {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let id = rustix::time::ClockId::Boottime;
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    let id = rustix::time::ClockId::Monotonic;
    let t = rustix::time::clock_gettime(id);
    u64::try_from(t.tv_sec)
        .unwrap_or(0)
        .saturating_mul(1000)
        .saturating_add(u64::try_from(t.tv_nsec).unwrap_or(0) / 1_000_000)
}

/// What the loop knows the daemon could claim: its projects, and their open
/// issues, in the tracker's order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Wants {
    /// The projects.
    pub projects: Vec<ProjectId>,
    /// The issues that are not done.
    pub open: Vec<IssueId>,
}

impl Wants {
    /// What `world` holds.
    pub fn of(world: &World) -> Self {
        let mut open: Vec<(u64, IssueId)> = world
            .issues
            .values()
            .filter(|i| i.stage != Stage::Done)
            .map(|i| (i.order, i.id.clone()))
            .collect();
        open.sort();
        Self {
            projects: world.projects.keys().cloned().collect(),
            open: open.into_iter().map(|(_, id)| id).collect(),
        }
    }
}

/// The claimer: the store, the daemon's name, and what it watches.
pub struct Claimer {
    store: Arc<dyn store::Store>,
    daemon: String,
    clock: fn() -> u64,
    renewed: Arc<AtomicU64>,
    held: BTreeSet<Stream>,
    /// Each lapsed claim of another daemon, as first seen unchanged: its
    /// epoch and lapse, and when it was first seen so on [`Claimer::clock`].
    watching: BTreeMap<Stream, (u64, u64, u64)>,
}

impl Claimer {
    /// A claimer on `store`, reading `clock` ([`boot_ms`] outside tests).
    pub fn new(store: Arc<dyn store::Store>, clock: fn() -> u64) -> Self {
        Self {
            daemon: store.daemon(),
            store,
            clock,
            renewed: Arc::new(AtomicU64::new(clock())),
            held: BTreeSet::new(),
            watching: BTreeMap::new(),
        }
    }

    /// When the last renewal that succeeded returned, on the claimer's clock.
    pub fn renewed(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.renewed)
    }

    /// The claimer's clock.
    pub fn clock(&self) -> fn() -> u64 {
        self.clock
    }

    /// One turn: renews, takes over what has lapsed long enough, takes what
    /// is free, and gives what the daemon holds now. Nothing waits on another
    /// daemon: a claim another statement holds is passed over.
    pub async fn turn(&mut self, wants: &Wants) -> Result<Claims, String> {
        self.renew().await?;
        self.take(wants).await
    }

    /// One turn of the writer's timer: [`Claimer::turn`], with the renewal only
    /// once [`RENEW_AFTER_MS`] have passed since the last that succeeded.
    pub async fn turn_when_due(&mut self, wants: &Wants) -> Result<Claims, String> {
        let since = (self.clock)().saturating_sub(self.renewed.load(Ordering::SeqCst));
        if since >= RENEW_AFTER_MS {
            self.renew().await?;
        }
        self.take(wants).await
    }

    /// Renews what the daemon holds; it holds what was renewed.
    async fn renew(&mut self) -> Result<(), String> {
        let kept = self.store.renew().await.map_err(|e| e.to_string())?;
        self.renewed.store((self.clock)(), Ordering::SeqCst);
        self.held = kept.into_iter().map(|c| c.on).collect();
        Ok(())
    }

    /// Takes over what has lapsed long enough, takes what is free, and gives
    /// what the daemon holds now.
    async fn take(&mut self, wants: &Wants) -> Result<Claims, String> {
        let holders = self.store.claims().await.map_err(|e| e.to_string())?;
        self.take_over(&holders).await?;
        let listed: BTreeSet<&Stream> = holders
            .held
            .iter()
            .filter(|h| h.daemon != self.daemon)
            .map(|h| &h.claim.on)
            .collect();
        let free = [Stream::Global, Stream::Origin(self.daemon.clone())]
            .into_iter()
            .chain(wants.projects.iter().cloned().map(Stream::Project))
            .filter(|on| !listed.contains(on) && !self.held.contains(on))
            .collect::<Vec<_>>();
        for on in free {
            self.claim(on).await?;
        }
        let mut live: BTreeSet<&str> = holders
            .held
            .iter()
            .filter(|h| h.claim.until_ms > holders.now_ms)
            .map(|h| h.daemon.as_str())
            .collect();
        live.insert(&self.daemon);
        let share = wants.open.len().div_ceil(live.len());
        let mut mine = wants
            .open
            .iter()
            .filter(|i| self.held.contains(&Stream::Issue((*i).clone())))
            .count();
        for id in &wants.open {
            if mine >= share {
                break;
            }
            let on = Stream::Issue(id.clone());
            if listed.contains(&on) || self.held.contains(&on) {
                continue;
            }
            if self.claim(on).await? {
                mine += 1;
            }
        }
        Ok(self.claims(&holders))
    }

    /// Takes `on` when it is free: whether the daemon holds it now.
    async fn claim(&mut self, on: Stream) -> Result<bool, String> {
        match self.store.claim(on.clone()).await {
            Ok(Some(_)) => {
                self.held.insert(on);
                Ok(true)
            }
            Ok(None) => Ok(false),
            Err(e) => Err(e.to_string()),
        }
    }

    /// Takes over each claim of another daemon that has stayed lapsed and
    /// unchanged for [`WATCH_LAPSE_MS`] on this daemon's clock.
    async fn take_over(&mut self, holders: &Holders) -> Result<(), String> {
        let now = (self.clock)();
        let mut watching = BTreeMap::new();
        for h in &holders.held {
            if h.daemon == self.daemon || h.claim.until_ms > holders.now_ms {
                continue;
            }
            let on = &h.claim.on;
            if matches!(on, Stream::Origin(_)) {
                continue;
            }
            let first = match self.watching.get(on) {
                Some((epoch, until, at))
                    if *epoch == h.claim.epoch && *until == h.claim.until_ms =>
                {
                    *at
                }
                _ => now,
            };
            if now.saturating_sub(first) < WATCH_LAPSE_MS {
                watching.insert(on.clone(), (h.claim.epoch, h.claim.until_ms, first));
                continue;
            }
            if let Some(c) = self
                .store
                .take_over(h.claim.clone())
                .await
                .map_err(|e| e.to_string())?
            {
                eprintln!(
                    "temet-workd: took over {} from {}, whose claim lapsed and stayed so for {} s",
                    c.on,
                    h.daemon,
                    WATCH_LAPSE_MS / 1000
                );
                self.held.insert(c.on);
            }
        }
        self.watching = watching;
        Ok(())
    }

    /// What the daemon holds, and who holds the rest of what `holders` lists.
    fn claims(&self, holders: &Holders) -> Claims {
        let mut out = Claims {
            daemon: self.daemon.clone(),
            global: self.held.contains(&Stream::Global),
            origin: self.held.contains(&Stream::Origin(self.daemon.clone())),
            ..Claims::default()
        };
        for on in &self.held {
            match on {
                Stream::Project(p) => {
                    out.projects.insert(p.clone());
                }
                Stream::Issue(i) => {
                    out.issues.insert(i.clone());
                }
                Stream::Global | Stream::Origin(_) => {}
            }
        }
        out.others = holders
            .held
            .iter()
            .filter(|h| h.daemon != self.daemon && !self.held.contains(&h.claim.on))
            .map(|h| (h.claim.on.clone(), h.daemon.clone()))
            .collect();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU64;
    use store::Fake;
    use temet_work_core::work::block_on;

    static CLOCK: AtomicU64 = AtomicU64::new(1_000_000);

    fn clock() -> u64 {
        CLOCK.load(Ordering::SeqCst)
    }

    fn wants(n: u64) -> Wants {
        Wants {
            projects: vec![ProjectId::new("watch")],
            open: (1..=n)
                .map(|k| IssueId::new("watch", k.to_string()))
                .collect(),
        }
    }

    #[test]
    fn claims_are_shared_renewed_moved_after_a_lapse_and_taken_back_on_a_restart() {
        cases![
            two_daemons_share_the_open_issues_and_the_first_takes_what_is_free,
            a_claim_moves_only_after_it_has_stayed_lapsed_for_thirty_seconds,
            turns_renew_the_claims_only_once_renew_after_has_passed_and_still_take_new_ones,
            a_daemon_started_again_under_its_name_takes_its_claims_back_at_once,
        ];
    }

    fn two_daemons_share_the_open_issues_and_the_first_takes_what_is_free() {
        let fake = Fake::default();
        let mut vimes = Claimer::new(Arc::new(fake.daemon("vimes")), clock);
        let mut carrot = Claimer::new(Arc::new(fake.daemon("carrot")), clock);
        let first = block_on(vimes.turn(&wants(4))).unwrap();
        assert!(first.global, "the first daemon takes the global stream");
        assert_eq!(first.projects.len(), 1);
        assert_eq!(first.issues.len(), 4, "alone, it takes every open issue");
        let second = block_on(carrot.turn(&wants(6))).unwrap();
        assert!(!second.global);
        assert_eq!(
            second.issues.len(),
            2,
            "two new issues, and a share of three that vimes's four already pass"
        );
        assert_eq!(
            second.others.len(),
            7,
            "global, the project, four issues and the origin of vimes"
        );
    }

    fn a_claim_moves_only_after_it_has_stayed_lapsed_for_thirty_seconds() {
        let fake = Fake::default();
        let mut vimes = Claimer::new(Arc::new(fake.daemon("vimes")), clock);
        let mut carrot = Claimer::new(Arc::new(fake.daemon("carrot")), clock);
        block_on(vimes.turn(&wants(1))).unwrap();
        fake.advance(store::LEASE_MS + 1);
        let seen = block_on(carrot.turn(&wants(1))).unwrap();
        assert!(!seen.global, "a lapse just seen is watched, not taken");
        CLOCK.fetch_add(WATCH_LAPSE_MS - 1, Ordering::SeqCst);
        assert!(!block_on(carrot.turn(&wants(1))).unwrap().global);
        CLOCK.fetch_add(1, Ordering::SeqCst);
        let taken = block_on(carrot.turn(&wants(1))).unwrap();
        assert!(taken.global && taken.issues.len() == 1);
        let after = block_on(vimes.turn(&wants(1))).unwrap();
        assert!(!after.global && after.issues.is_empty() && after.projects.is_empty());
    }

    fn turns_renew_the_claims_only_once_renew_after_has_passed_and_still_take_new_ones() {
        let fake = Fake::default();
        let store = fake.daemon("vimes");
        let mut vimes = Claimer::new(Arc::new(store.clone()), clock);
        let first = block_on(vimes.turn(&wants(1))).unwrap();
        let until = |s: &store::Fake| {
            block_on(store::Store::claims(s))
                .unwrap()
                .held
                .iter()
                .find(|h| h.claim.on == Stream::Global)
                .map(|h| h.claim.until_ms)
        };
        let renewed = until(&store);
        for _ in 0..2 {
            CLOCK.fetch_add(10_000, Ordering::SeqCst);
            fake.advance(10_000);
            let held = block_on(vimes.turn_when_due(&wants(2))).unwrap();
            assert!(held.global && held.issues.len() == 2, "{held:?}");
            assert_eq!(until(&store), renewed, "renewed before it was due");
        }
        CLOCK.fetch_add(10_000, Ordering::SeqCst);
        fake.advance(10_000);
        block_on(vimes.turn_when_due(&wants(2))).unwrap();
        assert!(until(&store) > renewed, "not renewed once due");
        assert!(first.global);
        const { assert!(RENEW_AFTER_MS + 10_000 < PAUSE_AFTER_MS) };
        const { assert!(PAUSE_AFTER_MS < store::LEASE_MS) };
    }

    fn a_daemon_started_again_under_its_name_takes_its_claims_back_at_once() {
        let fake = Fake::default();
        let mut vimes = Claimer::new(Arc::new(fake.daemon("vimes")), clock);
        let held = block_on(vimes.turn(&wants(2))).unwrap();
        let mut again = Claimer::new(Arc::new(fake.daemon("vimes")), clock);
        let back = block_on(again.turn(&wants(2))).unwrap();
        assert!(back.global && back.others.is_empty());
        assert_eq!((back.projects, back.issues), (held.projects, held.issues));
    }
}
