//! A repository's channel: while it is connected, a pull request in review is
//! read when a delivery names it or the whole repository, and once after each
//! connect, and not on its timer.

use temet_work_core::Commands as _;

use super::*;
use temet_work_core::host::due_here;
use temet_work_core::settings::Value;

const URL: &str = "https://channel.example.com/ankh";
const REPO: &str = "city/ankh";

fn pull(number: &str) -> (String, Pull) {
    (
        REPO.into(),
        Pull {
            title: None,
            base: None,
            number: number.into(),
            state: PullState::Open,
            checks: Some(Checks::Pending),
            conflicting: false,
            draft: false,
            from_fork: false,
            branch: "issue-57".into(),
            head: String::new(),
            runs: None,
        },
    )
}

/// ankh#1, #2 and #3 in review with pull requests 57, 58 and 59, and ankh's
/// channel set.
fn world() -> World {
    let mut w = World::default();
    w.apply(&Event::ProjectAdded {
        project: ProjectId::new("ankh"),
        tracker: "fake".into(),
        name: REPO.into(),
        code_host: None,
        repo: None,
    });
    for (key, number) in [("1", "57"), ("2", "58"), ("3", "59")] {
        let issue = IssueId::new("ankh", key);
        w.apply(&Event::IssueSynced {
            labels: None,
            issue: issue.clone(),
            title: format!("issue {key}"),
            milestone: None,
            depends_on: vec![],
            order: 1,
            from_outside: false,
            closed: false,
        });
        let i = w.issues.get_mut(&issue).expect("issue");
        i.stage = Stage::InReview { round: 1 };
        i.pulls.insert(ProjectId::new("ankh"), number.into());
    }
    w.apply(&Event::SettingSet {
        scope: Scope::Project(ProjectId::new("ankh")),
        role: None,
        key: "webhook_channel".into(),
        value: Value::Text(URL.into()),
        by: "person".into(),
    });
    w
}

/// A part reading every 30 s from a fake that hears on `channel` and lists
/// `pulls`, with the fake's reads.
fn part(channel: &Arc<FakeChannel>, pulls: &[&str]) -> (CodeHosts, Reads) {
    let host = FakeCodeHost {
        pulls: pulls.iter().map(|n| pull(n)).collect(),
        channel: Some(Arc::clone(channel)),
        ..FakeCodeHost::default()
    };
    let reads = Arc::clone(&host.reads);
    let mut part = CodeHosts::default().every(30_000);
    part.add(Box::new(host));
    (part, reads)
}

/// The pull requests read when `part` is asked what is due at `now_ms`, after
/// applying what it reports.
fn read_at(part: &mut CodeHosts, reads: &Reads, w: &mut World, now_ms: u64) -> Vec<String> {
    let before = reads.lock().expect("reads").len();
    let reported = due_here(part, w, now_ms);
    for e in &reported.events {
        w.apply(e);
    }
    let reads = reads.lock().expect("reads");
    reads[before..].iter().map(|(_, n, _)| n.clone()).collect()
}

#[test]
fn a_connected_channel_stops_the_timer_and_a_delivery_reads_the_pull_request_it_names() {
    passive_review_observations();
    passive_merge_observations();
    let channel = Arc::new(FakeChannel::default());
    let (mut part, reads) = part(&channel, &["57", "58", "59"]);
    let mut w = world();
    assert_eq!(read_at(&mut part, &reads, &mut w, 0), ["57", "58", "59"]);
    channel.connect(REPO);
    assert_eq!(
        read_at(&mut part, &reads, &mut w, 1_000),
        ["57", "58", "59"],
        "a connect reads each once"
    );
    assert_eq!(
        w.channels.get(&ProjectId::new("ankh")),
        Some(&ChannelState::Connected)
    );
    for t in (1..=120).map(|n| n * 30_000) {
        assert!(read_at(&mut part, &reads, &mut w, t).is_empty(), "at {t}");
    }
    channel.changed(REPO, Some("58"));
    assert_eq!(read_at(&mut part, &reads, &mut w, 3_700_000), ["58"]);
    assert!(
        read_at(&mut part, &reads, &mut w, 3_700_001).is_empty(),
        "once"
    );
    channel.changed(REPO, None);
    assert_eq!(
        read_at(&mut part, &reads, &mut w, 3_700_002),
        ["57", "58", "59"],
        "a delivery for the whole repository reads each"
    );
}

