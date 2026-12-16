use std::sync::{Arc, Mutex};

use super::*;
use crate::ids::{AgentId, FolderId, GroupId, MachineId, MilestoneId};
use crate::model::{Plan, Role};
use crate::settings::{Scope, Value};
use crate::work::Work;
use crate::{Claims, Due, Effect, Host, Note, ObjectKey, Outcome, Part, World};

/// A part that takes every effect, lists the problem it is set to, and reads its service
/// once when it starts, counting the reads.
#[derive(Clone, Default)]
struct Clacks {
    problem: Arc<Mutex<Option<String>>>,
    reads: Arc<Mutex<usize>>,
}

impl Clacks {
    fn set(&self, problem: Option<&str>) {
        *self.problem.lock().unwrap() = problem.map(String::from);
    }
}

impl Part for Clacks {
    fn id(&self) -> &'static str {
        "clacks"
    }
    fn due(&mut self, _: &World, _: u64) -> Due {
        let mut reads = self.reads.lock().unwrap();
        *reads += 1;
        Due {
            work: if *reads == 1 {
                vec![Work::blocking(|| ())]
            } else {
                Vec::new()
            },
            ..Due::nothing()
        }
    }
    fn settled(&mut self, _: Note, _: &World, _: u64) -> Outcome {
        Outcome::done()
    }
    fn carry_out(&mut self, _: &Effect, _: &World, _: u64) -> Outcome {
        Outcome::done()
    }
    fn problem(&self) -> Option<String> {
        self.problem.lock().unwrap().clone()
    }
}

fn ankh() -> ProjectId {
    ProjectId::new("ankh")
}

fn one() -> IssueId {
    IssueId::new("ankh", "1")
}

fn added(project: &str) -> Event {
    Event::ProjectAdded {
        project: ProjectId::new(project),
        tracker: "fake".into(),
        name: format!("city/{project}"),
        code_host: None,
        repo: None,
    }
}

fn synced(key: &str, from_outside: bool, depends_on: &[&str]) -> Event {
    Event::IssueSynced {
        labels: None,
        issue: IssueId::new("ankh", key),
        title: format!("Mend clock {key}"),
        milestone: Some(MilestoneId::new("m1")),
        depends_on: depends_on
            .iter()
            .map(|k| IssueId::new("ankh", *k))
            .collect(),
        order: key.parse().unwrap(),
        from_outside,
        closed: false,
    }
}

/// Project ankh with issue 1 planned, and the watch that works it.
fn planned() -> World {
    let mut w = World::default();
    for e in [
        added("ankh"),
        synced("1", false, &[]),
        Event::GroupCreated {
            group: GroupId::new("watch"),
            name: "Night watch".into(),
            projects: vec![ankh()],
            areas: Vec::new(),
            milestones: vec![MilestoneId::new("m1")],
            refining_at_once: 1,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        },
        Event::FolderAdded {
            folder: FolderId::new("f1"),
            project: ankh(),
            machine: MachineId::new("local"),
            path: "/srv/ankh/f1".into(),
            kind: Default::default(),
        },
        Event::PlanWritten {
            issue: one(),
            plan: Plan::default(),
        },
    ] {
        w.apply(&e);
    }
    w
}

fn host(w: World, clacks: &Clacks) -> Host {
    Host::new(w, vec![Box::new(clacks.clone())])
}

/// What the next batch changes of the notices. Each batch with a change also puts the row
/// of the stream that owns it, and no other batch puts one.
fn changes(h: &mut Host, now_ms: u64) -> Vec<Change> {
    let batch = h.flush(now_ms).expect("flushed").batch;
    let mut owners = std::collections::BTreeSet::new();
    let out: Vec<Change> = batch
        .events
        .iter()
        .filter_map(|(_, e)| match e {
            Event::NoticeChanged { owner, change } => {
                owners.insert(owner.clone());
                Some((**change).clone())
            }
            _ => None,
        })
        .collect();
    let rows: std::collections::BTreeSet<Stream> = batch
        .changes
        .keys()
        .into_iter()
        .filter_map(|k| match k {
            ObjectKey::Notices(owner) => Some(owner),
            _ => None,
        })
        .collect();
    assert_eq!(rows, owners, "the rows written with {out:?}");
    out
}

