use std::sync::Arc;

use temet_work_core::Event;
use temet_work_core::host::{carry_out_here, due_here};
use temet_work_core::ids::{IssueId, ProjectId};
use temet_work_core::model::{Addresses, Stage};
use temet_work_core::notice::Notice;
use temet_work_core::settings::{Scope, Value};

use super::*;

const WATCH: &str = "https://hooks.example.com/watch";
const GUILD: &str = "https://hooks.example.com/guild";

fn fake() -> Arc<FakePoster> {
    Arc::new(FakePoster::new(|name| match name {
        "WATCH_HOOK" => Some(WATCH.into()),
        "GUILD_HOOK" => Some(GUILD.into()),
        _ => None,
    }))
}

fn part(poster: &Arc<FakePoster>, delays: [u64; 3]) -> Notices {
    let mut part = Notices::default().delays(delays);
    part.add(Arc::clone(poster) as Arc<dyn Poster>);
    part
}

fn project(w: &mut World, id: &str, notify: Option<&str>) {
    w.apply(&Event::ProjectAdded {
        project: ProjectId::new(id),
        tracker: "fake".into(),
        name: format!("ankh-morpork/{id}"),
        code_host: Some("fake".into()),
        repo: Some(format!("ankh-morpork/{id}")),
    });
    if let Some(reference) = notify {
        w.apply(&Event::SettingSet {
            scope: Scope::Project(ProjectId::new(id)),
            role: None,
            key: "notify".into(),
            value: Value::Text(reference.into()),
            by: "person".into(),
        });
    }
}

/// A world with the watch project sending notices to `env:WATCH_HOOK`, its
/// issue 12 with pull requests in watch and clocks, and the addresses the
/// tracker and code-host parts would give.
fn world() -> World {
    let mut w = World::default();
    project(&mut w, "watch", Some("env:WATCH_HOOK"));
    project(&mut w, "clocks", None);
    w.apply(&Event::IssueSynced {
        labels: None,
        issue: twelve(),
        title: "Mend the clock".into(),
        milestone: None,
        depends_on: vec![],
        order: 1,
        from_outside: false,
        closed: false,
    });
    let issue = w.issues.get_mut(&twelve()).expect("synced");
    issue.pulls.insert(ProjectId::new("watch"), "57".into());
    issue.pulls.insert(ProjectId::new("clocks"), "3".into());
    for id in ["watch", "clocks"] {
        w.addresses.insert(
            ProjectId::new(id),
            Addresses {
                issue: Some(format!("https://tracker.example.com/{id}/issues/{{}}")),
                pull: Some(format!("https://git.example.com/{id}/pull/{{}}")),
                ..Addresses::default()
            },
        );
    }
    w
}

fn twelve() -> IssueId {
    IssueId::new("watch", "12")
}

fn moved(from: Stage, to: Stage) -> Effect {
    Effect::Notify {
        notice: Notice::Stage {
            issue: twelve(),
            title: "Mend the clock".into(),
            from,
            to,
        },
    }
}

#[test]
fn a_stage_change_is_one_text_with_the_project_issue_stages_and_addresses() {
    let poster = fake();
    let mut part = part(&poster, [0; 3]);
    let w = world();
    let done = carry_out_here(
        &mut part,
        &moved(Stage::Working, Stage::InReview { round: 1 }),
        &w,
        0,
    );
    assert_eq!(done, Outcome::done());
    assert_eq!(
        poster.taken(),
        [(
            WATCH.to_string(),
            "watch: watch#12 Mend the clock\n\
             working → in review, round 1\n\
             Issue: https://tracker.example.com/watch/issues/12\n\
             Pull request: https://git.example.com/clocks/pull/3\n\
             Pull request: https://git.example.com/watch/pull/57"
                .to_string()
        )]
    );
    assert_eq!(part.problem(), None);
}