#[test]
fn a_delivery_for_a_pull_request_no_longer_in_review_reads_nothing() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use temet_work_core::unheld::{Observation, PullId};
    let channel = Arc::new(FakeChannel::default());
    let mut host = FakeCodeHost {
        pulls: ["57", "58", "59"].map(pull).to_vec(),
        channel: Some(channel.clone()),
        gives_runs: true,
        ..Default::default()
    };
    for (_, p) in &mut host.pulls {
        p.branch = format!("watch-{}", p.number);
    }
    let reads = host.reads.clone();
    let ci = host.ci_asked.clone();
    let logs = host.logs_asked.clone();
    let merges = host.merges.clone();
    let reruns = host.reran.clone();
    let mut part = CodeHosts::default().every(30_000);
    part.add(Box::new(host));
    let wakes = Arc::new(AtomicUsize::new(0));
    let count = wakes.clone();
    part.wake_with(Wake::new(move || {
        count.fetch_add(1, Ordering::Relaxed);
    }));
    let mut w = world();
    let seen = |n: &str, open: bool| Observation::Pull {
        id: PullId {
            host: "fake".into(),
            repo: REPO.into(),
            number: n.into(),
        },
        branch: open.then(|| format!("watch-{n}")),
    };
    channel.connect(REPO);
    assert_eq!(read_at(&mut part, &reads, &mut w, 0), ["57", "58", "59"]);
    assert_eq!(
        part.observations(),
        ["57", "58", "59"].map(|n| seen(n, true))
    );
    assert!(read_at(&mut part, &reads, &mut w, 3_600_000).is_empty());
    assert!(part.observations().is_empty());
    let sync = |key: &str, closed| Event::IssueSynced {
        labels: None,
        issue: IssueId::new("ankh", key),
        title: "The Watch".into(),
        milestone: None,
        depends_on: vec![],
        order: 1,
        from_outside: false,
        closed,
    };
    w.apply(&sync("1", true));
    w.apply(&sync("2", true));
    w.issues
        .get_mut(&IssueId::new("ankh", "1"))
        .unwrap()
        .merged
        .insert(ProjectId::new("ankh"));
    let command = Command::Ci {
        issue: IssueId::new("ankh", "2"),
        json: true,
    };
    part.read(&w, &command)
        .unwrap()
        .and_then(Answer::wait)
        .unwrap();
    assert_eq!(part.observations(), [seen("58", true)]);
    assert_eq!(logs.lock().unwrap().len(), 1);
    assert_eq!(reads.lock().unwrap().len(), 4);
    let active = IssueId::new("ankh", "3");
    assert!(reads_pulls(&w, &w.issues[&active]));
    assert!(part.reading.is_empty());
    for number in ["57", "58", "60"] {
        channel.changed(REPO, Some(number));
    }
    assert!(read_at(&mut part, &reads, &mut w, 3_600_001).is_empty());
    assert!(part.observations().is_empty());
    channel.changed(REPO, Some("59"));
    let mut late = part.due(&w, 3_600_002).work;
    assert_eq!(late.len(), 1);
    w.apply(&sync("2", false));
    let again = w.issues.get_mut(&IssueId::new("ankh", "2")).unwrap();
    again.stage = Stage::InReview { round: 1 };
    again.pulls.insert(ProjectId::new("ankh"), "58".into());
    channel.changed(REPO, Some("58"));
    let mut failed = part.due(&w, 3_600_003).work;
    assert_eq!(failed.len(), 1);
    w.apply(&sync("2", true));
    w.apply(&sync("3", true));
    let now = 3_600_004;
    assert!(read_at(&mut part, &reads, &mut w, now).is_empty());
    for number in ["57", "58", "60"] {
        channel.changed(REPO, Some(number));
    }
    assert!(read_at(&mut part, &reads, &mut w, now + 1).is_empty());
    assert!(part.observations().is_empty());
    for _ in 0..2 {
        channel.source(REPO, "59", PullState::Closed, "watch-59");
    }
    assert!(read_at(&mut part, &reads, &mut w, now + 2).is_empty());
    assert_eq!(part.observations(), [seen("59", false)]);
    for note in [late.remove(0).wait(), failed.remove(0).lose("lost".into())] {
        assert_eq!(part.settled(note, &w, now + 3), Outcome::done());
        assert!(part.observations().is_empty());
    }
    for state in [PullState::Open, PullState::Merged] {
        channel.source(REPO, "59", state, "watch-59");
        assert!(read_at(&mut part, &reads, &mut w, now + 4).is_empty());
        assert_eq!(part.observations(), [seen("59", state == PullState::Open)]);
    }
    assert_eq!(wakes.load(Ordering::Relaxed), 13);
    assert_eq!(
        reads.lock().unwrap()[3..],
        [
            (REPO.to_string(), "58".to_string(), false),
            (REPO.to_string(), "59".to_string(), true)
        ]
    );
    assert!(ci.lock().unwrap().is_empty());
    assert!(merges.lock().unwrap().is_empty());
    assert!(reruns.lock().unwrap().is_empty());
}

#[test]
fn a_dropped_channel_brings_the_timer_back_and_a_reconnect_reads_once() {
    let channel = Arc::new(FakeChannel::default());
    let (mut part, reads) = part(&channel, &["57", "58", "59"]);
    let mut w = world();
    channel.connect(REPO);
    read_at(&mut part, &reads, &mut w, 0);
    assert!(read_at(&mut part, &reads, &mut w, 60_000).is_empty());
    channel.drop_connection(REPO);
    assert_eq!(
        read_at(&mut part, &reads, &mut w, 61_000).len(),
        3,
        "past due"
    );
    assert_eq!(
        w.channels.get(&ProjectId::new("ankh")),
        Some(&ChannelState::Lost)
    );
    assert!(read_at(&mut part, &reads, &mut w, 90_000).is_empty());
    assert_eq!(
        read_at(&mut part, &reads, &mut w, 91_000).len(),
        3,
        "30 s later"
    );
    channel.connect(REPO);
    assert_eq!(
        read_at(&mut part, &reads, &mut w, 92_000).len(),
        3,
        "the reconnect"
    );
    assert!(read_at(&mut part, &reads, &mut w, 200_000).is_empty());
}

#[test]
fn a_refused_delivery_reads_nothing_and_is_a_problem_until_one_is_taken_in() {
    let channel = Arc::new(FakeChannel::default());
    let (mut part, reads) = part(&channel, &["57", "58", "59"]);
    let mut w = world();
    channel.connect(REPO);
    read_at(&mut part, &reads, &mut w, 0);
    channel.refuse(REPO, "its signature does not match the secret");
    assert!(read_at(&mut part, &reads, &mut w, 1_000).is_empty());
    assert_eq!(
        part.problem().as_deref(),
        Some(
            "ankh: a delivery on its channel was refused: its signature does not match the secret"
        )
    );
    channel.changed(REPO, Some("57"));
    assert_eq!(read_at(&mut part, &reads, &mut w, 2_000), ["57"]);
    assert_eq!(part.problem(), None);
}