fn texts(w: &World) -> Vec<(Kind, String)> {
    let mut out: Vec<_> = w
        .shown_notices()
        .map(|r| (r.kind, r.text.clone()))
        .collect();
    out.sort();
    out
}

fn began(changes: &[Change]) -> Vec<Record> {
    changes
        .iter()
        .filter_map(|c| match c {
            Change::Began { notice, .. } => Some(notice.clone()),
            _ => None,
        })
        .collect()
}

/// A world a store gives back of `h`'s.
fn loaded(h: &Host) -> World {
    World::from_loaded(h.world().objects(), Default::default())
}

fn author(n: u32) -> AgentId {
    AgentId::new(format!("author-{n}"))
}

fn start(h: &mut Host, n: u32, now_ms: u64) {
    for e in [
        Event::AgentStarted {
            effort: None,
            brief: None,
            base: None,
            issue_text: None,
            agent: author(n),
            group: GroupId::new("watch"),
            role: Role::Author,
            issue: Some(one()),
            machine: MachineId::new("local"),
            folder: Some(FolderId::new("f1")),
            fresh: None,
            secret_digest: None,
            runtime: None,
            model: None,
            session_id: None,
        },
        Event::LaunchPending { agent: author(n) },
    ] {
        h.handle(now_ms, e).expect("started");
    }
}

fn ended(h: &mut Host, n: u32, why: Option<&str>, now_ms: u64) {
    if let Some(why) = why {
        let failed = Event::AgentNotStarted {
            agent: author(n),
            why: why.into(),
        };
        h.handle(now_ms, failed).expect("failed");
    }
    let settled = Event::LaunchSettled {
        agent: author(n),
        up: why.is_none(),
    };
    h.handle(now_ms, settled).expect("settled");
}

#[test]
fn notice_lifecycle() {
    let clacks = Clacks::default();
    let mut h = host(planned(), &clacks);
    assert_eq!(changes(&mut h, 0), [], "an issue that waits its turn");
    start(&mut h, 1, 1);
    assert_eq!(changes(&mut h, 1), [], "a start still pending");
    ended(&mut h, 1, Some("the clacks\nare down"), 2);
    let first = began(&changes(&mut h, 2)).pop().expect("a notice");
    assert_eq!(first.kind, Kind::StartFailed);
    assert_eq!(first.issue, Some(one()));
    assert_eq!((first.version, first.began_ms), (1, 2));
    assert_eq!(
        first.text,
        "ankh#1 author did not start: the clacks are down"
    );

    start(&mut h, 2, 3);
    assert_eq!(changes(&mut h, 3), [], "pending again is no recovery");
    ended(&mut h, 2, Some("the clacks\nare down"), 4);
    assert_eq!(changes(&mut h, 4), [], "the same failure again");
    start(&mut h, 3, 5);
    ended(&mut h, 3, Some("no such runner"), 6);
    assert_eq!(
        changes(&mut h, 6),
        [Change::Reworded {
            id: first.id.clone(),
            text: "ankh#1 author did not start: no such runner".into(),
            version: 2
        }]
    );
    let dismissed = crate::notice::notice_dismissed(h.world(), &first.id).expect("shown");
    h.handle(7, dismissed).expect("dismissed");
    assert_eq!(changes(&mut h, 7).len(), 1);
    assert_eq!(h.world().shown_notices().count(), 0);

    let mut h = host(loaded(&h), &clacks);
    start(&mut h, 4, 8);
    ended(&mut h, 2, Some("late news"), 9);
    ended(&mut h, 3, None, 9);
    assert_eq!(changes(&mut h, 9), [], "an older attempt's outcome");
    let cancelled = Event::LaunchSettled {
        agent: author(4),
        up: false,
    };
    h.handle(10, cancelled).expect("cancelled");
    assert_eq!(
        changes(&mut h, 10),
        [],
        "a cancelled attempt started nothing"
    );
    start(&mut h, 5, 11);
    ended(&mut h, 5, Some("the clacks are down"), 12);
    assert!(
        matches!(&changes(&mut h, 12)[..], [Change::Reworded { id, version: 4, .. }] if *id == first.id),
        "the hidden one still follows its cause"
    );
    assert_eq!(h.world().shown_notices().count(), 0, "and stays hidden");
    start(&mut h, 6, 13);
    ended(&mut h, 6, None, 13);
    let end = [Change::Ended {
        id: first.id.clone(),
        at_ms: 13,
    }];
    assert_eq!(changes(&mut h, 13), end);

    let gone = Event::AgentChanged {
        agent: author(6),
        state: crate::model::AgentState::Ended,
        lost: true,
    };
    h.handle(13, gone).expect("ended");
    start(&mut h, 7, 13);
    ended(&mut h, 7, Some("the clacks are down"), 13);
    let again = began(&changes(&mut h, 13)).pop().expect("it recurred");
    assert_ne!(again.id, first.id);
    assert_eq!(again.version, 1);
    assert_eq!(h.world().shown_notices().count(), 1);
    let stop = Event::AgentStoppedByPerson { agent: author(7) };
    h.handle(14, stop).expect("stopped");
    let moved = changes(&mut h, 14);
    assert!(
        moved.contains(&Change::Ended {
            id: again.id,
            at_ms: 14
        }),
        "a start no one wants any more is withdrawn: {moved:?}"
    );
}