#[test]
fn an_address_no_part_gives_is_left_out() {
    let poster = fake();
    let mut part = part(&poster, [0; 3]);
    let mut w = world();
    w.addresses.remove(&ProjectId::new("clocks"));
    w.addresses
        .get_mut(&ProjectId::new("watch"))
        .expect("watch")
        .issue = None;
    carry_out_here(&mut part, &moved(Stage::New, Stage::Refining), &w, 0);
    let (_, text) = &poster.taken()[0];
    assert_eq!(
        text,
        "watch: watch#12 Mend the clock\nnew → refining\n\
         Pull request: https://git.example.com/watch/pull/57"
    );
}

#[test]
fn a_decision_names_the_question_and_the_option_taken_but_not_the_reason() {
    let poster = fake();
    let mut part = part(&poster, [0; 3]);
    let notice = Notice::Decision {
        issue: twelve(),
        title: "Mend the clock".into(),
        question: "Which spring".into(),
        took: "the brass one".into(),
    };
    carry_out_here(&mut part, &Effect::Notify { notice }, &world(), 0);
    let (_, text) = &poster.taken()[0];
    assert!(
        text.starts_with(
            "watch: watch#12 Mend the clock\nDecision recorded: Which spring\nTook: the brass one\n"
        ),
        "{text}"
    );
}

#[test]
fn a_project_with_no_notify_sends_nothing() {
    let poster = fake();
    let mut part = part(&poster, [0; 3]);
    let mut w = world();
    w.apply(&Event::IssueSynced {
        labels: None,
        issue: IssueId::new("clocks", "3"),
        title: "Wind it".into(),
        milestone: None,
        depends_on: vec![],
        order: 2,
        from_outside: false,
        closed: false,
    });
    let notice = Notice::Stage {
        issue: IssueId::new("clocks", "3"),
        title: "Wind it".into(),
        from: Stage::New,
        to: Stage::Refining,
    };
    assert_eq!(
        carry_out_here(&mut part, &Effect::Notify { notice }, &w, 0),
        Outcome::done()
    );
    assert!(poster.attempts().is_empty());
}

#[test]
fn a_problem_goes_to_every_distinct_reference_once() {
    let poster = fake();
    let mut part = part(&poster, [0; 3]);
    let mut w = world();
    project(&mut w, "guild", Some("env:GUILD_HOOK"));
    project(&mut w, "night", Some("env:WATCH_HOOK"));
    let record = record("tracker: the tracker cannot be reached", None);
    announce(&mut part, &[record], &w, 0);
    let mut taken = poster.taken();
    taken.sort();
    let text = "tracker: the tracker cannot be reached".to_string();
    assert_eq!(
        taken,
        [(GUILD.to_string(), text.clone()), (WATCH.to_string(), text)]
    );
}

#[test]
fn a_post_that_fails_twice_arrives_on_the_third_attempt_and_lists_nothing() {
    let poster = fake();
    poster.fail(WATCH, 2);
    let mut part = part(&poster, [0; 3]);
    carry_out_here(&mut part, &moved(Stage::New, Stage::Refining), &world(), 0);
    assert_eq!(poster.attempts().len(), 3);
    assert_eq!(poster.taken().len(), 1);
    assert_eq!(part.problem(), None);
}

#[test]
fn a_post_that_keeps_failing_is_dropped_after_four_attempts_naming_the_reference_only() {
    let poster = fake();
    poster.refuse(WATCH);
    let mut part = part(&poster, [0; 3]);
    let w = world();
    carry_out_here(&mut part, &moved(Stage::New, Stage::Refining), &w, 0);
    assert_eq!(poster.attempts().len(), ATTEMPTS);
    let line = part.problem().expect("a problem");
    assert_eq!(
        line,
        "notify env:WATCH_HOOK: status 500, 4 times; dropped watch#12: new to refining"
    );
    assert!(!line.contains(WATCH));
    poster.fail(WATCH, 0);
    carry_out_here(&mut part, &moved(Stage::Refining, Stage::Ready), &w, 0);
    assert_eq!(part.problem(), None);
    assert_eq!(poster.taken().len(), 1);
}