#[test]
fn a_read_that_failed_while_connected_is_tried_again_on_the_timer() {
    let channel = Arc::new(FakeChannel::default());
    let (mut part, reads) = part(&channel, &["57", "58"]);
    let mut w = world();
    channel.connect(REPO);
    read_at(&mut part, &reads, &mut w, 0);
    assert!(part.problem().is_some_and(|p| p.contains("ankh#3")));
    assert!(read_at(&mut part, &reads, &mut w, 29_999).is_empty());
    assert_eq!(read_at(&mut part, &reads, &mut w, 30_000), ["59"]);
}

#[test]
fn an_issue_that_enters_review_or_a_new_round_while_connected_is_read_at_once() {
    let channel = Arc::new(FakeChannel::default());
    let (mut part, reads) = part(&channel, &["57", "58", "59", "60"]);
    let mut w = world();
    channel.connect(REPO);
    read_at(&mut part, &reads, &mut w, 0);
    w.apply(&Event::IssueSynced {
        labels: None,
        issue: IssueId::new("ankh", "4"),
        title: "issue 4".into(),
        milestone: None,
        depends_on: vec![],
        order: 1,
        from_outside: false,
        closed: false,
    });
    let four = w.issues.get_mut(&IssueId::new("ankh", "4")).expect("issue");
    four.stage = Stage::InReview { round: 1 };
    four.pulls.insert(ProjectId::new("ankh"), "60".into());
    assert_eq!(read_at(&mut part, &reads, &mut w, 1_000), ["60"]);
    assert!(read_at(&mut part, &reads, &mut w, 2_000).is_empty(), "once");
    let one = w.issues.get_mut(&IssueId::new("ankh", "1")).expect("issue");
    one.checks_ok = Some(true);
    read_at(&mut part, &reads, &mut w, 3_000);
    w.issues
        .get_mut(&IssueId::new("ankh", "1"))
        .expect("issue")
        .checks_ok = None;
    assert_eq!(read_at(&mut part, &reads, &mut w, 4_000), ["57"]);
    w.issues
        .get_mut(&IssueId::new("ankh", "2"))
        .expect("issue")
        .round = 2;
    assert_eq!(
        read_at(&mut part, &reads, &mut w, 5_000),
        ["58"],
        "a new round"
    );
}

#[test]
fn a_push_to_the_base_branch_reads_each_pull_request_at_once_and_again_ci_every_later() {
    let channel = Arc::new(FakeChannel::default());
    let (mut part, reads) = part(&channel, &["57", "58", "59"]);
    let mut w = world();
    channel.connect(REPO);
    read_at(&mut part, &reads, &mut w, 0);
    channel.base_moved(REPO);
    assert_eq!(
        read_at(&mut part, &reads, &mut w, 1_000),
        ["57", "58", "59"],
        "at once"
    );
    assert_eq!(
        part.due(&w, 2_000).next_ms,
        Some(31_000),
        "the part asks to be called for the second read"
    );
    assert!(read_at(&mut part, &reads, &mut w, 30_999).is_empty());
    assert_eq!(
        read_at(&mut part, &reads, &mut w, 31_000),
        ["57", "58", "59"],
        "ci_every later"
    );
    assert_eq!(part.due(&w, 31_001).next_ms, None);
    for t in (2..=120).map(|n| n * 30_000) {
        assert!(read_at(&mut part, &reads, &mut w, t).is_empty(), "at {t}");
    }
    channel.changed(REPO, Some("58"));
    assert_eq!(read_at(&mut part, &reads, &mut w, 3_700_000), ["58"]);
    assert!(read_at(&mut part, &reads, &mut w, 3_730_000).is_empty());
}

/// A part on a connected channel whose first read of ankh#1's pull request 57
/// finds no CI run, with the fake's answers for a later read.
fn no_run_on_57() -> (CodeHosts, Reads, Answers, World) {
    let channel = Arc::new(FakeChannel::default());
    let host = FakeCodeHost {
        pulls: ["57", "58", "59"].iter().map(|n| pull(n)).collect(),
        channel: Some(Arc::clone(&channel)),
        ..FakeCodeHost::default()
    };
    let (reads, answers) = (Arc::clone(&host.reads), Arc::clone(&host.answers));
    let none = Pull {
        checks: Some(Checks::None),
        ..pull("57").1
    };
    answers
        .lock()
        .expect("answers")
        .insert((REPO.into(), "57".into()), none);
    let mut part = CodeHosts::default().every(30_000);
    part.add(Box::new(host));
    channel.connect(REPO);
    let mut w = world();
    assert_eq!(read_at(&mut part, &reads, &mut w, 0), ["57", "58", "59"]);
    assert_eq!(
        part.problem(),
        None,
        "one read with no run says nothing yet"
    );
    (part, reads, answers, w)
}

#[test]
fn a_pull_request_whose_read_found_no_ci_run_is_read_again_ci_every_later() {
    let (mut part, reads, _, mut w) = no_run_on_57();
    assert_eq!(part.due(&w, 1).next_ms, Some(30_000));
    assert!(read_at(&mut part, &reads, &mut w, 29_999).is_empty());
    assert_eq!(read_at(&mut part, &reads, &mut w, 30_000), ["57"]);
    assert!(
        part.problem()
            .is_some_and(|p| p.contains("still no CI run on pull request 57 in ankh")),
        "the second read lists it"
    );
    assert_eq!(part.due(&w, 30_001).next_ms, None);
    for t in (2..=120).map(|n| n * 30_000) {
        assert!(read_at(&mut part, &reads, &mut w, t).is_empty(), "at {t}");
    }
}