/// What a scheduled run went through, as the part that runs schedules will report it.
struct Schedule<'a>(&'a mut Host);

impl Schedule<'_> {
    fn missed(&mut self, run: u64, now_ms: u64) {
        let text = format!("run {run} of nightly was missed");
        self.0
            .run_went_wrong(now_ms, &ankh(), run, RunOutcome::Missed, &text)
            .expect("missed");
    }
    fn failed(&mut self, run: u64, now_ms: u64) {
        let text = format!("run {run} of nightly failed");
        self.0
            .run_went_wrong(now_ms, &ankh(), run, RunOutcome::Failed, &text)
            .expect("failed");
    }
}

fn setting(key: &str, value: &str) -> Event {
    Event::SettingSet {
        scope: Scope::Project(ankh()),
        role: None,
        key: key.into(),
        value: Value::Text(value.into()),
        by: "person".into(),
    }
}

#[test]
fn notice_sources() {
    stages_held_for_a_person_are_told_and_ordinary_waits_are_not();
    each_pull_request_a_person_merges_is_an_occurrence_of_its_own();
    problems_are_told_once_by_whoever_owns_them();
    each_outcome_of_a_run_is_told_once();
}

fn stages_held_for_a_person_are_told_and_ordinary_waits_are_not() {
    let clacks = Clacks::default();
    let mut w = planned();
    w.apply(&synced("2", false, &["1"]));
    w.apply(&synced("3", true, &[]));
    let mut manual = |key: &str| {
        let id = IssueId::new("ankh", key);
        let Event::WorkflowSet { mut workflow } = crate::flow::tests::saved(
            &id,
            serde_json::json!([{"name":"plan"},{"name":"implement","checkout":"worktree"}]),
            1,
        ) else {
            unreachable!()
        };
        workflow.runs = false;
        w.apply(&Event::WorkflowSet { workflow });
    };
    manual("1");
    manual("2");
    let mut h = host(w, &clacks);
    let told = changes(&mut h, 1);
    assert_eq!(told.len(), 2, "{told:?}");
    let texts_of =
        |h: &Host| -> Vec<String> { texts(h.world()).into_iter().map(|(_, text)| text).collect() };
    let first = texts_of(&h);
    assert!(
        first[0].starts_with("ankh#1 Mend clock 1: paused"),
        "{first:?}"
    );
    assert!(
        first[1].starts_with("ankh#3 Mend clock 3: waits for a person to take in this outside"),
        "{first:?}"
    );
    assert_eq!(changes(&mut h, 2), [], "and issue 2 waits for issue 1");
    let stopped = |h: &mut Host, key: &str, now_ms| {
        let id = IssueId::new("ankh", key);
        let mut w = loaded(h);
        w.stopped_issues.insert(id, AgentId::new("author-9"));
        *h = host(w, &clacks);
        changes(h, now_ms)
    };
    let held = stopped(&mut h, "1", 3);
    assert!(
        matches!(&held[..], [Change::Began { notice, .. }, Change::Ended { .. }]
            if notice.text == "ankh#1 Mend clock 1: stopped by a person (author-9)"),
        "{held:?}"
    );
    h.handle(4, Event::IssueStartedByPerson { issue: one() })
        .expect("started again");
    let held = changes(&mut h, 4);
    assert!(
        matches!(&held[..], [Change::Began { .. }, Change::Ended { .. }]),
        "{held:?}"
    );
    let reads = *clacks.reads.lock().unwrap();
    for now_ms in 5..15 {
        assert_eq!(changes(&mut h, now_ms), []);
    }
    assert_eq!(
        *clacks.reads.lock().unwrap(),
        reads + 10,
        "one look at each part a batch, as before"
    );
}

