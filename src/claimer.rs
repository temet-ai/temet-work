//! The claims of a daemon that shares its store with other daemons. Every
//! turn of the writer's timer, the claimer renews what the daemon holds, takes
//! over a claim it has watched lapse for [`WATCH_LAPSE_MS`] on its own clock,
//! takes the global stream and its projects when no daemon holds them, and
//! takes its share of the open issues no daemon holds: as many as the open
//! issues divided among the daemons whose claims are live. What it holds then
//! goes to the loop ([`crate::daemon::Input::Claims`]), which decides only for
//! that. The loop pauses itself when no renewal has succeeded for
//! [`PAUSE_AFTER_MS`], measured on a clock that counts sleep ([`boot_ms`]).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use store::contract::Holders;
use temet_work_core::ids::{IssueId, ProjectId};
use temet_work_core::model::Stage;
use temet_work_core::{Claims, Stream, World};

/// How long after its last renewal that succeeded a daemon stops deciding:
/// before its claims lapse at 30 s, so it has stopped before another daemon
/// may take them over.
pub const PAUSE_AFTER_MS: u64 = 20_000;

/// How long a daemon watches a lapsed claim, unchanged, before it takes it
/// over: on its own clock, so a skew between the machines' clocks cannot cut
/// it short.
pub const WATCH_LAPSE_MS: u64 = 30_000;

/// Milliseconds on a clock that keeps counting while the machine sleeps, from
/// an arbitrary start: `CLOCK_BOOTTIME` on Linux, and on macOS
/// `CLOCK_MONOTONIC`, which counts sleep there. A daemon whose machine slept
/// past its claims' lapse pauses as soon as it wakes.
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
        let kept = self.store.renew().await.map_err(|e| e.to_string())?;
        self.renewed.store((self.clock)(), Ordering::SeqCst);
        // A claim another daemon took over is not among those renewed.
        self.held = kept.into_iter().map(|c| c.on).collect();
        let holders = self.store.claims().await.map_err(|e| e.to_string())?;
        self.take_over(&holders).await?;
        // A claim under this daemon's name that it does not hold, as one its
        // earlier process held before a restart, is its own to take again.
        let listed: BTreeSet<&Stream> = holders
            .held
            .iter()
            .filter(|h| h.daemon != self.daemon)
            .map(|h| &h.claim.on)
            .collect();
        let free = std::iter::once(Stream::Global)
            .chain(wants.projects.iter().cloned().map(Stream::Project))
            .filter(|on| !listed.contains(on) && !self.held.contains(on))
            .collect::<Vec<_>>();
        for on in free {
            self.claim(on).await?;
        }
        // The open issues shared out among the daemons whose claims are live.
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
                Stream::Global => {}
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
            6,
            "global, the project and four issues"
        );
    }

    #[test]
    fn a_claim_moves_only_after_it_has_stayed_lapsed_for_thirty_seconds() {
        let fake = Fake::default();
        let mut vimes = Claimer::new(Arc::new(fake.daemon("vimes")), clock);
        let mut carrot = Claimer::new(Arc::new(fake.daemon("carrot")), clock);
        block_on(vimes.turn(&wants(1))).unwrap();
        // Vimes stops renewing: its claims lapse on the store's clock.
        fake.advance(store::LEASE_MS + 1);
        let seen = block_on(carrot.turn(&wants(1))).unwrap();
        assert!(!seen.global, "a lapse just seen is watched, not taken");
        CLOCK.fetch_add(WATCH_LAPSE_MS - 1, Ordering::SeqCst);
        assert!(!block_on(carrot.turn(&wants(1))).unwrap().global);
        CLOCK.fetch_add(1, Ordering::SeqCst);
        let taken = block_on(carrot.turn(&wants(1))).unwrap();
        assert!(taken.global && taken.issues.len() == 1);
        // Vimes renews nothing now, and holds nothing.
        let after = block_on(vimes.turn(&wants(1))).unwrap();
        assert!(!after.global && after.issues.is_empty() && after.projects.is_empty());
    }

    #[test]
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
