//! Issues that schedules open and the read a waiting schedule asks for, through the part's
//! fake tracker.

use super::*;
use std::collections::BTreeMap;
use temet_work_core::flow::FILE;
use temet_work_core::schedule::{Change, ResultOfRun};
use temet_work_core::{Host, host::Job};

const REPO: &str = "ankh-morpork/watch";
const MIN: u64 = 60_000;

fn watch() -> ProjectId {
    ProjectId::new("watch")
}

fn tracker() -> SharedTracker {
    let fake = FakeTracker {
        labels_new: true,
        milestones: ["Night Watch 1", "Night Watch 2"]
            .iter()
            .zip(1..)
            .map(|(title, n)| {
                let milestone = TrackedMilestone {
                    title: (*title).into(),
                    open: 9,
                    due: None,
                    number: Some(n),
                };
                (REPO.to_owned(), milestone)
            })
            .collect(),
        ..FakeTracker::default()
    };
    SharedTracker::new(fake)
}

fn world(flow: &str) -> World {
    let mut w = World::default();
    w.apply(&Event::ProjectAdded {
        project: watch(),
        tracker: "fake".into(),
        name: REPO.into(),
        code_host: None,
        repo: None,
    });
    w.apply(&Event::ProjectFileRead {
        project: watch(),
        commit: "abc123def4567890".into(),
        text: None,
        briefs: BTreeMap::from([(FILE.into(), flow.into())]),
    });
    w
}

/// A host whose part's work a test runs when it wants to.
fn host(tracker: &SharedTracker, w: World) -> Host {
    let mut part = Trackers::default().every(60 * MIN);
    part.add(Box::new(tracker.clone()));
    Host::new(w, vec![Box::new(part)]).defer()
}

/// Runs everything that is due at `at`, as its commits succeed, and gives the events.
fn pass(h: &mut Host, at: u64) -> Vec<Event> {
    let mut events = Vec::new();
    for _ in 0..12 {
        let flushed = h.flush(at).unwrap();
        events.extend(flushed.batch.events.into_iter().map(|(_, e)| e));
        if flushed.jobs.is_empty() && flushed.next_ms.is_none_or(|next| next > at) {
            return events;
        }
        for job in flushed.jobs {
            h.settle(at, job.run()).unwrap();
        }
    }
    panic!("it keeps asking");
}

fn ask(h: &mut Host, at: u64) {
    let asked = Event::ScheduleChanged {
        project: watch(),
        name: "rota".into(),
        change: Box::new(Change::Asked),
    };
    h.handle(at, asked).unwrap();
}

fn results(h: &Host) -> Vec<String> {
    h.world()
        .schedule_runs
        .values()
        .map(|e| match &e.result {
            Some(ResultOfRun::Passed) => e.note.clone().unwrap_or_default(),
            Some(ResultOfRun::Skipped(why) | ResultOfRun::Failed(why)) => why.text().into(),
            other => format!("{other:?}"),
        })
        .collect()
}

const ROTA: &str = "[[schedule]]\nname='rota'\nevery='week'\nat='01:00'\noverlap='allow'\n\
    issue={title='Relieve the watch',labels=['lamps'],milestone=2}";
const OPEN: &str = "watch#1, the last issue it opened, is still open";

#[test]
fn scheduled_issue_creation_survives_pruning_and_handover() {
    for recent in [false, true] {
        a_lost_answer_is_looked_for_before_another_create(recent);
    }
    a_create_waits_for_its_commit_and_an_earlier_run();
    what_a_tracker_leaves_out_or_refuses_is_said();
}

fn a_lost_answer_is_looked_for_before_another_create(recent: bool) {
    let tracker = tracker();
    tracker.lists(|l| l.recent_offered = recent);
    let mut h = host(&tracker, world(ROTA));
    pass(&mut h, 1);
    tracker.look(|t| t.lose_answer = Some("the clacks broke".into()));
    ask(&mut h, MIN);
    pass(&mut h, MIN);
    assert!(results(&h)[0].contains("lost"), "{:?}", results(&h));
    let sent = tracker.look(|t| t.drafts.clone());
    assert_eq!(sent.len(), 1);
    let marker = h.world().schedule_runs.values().next().unwrap().marker();
    assert!(schedule_report::has_line(&sent[0].body, &marker));

    let saved = World::from_loaded(h.world().objects(), BTreeMap::new());
    let mut h = host(&tracker, saved);
    for at in [2 * MIN, 3 * MIN] {
        ask(&mut h, at);
        pass(&mut h, at);
    }
    assert_eq!(results(&h)[1..], [OPEN, OPEN], "recent: {recent}");
    tracker
        .look(|t| BlockingTracker::close(t, REPO, "1"))
        .unwrap();
    ask(&mut h, 4 * MIN);
    pass(&mut h, 4 * MIN);
    assert_eq!(results(&h)[3], "opened watch#2");
    assert_eq!(tracker.look(|t| t.drafts.len()), 2);
    assert!(
        h.world().issues.contains_key(&IssueId::new("watch", "2")),
        "the issue is known at once"
    );
}