fn each_pull_request_a_person_merges_is_an_occurrence_of_its_own() {
    let mut w = planned();
    w.apply(&setting("merged_by", "person"));
    let i = w.issues.get_mut(&one()).expect("issue 1");
    i.stage = Stage::Merging;
    i.pulls.insert(ankh(), "57".into());
    let mut addressed = w.clone();
    addressed.addresses.insert(
        ankh(),
        crate::model::Addresses {
            code: Some("https://git.example.com/ankh".into()),
            pull: Some("https://git.example.com/ankh/-/merge_requests/{}".into()),
            ..Default::default()
        },
    );
    let told: Vec<String> = addressed
        .states_to_tell()
        .into_iter()
        .map(|(_, text)| text)
        .collect();
    assert_eq!(
        told,
        ["ankh#1 Mend clock 1: waits for a person to merge \
             https://git.example.com/ankh/-/merge_requests/57"],
        "the address the code host itself gives"
    );
    let mut h = host(w, &Clacks::default());
    let first = began(&changes(&mut h, 1));
    assert_eq!(
        first.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(),
        ["ankh#1 Mend clock 1: waits for a person to merge pull request 57 of ankh"]
    );
    assert_eq!(first[0].kind, Kind::StageHeld);
    let mut w = loaded(&h);
    let i = w.issues.get_mut(&one()).expect("issue 1");
    i.pulls.insert(ankh(), "58".into());
    let mut h = host(w, &Clacks::default());
    let next = changes(&mut h, 2);
    assert!(
        matches!(&next[..], [Change::Began { notice, .. }, Change::Ended { id, .. }]
            if *id == first[0].id && notice.id != first[0].id
                && notice.text.ends_with("pull request 58 of ankh")),
        "{next:?}"
    );
    let merged = Event::Merged {
        snapshot: None,
        commit: None,
        issue: one(),
        repo: Some(ankh()),
    };
    h.handle(3, merged).expect("merged");
    assert!(matches!(&changes(&mut h, 3)[..], [Change::Ended { .. }]));
    assert_eq!(h.world().shown_notices().count(), 0);
}

