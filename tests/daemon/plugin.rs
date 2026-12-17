//! What the plugin's triage and docs-check skills send, as a scheduled session sends it.

use std::cell::{Cell, RefCell};
use std::sync::Arc;

use mirror::fake::FakeMirror;
use mirror::{Mirror, Mirrors};
use temet_work::labels::Ask;
use temet_work::socket::{self, Reply};
use temet_work_core::ids::{IssueId, ProjectId};
use temet_work_core::repository_change::{Change, Detail, Source, Ticket};
use temet_work_core::write::Write;
use temet_work_core::{Command, Event, Host, Peer, Request};
use tracker::{FakeTracker, Trackers};

const REPO: &str = "ankh-morpork/watch";
const SECRET: &str = "secret-of-the-yard";

/// A daemon with a live session that issue 12 of `watch` opening started.
struct Yard {
    host: RefCell<Host>,
    mirror: Arc<FakeMirror>,
    now: Cell<u64>,
}

impl Yard {
    fn new(allow: &[&str]) -> Self {
        let (mut world, mut run) = super::scheduled::live();
        run.run.input.payload = Some(Box::new(temet_work_core::schedule::Payload {
            event: Change {
                project: ProjectId::new("watch"),
                id: "d-1".into(),
                at_ms: 1,
                source: Source::Read,
                detail: Detail::Opened(Ticket {
                    number: "12".into(),
                    milestone: None,
                }),
            },
            captures: Default::default(),
        }));
        run.run
            .work
            .options
            .insert("allow".into(), serde_json::json!(allow));
        run.secret = Some(temet_work::token::digest(SECRET));
        world.apply(&run.event());
        world.apply(&Event::IssueSynced {
            labels: None,
            issue: IssueId::new("watch", "12"),
            title: "The lamps on Short Street are out".into(),
            milestone: None,
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: false,
        });
        let mirror = Arc::new(FakeMirror::default());
        mirror.open(REPO, 12, "The lamps on Short Street are out");
        mirror.open(REPO, 13, "A swan is loose");
        for (id, name) in [(1, "bug"), (2, "area: lamps"), (3, "area: swans")] {
            mirror.add_label(REPO, id, name, "d94fb0");
        }
        mirror.add_milestone(REPO, 3, "Night Watch");
        mirror.add_milestone(REPO, 4, "Parade");
        let mut mirrors = Mirrors::default();
        mirrors.add(mirror.clone() as Arc<dyn Mirror>);
        let mut trackers = Trackers::default();
        trackers.add(Box::new(FakeTracker {
            issues: vec![super::tracked(REPO, "12", 1)],
            ..FakeTracker::default()
        }));
        let host = Host::new(world, vec![Box::new(mirrors), Box::new(trackers)]);
        Self {
            host: RefCell::new(host),
            mirror,
            now: Cell::new(2),
        }
    }

    fn send(&self, request: &Request, peer: &Peer) -> Reply {
        self.now.set(self.now.get() + 1);
        socket::answer(&mut self.host.borrow_mut(), self.now.get(), request, peer).unwrap()
    }

    fn as_run(command: Command) -> Request {
        Request {
            secret: Some(SECRET.into()),
            ..Request::new(None, command)
        }
    }

    /// Runs a `tracker`, `label` or `assign-milestone` command line.
    fn run(&self, line: &[&str]) -> Reply {
        let line: Vec<String> = line.iter().map(ToString::to_string).collect();
        let ask = Ask::parse(&line).expect("ours").unwrap();
        ask.run(
            &Self::as_run(ask.read()),
            &mut |r| Ok(self.send(r, &Peer::NONE)),
            &mut || {
                self.now.set(self.now.get() + 1000);
                self.host.borrow_mut().advance(self.now.get()).unwrap();
            },
        )
        .unwrap()
    }

    fn tracker(&self) -> serde_json::Value {
        match self.run(&["tracker", "watch#12"]) {
            Reply::Done { text } => serde_json::from_str(&text).unwrap(),
            other => panic!("{other:?}"),
        }
    }

    fn filed(&self) -> usize {
        super::kept(&self.host.borrow())
            .iter()
            .filter(|e| matches!(e, Event::IssueFiled { .. }))
            .count()
    }
}

fn refused(reply: Reply) -> String {
    match reply {
        Reply::Refused { why, conflict } => socket::refusal_text(&why, conflict.as_ref()),
        other => panic!("{other:?}"),
    }
}

