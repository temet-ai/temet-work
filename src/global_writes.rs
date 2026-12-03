//! The mirror part on a daemon that may share its store with others. The
//! writes outside clients ask for are global rows, so only the daemon holding
//! the global claim carries them out; on any other the part reads for its
//! clients and sends no write. A daemon that gains the global claim, at start
//! or by taking it over, starts the part afresh, so every write asked for
//! before is one an earlier holder may have sent and is looked for before it
//! is sent again ([`mirror::Mirrors`]), and it sends nothing until
//! [`WRITE_TIMEOUT_MS`] after the latest of them was asked: the daemon that
//! asked has had its answer or given up by then. A lone daemon is the part
//! itself.

use temet_work_core::write::Progress;
use temet_work_core::{
    Answer, Command, Due, Effect, Fact, IssueText, Note, Outcome, Part, Stream, Wake, World,
};

/// How long after a write was asked for a daemon that took the global claim
/// over waits before it touches it: past any service's limit on one request
/// (GitHub's is 20 s), so the daemon that asked has had its answer.
pub const WRITE_TIMEOUT_MS: u64 = 60_000;

/// The mirror part, carrying writes out only under the global claim.
pub struct GlobalWrites {
    make: Box<dyn Fn() -> mirror::Mirrors + Send>,
    inner: mirror::Mirrors,
    wake: Option<Wake>,
    /// Whether the daemon held the global claim at the last call.
    held: bool,
    /// Until when it sends nothing, after it gained the claim.
    quiet_until: u64,
}

impl GlobalWrites {
    /// The part `make` makes, made again each time the daemon gains the
    /// global claim.
    pub fn new(make: impl Fn() -> mirror::Mirrors + Send + 'static) -> Self {
        Self {
            inner: make(),
            make: Box::new(make),
            wake: None,
            held: false,
            quiet_until: 0,
        }
    }
}

impl Part for GlobalWrites {
    fn id(&self) -> &'static str {
        self.inner.id()
    }

    fn due(&mut self, world: &World, now_ms: u64) -> Due {
        if !world.decides(&Stream::Global) {
            self.held = false;
            return Due::nothing();
        }
        if !self.held {
            self.held = true;
            if world.claims.is_some() {
                self.inner = (self.make)();
                if let Some(wake) = &self.wake {
                    self.inner.wake_with(wake.clone());
                }
                self.quiet_until = world
                    .writes
                    .values()
                    .filter(|w| w.progress == Progress::Pending)
                    .map(|w| w.asked_ms.saturating_add(WRITE_TIMEOUT_MS))
                    .max()
                    .unwrap_or(0);
            }
        }
        if now_ms < self.quiet_until {
            return Due {
                next_ms: Some(self.quiet_until),
                ..Due::nothing()
            };
        }
        self.inner.due(world, now_ms)
    }

    fn settled(&mut self, note: Note, world: &World, now_ms: u64) -> Outcome {
        self.inner.settled(note, world, now_ms)
    }

    fn problem(&self) -> Option<String> {
        self.inner.problem()
    }

    fn wake_with(&mut self, wake: Wake) {
        self.wake = Some(wake.clone());
        self.inner.wake_with(wake);
    }

    fn choices(&self) -> Vec<temet_work_core::settings::Choice> {
        self.inner.choices()
    }

    fn carry_out(&mut self, effect: &Effect, world: &World, now_ms: u64) -> Outcome {
        self.inner.carry_out(effect, world, now_ms)
    }

    fn issue_text(
        &self,
        world: &World,
        issue: &temet_work_core::ids::IssueId,
    ) -> Option<Result<IssueText, String>> {
        self.inner.issue_text(world, issue)
    }

    fn read(&mut self, world: &World, command: &Command) -> Option<Result<Answer, String>> {
        self.inner.read(world, command)
    }

    fn kept(&mut self) -> Vec<Fact> {
        self.inner.kept()
    }

    fn seed(&mut self, facts: &[Fact]) {
        self.inner.seed(facts);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use mirror::fake::FakeMirror;
    use mirror::{Mirror, Write};
    use temet_work_core::work::block_on;
    use temet_work_core::{Claims, Event};

    use super::*;

    const REPO: &str = "ankh-morpork/watch";

    fn kettle() -> Write {
        Write::Issue {
            title: "The Watch needs a new kettle".into(),
            body: "Nobby broke it.".into(),
            labels: vec!["area: watch".into()],
            milestone: Some(3),
        }
    }

    /// Calls the part at `now_ms`, runs its work in place and applies what
    /// it brings back; the events.
    fn round(part: &mut GlobalWrites, world: &mut World, now_ms: u64) -> Vec<Event> {
        let due = part.due(world, now_ms);
        let mut events = due.events;
        for work in due.work {
            if let Outcome::Done { events: more, .. } = part.settled(work.wait(), world, now_ms) {
                events.extend(more);
            }
        }
        for e in &events {
            world.apply_at(now_ms, e);
        }
        events
    }

    /// Carrot, which takes the global claim over from vimes after vimes
    /// asked for a write and lapsed, sends nothing for it until the write
    /// timeout has passed, then looks for it before it makes it, once.
    #[test]
    fn a_daemon_taking_the_global_claim_over_leaves_the_last_holders_write_until_the_timeout() {
        let fake = Arc::new(FakeMirror::default());
        let service = Arc::clone(&fake);
        let mut part = GlobalWrites::new(move || {
            let mut m = mirror::Mirrors::default();
            m.add(service.clone());
            m
        });
        let holding = |global| Claims {
            daemon: "carrot".into(),
            global,
            ..Claims::default()
        };
        let mut world = World {
            claims: Some(holding(false)),
            ..World::default()
        };
        let asked = Command::Write {
            repo: REPO.into(),
            id: "omit-9".into(),
            write: kettle(),
        };
        for e in world.events(None, &asked).expect("asked") {
            world.apply_at(1_000, &e);
        }
        assert_eq!(round(&mut part, &mut world, 2_000), [], "vimes holds it");
        world.claims = Some(holding(true));
        let due = part.due(&world, 40_000);
        assert!(due.work.is_empty() && due.events.is_empty());
        assert_eq!(due.next_ms, Some(1_000 + WRITE_TIMEOUT_MS));
        assert!(fake.made().is_empty(), "nothing sent before the timeout");
        // Vimes's last try reached the service after all.
        block_on(fake.write(REPO, &kettle())).expect("made");
        let events = round(&mut part, &mut world, 1_000 + WRITE_TIMEOUT_MS);
        assert!(
            matches!(&events[..], [Event::WriteDone { .. }]),
            "{events:?}"
        );
        assert_eq!(fake.made().len(), 1, "found, and not made again");
    }

    /// A lone daemon's writes go out as the part makes them.
    #[test]
    fn a_lone_daemon_sends_a_write_at_once() {
        let fake = Arc::new(FakeMirror::default());
        let service = Arc::clone(&fake);
        let mut part = GlobalWrites::new(move || {
            let mut m = mirror::Mirrors::default();
            m.add(service.clone());
            m
        });
        let mut world = World::default();
        let asked = Command::Write {
            repo: REPO.into(),
            id: "omit-10".into(),
            write: kettle(),
        };
        round(&mut part, &mut world, 500);
        for e in world.events(None, &asked).expect("asked") {
            world.apply_at(1_000, &e);
        }
        let events = round(&mut part, &mut world, 1_000);
        assert!(
            matches!(&events[..], [Event::WriteDone { .. }]),
            "{events:?}"
        );
        assert_eq!(fake.made().len(), 1);
    }
}