fn a_create_waits_for_its_commit_and_an_earlier_run() {
    let tracker = tracker();
    let mut h = host(&tracker, world(ROTA));
    pass(&mut h, 1);
    let before = h.world().objects();
    ask(&mut h, MIN);
    let refused = h.flush(MIN).unwrap();
    assert_eq!(refused.jobs.len(), 1);
    drop(refused);
    h.reload(World::from_loaded(before, BTreeMap::new()));
    pass(&mut h, MIN + 1);
    assert_eq!(
        tracker.look(|t| t.drafts.len()),
        0,
        "a refused commit writes nothing"
    );

    ask(&mut h, 2 * MIN);
    let mut first: Vec<Job> = h.flush(2 * MIN).unwrap().jobs;
    assert_eq!(first.len(), 1);
    ask(&mut h, 2 * MIN + 1);
    assert!(
        h.flush(2 * MIN + 1).unwrap().jobs.is_empty(),
        "behind the first"
    );
    assert_eq!(h.world().schedule_runs.len(), 2);
    let asked = Event::TrackerReadAsked { project: watch() };
    h.handle(2 * MIN + 2, asked).unwrap();
    let listing: Vec<_> = h.flush(2 * MIN + 2).unwrap().jobs;
    let listed: Vec<_> = listing.into_iter().map(Job::run).collect();
    h.settle(2 * MIN + 2, first.remove(0).run()).unwrap();
    for note in listed {
        h.settle(2 * MIN + 2, note).unwrap();
    }
    pass(&mut h, 2 * MIN + 3);
    assert_eq!(results(&h), ["opened watch#1", OPEN]);
    assert_eq!(tracker.look(|t| t.drafts.len()), 1);
    let made = &h.world().issues[&IssueId::new("watch", "1")];
    assert_ne!(
        made.stage,
        Stage::Done,
        "a list begun earlier does not close it"
    );
    let settled = pass(&mut h, 3 * MIN);
    assert!(settled.is_empty(), "{settled:#?}");
}

fn what_a_tracker_leaves_out_or_refuses_is_said() {
    let tracker = tracker();
    let mut h = host(&tracker, world(ROTA));
    pass(&mut h, 1);
    tracker.look(|t| t.labels_new = false);
    ask(&mut h, MIN);
    pass(&mut h, MIN);
    assert!(results(&h)[0].contains("labels"), "{:?}", results(&h));
    assert_eq!(tracker.look(|t| (t.drafts.len(), t.issues.len())), (0, 0));
    tracker.look(|t| (t.labels_new, t.drops_metadata) = (true, true));
    ask(&mut h, 2 * MIN);
    pass(&mut h, 2 * MIN);
    assert_eq!(
        results(&h)[1],
        "opened watch#1 without label lamps, milestone Night Watch 2"
    );
    tracker.look(|t| t.drops_metadata = false);
    ask(&mut h, 3 * MIN);
    pass(&mut h, 3 * MIN);
    assert_eq!(results(&h)[2], OPEN);
    let plain = ROTA.replace(",milestone=2", "");
    let mut none = Host::new(world(&plain), vec![Box::new(Trackers::default())]).defer();
    pass(&mut none, 1);
    ask(&mut none, MIN);
    pass(&mut none, MIN);
    assert!(
        results(&none)[0].contains("no tracker"),
        "{:?}",
        results(&none)
    );
}

#[test]
fn milestone_gate_uses_the_project_sync_once() {
    let tracker = tracker();
    let issue = |key: &str, closed| TrackedIssue {
        meta: None,
        key: key.into(),
        title: format!("Lamp {key}"),
        body: String::new(),
        milestone: Some("Night Watch 1".into()),
        depends_on: vec![],
        order: 1,
        from_outside: false,
        closed,
    };
    tracker.look(|t| t.issues.push((REPO.into(), issue("7", false))));
    let gate = |name: &str, what: &str| {
        format!(
            "[[schedule]]\nname='{name}'\nevery='day'\nat='01:00'\nzone='UTC'\n\
             milestone={{{what},when_empty='Night Watch 1'}}\n"
        )
    };
    let flow = gate("run", "run=2") + &gate("pause", "pause=1");
    let mut h = host(&tracker, world(&flow));
    const DUE: u64 = 60 * MIN;
    let moved = |events: &[Event]| {
        let moves = events.iter().filter(|e| {
            matches!(e, Event::ScheduleChanged { change, .. }
                if matches!(**change, Change::Milestones { .. }))
        });
        moves.count()
    };
    pass(&mut h, DUE - 1);
    assert_eq!(tracker.lists(|l| l.issues), 1, "the first sync");
    tracker.lists(|l| l.fail_issues = true);
    assert_eq!(moved(&pass(&mut h, DUE)), 0);
    assert_eq!(
        tracker.lists(|l| l.issues),
        2,
        "one read for both, which failed"
    );
    for idle in 1..4 {
        assert!(pass(&mut h, DUE + idle).is_empty());
    }
    assert_eq!(tracker.lists(|l| l.issues), 2);

    tracker
        .look(|t| BlockingTracker::close(t, REPO, "7"))
        .unwrap();
    tracker.lists(|l| l.fail_milestones = true);
    let retry = h.flush(DUE + 4).unwrap().next_ms.unwrap();
    assert_eq!(moved(&pass(&mut h, retry)), 0, "milestones were not read");
    assert_eq!(tracker.lists(|l| l.issues), 3);
    tracker.look(|t| t.issues.push((REPO.into(), issue("8", false))));
    let retry = h.flush(retry + 1).unwrap().next_ms.unwrap();
    assert_eq!(moved(&pass(&mut h, retry)), 0);
    let why: Vec<_> = h
        .problems()
        .iter()
        .filter(|(k, _)| k.ends_with("waiting"))
        .collect();
    assert_eq!(why.len(), 2);
    assert!(
        why[0].1.contains("Night Watch 1 has 1 open issue"),
        "{why:?}"
    );
    tracker
        .look(|t| BlockingTracker::close(t, REPO, "8"))
        .unwrap();
    let next = h.flush(retry + 1).unwrap().next_ms.unwrap();
    assert!(next >= retry + 60 * MIN, "its ordinary time");
    let events = pass(&mut h, next);
    assert_eq!((moved(&events), tracker.lists(|l| l.issues)), (2, 5));
    assert!(pass(&mut h, next + 1).is_empty());
}