fn problems_are_told_once_by_whoever_owns_them() {
    let clacks = Clacks::default();
    let mut h = host(planned(), &clacks);
    changes(&mut h, 0);
    clacks.set(Some("failed 1 time(s), next attempt at 10 ms"));
    h.set_problem(
        "gave up: ankh#1: 3 authors ended",
        Some("look at it".into()),
    );
    h.set_problem("launch ankh#1 author", Some("author-1: waiting".into()));
    h.set_problem(
        "run author-2",
        Some(format!("down; it{}local", crate::admission::RESTS)),
    );
    let told = changes(&mut h, 1);
    let ids: std::collections::BTreeSet<_> = began(&told).into_iter().map(|r| r.id).collect();
    assert_eq!(
        ids.len(),
        told.len(),
        "begun in one batch, each with its own id"
    );
    let owners: Vec<&Stream> = h.world().notices.keys().collect();
    assert_eq!(owners, [&Stream::Origin(String::new())], "{told:?}");
    assert_eq!(
        texts(h.world()),
        [
            (
                Kind::Problem,
                "clacks: failed 1 time(s), next attempt at 10 ms".into()
            ),
            (
                Kind::Problem,
                format!("run author-2: down; it{}local", crate::admission::RESTS)
            ),
        ],
        "a line the host itself rebuilds is gone, and a pending start is no problem"
    );
    h.set_problem("run author-2", None);
    changes(&mut h, 2);
    clacks.set(Some("failed 2 time(s), next attempt at 30 ms"));
    assert_eq!(changes(&mut h, 3), [], "only its count and time moved");
    clacks.set(Some("the semaphore burnt in /srv/ankh/f1/lamps"));
    assert!(matches!(
        &changes(&mut h, 4)[..],
        [Change::Reworded { version: 2, .. }]
    ));
    let shown = h.world().shown_notices().next().expect("one").clone();
    assert_eq!(
        shown.text, "clacks: the semaphore burnt in folder f1/lamps",
        "a work folder goes by its id, as in the view"
    );
    let id = shown.id;

    let after = Clacks::default();
    let mut h = host(loaded(&h), &after).defer();
    let mut flushed = h.flush(5).expect("flushed");
    let job = flushed.jobs.pop().expect("the first read");
    h.flush(6).expect("flushed");
    assert_eq!(
        h.world().shown_notices().count(),
        1,
        "the part has not heard from its service since it started"
    );
    h.settle(7, job.run()).expect("settled");
    assert_eq!(changes(&mut h, 7), [Change::Ended { id, at_ms: 7 }]);

    for (key, kept) in [
        (
            "ankh's .temet-work/config.toml at c0ffee, a key no longer read",
            "ankh's .temet-work/config.toml, a key no longer read",
        ),
        (
            "ankh's .temet-work/config.toml at c0ffee",
            "ankh's .temet-work/config.toml",
        ),
        ("discuss ankh#1 at plan", "discuss ankh#1 at plan"),
    ] {
        assert_eq!(crate::files::without_commit(key), kept);
    }
    let owner = |key: &str| h.world().problem_owner(key);
    for (key, stream) in [
        ("gave up: ankh#1: 3 authors ended", Stream::Issue(one())),
        ("run stage build of ankh#1", Stream::Issue(one())),
        ("schedules of ankh", Stream::Project(ankh())),
        ("after merge of ankh (2)", Stream::Project(ankh())),
        (
            "ankh's .temet-work/config.toml, a key no longer read",
            Stream::Project(ankh()),
        ),
        ("quota octavo", Stream::Global),
        ("summary ankh#1", Stream::Global),
        ("disk on omit", Stream::Origin(String::new())),
        ("store-sample", Stream::Origin(String::new())),
    ] {
        assert_eq!(owner(key), stream, "{key}");
    }
}

