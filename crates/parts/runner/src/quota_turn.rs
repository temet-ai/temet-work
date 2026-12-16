//! Whether an account's recovery turn still runs: a runner reports a status only when it
//! changes, so the part reads the terminal of a turn that has been working for
//! [`RUNS_MS`] and reports [`Event::QuotaTurnRan`] when it is still in that turn.

use std::sync::Arc;

use temet_work_world::ids::AgentId;
use temet_work_world::quota::RUNS_MS;
use temet_work_world::{Event, Outcome, Work, World};

use crate::{
    Called, Feed, Next, RunnerError, Runners, Seen, Status, TerminalId, Update, retry_delay,
};

/// How long after a read that did not find the turn working the next waits, doubling
/// after each in a row up to thirty minutes.
pub(super) const READ_AGAIN_MS: u64 = 60_000;

/// The turn a terminal last reported working on.
pub(super) struct Watch {
    runner: usize,
    terminal: TerminalId,
    /// The turns the terminal had finished when this one began.
    finished: u64,
    /// When it was first reported working, or since when its runner's feed has been whole.
    since_ms: u64,
    /// The reads in a row that did not find it working, and when the last came back.
    failed: u32,
    failed_ms: u64,
    /// The number of the running read. The answer of any other read is dropped.
    reading: Option<u64>,
}

impl Watch {
    /// Starts its clock again and drops the read that is running, whose answer may be
    /// from before an end the feed did not report.
    fn restart(&mut self, now_ms: u64) {
        self.since_ms = now_ms;
        self.reading = None;
    }
}

/// Whether a runner's updates are coming in.
fn whole(feed: &dyn Feed) -> bool {
    feed.following() && feed.problem().is_none()
}

impl Runners {
    /// Starts the clocks of runner `i`'s turns again, as when it lists its terminals in
    /// full after a break in its updates.
    pub(super) fn restart_turns(&mut self, i: usize, now_ms: u64) {
        for w in self.working.values_mut().filter(|w| w.runner == i) {
            w.restart(now_ms);
        }
    }

    /// Takes in one update of `agent`'s terminal on runner `i`: a turn starts its clock
    /// when it is first reported working, and any other status drops it.
    pub(super) fn watch_turn(&mut self, i: usize, agent: &str, u: &Update, now_ms: u64) {
        let (Status::Working, Some(finished)) = (&u.status, u.turns) else {
            self.working.remove(agent);
            return;
        };
        if self
            .working
            .get(agent)
            .is_some_and(|w| (w.runner, &w.terminal, w.finished) == (i, &u.terminal, finished))
        {
            return;
        }
        self.working.insert(
            agent.to_string(),
            Watch {
                runner: i,
                terminal: u.terminal.clone(),
                finished,
                since_ms: now_ms,
                failed: 0,
                failed_ms: 0,
                reading: None,
            },
        );
    }

    /// Starts the read of each recovery turn that has been working for [`RUNS_MS`], and
    /// notes in `next` when the next one is due.
    pub(super) fn read_quota_turns(
        &mut self,
        world: &World,
        now_ms: u64,
        next: &mut Next,
    ) -> Vec<Work> {
        let mut work = Vec::new();
        for (agent, w) in &mut self.working {
            let adapter = &self.adapters[w.runner];
            if !whole(adapter.feed.as_ref()) {
                w.restart(now_ms);
            }
            let id = AgentId::new(agent.clone());
            if w.reading.is_some()
                || !world.quota_recovering(&id)
                || !world.looks_after(&id)
                || world.launch_pending(&id)
            {
                continue;
            }
            let mut at = w.since_ms.saturating_add(RUNS_MS);
            if w.failed > 0 {
                let again = retry_delay(READ_AGAIN_MS, w.failed);
                at = at.max(w.failed_ms.saturating_add(again));
            }
            if now_ms < at {
                next.at(at);
                continue;
            }
            self.serial += 1;
            let read = self.serial;
            w.reading = Some(read);
            let held = Arc::clone(&adapter.runner);
            let (agent, terminal) = (agent.clone(), w.terminal.clone());
            let lost = agent.clone();
            work.push(Work::blocking_or(
                move || Called::QuotaTurn {
                    agent,
                    read,
                    result: held.status(&terminal),
                },
                move |why| Called::QuotaTurn {
                    agent: lost,
                    read,
                    result: Err(crate::panicked(why)),
                },
            ));
        }
        work
    }

    /// Takes in what a read found. Only the running read of a turn still working, with
    /// the runner's updates coming in and none waiting, opens the account.
    pub(super) fn quota_turn_read(
        &mut self,
        world: &World,
        agent: String,
        read: u64,
        result: Result<Seen, RunnerError>,
        now_ms: u64,
    ) -> Outcome {
        let Some(w) = self
            .working
            .get_mut(&agent)
            .filter(|w| w.reading == Some(read))
        else {
            return Outcome::done();
        };
        w.reading = None;
        let feed = self.adapters[w.runner].feed.as_ref();
        if !whole(feed) {
            w.restart(now_ms);
            return Outcome::done();
        }
        let still = Seen {
            status: Status::Working,
            turns: Some(w.finished),
        };
        if result != Ok(still) || feed.latest(&w.terminal).is_some() {
            w.failed = w.failed.saturating_add(1);
            w.failed_ms = now_ms;
            return Outcome::done();
        }
        let id = AgentId::new(agent);
        if !world.quota_recovering(&id) || !world.looks_after(&id) {
            return Outcome::done();
        }
        Outcome::Done {
            events: vec![Event::QuotaTurnRan { agent: id }],
            effects: Vec::new(),
        }
    }
}
