//! The part on a daemon that may share its store with others: only the daemon
//! holding the global claim sends the writes clients ask for, and it looks for
//! each one an earlier holder may have sent before sending it ([`Mirrors`]).

use temet_work_core::settings::Scope;
use temet_work_core::write::Progress;
use temet_work_core::{
    Answer, Command, Due, Effect, Fact, IssueText, Note, Outcome, Part, Stream, Wake, World,
};

use crate::Mirrors;

/// How long after a write was asked for a daemon that took the global claim
/// over waits before it touches it.
pub const WRITE_TIMEOUT_MS: u64 = 60_000;

/// The mirror part, carrying writes out only under the global claim.
pub struct GlobalWrites {
    make: Box<dyn Fn() -> Mirrors + Send>,
    inner: Mirrors,
    wake: Option<Wake>,
    /// When the daemon gained the global claim it holds, at the first call
    /// that saw it; None while it does not hold it.
    gained_ms: Option<u64>,
    /// The channels the part last followed for a daemon without the claim.
    followed: Vec<String>,
}

impl GlobalWrites {
    /// The part `make` makes, made again each time the daemon gains the
    /// global claim.
    pub fn new(make: impl Fn() -> Mirrors + Send + 'static) -> Self {
        Self {
            inner: make(),
            make: Box::new(make),
            wake: None,
            gained_ms: None,
            followed: Vec::new(),
        }
    }

    /// Until when a daemon that gained the claim at `gained` sends nothing:
    /// the write timeout after the latest pending write asked before it.
    fn quiet_until(world: &World, gained: u64) -> u64 {
        world
            .writes
            .values()
            .filter(|w| w.progress == Progress::Pending)
            .filter_map(|w| {
                w.dispatched_ms
                    .or_else(|| w.creation.is_none().then_some(w.asked_ms))
            })
            .filter(|at| *at < gained)
            .map(|at| at.saturating_add(WRITE_TIMEOUT_MS))
            .max()
            .unwrap_or(0)
    }

    /// The webhook channels the part follows for `world`'s projects, as text.
    fn channels(world: &World) -> Vec<String> {
        world
            .projects
            .values()
            .filter(|p| !p.leaving)
            .map(|p| {
                let url = world
                    .text_at(&Scope::Project(p.id.clone()), None, "webhook_channel")
                    .unwrap_or_default();
                format!("{} {} {} {} {url}", p.tracker, p.name, p.code_host, p.repo)
            })
            .collect()
    }
}