#[test]
fn a_failed_post_is_tried_again_on_the_parts_own_timer_and_in_order() {
    let poster = fake();
    poster.fail(WATCH, 1);
    let mut part = part(&poster, [1_000, 2_000, 3_000]);
    let w = world();
    carry_out_here(&mut part, &moved(Stage::New, Stage::Refining), &w, 0);
    carry_out_here(&mut part, &moved(Stage::Refining, Stage::Ready), &w, 10);
    assert_eq!(
        poster.attempts().len(),
        1,
        "the second waits behind the first"
    );
    let early = part.due(&w, 500);
    assert!(early.work.is_empty());
    assert_eq!(early.next_ms, Some(1_000));
    due_here(&mut part, &w, 1_000);
    let order: Vec<String> = poster
        .taken()
        .into_iter()
        .map(|(_, t)| t.lines().nth(1).unwrap_or_default().to_string())
        .collect();
    assert_eq!(order, ["new → refining", "refining → ready"]);
}

#[test]
fn a_reference_that_cannot_be_read_is_dropped_at_once() {
    let poster = fake();
    let mut part = part(&poster, [1_000; 3]);
    let mut w = world();
    w.apply(&Event::SettingSet {
        scope: Scope::Project(ProjectId::new("watch")),
        role: None,
        key: "notify".into(),
        value: Value::Text("env:NOBODY_SET_THIS".into()),
        by: "person".into(),
    });
    carry_out_here(&mut part, &moved(Stage::New, Stage::Refining), &w, 0);
    assert_eq!(
        part.problem().as_deref(),
        Some(
            "notify env:NOBODY_SET_THIS: the variable NOBODY_SET_THIS is not set; dropped \
             watch#12: new to refining"
        )
    );
    assert_eq!(part.due(&w, 5_000).next_ms, None, "nothing is tried again");
}

#[test]
fn at_most_a_hundred_wait_for_one_reference_and_the_oldest_is_dropped() {
    let poster = fake();
    poster.refuse(WATCH);
    let mut part = part(&poster, [60_000; 3]);
    let w = world();
    for n in 0..=MOST_WAITING {
        let to = Stage::InReview {
            round: u8::try_from(n % 200).unwrap_or(0),
        };
        carry_out_here(&mut part, &moved(Stage::Working, to), &w, 0);
    }
    let line = part.problem().expect("a problem");
    assert!(
        line.starts_with("notify env:WATCH_HOOK: more than 100 notices waited; dropped the oldest"),
        "{line}"
    );
    assert!(line.ends_with("working to in review, round 0"), "{line}");
    assert_eq!(part.hooks["env:WATCH_HOOK"].waiting.len(), MOST_WAITING);
}

fn record(text: &str, project: Option<&str>) -> Record {
    Record {
        id: "c0ffee-1".into(),
        kind: temet_work_core::notice::Kind::Problem,
        project: project.map(ProjectId::new),
        issue: None,
        text: text.into(),
        version: 1,
        began_ms: 1,
        ended_ms: None,
    }
}

/// Hands `records` to the part as the host does, and runs its posts here to their end.
fn announce(part: &mut Notices, records: &[Record], world: &World, now_ms: u64) {
    let mut outcome = part.announce(records, world, now_ms);
    while let Outcome::Later { work, .. } = outcome {
        outcome = part.settled(work.wait(), world, now_ms);
    }
}

