use super::*;
use crate::command::Commands as _;
use crate::{Claims, Effect, Event, Host, Outcome, Part, World};
use jiff::tz::TimeZone;
use std::sync::{Arc, Mutex};

#[path = "schedule/control_tests.rs"]
mod control;
#[path = "schedule/own_tests.rs"]
pub(crate) mod own;

fn watch() -> ProjectId {
    ProjectId::new("watch")
}
pub(crate) fn flow(text: &str) -> Event {
    Event::ProjectFileRead {
        project: watch(),
        commit: "abc123def4567890".into(),
        text: None,
        briefs: BTreeMap::from([(crate::flow::FILE.into(), text.into())]),
    }
}
pub(crate) fn world(text: &str) -> World {
    let mut w = World::default();
    w.apply(&Event::ProjectAdded {
        project: watch(),
        tracker: "fake".into(),
        name: "ankh-morpork/watch".into(),
        code_host: None,
        repo: None,
    });
    w.apply(&flow(text));
    w
}
fn when(text: &str) -> u64 {
    text.parse::<jiff::Timestamp>()
        .expect("time")
        .as_millisecond() as u64
}

fn change(name: &str, change: Change) -> Event {
    Event::ScheduleChanged {
        project: watch(),
        name: name.to_owned(),
        change: Box::new(change),
    }
}

fn trigger(name: &str, reason: &str) -> Event {
    change(
        name,
        Change::Triggered {
            cause: Cause::Signal(reason.into()),
        },
    )
}

fn done(name: &str, id: u64, passed: bool) -> Event {
    change(
        name,
        Change::Finished {
            id,
            result: if passed {
                ResultOfRun::Passed
            } else {
                ResultOfRun::Failed("The bell rope broke.".to_string().into())
            },
        },
    )
}

fn entry<'a>(h: &'a Host, name: &str) -> &'a Entry {
    &h.world().schedule_queues[&watch()].entries[name]
}

#[derive(Clone, Default)]
pub(crate) struct Runs(Arc<Mutex<Vec<Run>>>);
impl Part for Runs {
    fn id(&self) -> &'static str {
        "bells"
    }
    fn carry_out(&mut self, e: &Effect, _: &World, _: u64) -> Outcome {
        if let Effect::RunSchedule { run, .. } = e {
            let queue = self.clone();
            let run = run.clone();
            Outcome::later(crate::Work::blocking(move || {
                queue.0.lock().unwrap().push(*run)
            }))
        } else {
            Outcome::NotMine
        }
    }
}
impl Runs {
    pub(crate) fn take(&self) -> Vec<Run> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
    pub(crate) fn host(&self, w: World) -> Host {
        Host::new(w, vec![Box::new(self.clone())])
    }
}

#[test]
fn schedules_follow_the_clock_and_queue() {
    let cases = [
        (
            "calendar",
            the_watch_keeps_civil_time_through_midnight_and_clock_changes as fn(),
        ),
        (
            "offsets and jitter",
            each_source_keeps_its_names_and_waits_for_the_right_zone,
        ),
        (
            "debounce, priority and overlap",
            one_waiter_folds_a_burst_and_releases_the_next_watch_in_order,
        ),
        (
            "retries and after",
            retries_keep_their_attempt_and_an_after_chain_uses_each_completion_once,
        ),
        ("commit", a_run_stays_with_the_uncommitted_batch),
        (
            "event burst",
            a_burst_has_one_wake_and_retries_with_the_last_notice,
        ),
        ("hold and restore", only_unchanged_waiters_survive_a_hold),
        ("dispatch refused", a_refusal_releases_only_its_own_start),
    ];
    for (case, check) in cases {
        eprintln!("schedule case {case}");
        check();
    }
}