impl Part for GlobalWrites {
    fn id(&self) -> &'static str {
        self.inner.id()
    }

    fn due(&mut self, world: &World, now_ms: u64) -> Due {
        let Some(claims) = &world.claims else {
            return self.inner.due(world, now_ms);
        };
        self.inner.now_ms = now_ms;
        if !claims.global {
            self.gained_ms = None;
            let channels = Self::channels(world);
            if channels != self.followed {
                self.followed = channels;
                let mut bare = world.clone();
                bare.writes.clear();
                self.inner.due(&bare, now_ms);
            }
            return Due::nothing();
        }
        let gained = match self.gained_ms {
            Some(at) => at,
            None => {
                self.gained_ms = Some(now_ms);
                self.followed.clear();
                let mut next = (self.make)();
                next.listings = std::mem::take(&mut self.inner.listings);
                next.observations = self.inner.observations.clone();
                next.read_sequence = self.inner.read_sequence;
                self.inner = next;
                if let Some(wake) = &self.wake {
                    self.inner.wake_with(wake.clone());
                }
                now_ms
            }
        };
        if !world.decides(&Stream::Global) {
            return Due::nothing();
        }
        let quiet_until = Self::quiet_until(world, gained);
        if now_ms < quiet_until {
            return Due {
                next_ms: Some(quiet_until),
                ..Due::nothing()
            };
        }
        self.inner.due(world, now_ms)
    }

    fn settled(&mut self, note: Note, world: &World, now_ms: u64) -> Outcome {
        if !world.writes(&Stream::Global) {
            return Outcome::done();
        }
        self.inner.settled(note, world, now_ms)
    }

    fn reloaded(&mut self, before: &World, restored: &World) {
        self.inner.reloaded(before, restored);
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

    fn listing_source(
        &mut self,
        world: &World,
        project: &temet_work_core::ids::ProjectId,
        rows: bool,
    ) -> Option<Result<temet_work_core::list::Source, String>> {
        self.inner.listing_source(world, project, rows)
    }

    fn mirror_repo(&self, repo: &str) -> Option<String> {
        self.inner.mirror_repo(repo)
    }

    fn mirror_mark(
        &self,
        world: &World,
        repo: &str,
        object: temet_work_core::version::MirrorObject,
    ) -> Option<(String, Option<String>)> {
        self.inner.mirror_mark(world, repo, object)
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
    use temet_work_core::Commands as _;

    use std::sync::Arc;

    use crate::fake::FakeMirror;
    use crate::{Mirror, Write, WriteContext};
    use temet_work_core::ids::ProjectId;
    use temet_work_core::settings::{Scope, Value};
    use temet_work_core::work::block_on;
    use temet_work_core::write::{ImageContent, Written};
    use temet_work_core::{Claims, Event};

    use super::*;

    const REPO: &str = "ankh-morpork/watch";

    fn kettle() -> Write {
        Write::Issue {
            depends_on: Vec::new(),
            workflow: None,
            milestone_name: None,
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
        for e in &events {
            world.apply_at(now_ms, e);
        }
        let reported = events.len();
        for work in due.work {
            if let Outcome::Done { events: more, .. } = part.settled(work.wait(), world, now_ms) {
                events.extend(more);
            }
        }
        for e in &events[reported..] {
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
            let mut m = Mirrors::default();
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
            guard: Default::default(),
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
        block_on(fake.write(
            REPO,
            &kettle(),
            &WriteContext {
                id: "omit-9".into(),
                image_branch: None,
            },
        ))
        .expect("made");
        let events = round(&mut part, &mut world, 1_000 + WRITE_TIMEOUT_MS);
        assert!(
            matches!(&events[..], [Event::WriteDone { .. }]),
            "{events:?}"
        );
        assert_eq!(fake.made().len(), 1, "found, and not made again");

        world.claims = Some(holding(false));
        world.apply_at(
            100_000,
            &Event::ProjectAdded {
                project: ProjectId::new("watch"),
                tracker: "fake".into(),
                name: REPO.into(),
                code_host: Some("fake".into()),
                repo: Some(REPO.into()),
            },
        );
        world.apply_at(
            100_000,
            &Event::SettingSet {
                scope: Scope::Project(ProjectId::new("watch")),
                role: None,
                key: "image_branch".into(),
                value: Value::Text("assets/images".into()),
                by: "person".into(),
            },
        );
        let img = Write::Image {
            content: ImageContent::new("AQID"),
            extension: "png".into(),
            alt: Some("boots".into()),
        };
        let asked_img = Command::Write {
            guard: Default::default(),
            repo: REPO.into(),
            id: "omit-img-1".into(),
            write: img.clone(),
        };
        for e in world.events(None, &asked_img).expect("asked image") {
            world.apply_at(101_000, &e);
        }
        world.apply_at(
            102_000,
            &Event::SettingSet {
                scope: Scope::Project(ProjectId::new("watch")),
                role: None,
                key: "image_branch".into(),
                value: Value::Text("later/images".into()),
                by: "person".into(),
            },
        );
        assert_eq!(
            round(&mut part, &mut world, 103_000),
            [],
            "follower sends nothing"
        );
        world.claims = Some(holding(true));
        let due = part.due(&world, 120_000);
        assert!(due.work.is_empty() && due.events.is_empty());
        assert_eq!(due.next_ms, Some(101_000 + WRITE_TIMEOUT_MS));
        let orig_ctx = WriteContext {
            id: "omit-img-1".into(),
            image_branch: Some("assets/images".into()),
        };
        block_on(fake.write(REPO, &img, &orig_ctx)).expect("old holder uploaded");
        let made_before = fake.made().len();
        let finds_before = fake.finds();
        let events = round(&mut part, &mut world, 101_000 + WRITE_TIMEOUT_MS);
        assert!(
            matches!(
                &events[..],
                [Event::WriteDone {
                    id,
                    done: Written::Image { branch, .. },
                    ..
                }] if id == "omit-img-1" && branch == "assets/images"
            ),
            "{events:?}"
        );
        assert_eq!(fake.made().len(), made_before, "found, not uploaded again");
        assert_eq!(fake.finds(), finds_before + 1, "one recovery lookup");
        assert_eq!(
            fake.contexts().last().map(|(_, c)| c),
            Some(&orig_ctx),
            "takeover kept the original snapshotted branch"
        );
        let idle = part.due(&world, 101_000 + WRITE_TIMEOUT_MS + 1_000);
        assert!(idle.work.is_empty() && idle.events.is_empty());
        assert_eq!(fake.made().len(), made_before);
        assert_eq!(fake.finds(), finds_before + 1);
        split_creation();
    }

    fn split_creation() {
        use temet_work_core::Host;
        use temet_work_core::ids::IssueId;
        let fake = Arc::new(FakeMirror::default());
        let holder = || {
            let service = fake.clone();
            GlobalWrites::new(move || {
                let mut m = Mirrors::default();
                m.add(service.clone());
                m
            })
        };
        let project = ProjectId::new("watch");
        let issue = IssueId::new("watch", "1");
        let mut w = World {
            claims: Some(Claims {
                global: true,
                daemon: "vimes".into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        w.apply(&Event::ProjectAdded {
            project: project.clone(),
            tracker: "fake".into(),
            name: REPO.into(),
            code_host: None,
            repo: None,
        });
        let write:Write=serde_json::from_value(serde_json::json!({
          "kind":"issue","title":"fix: the boots leak","depends_on":[7,7],"workflow":{"runs":false,"until":"plan-review"},
          "body":"Filed by session watch-12.\n## What it is for\n## What changes\n## Done when\n## Out of scope"
        })).unwrap();
        let command = Command::Write {
            repo: REPO.into(),
            id: "boots".into(),
            guard: Default::default(),
            write,
        };
        for event in w.events(None, &command).unwrap() {
            w.apply_at(1000, &event);
        }
        let mut first = holder();
        round(&mut first, &mut w, 1000);
        assert_eq!(fake.made().len(), 1);
        let mut global = holder();
        let mut restart = World::from_loaded(w.objects(), Default::default());
        restart.claims = w.claims.clone();
        let dispatch = global.due(&restart, 90000);
        assert_eq!(dispatch.work.len(), 1);
        for event in dispatch.events {
            restart.apply_at(90000, &event);
        }
        assert!(global.due(&restart, 91000).work.is_empty());
        let before = restart.clone();
        let answer = dispatch.work.into_iter().next().unwrap().wait();
        let Outcome::Done { events, .. } = global.settled(answer, &restart, 92000) else {
            panic!()
        };
        for e in events {
            restart.apply_at(92000, &e);
        }
        assert_eq!(restart.writes["boots"].next_blocker(), None);
        global.reloaded(&restart, &before);
        let mut restart = before;
        let mut takeover = holder();
        assert_eq!(takeover.due(&restart, 100000).next_ms, Some(150000));
        round(&mut takeover, &mut restart, 150000);
        assert_eq!(fake.block_calls(), 1);
        assert_eq!(restart.writes["boots"].next_blocker(), None);
        let mut global = Host::new(restart.clone(), vec![Box::new(takeover)]);
        assert!(global.flush(151000).unwrap().batch.events.is_empty());
        assert_eq!(global.world().writes["boots"].progress, Progress::Pending);
        let synced = Event::IssueSynced {
            issue: issue.clone(),
            title: "fix: the boots leak".into(),
            depends_on: vec![IssueId::new("watch", "7")],
            labels: None,
            milestone: None,
            order: 1,
            from_outside: false,
            closed: false,
        };
        global.follow(152000, &synced).unwrap();
        assert!(global.flush(152000).unwrap().batch.events.is_empty());
        restart.apply_at(152000, &synced);
        restart.claims = Some(Claims {
            daemon: "carrot".into(),
            issues: [issue.clone()].into(),
            ..Default::default()
        });
        let mut owner = Host::new(restart.clone(), vec![]);
        let saved = owner.flush(153000).unwrap().batch;
        let [(_, Event::WorkflowSet { workflow })] = saved.events.as_slice() else {
            panic!("{saved:?}")
        };
        assert_eq!(workflow.until.as_deref(), Some("plan-review"));
        assert!(!workflow.runs);
        assert!(owner.flush(154000).unwrap().batch.events.is_empty());
        let mut later = workflow.clone();
        later.at_ms += 1;
        later.until = None;
        restart.apply(&Event::WorkflowSet {
            workflow: later.clone(),
        });
        let mut newer = Host::new(restart, vec![]);
        assert!(newer.flush(155000).unwrap().batch.events.is_empty());
        assert_eq!(newer.world().workflows[&issue], later);
        global.follow(153000, &saved.events[0].1).unwrap();
        assert!(matches!(
            global.flush(155000).unwrap().batch.events.as_slice(),
            [(_, Event::WriteDone { .. })]
        ));
        assert!(global.flush(156000).unwrap().batch.events.is_empty());
        assert_eq!((fake.made().len(), fake.block_calls()), (1, 1));
    }

    /// A write the last holder asked for that is followed only after the gain
    /// waits as well, and a pause, which keeps the claim, is no new start.
    #[test]
    fn a_write_followed_after_the_gain_waits_and_a_pause_is_no_new_start() {
        let fake = Arc::new(FakeMirror::default());
        let service = Arc::clone(&fake);
        let mut part = GlobalWrites::new(move || {
            let mut m = Mirrors::default();
            m.add(service.clone());
            m
        });
        let mut claims = Claims {
            daemon: "carrot".into(),
            global: true,
            ..Claims::default()
        };
        let mut world = World {
            claims: Some(claims.clone()),
            ..World::default()
        };
        assert_eq!(part.due(&world, 40_000).next_ms, None);
        let asked = Command::Write {
            guard: Default::default(),
            repo: REPO.into(),
            id: "omit-11".into(),
            write: kettle(),
        };
        for e in world.events(None, &asked).expect("asked") {
            world.apply_at(39_000, &e);
        }
        assert_eq!(
            part.due(&world, 41_000).next_ms,
            Some(39_000 + WRITE_TIMEOUT_MS)
        );
        claims.paused = Some("no renewal for 20 s".into());
        world.claims = Some(claims.clone());
        assert!(part.due(&world, 50_000).next_ms.is_none());
        claims.paused = None;
        world.claims = Some(claims);
        assert_eq!(part.gained_ms, Some(40_000), "the pause kept the claim");
        let events = round(&mut part, &mut world, 39_000 + WRITE_TIMEOUT_MS);
        assert!(
            matches!(&events[..], [Event::WriteDone { .. }]),
            "{events:?}"
        );
        assert_eq!(fake.made().len(), 1);
    }

    /// A lone daemon's writes go out as the part makes them.
    #[test]
    fn a_lone_daemon_sends_a_write_at_once() {
        let fake = Arc::new(FakeMirror::default());
        let service = Arc::clone(&fake);
        let mut part = GlobalWrites::new(move || {
            let mut m = Mirrors::default();
            m.add(service.clone());
            m
        });
        let mut world = World::default();
        let asked = Command::Write {
            guard: Default::default(),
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