#[test]
fn notice_delivery() {
    let poster = fake();
    let mut part = part(&poster, [1_000, 2_000, 3_000]);
    let mut w = world();
    project(&mut w, "guild", Some("env:GUILD_HOOK"));
    project(&mut w, "night", Some("env:WATCH_HOOK"));
    let merge = record(
        "watch#12 Mend the clock: waits for a person to merge",
        Some("watch"),
    );
    let quiet = record(
        "clocks's .temet/flow.toml: it is not a file",
        Some("clocks"),
    );
    let shared = record("tracker: the clacks are down", None);
    let batch = [merge.clone(), quiet, shared.clone()];
    announce(&mut part, &batch, &w, 0);
    let sent = |poster: &FakePoster, to: &str| -> Vec<String> {
        let taken = poster.taken().into_iter();
        taken.filter(|(at, _)| at == to).map(|(_, t)| t).collect()
    };
    assert_eq!(
        sent(&poster, WATCH),
        [merge.text.clone(), shared.text.clone()],
        "once for the two projects that share an address"
    );
    assert_eq!(sent(&poster, GUILD), std::slice::from_ref(&shared.text));
    assert_eq!(poster.attempts().len(), 3);
    for now_ms in 1..5 {
        assert!(
            part.due(&w, now_ms).work.is_empty(),
            "nothing is posted again"
        );
    }

    let Outcome::Later { work, .. } = part.announce(std::slice::from_ref(&shared), &w, 10) else {
        panic!("a post in flight");
    };
    let behind: Vec<Record> = (0..MOST_WAITING + 5)
        .map(|n| record(&format!("lamp {n} is out"), Some("watch")))
        .collect();
    assert_eq!(
        part.announce(&behind, &w, 10),
        Outcome::done(),
        "one post at a time for an address"
    );
    assert_eq!(part.hooks["env:WATCH_HOOK"].waiting.len(), MOST_WAITING);
    assert!(
        part.problem()
            .expect("a full queue is a problem")
            .contains("more than 100 notices waited")
    );
    let mut outcome = part.settled(work.wait(), &w, 10);
    while let Outcome::Later { work, .. } = outcome {
        outcome = part.settled(work.wait(), &w, 10);
    }
    assert_eq!(
        sent(&poster, WATCH).len(),
        2 + MOST_WAITING,
        "the one in flight and those that waited"
    );

    let before = poster.attempts().len();
    poster.refuse(GUILD);
    let lost = record("guild's .temet/flow.toml: it is not a file", Some("guild"));
    announce(&mut part, &[lost], &w, 20);
    for (n, at) in [1_020, 3_020, 6_020].into_iter().enumerate() {
        assert_eq!(poster.attempts().len(), before + n + 1);
        assert_eq!(part.due(&w, at - 1).next_ms, Some(at));
        due_here(&mut part, &w, at);
    }
    assert_eq!(poster.attempts().len(), before + ATTEMPTS);
    assert_eq!(part.due(&w, 100_000).next_ms, None);
    assert!(
        part.problem()
            .expect("exhausted")
            .contains("dropped the notice c0ffee-1")
    );
}

fn set_notify(w: &mut World, reference: Option<&str>) {
    let scope = Scope::Project(ProjectId::new("watch"));
    match reference {
        Some(r) => w.apply(&Event::SettingSet {
            scope,
            role: None,
            key: "notify".into(),
            value: Value::Text(r.into()),
            by: "person".into(),
        }),
        None => w.apply(&Event::SettingUnset {
            scope,
            role: None,
            key: "notify".into(),
            by: "person".into(),
        }),
    };
}