#[test]
fn setting_ci_to_false_after_a_second_read_with_no_ci_run_reads_it_ci_every_later() {
    let (mut part, reads, _, mut w) = no_run_on_57();
    assert_eq!(read_at(&mut part, &reads, &mut w, 30_000), ["57"]);
    assert!(part.problem().is_some(), "the second read lists it");
    w.apply(&Event::SettingSet {
        scope: Scope::Project(ProjectId::new("ankh")),
        role: None,
        key: "ci".into(),
        value: Value::Flag(false),
        by: "person".into(),
    });
    assert_eq!(part.due(&w, 30_001).next_ms, Some(60_000));
    assert!(read_at(&mut part, &reads, &mut w, 59_999).is_empty());
    let reported = due_here(&mut part, &w, 60_000);
    assert_eq!(reads.lock().expect("reads").len(), 5, "57 read once more");
    assert_eq!(
        reported.events,
        [Event::ChecksFinished {
            issue: IssueId::new("ankh", "1"),
            passed: true,
            failing: vec![],
            on_main: Vec::new(),
        }]
    );
    for e in &reported.events {
        w.apply(e);
    }
    assert_eq!(part.problem(), None, "57 is no longer listed");
    assert_eq!(part.due(&w, 60_001).next_ms, None);
    for t in (3..=120).map(|n| n * 30_000) {
        assert!(read_at(&mut part, &reads, &mut w, t).is_empty(), "at {t}");
    }
}

#[test]
fn a_conflict_worked_out_after_a_read_with_no_ci_run_is_reported_on_the_second_read() {
    let (mut part, reads, answers, w) = no_run_on_57();
    answers.lock().expect("answers").insert(
        (REPO.into(), "57".into()),
        Pull {
            checks: Some(Checks::None),
            conflicting: true,
            ..pull("57").1
        },
    );
    let reported = due_here(&mut part, &w, 30_000);
    assert_eq!(reads.lock().expect("reads").len(), 4);
    assert!(
        reported.events.contains(&Event::PullConflicts {
            issue: IssueId::new("ankh", "1"),
            repo: Some(ProjectId::new("ankh")),
        }),
        "{:?}",
        reported.events
    );
}

#[test]
fn repeated_pull_read_errors_back_off_and_recovery_resets_the_count() {
    let channel = Arc::new(FakeChannel::default());
    let host = FakeCodeHost {
        pulls: vec![pull("57"), pull("58")],
        channel: Some(channel.clone()),
        ..FakeCodeHost::default()
    };
    let reads = host.reads.clone();
    let answers = host.answers.clone();
    let mut part = CodeHosts::default().every(30_000);
    part.add(Box::new(host));
    let mut w = world();
    let issue = IssueId::new("ankh", "3");
    channel.connect(REPO);
    let mut at = 0;
    for (n, delay) in [
        30_000, 60_000, 120_000, 240_000, 480_000, 960_000, 1_800_000, 1_800_000,
    ]
    .into_iter()
    .enumerate()
    {
        let got = read_at(&mut part, &reads, &mut w, at);
        assert!(got.contains(&"59".to_string()));
        assert_eq!(part.read_retries[&issue], ((n + 1) as u32, at + delay));
        assert!(read_at(&mut part, &reads, &mut w, at + delay - 1).is_empty());
        at += delay;
    }
    answers
        .lock()
        .unwrap()
        .insert((REPO.into(), "59".into()), pull("59").1);
    channel.changed(REPO, Some("59"));
    assert_eq!(read_at(&mut part, &reads, &mut w, at - 10), ["59"]);
    assert!(part.read_retries.is_empty());
    assert!(part.problem().is_none());
    answers.lock().unwrap().clear();
    channel.changed(REPO, Some("59"));
    assert_eq!(read_at(&mut part, &reads, &mut w, at), ["59"]);
    assert_eq!(part.read_retries[&issue].0, 1);
}

#[test]
fn project_file_errors_back_off_but_a_push_can_retry_and_success_clears_them() {
    let channel = Arc::new(FakeChannel::default());
    let (part, _) = part(&channel, &["57", "58", "59"]);
    let mut part = part.copies("/watch/unused-copy");
    let w = world();
    let project = ProjectId::new("ankh");
    let base = w.source_number(&project, "sync_every") * 1000;
    let mut at = 0;
    for n in 1..=8 {
        let (jobs, _) = part.read_files(&w, at);
        assert_eq!(jobs.len(), 1);
        part.file_read(
            &w,
            FileRead {
                observation: None,
                project: project.clone(),
                since: read::Since::Off,
                read: Err("cannot reach the clacks".into()),
            },
            at,
        );
        let delay = (base * (1 << (n - 1))).min(base.max(1_800_000));
        assert_eq!(part.files[&project].retry, Some((n, at + delay)));
        assert!(part.read_files(&w, at + delay - 1).0.is_empty());
        at += delay;
    }
    part.files.get_mut(&project).unwrap().pushed = true;
    assert_eq!(part.read_files(&w, at - 10).0.len(), 1);
    part.file_read(
        &w,
        FileRead {
            observation: None,
            project: project.clone(),
            since: read::Since::Off,
            read: Ok(read::ProjectFileAt {
                push: None,
                commit: "abc123".into(),
                file: None,
                landed: None,
            }),
        },
        at - 10,
    );
    assert!(part.files[&project].retry.is_none());
    assert!(part.problem().is_none());
}

fn publication(w: &mut World, events: Vec<Event>) -> Vec<feed::Change> {
    let mut changes = Vec::new();
    for event in events {
        w.apply(&event);
        if let Event::RepositoryChanged { change } = event {
            changes.push(*change);
        }
    }
    changes
}

fn movement(id: &str, branch: &str, before: &str, after: &str) -> feed::Delivery {
    feed::Delivery {
        id: id.into(),
        detail: feed::Detail::Push(feed::Push {
            branch: branch.into(),
            before: before.repeat(40),
            after: after.repeat(40),
            commits: vec![],
            complete: false,
        }),
    }
}