fn each_outcome_of_a_run_is_told_once() {
    let mut h = host(planned(), &Clacks::default());
    changes(&mut h, 0);
    for _ in 0..3 {
        Schedule(&mut h).missed(7, 1);
        Schedule(&mut h).failed(7, 1);
        Schedule(&mut h).failed(8, 1);
    }
    let kinds: Vec<Kind> = began(&changes(&mut h, 1)).iter().map(|r| r.kind).collect();
    assert_eq!(
        kinds,
        [
            Kind::ScheduleMissed,
            Kind::ScheduleFailed,
            Kind::ScheduleFailed
        ]
    );
    h.run_set_right(2, &ankh(), 7).expect("cleared");
    assert_eq!(changes(&mut h, 2).len(), 2);
    assert_eq!(
        texts(h.world()),
        [(Kind::ScheduleFailed, "run 8 of nightly failed".into())]
    );
    h.handle(3, Event::ProjectRemoved { project: ankh() })
        .expect("removed");
    assert_eq!(changes(&mut h, 3).len(), 1, "its project left");
}

#[test]
fn notice_occurrences_survive_replay_and_load() {
    let claims = |daemon: &str| Claims {
        daemon: daemon.into(),
        origin: true,
        global: true,
        projects: [ankh()].into(),
        issues: [one()].into(),
        ..Claims::default()
    };
    let clacks = Clacks::default();
    let mut h = host(planned(), &clacks);
    h.set_claims(Some(claims("omit")));
    let events = std::cell::RefCell::new(Vec::new());
    let step = |h: &mut Host, now_ms: u64| -> Vec<Change> {
        let batch = h.flush(now_ms).expect("flushed").batch;
        let told: Vec<_> = batch
            .events
            .into_iter()
            .filter(|(_, e)| matches!(e, Event::NoticeChanged { .. }))
            .collect();
        events.borrow_mut().extend(told.clone());
        told.into_iter()
            .filter_map(|(_, e)| match e {
                Event::NoticeChanged { change, .. } => Some(*change),
                _ => None,
            })
            .collect()
    };
    let at = 5;
    let fail = |h: &mut Host, text: &str| {
        h.run_went_wrong(at, &ankh(), 7, RunOutcome::Failed, text)
            .expect("told");
    };
    fail(&mut h, "the lamp went out");
    fail(&mut h, "the lamp went out");
    let id = began(&step(&mut h, at)).pop().expect("it began").id;
    fail(&mut h, "the lamp and the bell went out");
    let dismissed = crate::notice::notice_dismissed(h.world(), &id).expect("shown");
    h.handle(at, dismissed).expect("dismissed");
    assert_eq!(step(&mut h, at).len(), 2, "an edit and a dismissal");

    let replayed = {
        let mut w = planned();
        for (at, e) in events.borrow().iter() {
            w.apply_at(*at, e);
        }
        w
    };
    assert_eq!(replayed.notices, h.world().notices, "as a follower has it");
    let mut other = host(loaded(&h), &clacks);
    assert_eq!(other.world().notices, h.world().notices, "as a load has it");
    other.set_claims(Some(claims("mac")));
    fail(&mut other, "the lamp and the bell went out");
    assert_eq!(step(&mut other, at), [], "another daemon goes on with it");
    assert_eq!(other.world().shown_notices().count(), 0, "still hidden");
    other.run_set_right(at, &ankh(), 7).expect("cleared");
    assert_eq!(
        step(&mut other, at),
        [Change::Ended {
            id: id.clone(),
            at_ms: at
        }]
    );
    let kept = &loaded(&other).notices[&Stream::Project(ankh())];
    assert_eq!((kept.begun, kept.live.len()), (1, 0), "the count stays");

    let mut last = host(loaded(&other), &clacks);
    last.set_claims(Some(claims("omit")));
    fail(&mut last, "the lamp went out");
    let again = began(&step(&mut last, at)).pop().expect("it recurred");
    assert_ne!(
        again.id, id,
        "at the same time, and not the same occurrence"
    );
    assert_eq!(last.world().shown_notices().count(), 1);
    let count = |f: fn(&Change) -> bool| {
        events
            .borrow()
            .iter()
            .filter(|(_, e)| matches!(e, Event::NoticeChanged { change, .. } if f(change)))
            .count()
    };
    assert_eq!(
        (
            count(|c| matches!(c, Change::Began { .. })),
            count(|c| matches!(c, Change::Reworded { .. })),
            count(|c| matches!(c, Change::Dismissed { .. })),
            count(|c| matches!(c, Change::Ended { .. })),
        ),
        (2, 1, 1, 1)
    );
    let long = bounded(&"é ".repeat(TEXT));
    assert_eq!(long.chars().count(), TEXT);
    assert!(long.ends_with('…'));
}