fn the_watch_keeps_civil_time_through_midnight_and_clock_changes() {
    for (case, rule, zone, from, due) in [
        (
            "morning",
            r#"every="day"
at="06:30""#,
            "+02:00",
            "2024-01-01T01:00Z",
            "2024-01-01T04:30Z",
        ),
        (
            "overnight",
            r#"every="mon,thu"
at="23:30-01:00""#,
            "UTC",
            "2024-01-02T00:30Z",
            "2024-01-01T23:30Z",
        ),
        (
            "window end",
            r#"every="mon,thu"
at="23:30-01:00""#,
            "UTC",
            "2024-01-02T01:00Z",
            "2024-01-04T23:30Z",
        ),
        (
            "hour",
            r#"every="hour""#,
            "UTC",
            "2024-01-01T05:59Z",
            "2024-01-01T06:00Z",
        ),
        (
            "step",
            r#"every="7m"
at="23:55-01:30""#,
            "UTC",
            "2024-01-01T23:58Z",
            "2024-01-02T00:00Z",
        ),
        (
            "weekday",
            r#"every="weekday"
at="03:00""#,
            "UTC",
            "2024-01-05T03:01Z",
            "2024-01-08T03:00Z",
        ),
        (
            "week",
            r#"every="week"
at="06:30""#,
            "UTC",
            "2024-01-01T06:31Z",
            "2024-01-08T06:30Z",
        ),
        (
            "cron",
            r#"cron="5,25-55/15 4-6 * Jan-Mar Mon-Fri""#,
            "UTC",
            "2024-01-01T06:26Z",
            "2024-01-01T06:40Z",
        ),
        (
            "leap day",
            r#"cron="0 0 29 feb *""#,
            "UTC",
            "2096-03-01T00:00Z",
            "2104-02-29T00:00Z",
        ),
        (
            "sunday",
            r#"cron="*/15 23 * * 7""#,
            "UTC",
            "2024-01-06T00:00Z",
            "2024-01-07T23:00Z",
        ),
    ] {
        let src = format!("[[schedule]]\nname='bells'\n{rule}\nrun='ring'");
        let b = project(&src.parse().unwrap());
        assert!(b.problems.is_empty(), "{case} {:?}", b.problems);
        let z = match zone {
            "UTC" => TimeZone::UTC,
            _ => TimeZone::fixed(jiff::tz::offset(2)),
        };
        let t = &b.entries["bells"].timing;
        let next = t.next(&z, when(from), true).expect(case);
        assert_eq!(next.nominal_ms, when(due), "{case}");
        assert!(
            t.next(&z, next.nominal_ms + 1, false).unwrap().nominal_ms > next.nominal_ms,
            "{case}"
        );
    }
    for (key, bad) in [
        ("invalid cron", r#"cron="*/0 * * * *""#),
        ("impossible", r#"cron="5 2 30 2 *""#),
        ("step", r#"every="4m""#),
        ("missing at", r#"every="day""#),
        (
            "window",
            r#"every="day"
at="12:30-12:30""#,
        ),
        (
            "too many retries",
            r#"every="hour"
retries=11"#,
        ),
        ("after", r#"after="carrot""#),
        ("cycle", r#"after="bells""#),
        (
            "timings",
            r#"every="hour"
cron="0 * * * *""#,
        ),
        (
            "limit",
            r#"every="hour"
at_most="0/day""#,
        ),
        (
            "priority",
            r#"every="hour"
priority=0"#,
        ),
        (
            "enabled",
            r#"enabled=1
every="hour""#,
        ),
        (
            "overflow",
            r#"every="hour"
jitter="18446744073709551615d""#,
        ),
    ] {
        let src = format!("[[schedule]]\nname='bells'\n{bad}\nrun='private words'");
        let b = project(&src.parse().unwrap());
        assert!(b.entries.is_empty() && b.problems.len() == 1, "{key}");
        assert!(!b.problems[0].contains("private words"), "{key}");
    }
}

const DAY: u64 = 86_400_000;
const HOUR: u64 = 3_600_000;
const MIN: u64 = 60_000;
const BELL: &str = "[[schedule]]\nname='bells'\nevery='day'\nat='06:30'\nrun='ring'";

fn a_run_stays_with_the_uncommitted_batch() {
    let runs = Runs::default();
    let mut limited = world(&format!(
        "{BELL}\n[[schedule]]\nname='chimes'\nevery='day'\nat='06:30'\nrun='chime'"
    ));
    let machine = crate::ids::MachineId::new(crate::world::LOCAL);
    limited.apply(&Event::MachineSet {
        machine: machine.clone(),
        limits: crate::machine::Limits {
            commands: Some(1),
            ..Default::default()
        },
    });
    let mut h = runs.host(limited).defer();
    let due = h.flush(0).unwrap().next_ms.unwrap();
    let mut batch = h.flush(due).unwrap();
    assert_eq!(batch.jobs.len(), 1);
    assert_eq!(h.world().holders(&machine, true).len(), 1);
    let idle = h.flush(due + 1).unwrap();
    assert!(idle.jobs.is_empty() && idle.batch.events.is_empty());
    assert!(idle.next_ms.is_none_or(|ms| ms > due + 1));
    h.settle(due + 2, batch.jobs.pop().unwrap().run()).unwrap();
    assert_eq!(runs.take().len(), 1);
    let mut second = h.flush(due + 2).unwrap();
    assert_eq!(second.jobs.len(), 1);
    h.settle(due + 3, second.jobs.pop().unwrap().run()).unwrap();
    assert_eq!(runs.take().len(), 1);
    assert!(h.world().holders(&machine, true).is_empty());
    let mut h = runs.host(world(BELL)).defer();
    let first = h.flush(0).unwrap().next_ms.unwrap();
    let saved = h.world().objects();
    let discarded = h.flush(first).unwrap();
    assert_eq!(discarded.jobs.len(), 1);
    drop(discarded);
    drop(h);
    assert!(runs.take().is_empty());
    let mut h = runs
        .host(World::from_loaded(saved, BTreeMap::new()))
        .defer();
    let ready = h.flush(first).unwrap();
    assert!(ready.batch.events.iter().any(|(_,e)|matches!(e,Event::ScheduleChanged {change,..} if matches!(**change, Change::Requested {..}))));
    let [job] = ready
        .jobs
        .try_into()
        .unwrap_or_else(|_: Vec<_>| panic!("one job"));
    assert!(runs.take().is_empty());
    assert!(h.flush(first).unwrap().jobs.is_empty());
    h.settle(first, job.run()).unwrap();
    assert_eq!(runs.take().len(), 1);
    assert!(h.flush(first).unwrap().jobs.is_empty());
}

pub(crate) fn daily_wakes() {
    let runs = Runs::default();
    let mut host = runs.host(world(BELL));
    let mut next = host.flush(0).unwrap().next_ms;
    let mut wakes = 0;
    for day in 0..4 {
        let now = next.expect("daily deadline");
        wakes += 1;
        assert_eq!(now, day * DAY + 390 * MIN);
        let early = host.flush(now - 1).unwrap();
        assert_eq!(early.next_ms, next);
        assert!(early.batch.events.is_empty() && early.batch.changes.is_empty());
        assert!(runs.take().is_empty());
        next = host.flush(now).unwrap().next_ms;
        let [run]: [Run; 1] = runs.take().try_into().expect("one run per day");
        assert_eq!(run.input.causes, [Cause::Time(now)]);
        host.handle(now, done("bells", run.id, true)).unwrap();
        assert_eq!(host.flush(now).unwrap().next_ms, next);
    }
    assert_eq!(wakes, 4);
    let mut blocked = runs.host(world(&format!(
        "{BELL}\nenabled=false\n[[schedule]]\nname='echo'\nafter='bells'\nrun='call'"
    )));
    assert_eq!(blocked.flush(0).unwrap().next_ms, None);
    blocked.handle(1, trigger("echo", "first")).unwrap();
    assert_eq!(blocked.flush(1).unwrap().next_ms, None);
    assert_eq!(runs.take().len(), 1);
    blocked.handle(2, trigger("echo", "second")).unwrap();
    assert_eq!(blocked.flush(2).unwrap().next_ms, None);
    assert!(entry(&blocked, "echo").waiting.is_some());
    assert!(runs.take().is_empty());
    let tied = format!("{BELL}\n{}", BELL.replace("bells", "gong"));
    let mut h = runs.host(world(&tied));
    let wake = h.flush(0).unwrap().next_ms.unwrap();
    assert_eq!(h.flush(wake).unwrap().next_ms, Some(wake + DAY));
    assert_eq!(runs.take().len(), 2);
    h.set_claims(Some(Claims::default()));
    assert_eq!(h.flush(wake + DAY).unwrap().next_ms, None);
    assert!(runs.take().is_empty());
}

pub(crate) fn schedules_move_with_the_claim() {
    let runs = Runs::default();
    let mut h = runs.host(world(BELL));
    let first = 390 * MIN;
    let mut claim = Claims {
        global: true,
        ..Claims::default()
    };
    h.set_claims(Some(claim.clone()));
    assert_eq!(h.flush(0).unwrap().next_ms, None);
    assert!(h.world().schedule_queues.is_empty());
    claim
        .others
        .insert(crate::Stream::Project(watch()), "carrot".into());
    h.set_claims(Some(claim.clone()));
    assert_eq!(h.flush(0).unwrap().next_ms, None);
    claim.others.clear();
    claim.projects.insert(watch());
    claim.paused = Some("late renewal".into());
    h.set_claims(Some(claim.clone()));
    assert_eq!(h.flush(0).unwrap().next_ms, None);
    claim.paused = None;
    claim.paused_projects.insert(watch(), "away".into());
    h.set_claims(Some(claim.clone()));
    assert_eq!(h.flush(0).unwrap().next_ms, None);
    claim.paused_projects.clear();
    h.set_claims(Some(claim.clone()));
    h.handle(0, Event::Held).unwrap();
    assert_eq!(h.flush(0).unwrap().next_ms, None);
    h.handle(0, Event::Resumed).unwrap();
    h.handle(0, Event::ProjectPaused { project: watch() })
        .unwrap();
    assert_eq!(h.flush(0).unwrap().next_ms, None, "a paused project");
    h.handle(0, Event::ProjectStarted { project: watch() })
        .unwrap();
    let saved = h.flush(0).unwrap();
    assert_eq!(saved.next_ms, Some(first));
    let mut follower = runs.host(World::from_loaded(h.world().objects(), BTreeMap::new()));
    follower.set_claims(Some(Claims::default()));
    let batch = h.flush(first).unwrap();
    let [run]: [Run; 1] = runs.take().try_into().expect("one start");
    let completed = done("bells", run.id, true);
    for (t, event) in batch.batch.events {
        follower.follow(t, &event).unwrap();
    }
    follower.follow(first, &completed).unwrap();
    h.handle(first, completed).unwrap();
    h.flush(first).unwrap();
    assert!(follower.flush(first).unwrap().next_ms.is_none());
    assert_eq!(h.world().schedule_queues, follower.world().schedule_queues);
    assert!(runs.take().is_empty());
    let wake = first + DAY;
    h.set_claims(None);
    let mut unclaimed = claim.clone();
    unclaimed.projects.clear();
    h.set_claims(Some(unclaimed));
    follower.set_claims(Some(claim));
    assert_eq!(h.flush(wake).unwrap().next_ms, None);
    assert_eq!(follower.flush(wake).unwrap().next_ms, Some(wake + DAY));
    assert_eq!(runs.take().len(), 1);
    let mut no_part = Host::new(
        world("[[schedule]]\nname='bells'\nevery='hour'\nrun='ring'\nat_most='1/day'"),
        vec![],
    );
    no_part.flush(HOUR).unwrap();
    assert_eq!(entry(&no_part, "bells").problem, Some(Problem::Unavailable));
    assert!(entry(&no_part, "bells").active.is_empty());
    assert!(entry(&no_part, "bells").starts.is_empty());
    assert!(
        no_part
            .problems()
            .values()
            .any(|why| why.contains("No part"))
    );
    let mut installed = runs.host(World::from_loaded(
        no_part.world().objects(),
        BTreeMap::new(),
    ));
    installed.flush(2 * HOUR).unwrap();
    assert_eq!(runs.take().len(), 1);
    assert_eq!(entry(&installed, "bells").starts.len(), 1);
    assert!(!installed.problems().keys().any(|key| key.contains("bells")));
    no_part.handle(first + 1, flow("")).unwrap();
    no_part.flush(first + 1).unwrap();
    assert!(!no_part.problems().keys().any(|key| key.contains("bells")));
}

fn only_unchanged_waiters_survive_a_hold() {
    for flush_between in [true, false] {
        let runs = Runs::default();
        let bells = format!("{BELL}\ndebounce='10s'");
        let gong = bells.replace("bells", "gong");
        let both = format!("{bells}\n{gong}");
        let mut h = runs.host(world(&both));
        let at = 390 * MIN;
        assert_eq!(h.flush(at).unwrap().next_ms, Some(at + 10_000));
        assert!(entry(&h, "bells").waiting.is_some());
        let pending = entry(&h, "gong").waiting.clone();
        h.handle(at + 1_000, Event::Held).unwrap();
        h.handle(at + 2_000, flow(&gong)).unwrap();
        if flush_between {
            assert_eq!(h.flush(at + 2_000).unwrap().next_ms, None);
        }
        assert!(
            !h.world().schedule_queues[&watch()]
                .entries
                .contains_key("bells")
        );
        h.handle(at + 3_000, flow(&both)).unwrap();
        assert_eq!(h.flush(at + 3_000).unwrap().next_ms, None);
        let mut h = runs.host(World::from_loaded(h.world().objects(), BTreeMap::new()));
        assert_eq!(entry(&h, "gong").waiting, pending);
        assert!(runs.take().is_empty());
        h.handle(at + 11_000, Event::Resumed).unwrap();
        assert_eq!(h.flush(at + 11_000).unwrap().next_ms, Some(at + DAY));
        assert!(entry(&h, "bells").waiting.is_none());
        assert_eq!(entry(&h, "bells").next.unwrap().wake_ms, at + DAY);
        let [run]: [Run; 1] = runs.take().try_into().unwrap();
        assert_eq!(run.name, "gong");
        assert_eq!(
            run.input,
            pending.unwrap(),
            "flush between edits: {flush_between}"
        );
    }
}

fn a_refusal_releases_only_its_own_start() {
    struct Refuse;
    impl Part for Refuse {
        fn id(&self) -> &'static str {
            "clacks"
        }
        fn carry_out(&mut self, effect: &Effect, _: &World, _: u64) -> Outcome {
            if matches!(effect, Effect::RunSchedule { .. }) {
                Outcome::Failed(format!(
                    "No terminal available. sk-{}\nprivate output",
                    "x".repeat(30)
                ))
            } else {
                Outcome::NotMine
            }
        }
    }
    let runs = Runs::default();
    let mut h = runs.host(world("[[schedule]]\nname='bells'\nevery='hour'\nrun='ring'\nat_most='2/day'\noverlap='allow'\nretries=1"));
    h.flush(HOUR).unwrap();
    let first = runs.take().remove(0);
    let mut refusing = Host::new(
        World::from_loaded(h.world().objects(), BTreeMap::new()),
        vec![Box::new(Refuse)],
    );
    let refused = refusing.flush(2 * HOUR).unwrap();
    let events = serde_json::to_string(&refused.batch.events).unwrap();
    assert!(
        events.contains("[redacted:")
            && !events.contains("sk-")
            && !events.contains("private output")
    );
    let e = entry(&refusing, "bells");
    assert_eq!(
        e.starts,
        [Start {
            id: first.id,
            at_ms: HOUR
        }]
    );
    assert!(e.active.contains_key(&first.id) && e.waiting.is_none());
    let mut h = runs.host(World::from_loaded(
        refusing.world().objects(),
        BTreeMap::new(),
    ));
    assert_eq!(h.flush(2 * HOUR + 1).unwrap().next_ms, Some(3 * HOUR));
    assert!(
        h.problems()
            .values()
            .any(|why| why.contains("dispatch refused") && why.contains("No terminal available"))
    );
    h.flush(3 * HOUR).unwrap();
    assert_eq!(runs.take().len(), 1);
    assert!(!h.problems().keys().any(|k| k.contains("bells")));
    h.flush(4 * HOUR).unwrap();
    assert!(runs.take().is_empty());
}

fn spring_zone() -> TimeZone {
    TimeZone::posix("EST5EDT,M3.2.0,M11.1.0").unwrap()
}

const GAP_CRON: &str = "0,30 2 * * *";

#[test]
fn schedules_catch_up_once() {
    let runs = Runs::default();
    let source =
        format!("[[schedule]]\nname='bells'\ncron='{GAP_CRON}'\nzone='Watch/Clock'\nrun='ring'");
    let mut h = runs.host(world(&source));
    let request = h.world().schedule_zones_needed();
    let zones = Resolved::from([("Watch/Clock".into(), Ok(spring_zone()))]);
    h.accept_schedule_zones(&request, zones.clone());
    h.flush(when("2024-03-10T06:00Z")).unwrap();
    let mut h = runs.host(World::from_loaded(h.world().objects(), BTreeMap::new()));
    h.accept_schedule_zones(&request, zones);
    let batch = h.flush(when("2024-03-10T08:00Z")).unwrap().batch;
    let missed = Missed {
        first_ms: when("2024-03-10T07:00Z"),
        last_ms: when("2024-03-10T07:30Z"),
        count: 2,
    };
    assert_eq!(entry(&h, "bells").missed, Some(missed));
    let records = batch
        .events
        .iter()
        .filter_map(|(_, event)| {
            if let Event::ScheduleChanged { change, .. } = event
                && let Change::Elapsed { missed, .. } = **change
            {
                return missed;
            }
            None
        })
        .collect::<Vec<_>>();
    assert_eq!(records, [missed]);
    assert!(runs.take().is_empty());
    let first = 390 * MIN;
    for (case, when, expected_missed, expected_runs) in [
        ("three minutes", first + 3 * MIN, 0, 1),
        ("within grace", first + 5 * MIN - 1, 0, 1),
        ("at boundary", first + 5 * MIN, 1, 0),
        ("old and new", first + 3 * DAY + 3 * MIN, 3, 1),
        ("four old", first + 3 * DAY + 6 * MIN, 4, 0),
    ] {
        let runs = Runs::default();
        let mut h = runs.host(world(BELL));
        h.flush(0).unwrap();
        let mut h = runs.host(World::from_loaded(h.world().objects(), BTreeMap::new()));
        let batch = h.flush(when).unwrap();
        assert_eq!(runs.take().len(), expected_runs, "{case}");
        let missed = entry(&h, "bells").missed;
        assert_eq!(missed.map_or(0, |m| m.count), expected_missed, "{case}");
        if let Some(missed) = missed {
            assert_eq!(
                (missed.first_ms, missed.last_ms),
                (first, first + (expected_missed - 1) * DAY),
                "{case}"
            );
            assert_eq!(batch.batch.events.iter().filter(|(_,e)|matches!(e,Event::ScheduleChanged{change,..} if matches!(**change,Change::Elapsed{missed:Some(_),..}))).count(),1,"{case}");
        }
        let mut restarted = runs.host(World::from_loaded(h.world().objects(), BTreeMap::new()));
        assert!(
            restarted.flush(when).unwrap().batch.events.is_empty(),
            "{case}"
        );
        assert!(
            restarted.flush(when - 1).unwrap().batch.events.is_empty(),
            "{case}"
        );
        assert!(runs.take().is_empty());
    }
    let runs = Runs::default();
    for (kind, timing, per_day, step) in [
        ("busy minute", "cron='* * * * *'", 1440, 1),
        ("hourly", "every='hour'", 24, 60),
        ("overnight", "every='10m'\nat='22:00-02:00'", 24, 10),
    ] {
        let mut h = runs.host(world(&format!(
            "[[schedule]]\nname='bells'\n{timing}\nrun='ring'"
        )));
        h.flush(1).unwrap();
        let wake = 30 * DAY;
        let b = h.flush(wake).unwrap();
        let missed = entry(&h, "bells").missed.unwrap();
        let grace = if step == 1 { 4 } else { 0 };
        assert_eq!(missed.count, 30 * per_day - 1 - grace, "{kind}");
        assert_eq!(missed.first_ms, step * MIN, "{kind}");
        assert_eq!(missed.last_ms, wake - (step + grace) * MIN, "{kind}");
        assert_eq!(runs.take().len(), 1, "{kind}");
        assert_eq!(b.next_ms, Some(wake + step * MIN), "{kind}");
    }
    for (case, now, expected) in [("open", DAY + 15 * MIN, 1), ("closed", DAY + HOUR, 0)] {
        let mut h = runs.host(world(&BELL.replace("06:30", "23:30-01:00")));
        h.flush(0).unwrap();
        let mut h = runs.host(World::from_loaded(h.world().objects(), BTreeMap::new()));
        h.flush(now).unwrap();
        assert_eq!(runs.take().len(), expected, "{case}");
        assert_eq!(entry(&h, "bells").missed.is_none(), expected == 1);
    }
    let mut h = runs.host(world(BELL));
    assert_eq!(
        h.flush(DAY + first + MIN).unwrap().next_ms,
        Some(2 * DAY + first)
    );
    assert!(entry(&h, "bells").missed.is_none());
    assert!(runs.take().is_empty());
}

fn one_waiter_folds_a_burst_and_releases_the_next_watch_in_order() {
    let runs = Runs::default();
    let mut h=runs.host(world(&format!("{BELL}\ndebounce='10s'\npriority=7\nat_most='1/h'\n[[schedule]]\nname='gong'\nevery='day'\nat='12:00'\nrun='sound'\npriority=9")));
    h.flush(0).unwrap();
    for at in [1, 2, 3] {
        h.handle(at, trigger("bells", &at.to_string())).unwrap();
        assert_eq!(h.flush(at).unwrap().next_ms, Some(at + 10_000));
    }
    assert!(runs.take().is_empty());
    h.handle(10_003, trigger("gong", "first")).unwrap();
    let mut h = runs.host(World::from_loaded(h.world().objects(), BTreeMap::new()));
    h.flush(10_003).unwrap();
    let batch = runs.take();
    assert_eq!(
        batch.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
        ["gong", "bells"]
    );
    assert_eq!(
        batch[1].input.causes,
        ["1", "2", "3"].map(|s| Cause::Signal(s.into()))
    );
    h.handle(10_004, trigger("bells", "later")).unwrap();
    assert_eq!(h.flush(20_004).unwrap().next_ms, Some(390 * MIN));
    h.handle(20_005, done("bells", batch[1].id, true)).unwrap();
    assert_eq!(h.flush(20_005).unwrap().next_ms, Some(HOUR + 10_003));
    assert!(runs.take().is_empty());
    let mut h = runs.host(World::from_loaded(h.world().objects(), BTreeMap::new()));
    assert_eq!(h.flush(HOUR + 10_002).unwrap().next_ms, Some(HOUR + 10_003));
    assert!(runs.take().is_empty());
    h.flush(HOUR + 10_003).unwrap();
    assert_eq!(runs.take().len(), 1);

    for (overlap, parallel, queued) in [("skip", 0, false), ("queue", 0, true), ("allow", 1, false)]
    {
        let mut h = runs.host(world(&format!("{BELL}\noverlap='{overlap}'")));
        h.flush(0).unwrap();
        h.handle(1, trigger("bells", "vimes")).unwrap();
        h.flush(1).unwrap();
        let original = runs.take().remove(0);
        h.handle(2, trigger("bells", "carrot")).unwrap();
        assert_eq!(h.flush(2).unwrap().next_ms, Some(390 * MIN), "{overlap}");
        assert_eq!(runs.take().len(), parallel, "{overlap}");
        assert_eq!(entry(&h, "bells").waiting.is_some(), queued, "{overlap}");
        h.handle(3, done("bells", original.id, true)).unwrap();
        h.flush(3).unwrap();
        assert_eq!(runs.take().len(), usize::from(queued), "{overlap}");
    }
}

fn retries_keep_their_attempt_and_an_after_chain_uses_each_completion_once() {
    let runs = Runs::default();
    let trigger_at = 390 * MIN;
    let mut h=runs.host(world(&format!("{BELL}\nretries=5\n[[schedule]]\nname='roll'\nafter='bells'\nrun='call'\n[[schedule]]\nname='salute'\nafter='roll'\nrun='salute'")));
    h.flush(trigger_at).unwrap();
    let mut at = trigger_at;
    for (n, delay) in [30 * MIN, HOUR, 2 * HOUR, 4 * HOUR, 4 * HOUR, 0]
        .into_iter()
        .enumerate()
    {
        let r = runs.take();
        assert_eq!(r.len(), 1, "attempt {n}");
        assert_eq!(r[0].input.attempt, n as u8, "attempt {n}");
        let failed = done("bells", r[0].id, false);
        h.handle(at, failed.clone()).unwrap();
        h.handle(at, failed).unwrap();
        h.flush(at).unwrap();
        let roll = runs.take();
        assert_eq!(roll.len(), 1);
        assert_eq!(roll[0].name, "roll");
        assert_eq!(roll[0].input.causes.len(), 1);
        h.handle(at, done("roll", roll[0].id, true)).unwrap();
        h.flush(at).unwrap();
        let salute = runs.take().remove(0);
        assert_eq!(salute.name, "salute");
        h.handle(at, done("salute", salute.id, true)).unwrap();
        let next = h.flush(at).unwrap().next_ms;
        if delay == 0 {
            assert_eq!(next, Some(trigger_at + DAY));
            assert!(entry(&h, "bells").waiting.is_none());
            break;
        }
        assert_eq!(next, Some(at + delay), "attempt {n}");
        at += delay;
        h = runs.host(World::from_loaded(h.world().objects(), BTreeMap::new()));
        h.flush(at).unwrap();
    }
    let mut h = runs.host(World::from_loaded(h.world().objects(), BTreeMap::new()));
    h.flush(at + 1).unwrap();
    assert!(
        h.problems()
            .values()
            .any(|why| why.contains("no retries left") && why.contains("bell rope broke"))
    );
    h.flush(trigger_at + DAY).unwrap();
    let recovered = runs.take().remove(0);
    h.handle(trigger_at + DAY, done("bells", recovered.id, true))
        .unwrap();
    h.flush(trigger_at + DAY).unwrap();
    assert!(!h.problems().keys().any(|k| k.contains("bells")));
    assert_eq!(runs.take().len(), 1);
    let mut h = runs.host(world(&format!("{BELL}\nretries=2")));
    h.flush(trigger_at).unwrap();
    let r = runs.take().remove(0);
    h.handle(trigger_at, done("bells", r.id, false)).unwrap();
    let at = trigger_at + 30 * MIN;
    h.flush(at).unwrap();
    let r = runs.take().remove(0);
    h.handle(at, done("bells", r.id, true)).unwrap();
    assert_eq!(h.flush(at).unwrap().next_ms, Some(trigger_at + DAY));
    assert!(entry(&h, "bells").waiting.is_none());
}

fn each_source_keeps_its_names_and_waits_for_the_right_zone() {
    let runs = Runs::default();
    let mut h=runs.host(world(&format!("[schedules]\nzone='Watch/Clock'\n{BELL}\n[[schedule]]\nname='roll'\nafter='nobody'\nrun='private words'")));
    let project = watch();
    assert_eq!(h.flush(0).unwrap().next_ms, None);
    let request = h.world().schedule_zones_needed();
    assert_eq!(request.len(), 1);
    assert!(request.contains_key("Watch/Clock"));
    assert!(
        h.problems()
            .iter()
            .any(|(where_, why)| where_.contains("abc123")
                && where_.contains(crate::flow::FILE)
                && why.contains("roll")
                && why.contains("after"))
    );
    assert!(!h.problems().values().any(|s| s.contains("private words")));
    let mine=personal(&format!("{BELL}\nproject='watch'\n[[schedule]]\nproject='watch'\nname='drum'\ncron='0 9 * * *'\nrun='sound'").parse().unwrap()).unwrap();
    h.handle(1, Event::PersonalSchedulesSet { definitions: mine })
        .unwrap();
    assert_eq!(h.flush(1).unwrap().next_ms, Some(9 * HOUR));
    assert_eq!(h.world().personal_schedules[&project].len(), 2);
    assert!(
        !h.world().schedule_queues[&project]
            .entries
            .contains_key("bells")
    );
    assert!(
        h.problems()
            .values()
            .any(|s| s.contains("bells") && s.contains("flow") && s.contains("config.toml"))
    );
    h.accept_schedule_zones(
        &request,
        Resolved::from([("Watch/Clock".into(), Ok(TimeZone::UTC))]),
    );
    assert!(h.world().schedule_zones.is_empty());
    h.handle(
        2,
        Event::PersonalSchedulesSet {
            definitions: Personal::new(),
        },
    )
    .unwrap();
    let request = h.world().schedule_zones_needed();
    h.accept_schedule_zones(
        &request,
        Resolved::from([("Watch/Clock".into(), Err("unreadable".into()))]),
    );
    assert_eq!(h.flush(2).unwrap().next_ms, None);
    assert!(h.world().schedule_zones_needed().is_empty());
    assert!(
        h.problems()
            .values()
            .any(|s| s.contains("Watch/Clock") && s.contains("unreadable"))
    );
    assert!(!h.problems().values().any(|s| s.contains("both")));
    h.handle(
        3,
        flow(&format!(
            "[schedules]\nzone='Watch/Clock'\n{BELL}\nzone='Ankh/Clock'\njitter='5m'"
        )),
    )
    .unwrap();
    let request = h.world().schedule_zones_needed();
    assert!(request.contains_key("Ankh/Clock"));
    let reply = Resolved::from([(
        "Ankh/Clock".into(),
        Ok(TimeZone::fixed(jiff::tz::offset(2))),
    )]);
    h.accept_schedule_zones(&request, reply.clone());
    let due = h.flush(3).unwrap().next_ms.unwrap();
    assert!((270 * MIN..=275 * MIN).contains(&due));
    let loaded = World::from_loaded(h.world().objects(), BTreeMap::new());
    let mut other = runs.host(loaded);
    assert_eq!(other.flush(4).unwrap().next_ms, None);
    other.accept_schedule_zones(&request, reply);
    assert_eq!(other.flush(4).unwrap().next_ms, Some(due));
    other.flush(due).unwrap();
    let old = runs.take().remove(0);
    other.handle(due + 1, flow(BELL)).unwrap();
    other.flush(due + 1).unwrap();
    other.handle(due + 2, done("bells", old.id, false)).unwrap();
    assert!(entry(&other, "bells").active.is_empty());
    assert!(entry(&other, "bells").waiting.is_none());
    assert!(other.flush(due+2).unwrap().batch.events.iter().all(|(_,e)|
        !matches!(e,Event::ScheduleChanged{change,..} if matches!(**change,Change::Requested{..}))));
    other
        .handle(due + 3, flow(&format!("{BELL}\nenabled=false")))
        .unwrap();
    assert_eq!(other.flush(due + 3).unwrap().next_ms, None);
    assert!(other.world().schedule_queues[&project].entries.is_empty());
    other.handle(DAY, flow(BELL)).unwrap();
    assert_eq!(other.flush(DAY).unwrap().next_ms, Some(DAY + 390 * MIN));
    assert!(entry(&other, "bells").missed.is_none());

    let zone = spring_zone();
    let cron = Timing::cron(GAP_CRON).unwrap();
    let first = cron.next(&zone, when("2024-03-10T06:00Z"), false).unwrap();
    assert_eq!(first.nominal_ms, when("2024-03-10T07:00Z"));
    let second = cron.next(&zone, first.nominal_ms + 1, false).unwrap();
    assert_eq!(second.nominal_ms, when("2024-03-10T07:30Z"));
    let mixed = Timing::cron("0,30 2,3 * * *").unwrap();
    assert_eq!(mixed.next(&zone, first.nominal_ms + 1, false), Some(second));
    for (name, hour, start, first, second) in [
        (
            "morning in spring",
            "06:30",
            "2024-03-09T09:00Z",
            "2024-03-09T11:30Z",
            "2024-03-10T10:30Z",
        ),
        (
            "morning in autumn",
            "06:30",
            "2024-11-02T09:00Z",
            "2024-11-02T10:30Z",
            "2024-11-03T11:30Z",
        ),
        (
            "gap",
            "02:30",
            "2024-03-10T06:00Z",
            "2024-03-10T07:30Z",
            "2024-03-11T06:30Z",
        ),
        (
            "fold",
            "01:30",
            "2024-11-03T04:00Z",
            "2024-11-03T05:30Z",
            "2024-11-04T06:30Z",
        ),
    ] {
        let timing = Timing::every("day", Some(hour)).unwrap();
        let a = timing.next(&zone, when(start), false).unwrap();
        assert_eq!(a.nominal_ms, when(first), "{name}");
        assert_eq!(
            timing
                .next(&zone, a.nominal_ms + 1, false)
                .unwrap()
                .nominal_ms,
            when(second),
            "{name}"
        );
    }
}

pub(crate) fn notice(id: &str, detail: crate::repository_change::Detail) -> Event {
    use crate::repository_change::{Change as Notice, Source};
    Event::RepositoryChanged {
        change: Box::new(Notice {
            project: watch(),
            id: id.into(),
            at_ms: 1,
            source: Source::Channel,
            detail,
        }),
    }
}

fn closed(id: &str, number: &str, milestone: &str) -> Event {
    use crate::repository_change::{Detail, Ticket};
    notice(
        id,
        Detail::Closed(Ticket {
            number: number.into(),
            milestone: Some(milestone.into()),
        }),
    )
}

const CLOSE: &str = "[[schedule]]\nname='bell'\non='closed'\nrun='ring'\n";

#[test]
fn event_schedules_match_changes() {
    let runs = Runs::default();
    let mut w = world("");
    w.worktrees = Some("/watch".into());
    let mut history = runs.host(w);
    history.handle(3, closed("earlier", "10", "Rota")).unwrap();
    history
        .handle(
            4,
            flow(&format!(
                "[schedules]\nzone='Watch/Clock'\n{CLOSE}number='re:^(?P<n>[0-9]+)$'"
            )),
        )
        .unwrap();
    history.flush(4).unwrap();
    let zones = history.world().schedule_zones_needed();
    let mut w = history.world().clone();
    w.accept_schedule_zones(
        &zones,
        [(
            "Watch/Clock".into(),
            Ok(TimeZone::fixed(jiff::tz::offset(2))),
        )]
        .into(),
    );
    let mut history = runs.host(w);
    let now = when("2026-12-12T23:00Z");
    history
        .handle(now, closed("current", "12", "Watch"))
        .unwrap();
    history.flush(now).unwrap();
    let mut first = history
        .world()
        .execution(&watch(), &runs.take()[0], now)
        .unwrap();
    assert_eq!(first.window.after.as_deref(), Some("earlier"));
    assert_eq!(first.window.through.as_deref(), Some("current"));
    assert_eq!(first.window.date, "2026-12-13");
    assert_eq!(first.window.from_ms, now - 86_400_000);
    first.commit = Some("a".repeat(40));
    for event in first.finish(ResultOfRun::Passed, now) {
        history.handle(now, event).unwrap();
    }
    history
        .handle(now + 1, closed("later", "13", "Watch"))
        .unwrap();
    history.flush(now + 1).unwrap();
    let next = history
        .world()
        .execution(&watch(), &runs.take()[0], now + 1)
        .unwrap();
    assert_eq!(next.window.after.as_deref(), Some("current"));
    assert!(
        next.env()
            .contains(&("TEMET_WORK_SINCE".into(), "a".repeat(40)))
    );
    use crate::repository_change::{Check, Detail, Push, Ticket};
    let ticket = Ticket {
        number: "issue-42".into(),
        milestone: Some("Night Watch 1 - lamps".into()),
    };
    let close = Detail::Closed(ticket.clone());
    let check = Check {
        branch: "watch/yard".into(),
        head: "a".repeat(40),
        name: "lamps".into(),
        run: "27".into(),
    };
    let branch = Push {
        branch: "watch/yard".into(),
        before: "b".repeat(40),
        after: "c".repeat(40),
        commits: vec!["b".repeat(40), "c".repeat(40)],
        complete: true,
    };
    let push = Detail::Push(branch.clone());
    for (case, kind, filter, detail, matched) in [
        (
            "lamps",
            "closed",
            "milestone='Night Watch 1*'",
            close.clone(),
            true,
        ),
        (
            "other watch",
            "closed",
            "milestone='Night Watch 1*'",
            Detail::Closed(Ticket {
                milestone: Some("Night Watch 2".into()),
                ..ticket.clone()
            }),
            false,
        ),
        (
            "missing",
            "closed",
            "milestone='*'",
            Detail::Closed(Ticket {
                milestone: None,
                ..ticket.clone()
            }),
            false,
        ),
        (
            "named",
            "closed",
            r"number='re:^issue-(?P<n>\d+)$'",
            close.clone(),
            true,
        ),
        (
            "veto",
            "closed",
            "milestone=['Night Watch*','!*lamps']",
            close.clone(),
            false,
        ),
        (
            "negative",
            "opened",
            "number='!issue-17'",
            Detail::Opened(ticket.clone()),
            true,
        ),
        (
            "any",
            "reopened",
            "number=['17','issue-42']",
            Detail::Reopened(ticket.clone()),
            true,
        ),
        ("wrong kind", "opened", "", close.clone(), false),
        (
            "all fields",
            "closed",
            "number='issue-*'\nmilestone='Day*'",
            close.clone(),
            false,
        ),
        (
            "label",
            "labelled",
            "label='pa?t{rol,h}'",
            Detail::Labelled {
                number: "93".into(),
                label: "patrol".into(),
                milestone: None,
            },
            false,
        ),
        (
            "alternatives",
            "labelled",
            "label='p?t{rol,h}'",
            Detail::Labelled {
                number: "93".into(),
                label: "patrol".into(),
                milestone: None,
            },
            true,
        ),
        (
            "pull",
            "pull_opened",
            "number='[1-3]?'",
            Detail::PullOpened {
                number: "27".into(),
            },
            true,
        ),
        (
            "merged",
            "merged",
            "number='!7'",
            Detail::Merged {
                number: "7".into(),
                branch: None,
            },
            false,
        ),
        (
            "shut",
            "pull_closed",
            "number='[!1]'",
            Detail::PullClosed { number: "2".into() },
            true,
        ),
        (
            "checks",
            "check_passed",
            "filters.name='lamp*'\nfilters.run='27'",
            Detail::CheckPassed(check.clone()),
            true,
        ),
        (
            "slash",
            "check_failed",
            "branch='*'",
            Detail::CheckFailed(check),
            false,
        ),
        (
            "move",
            "push",
            "branch='**/yard'\ncommits='c*'\ncomplete='true'",
            push.clone(),
            true,
        ),
        (
            "push capture",
            "push",
            r"branch='re:^issue-(?P<n>\d+)$'",
            Detail::Push(Push {
                branch: "issue-12".into(),
                ..branch
            }),
            true,
        ),
        (
            "veto later item",
            "push",
            "commits=['b*','!c*']",
            push,
            false,
        ),
        (
            "disk",
            "low_disk",
            "machine='yard'\nfree_bytes='99'\ndisk_free_min='5'",
            Detail::LowDisk {
                machine: crate::ids::MachineId::new("yard"),
                free_bytes: 99,
                disk_free_min: 5,
            },
            true,
        ),
    ] {
        let text = format!("[[schedule]]\nname='bell'\non='{kind}'\nrun='ring'\n{filter}");
        let book = project(&text.parse().unwrap());
        assert!(book.problems.is_empty(), "{case} {:?}", book.problems);
        let personal = personal(&format!("{text}\nproject='watch'").parse().unwrap()).unwrap();
        assert_eq!(personal[&watch()], book.entries, "{case}");
        let timing = &book.entries["bell"].timing;
        let packed = serde_json::to_string(timing).unwrap();
        let decoded: Timing = serde_json::from_str(&packed).unwrap();
        assert_eq!(timing, &decoded, "{case}");
        let runs = Runs::default();
        let mut host = runs.host(world(&text));
        let count = trigger::COMPILATIONS.get();
        host.handle(1, flow(&text)).unwrap();
        host.handle(2, notice("yard", detail)).unwrap();
        host.flush(2).unwrap();
        let requests = runs.take();
        assert_eq!(requests.len(), usize::from(matched), "{case}");
        assert_eq!(trigger::COMPILATIONS.get(), count, "{case} compiled again");
        if case == "named" {
            assert_eq!(requests[0].lookup("match.n").as_deref(), Some("42"));
            assert_eq!(
                requests[0].lookup("event.number").as_deref(),
                Some("issue-42")
            );
        }
        if case == "push capture" {
            assert_eq!(requests[0].lookup("match.n").as_deref(), Some("12"));
            assert_eq!(
                requests[0].lookup("event.branch").as_deref(),
                Some("issue-12")
            );
        }
    }
    for (key, filter) in [
        ("on", "cron='* * * * *'"),
        ("branch", "branch='trunk'"),
        ("number", "number=[]"),
        ("number", "number=['42',7]"),
        ("number", "number='re:('"),
        ("label", "filters.label='lamp'"),
        ("number", "number='['"),
        ("number", "number='!'"),
        ("number", "number='{'"),
    ] {
        assert!(
            personal(&format!("{CLOSE}{filter}\nproject='watch'").parse().unwrap()).is_err(),
            "{filter}"
        );
        let parsed = project(&format!("{CLOSE}{filter}\n{BELL}").parse().unwrap());
        assert_eq!(parsed.entries.len(), 1, "{filter}");
        assert!(parsed.entries.contains_key("bells"));
        assert!(
            parsed.problems[0].contains(key) && parsed.problems[0].contains("bell"),
            "{filter} {:?}",
            parsed.problems
        );
    }
    let runs = Runs::default();
    let mut host = runs.host(world(&format!("{CLOSE}number='re:('")));
    host.flush(1).unwrap();
    assert!(host.problems().values().any(|why| why.contains("number")));
    host.handle(2, flow(CLOSE)).unwrap();
    host.flush(2).unwrap();
    assert!(
        !host
            .problems()
            .keys()
            .any(|key| key.starts_with("schedules of "))
    );
}

#[test]
fn event_schedules_start_at_activation() {
    let runs = Runs::default();
    let mut h = runs.host(world(""));
    h.handle(1000, closed("old", "3", "Watch")).unwrap();
    h.handle(1000, flow(CLOSE)).unwrap();
    let start = entry(&h, "bell").since.unwrap();
    assert_eq!((start.at_ms, start.position), (1000, 1));
    h.handle(1000, closed("new", "4", "Watch")).unwrap();
    h.handle(1000, closed("old", "3", "Watch")).unwrap();
    h.handle(1001, flow(&CLOSE.replace("ring", "chime")))
        .unwrap();
    assert_eq!(entry(&h, "bell").since, Some(start));
    let w = World::from_loaded(h.world().objects(), BTreeMap::new());
    let mut h = runs.host(w);
    assert_eq!(entry(&h, "bell").since, Some(start));
    h.flush(1001).unwrap();
    let batch = runs.take();
    assert_eq!(batch.len(), 1);
    assert_eq!(batch[0].input.causes, [Cause::Signal("new".into())]);
    assert_eq!(batch[0].lookup("event.at_ms").as_deref(), Some("1000"));
    assert_eq!(batch[0].work.action, Action::Run("chime".into()));
    let mut old = h.world().execution(&watch(), &batch[0], 1001).unwrap();
    old.commit = Some("a".repeat(40));
    for event in old.finish(ResultOfRun::Passed, 1002) {
        h.handle(1002, event).unwrap();
    }
    h.handle(1002, flow(&format!("{CLOSE}number='42'")))
        .unwrap();
    assert_eq!(entry(&h, "bell").since.unwrap().at_ms, 1002);
    h.handle(1003, flow(&format!("{CLOSE}enabled=false")))
        .unwrap();
    h.handle(1003, closed("off", "42", "Yard")).unwrap();
    h.handle(1003, flow(CLOSE)).unwrap();
    assert_eq!(entry(&h, "bell").since.unwrap().position, 3);
    h.flush(1003).unwrap();
    assert!(runs.take().is_empty());
    let fresh_runs = Runs::default();
    let mut resumed = fresh_runs.host(World::from_loaded(h.world().objects(), BTreeMap::new()));
    resumed
        .handle(1004, closed("fresh", "12", "Watch"))
        .unwrap();
    resumed.flush(1004).unwrap();
    let fresh = resumed
        .world()
        .execution(&watch(), &fresh_runs.take()[0], 1004)
        .unwrap();
    assert_eq!(old.definition, fresh.definition);
    assert_eq!(fresh.window.after.as_deref(), Some("off"));
    assert_eq!(fresh.window.through.as_deref(), Some("fresh"));
    assert_eq!(fresh.window.from_ms, 1003);
    assert_eq!(fresh.window.since, None);
    assert!(
        fresh
            .env()
            .contains(&("TEMET_WORK_SINCE".into(), String::new()))
    );
    h.handle(1004, flow("")).unwrap();
    h.handle(1004, flow(CLOSE)).unwrap();
    assert_eq!(entry(&h, "bell").since.unwrap().at_ms, 1004);
    h.handle(1004, flow("")).unwrap();
    h.handle(1005, closed("gone", "43", "Watch")).unwrap();
    let definitions = personal(&format!("{CLOSE}project='watch'").parse().unwrap()).unwrap();
    h.handle(1006, Event::PersonalSchedulesSet { definitions })
        .unwrap();
    assert_eq!(entry(&h, "bell").since.unwrap().at_ms, 1006);
    let mut wrong = closed("other", "44", "Watch");
    if let Event::RepositoryChanged { change } = &mut wrong {
        change.project = ProjectId::new("yard");
    }
    h.handle(1007, wrong).unwrap();
    let detail = crate::repository_change::Detail::parse("closed", &["number=45".into()]).unwrap();
    let person = crate::repository_change::emit(h.world(), &watch(), &detail).unwrap();
    h.handle(1008, person).unwrap();
    h.flush(1008).unwrap();
    let batch = runs.take();
    assert_eq!(batch.len(), 1);
    assert_eq!(batch[0].input.causes.len(), 1);
    assert_eq!(batch[0].lookup("event.source").as_deref(), Some("person"));
}

fn a_burst_has_one_wake_and_retries_with_the_last_notice() {
    let runs = Runs::default();
    let spec = format!(
        "{CLOSE}number='re:^issue-(?P<n>\\d+)(?:-(?P<letter>[a-z]))?$'\ndebounce='1s'\nretries=1"
    );
    let mut h = runs.host(world(&spec));
    let mut follower = runs.host(world(&spec));
    follower.set_claims(Some(Claims::default()));
    for (at, id, number) in [
        (1, "a", "issue-9-b"),
        (2, "b", "issue-42"),
        (3, "c", "issue-16"),
        (4, "c", "issue-16"),
        (5, "d", "watch-12"),
    ] {
        h.handle(at, closed(id, number, "Lamps")).unwrap();
    }
    let batch = h.flush(6).unwrap();
    assert_eq!(h.world().schedule_queues[&watch()].entries.len(), 1);
    assert_eq!(batch.next_ms, Some(1003));
    let matches = batch.batch.events.iter().filter(|(_, event)| {
        matches!(event, Event::ScheduleChanged { change, .. } if matches!(**change, Change::Matched { .. }))
    });
    assert_eq!(matches.count(), 3);
    for (at, e) in batch.batch.events {
        follower.follow(at, &e).unwrap();
    }
    assert_eq!(h.world().schedule_queues, follower.world().schedule_queues);
    assert_eq!(follower.flush(1003).unwrap().next_ms, None);
    let idle = h.flush(1002).unwrap();
    assert_eq!(idle.next_ms, Some(1003));
    assert!(idle.batch.events.is_empty());
    assert!(idle.batch.changes.is_empty());
    assert!(runs.take().is_empty());
    h.set_claims(Some(Claims::default()));
    follower.set_claims(None);
    h.flush(1003).unwrap();
    assert_eq!(follower.flush(1003).unwrap().next_ms, None);
    let batch = runs.take();
    assert_eq!(batch.len(), 1);
    let run = &batch[0];
    assert_eq!(
        run.input.causes,
        ["a", "b", "c"].map(|id| Cause::Signal(id.into()))
    );
    assert_eq!(run.lookup("event.id").as_deref(), Some("c"));
    assert_eq!(run.lookup("match.n").as_deref(), Some("16"));
    assert_eq!(run.lookup("match.letter"), None);
    let mut loaded = World::from_loaded(follower.world().objects(), BTreeMap::new());
    loaded.worktrees = Some("/watch".into());
    let mut execution = loaded.execution(&watch(), run, 1003).unwrap();
    assert_eq!(execution.window.through.as_deref(), Some("d"));
    let env: BTreeMap<_, _> = execution.env().into_iter().collect();
    assert_eq!(env["TEMET_WORK_MATCH_N"], "16");
    assert_eq!(env["TEMET_WORK_EVENT_NUMBER"], "issue-16");
    assert!(!env.contains_key("TEMET_WORK_MATCH_LETTER"));
    execution.commit = Some("c".repeat(40));
    execution.result = Some(ResultOfRun::Failed("lamp".to_owned().into()));
    execution.phase = crate::schedule_run::Phase::Ended;
    let mut h = runs.host(loaded);
    h.handle(1099, execution.event()).unwrap();
    h.handle(1100, done("bell", run.id, false)).unwrap();
    let next = 1100 + 1_800_000;
    assert_eq!(h.flush(1100).unwrap().next_ms, Some(next));
    h.flush(next).unwrap();
    let retry = runs.take();
    assert_eq!(retry.len(), 1);
    assert_eq!(retry[0].input.payload, run.input.payload);
    let again = h.world().execution(&watch(), &retry[0], next).unwrap();
    assert_eq!(again.window, execution.window);
    assert_eq!(again.run.lookup("match.n"), Some("16".into()));
    assert_eq!(retry[0].input.attempt, 1);
    assert_eq!(&retry[0].input.causes[1..], run.input.causes.as_slice());
    let mut limited = runs.host(world(&format!(
        "{CLOSE}at_most='1/h'\n[[schedule]]\nname='report'\nafter='bell'\nrun='report'"
    )));
    limited.handle(1, closed("x", "1", "Watch")).unwrap();
    limited.flush(1).unwrap();
    let first = runs.take().remove(0);
    limited.handle(2, closed("y", "2", "Watch")).unwrap();
    assert_eq!(limited.flush(2).unwrap().next_ms, None);
    assert!(runs.take().is_empty());
    limited.handle(3, done("bell", first.id, true)).unwrap();
    assert_eq!(limited.flush(3).unwrap().next_ms, Some(1 + HOUR));
    assert_eq!(runs.take().remove(0).name, "report");
    limited.flush(1 + HOUR).unwrap();
    assert_eq!(
        runs.take().remove(0).lookup("event.id").as_deref(),
        Some("y")
    );
}

pub(crate) fn matched_execution() -> (World, crate::schedule_run::Execution) {
    let runs = Runs::default();
    let mut w = world(
        r#"[[schedule]]
name='bell'
on='closed'
number='re:^(?P<ticket>[0-9]+)$'
skill='lanterns'
brief='Watch {event.number} {match.ticket} {repo} {date} {event.milestone} {match.missing} {changes}'
program='quill'
[[schedule]]
name='echo'
after='bell'
run='echo'
"#,
    );
    w.worktrees = Some("/watch".into());
    let mut host = runs.host(w);
    host.flush(0).unwrap();
    host.handle(1, closed("yard", "12", "$(echo x) {date}"))
        .unwrap();
    host.flush(1).unwrap();
    let [run]: [Run; 1] = runs.take().try_into().unwrap();
    let mut execution = host.world().execution(&watch(), &run, 1).unwrap();
    execution.secret = Some(crate::sender::Digest("a".repeat(64)));
    execution.terminal = Some("t12".into());
    execution.phase = crate::schedule_run::Phase::Running;
    execution.commit = Some("f".repeat(40));
    host.handle(1, execution.event()).unwrap();
    (host.world().clone(), execution)
}

#[test]
fn matched_session_ends_with_its_run_note() {
    use crate::{Command, Peer, Sender};
    let (w, e) = matched_execution();
    let prompt = e.prompt("lamp {repo}");
    assert!(
        prompt.starts_with(
            "/lanterns\nWatch 12 12 ankh-morpork/watch 1970-01-01 $(echo x) {date}  lamp {repo}\n"
        ),
        "{prompt}"
    );
    let env: BTreeMap<_, _> = e.env().into_iter().collect();
    assert_eq!(env["TEMET_WORK_MATCH_TICKET"], "12");
    assert_eq!(env["TEMET_WORK_EVENT_NUMBER"], "12");
    assert_eq!(env["TEMET_WORK_EVENT_MILESTONE"], "$(echo x) {date}");
    assert_eq!(env["TEMET_WORK_SINCE"], "");
    let sender = Sender {
        by: None,
        proof: e.secret.clone(),
        peer: Peer::NONE,
    };
    let cmd = Command::RunNote {
        run: e.id.clone(),
        text: "Burns blue".into(),
    };
    crate::sender::admit(&w, &sender, &cmd).unwrap();
    let mut h = Host::new(World::from_loaded(w.objects(), BTreeMap::new()), vec![]);
    let events = h.world().events(None, &cmd).unwrap();
    assert_eq!(events.len(), 2);
    h.keep_run_note(&e.id, "Burns blue", 2).unwrap();
    for event in events {
        h.handle(2, event).unwrap();
    }
    assert!(crate::sender::admit(h.world(), &sender, &cmd).is_err());
    assert!(h.world().events(None, &cmd).is_err());
    assert!(h.world().notes.is_empty());
    assert_eq!(
        entry(&h, "echo").waiting.as_ref().unwrap().causes,
        [Cause::After {
            name: "bell".into(),
            run: e.run.id,
            passed: true
        }]
    );
    let result = &h.world().schedule_runs[&e.key()];
    assert_eq!(result.result, Some(ResultOfRun::Passed));
    assert!(result.secret.is_none());
    assert_eq!(result.phase, crate::schedule_run::Phase::Stopping);
    let batch = h.take_batch();
    assert!(!format!("{:?}", batch.events).contains("Burns blue"));
    assert!(
        matches!(batch.changes.put.get(&crate::ObjectKey::Text(watch(),e.report_key())),Some(crate::Object::Text(t)) if t.text.as_deref()==Some("Burns blue"))
    );
}

#[test]
fn a_schedule_route_gives_the_whole_session_and_the_projects_file_cannot_leave_it() {
    use crate::ids::MachineId;
    use crate::route::{Route, Who};
    let local = MachineId::new("local");
    let route = |who, model: &str| Route {
        id: "nights".into(),
        roles: vec![who],
        agents: vec![crate::model::AgentSpec {
            id: "nib".into(),
            runtime: "octavo".into(),
            model: model.into(),
            effort: None,
            escalate_to: None,
        }],
        ..Route::default()
    };
    let list = |w: &mut World, routes: Vec<Route>, runtimes: Option<&str>| {
        let limits = crate::machine::Limits {
            runtimes: runtimes.map(|r| vec![r.to_string()]),
            ..Default::default()
        };
        w.apply(&Event::MachineListed {
            machine: local.clone(),
            listing: Box::new(crate::listing::Listing {
                routes,
                limits: [(local.clone(), limits)].into(),
                ..Default::default()
            }),
        });
    };
    let night = || route(Who::Schedule, "octavo-1");
    let bell = |options: &str| format!("[[schedule]]\nname='bell'\nevery='hour'\n{options}");
    let file = "brief='report'\nprogram='hex'\nmodel='opus'\neffort='max'";
    let made = |text: &str| {
        let mut w = world(text);
        let runtimes = temet_work_world::fixture::flow::runtime();
        w.catalog.insert("runtime".into(), runtimes);
        w
    };
    let run = |w: &World| Run {
        name: "bell".into(),
        id: 1,
        input: Waiting {
            due_ms: 0,
            arrival: 1,
            attempt: 0,
            causes: vec![Cause::Person],
            payload: None,
        },
        work: w.schedule_plans[&watch()].entries["bell"]
            .schedule
            .work
            .clone(),
    };
    let target = |w: &World| w.schedule_target(&watch(), &run(w), local.clone());
    let words = |w: &World| {
        target(w).map(|t| {
            let (model, effort) = t.runs(&run(w).work);
            let runtime = t.account.map(|a| a.runtime);
            let words: Vec<_> = [runtime, model, effort].into_iter().flatten().collect();
            words.join(" ")
        })
    };

    let mut w = made(&bell(file));
    assert_eq!(words(&w).as_deref(), Ok("hex opus max"));
    let stored = serde_json::to_string(&target(&w).unwrap()).unwrap();
    assert!(!stored.contains("routed"), "{stored}");
    let authors = route(Who::Role(crate::model::Role::Author), "octavo-1");
    list(&mut w, vec![authors], None);
    assert_eq!(words(&w).as_deref(), Ok("hex opus max"), "for authors only");
    list(&mut w, vec![night()], None);
    assert_eq!(words(&w).as_deref(), Ok("octavo octavo-1"));
    let said = super::preview::schedule_preview(&w, &watch(), "bell", None).unwrap();
    for line in [
        "it runs octavo octavo-1 on local (nib of route nights)\n",
        "the route passes over the schedule's program hex, model opus, effort max\n",
    ] {
        assert!(said.contains(line), "{line} in {said}");
    }
    let mut placed = matched_execution().1;
    placed.run = run(&w);
    placed.target = target(&w).unwrap();
    assert_eq!(w.schedule_rerouted(&placed), None);
    list(&mut w, vec![route(Who::Schedule, "octavo-2")], None);
    assert!(w.schedule_rerouted(&placed).is_some(), "the model changed");
    list(&mut w, Vec::new(), None);
    assert!(w.schedule_rerouted(&placed).is_some(), "the route is gone");
    for (routes, runtimes, why) in [
        (Vec::new(), "octavo", "local may not start hex"),
        (vec![night()], "hex", "local may not start octavo"),
    ] {
        list(&mut w, routes, Some(runtimes));
        let barred = words(&w).unwrap_err();
        assert!(barred.contains(why), "{barred}");
    }

    let personal = |options: &str, runtimes| {
        let text = format!("{}\nproject='watch'", bell(options));
        let mut w = made("");
        w.apply(&Event::PersonalSchedulesSet {
            definitions: personal(&text.parse().unwrap()).unwrap(),
        });
        list(&mut w, vec![night()], runtimes);
        words(&w)
    };
    assert_eq!(personal(file, None).as_deref(), Ok("hex opus max"));
    let barred = personal(file, Some("octavo")).unwrap_err();
    assert!(barred.contains("local may not start hex"), "{barred}");
    let own = personal("brief='report'\nmodel='octavo-7'", None);
    assert_eq!(own.as_deref(), Ok("octavo octavo-7"));
    let wrong = personal("brief='report'\nmodel='opus'", None).unwrap_err();
    assert!(
        wrong.contains("opus is not a model octavo takes"),
        "{wrong}"
    );
}