fn push_delivery() -> feed::Delivery {
    movement("watch-push", "trunk", "a", "c")
}

#[test]
fn compare_each_new_push_once_even_with_repeats_in_flight_and_after_restart() {
    let mut w = world();
    w.issues.clear();
    let channel = Arc::new(FakeChannel::default());
    let commits = vec!["b".repeat(40), "c".repeat(40)];
    let host = FakeCodeHost {
        channel: Some(channel.clone()),
        range: Some(Ok(RangeRead {
            commits: commits.clone(),
            complete: true,
        })),
        ..Default::default()
    };
    let compared = host.compared.clone();
    let build = || {
        let mut part = CodeHosts::default();
        part.add(Box::new(FakeCodeHost {
            range: host.range.clone(),
            channel: host.channel.clone(),
            compared: host.compared.clone(),
            ..Default::default()
        }));
        part
    };
    let mut part = build();
    let _ = part.due(&w, 0);
    channel.connect(REPO);
    channel.base_moved(REPO);
    channel.deliver(REPO, push_delivery());
    channel.deliver(REPO, push_delivery());
    let mut first = part.due(&w, 10);
    assert_eq!(first.work.len(), 1);
    channel.deliver(REPO, push_delivery());
    assert!(part.due(&w, 20).work.is_empty());
    let note = first.work.remove(0).wait();
    let Outcome::Done { events, .. } = part.settled(note, &w, 30) else {
        panic!("comparison did not settle")
    };
    let changes = publication(&mut w, events);
    assert!(
        matches!(&changes[..],[change] if change.id=="watch-push" && change.source==feed::Source::Channel &&
        matches!(&change.detail,feed::Detail::Push(p) if p.complete && p.commits==commits && p.branch=="trunk"))
    );
    assert!(part.due(&w, 40).work.is_empty());
    let mut again = build();
    channel.deliver(REPO, push_delivery());
    assert!(again.due(&w, 50).work.is_empty());
    assert_eq!(
        *compared.lock().expect("comparisons"),
        [(REPO.into(), "a".repeat(40), "c".repeat(40))]
    );
}

#[test]
fn read_and_delivered_pushes_reconcile_by_branch_and_both_endpoints() {
    let project = ProjectId::new("ankh");
    let ab = movement("first", "trunk", "a", "b");
    let bc = movement("next", "trunk", "b", "c");
    let git = |w: &World, delivery: &feed::Delivery| -> Note {
        let feed::Detail::Push(push) = &delivery.detail else {
            unreachable!()
        };
        Box::new(FileRead {
            observation: w.observation(&project, feed::Part::Code),
            project: project.clone(),
            since: read::Since::Off,
            read: Ok(read::ProjectFileAt {
                push: Some(push.clone()),
                commit: push.after.clone(),
                file: None,
                landed: None,
            }),
        })
    };
    let settle = |part: &mut CodeHosts, w: &mut World, note| {
        let Outcome::Done { events, .. } = part.settled(note, w, 30) else {
            panic!("push did not settle")
        };
        publication(w, events)
    };
    for order in ["delayed", "git first", "compare first"] {
        let mut w = world();
        w.issues.clear();
        let channel = Arc::new(FakeChannel::default());
        let host = FakeCodeHost {
            channel: Some(channel.clone()),
            ..Default::default()
        };
        let compared = host.compared.clone();
        let mut part = CodeHosts::default();
        part.add(Box::new(host));
        let _ = part.due(&w, 0);
        part.files.entry(project.clone()).or_default().reading = true;
        let read = git(&w, &ab);
        let mut changes = vec![];
        if order == "delayed" {
            changes.extend(settle(&mut part, &mut w, read));
            let next = git(&w, &bc);
            changes.extend(settle(&mut part, &mut w, next));
            w = World::from_loaded(w.objects(), BTreeMap::new());
            channel.deliver(REPO, ab.clone());
            let due = part.due(&w, 10);
            assert!(due.work.is_empty());
            assert!(publication(&mut w, due.events).is_empty());
            assert!(compared.lock().unwrap().is_empty());
            assert!(
                changes
                    .iter()
                    .all(|c| c.source == feed::Source::Read && c.id.starts_with("read-"))
            );
        } else {
            channel.deliver(REPO, ab.clone());
            channel.deliver(REPO, bc.clone());
            channel.deliver(REPO, movement("alias", "trunk", "a", "b"));
            let mut due = part.due(&w, 10);
            assert_eq!(due.work.len(), 1, "{order}");
            assert!(publication(&mut w, due.events).is_empty());
            channel.deliver(REPO, movement("waiting", "trunk", "a", "b"));
            assert!(part.due(&w, 20).work.is_empty());
            let compare = due.work.remove(0).wait();
            let notes = if order == "git first" {
                [read, compare]
            } else {
                [compare, read]
            };
            for note in notes {
                changes.extend(settle(&mut part, &mut w, note));
            }
            let due = part.due(&w, 40);
            assert!(due.work.is_empty(), "{order}");
            assert!(publication(&mut w, due.events).is_empty(), "{order}");
            assert!(w.delivered(&project, "waiting") && w.delivered(&project, "alias"));
            assert!(w.delivered(&project, "next"));
            assert_eq!(
                *compared.lock().unwrap(),
                [
                    (REPO.into(), "a".repeat(40), "b".repeat(40)),
                    (REPO.into(), "b".repeat(40), "c".repeat(40))
                ],
                "{order}"
            );
            assert_eq!(
                changes[0].id.starts_with("read-"),
                order == "git first",
                "{order}"
            );
            assert_eq!(changes[1].id, "next", "{order}");
        }
        assert_eq!(changes.len(), 2, "{order}");
        assert!(w.delivered(&project, "first"), "{order}");
        for (change, expected) in changes.iter().zip([&ab, &bc]) {
            let (feed::Detail::Push(p), feed::Detail::Push(want)) =
                (&change.detail, &expected.detail)
            else {
                panic!("expected a push in {order}")
            };
            assert_eq!(
                (&p.branch, &p.before, &p.after),
                (&want.branch, &want.before, &want.after),
                "{order}"
            );
        }
        let sample = w.sample(&project, feed::Part::Code, None).unwrap();
        assert_eq!(
            sample.head("trunk"),
            Some("c".repeat(40).as_str()),
            "{order}"
        );
        if order == "delayed" {
            channel.deliver(REPO, push_delivery());
            channel.deliver(REPO, movement("side", "watch", "a", "c"));
            let mut due = part.due(&w, 50);
            assert_eq!(due.work.len(), 1);
            let other = settle(&mut part, &mut w, due.work.remove(0).wait());
            assert_eq!(other.len(), 2);
            assert_eq!(compared.lock().unwrap().len(), 2);
        }
    }
}