#[test]
fn plugin_skill_commands() {
    let yard = Yard::new(&["labels", "milestone"]);
    let stage = || {
        let host = yard.host.borrow();
        let issue = &host.world().issues[&IssueId::new("watch", "12")];
        (issue.stage, issue.round)
    };
    let before = stage();
    let by_hand = Write::Labels {
        issue: 12,
        labels: vec!["bug".into()],
    };
    yard.send(
        &Request::new(
            None,
            Command::Write {
                repo: "watch".into(),
                id: "colon-1".into(),
                write: by_hand.clone(),
                guard: temet_work_core::version::Guard::FORCE,
            },
        ),
        &Peer::Person,
    );
    yard.host.borrow_mut().advance(10).unwrap();

    let first = yard.tracker();
    assert_eq!(first["labels"], serde_json::json!(["bug"]));
    assert_eq!(first["milestone"], serde_json::Value::Null);
    assert_eq!(first["can_take"]["labels"][0]["name"], "area: lamps");
    assert_eq!(first["can_take"]["milestones"][0]["title"], "Night Watch");
    let version = first["version"].as_str().unwrap();

    let label = ["label", "watch#12", "Area: Lamps", "--expect", version];
    assert!(matches!(yard.run(&label), Reply::Done { .. }));
    let labelled = Write::Labels {
        issue: 12,
        labels: vec!["bug".into(), "area: lamps".into()],
    };
    let stale = ["assign-milestone", "watch#12", "3", "--expect", version];
    assert!(refused(yard.run(&stale)).starts_with("changed"));
    let next = yard.tracker();
    let version = next["version"].as_str().unwrap();
    let to = ["assign-milestone", "watch#12", "3", "--expect", version];
    assert!(matches!(yard.run(&to), Reply::Done { .. }));
    let moved = Write::Move {
        issue: 12,
        milestone: Some(3),
    };
    let writes = || yard.mirror.made().into_iter().map(|(_, w)| w).collect();
    let made: Vec<Write> = writes();
    assert_eq!(made, [by_hand, labelled, moved]);

    for (line, said) in [
        (&["label", "watch#12", "area: lamps"][..], None),
        (&["assign-milestone", "watch#12", "3"], None),
        (
            &["assign-milestone", "watch#12", "4"],
            Some("milestone 3 and stays"),
        ),
        (&["label", "watch#12", "area: dragons"], Some("no label")),
        (&["label", "watch#13", "area: swans"], Some("started it")),
        (
            &["assign-milestone", "watch#13", "9"],
            Some("no open milestone"),
        ),
        (&["tracker", "watch#14"], Some("not an open issue")),
        (&["tracker", "guild#1"], Some("repository alone")),
    ] {
        let reply = yard.run(line);
        match said {
            None => assert!(matches!(reply, Reply::Done { .. }), "{line:?} {reply:?}"),
            Some(part) => {
                let why = refused(reply);
                assert!(why.contains(part), "{line:?}: {why}");
            }
        }
    }
    let after: Vec<Write> = writes();
    assert_eq!(after, made, "nothing more was written");
    let last = yard.tracker();
    assert_eq!(last["labels"], serde_json::json!(["bug", "area: lamps"]));
    assert_eq!(last["milestone"], 3);
    assert_eq!(stage(), before);

    let report = || {
        Yard::as_run(Command::File {
            project: ProjectId::new("watch"),
            title: "docs: the docs name what the code no longer has".into(),
            body: "Filed by session watch-12.\n## What it is for\ndocs/lamps.md:4 names --wick\n\
                   ## What changes\nName --oil\n## Done when\nIt does\n## Out of scope\nSwans"
                .into(),
            milestone: None,
            labels: Vec::new(),
            depends_on: Vec::new(),
            part_of: None,
        })
    };
    assert!(refused(yard.send(&report(), &Peer::NONE)).contains("does not allow file"));
    assert_eq!(yard.filed(), 0);
    let docs = Yard::new(&["file"]);
    let filed = docs.send(&report(), &Peer::NONE);
    assert!(
        matches!(&filed, Reply::Done { text } if text.starts_with("filed watch#")),
        "{filed:?}"
    );
    assert!(refused(docs.send(&report(), &Peer::NONE)).contains("is open with the title"));
    assert_eq!(docs.filed(), 1);
    assert!(docs.mirror.made().is_empty());
}