#[test]
fn a_bad_flow_has_one_notice_until_it_reads() {
    let read = |project: &str, commit: &str, flow: Option<&str>| Event::ProjectFileRead {
        project: ProjectId::new(project),
        commit: commit.into(),
        text: None,
        briefs: flow
            .map(|f| (crate::flow::FILE.to_string(), f.to_string()))
            .into_iter()
            .collect(),
    };
    let good = "[[stage]]\nname = \"plan\"\n";
    let bad = "[[stage]]\nname = \"plan\nsecret = 1\n";
    let clacks = Clacks::default();
    let mut w = World::default();
    for project in ["ankh", "clocks"] {
        w.apply(&added(project));
        w.apply(&read(project, "c0", Some(good)));
    }
    let mut h = host(w, &clacks);
    assert_eq!(changes(&mut h, 0), []);
    let reads = *clacks.reads.lock().unwrap();
    let go = |h: &mut Host, e: Event, now_ms: u64| {
        h.handle(now_ms, e).expect("read");
        changes(h, now_ms)
    };
    let first = began(&go(&mut h, read("ankh", "c1", Some(bad)), 1));
    let second = began(&go(&mut h, read("clocks", "c1", Some(bad)), 2));
    assert_eq!((first.len(), second.len()), (1, 1));
    assert_ne!(first[0].id, second[0].id);
    assert_eq!(
        (first[0].kind, first[0].project.clone()),
        (Kind::FlowFile, Some(ankh()))
    );
    assert!(
        first[0].text.starts_with("ankh's .temet/flow.toml: ")
            && !first[0].text.contains("secret")
            && !first[0].text.contains('\n'),
        "{}",
        first[0].text
    );
    assert!(
        h.problems()
            .keys()
            .any(|k| k.contains("'s .temet/flow.toml at c1")),
        "Problems names the commit as before"
    );
    assert_eq!(go(&mut h, read("ankh", "c2", Some(bad)), 3), []);
    assert_eq!(go(&mut h, read("ankh", "c2", Some(bad)), 4), []);
    for now_ms in 5..10 {
        assert_eq!(changes(&mut h, now_ms), []);
    }
    assert_eq!(*clacks.reads.lock().unwrap(), reads + 9, "one look a batch");
    let unread = Event::FlowFileUnread {
        project: ankh(),
        commit: "c2".into(),
        why: "it is not UTF-8 text".into(),
    };
    h.handle(10, read("ankh", "c2", None)).expect("read");
    assert!(
        matches!(&go(&mut h, unread, 10)[..], [Change::Reworded { id, text, version: 2 }]
            if *id == first[0].id && text.contains("it is not UTF-8 text"))
    );
    let end = |r: &Record, at_ms| {
        [Change::Ended {
            id: r.id.clone(),
            at_ms,
        }]
    };
    assert_eq!(
        go(&mut h, read("ankh", "c2", Some(good)), 11),
        end(&first[0], 11),
        "the same commit, read at last"
    );
    let again = began(&go(&mut h, read("ankh", "c3", Some(bad)), 12));
    assert_ne!(again[0].id, first[0].id);
    assert_eq!(
        go(&mut h, read("ankh", "c4", None), 13),
        end(&again[0], 13),
        "the file was removed"
    );
    let gone = Event::ProjectRemoved {
        project: ProjectId::new("clocks"),
    };
    assert_eq!(go(&mut h, gone, 14), end(&second[0], 14));
}