#[test]
fn repository_change_observations_reconcile() {
    let project = ProjectId::new("ankh");
    let check = feed::Check {
        run: "727".into(),
        head: "d".repeat(40),
        branch: "trunk".into(),
        name: "watch".into(),
    };
    for (known, channel_first) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut w = world();
        let sample = |w: &World, finished: bool| {
            let mut reads = changes::Reads::start(w, [&project]);
            let (_, mut p) = pull("57");
            if finished {
                p.state = PullState::Merged;
            }
            reads.pull(
                &project,
                feed::Offers {
                    reads: feed::CODE,
                    channel: feed::CODE,
                },
                Observed {
                    value: p,
                    checks: if known {
                        vec![
                            ObservedRun {
                                check: feed::Check {
                                    run: "724".into(),
                                    ..check.clone()
                                },
                                passed: Some(true),
                            },
                            ObservedRun {
                                check: feed::Check {
                                    run: "725".into(),
                                    ..check.clone()
                                },
                                passed: Some(false),
                            },
                            ObservedRun {
                                check: check.clone(),
                                passed: finished.then_some(true),
                            },
                        ]
                    } else {
                        vec![ObservedRun {
                            check: check.clone(),
                            passed: Some(true),
                        }]
                    },
                },
            );
            reads
        };
        if known {
            let baseline = sample(&w, false).finish(&w);
            assert!(publication(&mut w, baseline).is_empty());
        }
        let stale = sample(&w, false);
        let delivered = |w: &World| {
            let mut s = w.sample(&project, feed::Part::Code, None).expect("project");
            for (id, detail) in [
                (
                    "pull",
                    feed::Detail::Merged {
                        branch: None,
                        number: "57".into(),
                    },
                ),
                ("check", feed::Detail::CheckPassed(check.clone())),
            ] {
                s.delivery(&feed::Delivery {
                    id: id.into(),
                    detail,
                });
            }
            s.finish()
        };
        let first = if channel_first {
            delivered(&w)
        } else {
            sample(&w, true).finish(&w)
        };
        let mut public = publication(&mut w, first);
        assert_eq!(
            public.len(),
            if known || channel_first { 2 } else { 0 },
            "known {known}, channel first {channel_first}"
        );
        w = World::from_loaded(w.objects(), BTreeMap::new());
        if !channel_first {
            assert!(sample(&w, true).finish(&w).is_empty());
        }
        let second = if channel_first {
            sample(&w, true).finish(&w)
        } else {
            delivered(&w)
        };
        public.extend(publication(&mut w, second));
        assert_eq!(
            public.len(),
            2,
            "known {known}, channel first {channel_first}"
        );
        assert_eq!(public[0].detail.kind(), feed::Kind::Merged);
        assert_eq!(public[1].detail.kind(), feed::Kind::CheckPassed);
        if channel_first || !known {
            assert_eq!(public[0].id, "pull");
            assert_eq!(public[1].id, "check");
        } else {
            assert!(public.iter().all(|c| c.id.starts_with("read-")));
            assert!(
                matches!(&public[0].detail, feed::Detail::Merged { branch: Some(b), .. } if b == "issue-57"),
                "{:?}",
                public[0]
            );
        }
        w = World::from_loaded(w.objects(), BTreeMap::new());
        assert!(w.delivered(&project, "check"));
        assert!(w.delivered(&project, "pull"));
        assert!(delivered(&w).is_empty());
        assert!(sample(&w, true).finish(&w).is_empty());
        assert!(
            stale.finish(&w).is_empty(),
            "a late read cannot reopen the pull"
        );
        let channel = Arc::new(FakeChannel::default());
        w.issues.clear();
        let (mut part, _) = part(&channel, &[]);
        let _ = part.due(&w, 0);
        channel.deliver("city/guards", push_delivery());
        let due = part.due(&w, 1);
        assert!(
            due.events
                .iter()
                .all(|e| !matches!(e, Event::RepositoryChanged { .. }))
        );
        assert!(due.work.is_empty(), "no compare for another repository");
        let old_source = sample(&w, false);
        w.projects.get_mut(&project).unwrap().repo = "city/guards".into();
        assert!(old_source.finish(&w).is_empty());
    }
}

