//! An issue whose plan changes nothing, from its refiner to the tracker's close.

use super::*;
use temet_work::socket::{Reply, answer};
use temet_work_core::Event;
use temet_work_core::event::Verdict;
use temet_work_core::model::Role;
use temet_work_core::version::{Guard, Version};

const PLAN: &str = "checks:\n  - done_when: the clock strikes on time\n    proven_by: listening at noon\n\
                    change: none\nfinding: |\n  The clock is right.\n\n  It struck twelve at noon.\n";
const FINDING: &str = "The clock is right.\n\nIt struck twelve at noon.";

type Merges = std::sync::Arc<std::sync::Mutex<Vec<String>>>;

fn host_on_world(world: World, titled: &Titled) -> (Host, Starts, Merges) {
    let mut trackers = tracker::Trackers::default();
    trackers.add(Box::new(titled.clone()));
    let code_host = FakeCodeHost::default();
    let merges = code_host.merges.clone();
    let (host, starts) = common::host::host_on_trackers(
        world,
        fake_runtimes(),
        CONFIG,
        None,
        trackers,
        runner::Runners::default(),
        fake_runner(),
        code_host,
    );
    (host, starts, merges)
}

fn id() -> IssueId {
    IssueId::new("ankh", "1")
}

fn run(host: &mut Host, starts: &Starts, by: Option<&str>, command: Command) -> Reply {
    answer(host, 1, &from(starts, by, command), &Peer::Person).expect("answer")
}

/// Plans and approves ankh#1's finding; `before` is sent by a person ahead of the last vote.
fn approved(host: &mut Host, starts: &Starts, titled: &Titled, before: Option<Command>) {
    let done = |reply: Reply| assert!(matches!(reply, Reply::Done { .. }), "{reply:?}");
    done(run(
        host,
        starts,
        Some("refiner-1"),
        Command::Note {
            issue: id(),
            id: "01950000-0000-7000-8000-000000000011".into(),
            kind: "result".into(),
            text: "The clock is right".into(),
            replaces: None,
            step: None,
        },
    ));
    let plan = temet_work::cli::plan(PLAN).expect("plan");
    done(run(
        host,
        starts,
        Some("refiner-1"),
        Command::Plan { issue: id(), plan },
    ));
    host.advance(1).expect("reviewers");
    let seats: Vec<String> = host
        .world()
        .agents
        .values()
        .filter(|a| a.role == Role::Reviewer)
        .map(|a| a.id.0.clone())
        .collect();
    assert_eq!(seats.len(), 2);
    if let Some(command) = before {
        let reply = run(host, starts, None, command);
        assert!(matches!(reply, Reply::Applied { .. }), "{reply:?}");
    }
    for seat in seats {
        assert!(titled.fake.lock().unwrap().comments.is_empty());
        assert_eq!(titled.closes_sent(), 0);
        let approve = Command::Review {
            issue: id(),
            verdict: Verdict::Approve,
            failed: vec![],
            open: vec![],
        };
        done(run(host, starts, Some(&seat), approve));
    }
}

/// Asserts that the finding is on the tracker once and that no branch work was done.
fn closed_once(host: &Host, starts: &Starts, titled: &Titled, merges: &Merges) {
    assert_eq!(host.world().issues[&id()].stage, Stage::Done);
    assert!(titled.is_closed("1"));
    assert_eq!(
        titled.fake.lock().unwrap().comments,
        [("city/ankh".into(), "1".into(), FINDING.into())]
    );
    assert!(merges.lock().unwrap().is_empty());
    assert!(host.problems().is_empty(), "{:?}", host.problems());
    assert!(starts.lock().unwrap().iter().all(|s| {
        !s.labels
            .get("agent")
            .is_some_and(|a| a.starts_with("author"))
    }));
    assert!(!kept(host).iter().any(|e| matches!(
        e,
        Event::FolderPrepared { .. }
            | Event::PullRequestReady { .. }
            | Event::ChecksFinished { .. }
            | Event::MergeCheckRan { .. }
            | Event::Merged { .. }
    )));
}

fn titled_one() -> Titled {
    let titled = Titled::default();
    titled.fake.lock().expect("fake").issues = vec![tracked("city/ankh", "1", 1)];
    titled
}

pub fn an_approved_finding_is_posted_once_and_closes_the_issue_after_a_refused_close() {
    let titled = titled_one();
    *titled.refuse_close.lock().unwrap() = Some("locked".into());
    let (mut host, starts, merges) = host_on_world(world(), &titled);
    host.advance(0).expect("sync");
    approved(&mut host, &starts, &titled, None);
    host.advance(2).expect("the problem is listed");
    assert_eq!(titled.closes_sent(), 1);
    assert!(
        host.problems()["finding of ankh#1"].contains("locked"),
        "{:?}",
        host.problems()
    );
    for now in 3..6 {
        host.advance(now).expect("idle");
    }
    assert_eq!(titled.closes_sent(), 1, "no retry before it is due");

    let (mut host, starts, _) = host_on_world(restarted(&host), &titled);
    host.advance(7).expect("restarted");
    assert_eq!(titled.closes_sent(), 1);
    *titled.refuse_close.lock().unwrap() = None;
    host.advance(61_000).expect("the retry");
    assert_eq!(titled.closes_sent(), 2);
    host.advance(61_001).expect("settled");
    closed_once(&host, &starts, &titled, &merges);
    host.advance(200_000).expect("idle");
    assert_eq!(titled.closes_sent(), 2);
}

pub fn a_waiting_finding_closes_once_when_a_person_starts_its_merge() {
    let titled = titled_one();
    let (mut host, starts, merges) = host_on_world(world(), &titled);
    host.advance(0).expect("sync");
    let start = |host: &Host| {
        let flow = host.view();
        let issue = flow.issues.iter().find(|i| i.id == "ankh#1").unwrap();
        let revision = host.world().updated.revision(&id());
        Command::StartStage {
            issue: id(),
            stage: issue.stages.last().unwrap().stage.clone(),
            guard: Guard {
                expect: Some(Version::Revision(revision)),
                force: false,
            },
        }
    };
    let early = start(&host);
    assert!(matches!(
        run(&mut host, &starts, None, early),
        Reply::Refused { .. }
    ));
    let wait = Command::SetWorkflow {
        issue: id(),
        stages: None,
        planned: false,
        runs: false,
        until: None,
        at_ms: 8,
        expect: None,
        force: true,
    };
    approved(&mut host, &starts, &titled, Some(wait));
    for now in [2, 61_000, 200_000] {
        host.advance(now).expect("waits");
        host.view();
    }
    assert!(titled.fake.lock().unwrap().comments.is_empty());
    assert_eq!(titled.closes_sent(), 0);
    let kept = host.world().workflows.clone();
    let command = start(&host);
    let reply = run(&mut host, &starts, None, command.clone());
    assert!(matches!(reply, Reply::Applied { .. }), "{reply:?}");
    let again = run(&mut host, &starts, None, command);
    assert!(matches!(again, Reply::Refused { .. }), "{again:?}");
    host.advance(200_001).expect("settled");
    assert_eq!(host.world().workflows, kept);
    closed_once(&host, &starts, &titled, &merges);
    assert_eq!(titled.closes_sent(), 1);
}