#[test]
fn a_line_goes_once_no_project_names_its_reference() {
    let poster = fake();
    let mut part = part(&poster, [0; 3]);
    let mut w = world();
    set_notify(&mut w, Some("env:OLD"));
    carry_out_here(&mut part, &moved(Stage::New, Stage::Refining), &w, 0);
    assert!(
        part.problem()
            .is_some_and(|l| l.starts_with("notify env:OLD:"))
    );
    set_notify(&mut w, Some("env:WATCH_HOOK"));
    carry_out_here(&mut part, &moved(Stage::Refining, Stage::Ready), &w, 1);
    assert_eq!(
        poster.taken().len(),
        1,
        "the post to the new reference worked"
    );
    assert_eq!(part.problem(), None);

    let mut part = self::part(&poster, [0; 3]);
    let mut w = world();
    set_notify(&mut w, Some("env:OLD"));
    carry_out_here(&mut part, &moved(Stage::New, Stage::Refining), &w, 0);
    assert!(part.problem().is_some());
    set_notify(&mut w, None);
    assert_eq!(due_here(&mut part, &w, 1).problem, None);
}

#[test]
fn a_line_stays_while_its_reference_is_still_named() {
    let poster = fake();
    let mut part = part(&poster, [0; 3]);
    let mut w = world();
    set_notify(&mut w, Some("env:OLD"));
    carry_out_here(&mut part, &moved(Stage::New, Stage::Refining), &w, 0);
    assert!(due_here(&mut part, &w, 1).problem.is_some());
}

#[test]
fn failed_and_missed_runs_raise_notices() {
    use temet_work_core::Host;
    use temet_work_core::notice::Change as Told;
    use temet_work_core::schedule::{Cause, Change, ResultOfRun};
    use temet_work_core::schedule_report::fake::{Bells, begin, changed, end};

    const HOUR: u64 = 3_600_000;
    let start = 1_700_000_000_000 / HOUR * HOUR;
    let poster = fake();
    let mut w = world();
    let bell = "[[schedule]]\nname='bell'\nevery='hour'\nrun='ring'\nretries=0";
    for id in ["watch", "clocks"] {
        w.apply(&Event::ProjectFileRead {
            project: ProjectId::new(id),
            commit: "abc123def4567890".into(),
            text: None,
            briefs: [(temet_work_core::flow::FILE.into(), bell.into())].into(),
        });
    }
    let mut h = Host::new(w, vec![Box::new(part(&poster, [0; 3])), Box::new(Bells)]);
    let commit = |h: &mut Host, at: u64| {
        let batch = h.flush(at).unwrap().batch;
        let records: Vec<Record> = batch
            .events
            .iter()
            .filter_map(|(_, e)| match e {
                Event::NoticeChanged { change, .. } => match &**change {
                    Told::Began { notice, .. } => Some(notice.clone()),
                    _ => None,
                },
                _ => None,
            })
            .filter(|n| n.text.starts_with("schedule "))
            .collect();
        h.announce(at, &records).unwrap();
        records.len()
    };
    let posted = || -> Vec<(String, String)> { poster.taken() };
    commit(&mut h, start + 1);
    let before = posted().len();

    for id in ["watch", "clocks"] {
        let p = ProjectId::new(id);
        let cause = Cause::Signal("yard".into());
        h.handle(start + 2, changed(&p, "bell", Change::Triggered { cause }))
            .unwrap();
        let run = begin(&mut h, &p, "bell", start + 2).unwrap();
        let why = ResultOfRun::Failed("the rope broke\nprivate output".to_string().into());
        end(&mut h, run, why, start + 3).unwrap();
    }
    assert_eq!(commit(&mut h, start + 3), 2, "one for each project");
    assert_eq!(
        posted()[before..],
        [(
            WATCH.to_string(),
            "schedule bell of watch failed: the rope broke".to_string()
        )],
        "only the project that names an address is posted"
    );
    let late = start + 2 * HOUR + HOUR / 2;
    assert_eq!(commit(&mut h, late), 2);
    let all = posted();
    assert_eq!(all.len(), before + 2);
    assert!(
        all[before + 1]
            .1
            .starts_with("schedule bell of watch missed 2 runs from "),
        "{all:?}"
    );
    for at in [late + 1, late + 2] {
        assert_eq!(commit(&mut h, at), 0);
    }
    assert_eq!(poster.attempts().len(), all.len(), "each is posted once");
}