/// An issue whose merge waits for a person is read as it was in review, on the same schedule.
fn passive_merge_observations() {
    let mut w = world();
    let id = IssueId::new("ankh", "1");
    let repo = id.project.clone();
    w.issues.retain(|k, _| k == &id);
    w.apply(&Event::IssueFlowsEnabled);
    let i = w.issues.get_mut(&id).unwrap();
    i.stage = Stage::Merging;
    i.review_ok = true;
    i.pulls = [(repo.clone(), "57".into())].into();
    w.apply(&Event::WorkflowSet {
        workflow: temet_work_core::model::IssueWorkflow {
            issue: id.clone(),
            stages: None,
            agents: Default::default(),
            agents_commit: None,
            planned: false,
            runs: false,
            until: None,
            at_ms: 1,
        },
    });
    let channel = Arc::new(FakeChannel::default());
    let host = FakeCodeHost {
        channel: Some(channel.clone()),
        ..Default::default()
    };
    let (reads, answers) = (host.reads.clone(), host.answers.clone());
    let merges = host.merged_numbers.clone();
    let mut part = CodeHosts::default().every(30_000);
    part.add(Box::new(host));
    channel.connect(REPO);
    let command = Command::StartStage {
        issue: id.clone(),
        stage: "merge".into(),
        guard: temet_work_core::version::Guard::FORCE,
    };
    let ready = Pull {
        head: "cafe".into(),
        checks: Some(Checks::Passed),
        ..pull("57").1
    };
    let mut seen = 0;
    for (t, answer, why) in [
        (0, ready.clone(), None),
        (
            1,
            Pull {
                draft: true,
                ..ready.clone()
            },
            Some("draft"),
        ),
        (
            2,
            Pull {
                conflicting: true,
                ..ready.clone()
            },
            Some("conflicts"),
        ),
        (
            3,
            Pull {
                checks: Some(Checks::Pending),
                ..ready.clone()
            },
            Some("CI is pending"),
        ),
        (4, ready.clone(), None),
    ] {
        answers
            .lock()
            .unwrap()
            .insert((REPO.into(), "57".into()), answer);
        channel.changed(REPO, Some("57"));
        for e in due_here(&mut part, &w, t).events {
            assert!(w.apply(&e).is_empty(), "{e:?}");
        }
        seen += 1;
        assert_eq!(reads.lock().unwrap().len(), seen, "{t}");
        let view = temet_work_core::View::new(&w, &Default::default());
        let rows = &view.issues[0].stages;
        let row = rows.iter().find(|s| s.stage == "merge").unwrap();
        assert_eq!(row.can_start, why.is_none(), "{row:?}");
        let refused = w.events(None, &command).err();
        assert_eq!(row.start_refusal, refused);
        assert!(why.is_none_or(|why| refused.unwrap().contains(why)));
        assert!(due_here(&mut part, &w, t).events.is_empty());
        assert_eq!(reads.lock().unwrap().len(), seen, "nothing changed");
    }
    let mut pushed = w.clone();
    for e in w.events(None, &command).unwrap() {
        w.apply(&e);
    }
    channel.changed(REPO, Some("57"));
    assert!(due_here(&mut part, &w, 5).events.is_empty());
    assert_eq!(reads.lock().unwrap().len(), seen, "merging, it is not read");
    channel.drop_connection(REPO);
    part.reviewed.clear();
    answers.lock().unwrap().insert(
        (REPO.into(), "57".into()),
        Pull {
            head: "beef".into(),
            ..ready
        },
    );
    for e in due_here(&mut part, &pushed, 60_000).events {
        pushed.apply(&e);
    }
    assert_eq!(pushed.issues[&id].heads[&repo], "beef");
    assert!(!pushed.issues[&id].review_ok);
    let refused = pushed.events(None, &command).unwrap_err();
    assert!(refused.contains("has not approved"), "{refused}");
    assert!(merges.lock().unwrap().is_empty());
}

fn passive_review_observations() {
    let mut w = world();
    let id = IssueId::new("ankh", "1");
    let repo = id.project.clone();
    w.issues.retain(|k, _| k == &id);
    w.issues.get_mut(&id).unwrap().stage = Stage::Working;
    w.apply(&Event::IssueFlowsEnabled);
    let workflow = temet_work_core::model::IssueWorkflow {
        issue: id.clone(),
        stages: None,
        agents: Default::default(),
        agents_commit: None,
        planned: false,
        runs: false,
        until: None,
        at_ms: 1,
    };
    w.apply(&Event::WorkflowSet { workflow });
    w.apply(&Event::PullRequestReady {
        issue: id.clone(),
        pull: Some("57".into()),
        pulls: Default::default(),
        replies: vec![],
        tests: None,
    });
    assert!(w.issues[&id].waiting_for_review());
    let channel = Arc::new(FakeChannel::default());
    let host = FakeCodeHost {
        channel: Some(channel.clone()),
        ..Default::default()
    };
    let reads = host.reads.clone();
    let answers = host.answers.clone();
    let mut part = CodeHosts::default().every(30_000);
    part.add(Box::new(host));
    channel.connect(REPO);
    let answer = |head: &str, draft, checks| {
        answers.lock().unwrap().insert(
            (REPO.into(), "57".into()),
            Pull {
                head: head.into(),
                draft,
                checks,
                ..pull("57").1
            },
        );
    };
    for (t, head, draft, checks, expected, updates) in [
        (0, "cafe", true, Some(Checks::Passed), PullChecks::Passed, 1),
        (1, "cafe", true, None, PullChecks::Passed, 0),
        (2, "cafe", false, None, PullChecks::Passed, 1),
        (3, "beef", false, None, PullChecks::Unknown, 1),
        (
            4,
            "beef",
            false,
            Some(Checks::Passed),
            PullChecks::Passed,
            1,
        ),
    ] {
        answer(head, draft, checks);
        if t != 0 {
            channel.changed(REPO, Some("57"));
        }
        let result = due_here(&mut part, &w, t);
        assert_eq!(
            result
                .events
                .iter()
                .filter(|e| matches!(e, Event::PullReadiness { .. }))
                .count(),
            updates,
            "{t}"
        );
        for e in result.events {
            assert!(!matches!(e, Event::ChecksFinished { .. }));
            assert!(w.apply(&e).is_empty());
        }
        let obs = &w.issues[&id].selection.readiness[&repo];
        assert_eq!(
            (obs.head.as_str(), obs.draft, obs.checks),
            (head, draft, expected)
        );
        let _ = temet_work_core::view::View::new(&w, &Default::default());
        assert!(due_here(&mut part, &w, t).events.is_empty());
        assert_eq!(reads.lock().unwrap().len() as u64, t + 1);
    }
    channel.drop_connection(REPO);
    assert!(read_at(&mut part, &reads, &mut w, 29_999).is_empty());
    assert_eq!(read_at(&mut part, &reads, &mut w, 30_004), ["57"]);
    channel.connect(REPO);
    assert_eq!(read_at(&mut part, &reads, &mut w, 30_005), ["57"]);
    channel.changed(REPO, Some("57"));
    let pending = part.due(&w, 30_006).work.pop().unwrap();
    w.apply(&Event::PullHead {
        issue: id.clone(),
        repo: repo.clone(),
        number: "57".into(),
        head: "face".into(),
    });
    let Outcome::Done { events, .. } = part.settled(pending.wait(), &w, 30_007) else {
        panic!("stale read")
    };
    assert!(!events.iter().any(|e| matches!(
        e,
        Event::PullHead { .. } | Event::PullReadiness { .. } | Event::ChecksFinished { .. }
    )));
    assert!(w.issues[&id].selection.readiness.is_empty());
    answer("face", false, Some(Checks::Pending));
    assert_eq!(read_at(&mut part, &reads, &mut w, 30_008), ["57"]);
    assert_eq!(
        w.issues[&id].selection.readiness[&repo].checks,
        PullChecks::Pending
    );
    for (t, state, head, changes) in [
        (30_009, PullState::Merged, "face", 1),
        (30_010, PullState::Merged, "face", 0),
        (30_011, PullState::Open, "face", 1),
        (30_012, PullState::Open, "", 1),
        (30_013, PullState::Open, "", 0),
        (30_014, PullState::Open, "face", 1),
    ] {
        answer(head, false, Some(Checks::Passed));
        answers
            .lock()
            .unwrap()
            .get_mut(&(REPO.into(), "57".into()))
            .unwrap()
            .state = state;
        channel.changed(REPO, Some("57"));
        let before = reads.lock().unwrap().len();
        let result = due_here(&mut part, &w, t);
        assert_eq!(reads.lock().unwrap().len(), before + 1, "{t}");
        let mut writes = 0;
        for e in result.events {
            if w.stream(&e) == temet_work_core::Stream::Issue(id.clone()) {
                assert!(matches!(e, Event::PullReadiness { .. }), "{t}: {e:?}");
                writes += 1;
            }
            w.apply(&e);
        }
        assert_eq!(writes, changes, "{t}");
        assert_eq!(
            w.issues[&id].selection.readiness.contains_key(&repo),
            state == PullState::Open && !head.is_empty(),
            "{t}"
        );
    }
    let mut active = w.clone();
    let watch = temet_work_core::ids::GroupId::new("watch");
    active.apply(&Event::GroupCreated {
        group: watch.clone(),
        name: "Watch".into(),
        projects: vec![repo.clone()],
        areas: vec![],
        milestones: vec![],
        refining_at_once: 1,
        model: None,
        queue_low: None,
        investigate_every: None,
        does: None,
        agents: Default::default(),
    });
    active.issues.get_mut(&id).unwrap().group = Some(watch);
    let mut workflow = active.workflows[&id].clone();
    workflow.runs = true;
    workflow.at_ms += 1;
    active.apply(&Event::WorkflowSet { workflow });
    assert!(active.issues[&id].active_review().is_some());
    active.apply(&Event::ChecksFinished {
        issue: id.clone(),
        passed: true,
        failing: vec![],
        on_main: vec![],
    });
    let eligible = |w: &World, expected: bool| {
        let view = temet_work_core::View::new(w, &Default::default());
        let row = view.issues[0]
            .stages
            .iter()
            .find(|s| s.stage == "review")
            .unwrap();
        let command = Command::StartStage {
            issue: id.clone(),
            stage: "review".into(),
            guard: temet_work_core::version::Guard::FORCE,
        };
        let result = w.events(None, &command);
        assert_eq!(result.is_ok(), expected, "{result:?}");
        assert_eq!(row.can_start, expected);
        assert_eq!(row.start_refusal, result.err());
    };
    eligible(&active, true);
    for (t, head, ci, writes) in [
        (30_015, "", false, 1),
        (30_016, "face", true, 1),
        (30_017, "face", false, 0),
    ] {
        answer(head, false, Some(Checks::Passed));
        channel.changed(REPO, Some("57"));
        let before = reads.lock().unwrap().len();
        let result = due_here(&mut part, &active, t);
        assert_eq!(
            reads.lock().unwrap()[before..],
            [(REPO.into(), "57".into(), ci)],
            "{t}"
        );
        let mut changed = 0;
        for e in result.events {
            if active.stream(&e) == temet_work_core::Stream::Issue(id.clone()) {
                assert!(matches!(e, Event::PullReadiness { .. }), "{e:?}");
                changed += 1;
            }
            active.apply(&e);
        }
        assert_eq!(changed, writes, "{t}");
        assert_eq!(active.issues[&id].checks_ok, Some(true));
        eligible(&active, !head.is_empty());
        assert!(due_here(&mut part, &active, t).events.is_empty());
        assert_eq!(reads.lock().unwrap().len(), before + 1);
    }
    w.apply(&Event::PullClosed {
        issue: id.clone(),
        repo: repo.clone(),
        number: "57".into(),
    });
    assert!(w.issues[&id].selection.readiness.is_empty());
    assert!(!w.issues[&id].pulls.contains_key(&repo));
}
