use super::*;
use harness::{Brief, Harness, Program, Session};
use temet_work::socket::{self, Reply};
use temet_work_core::model::Role;
use temet_work_core::settings::Takes;
use temet_work_core::tests_changed::{ChangeSize, ReadyTests};
use temet_work_core::{Event, Verdict};

struct Reader(bool);

impl Harness for Reader {
    fn id(&self) -> &'static str {
        "fake"
    }
    fn is_default(&self) -> bool {
        true
    }
    fn program(&self, brief: &Brief) -> Program {
        FakeHarness.program(brief)
    }
    fn takes(&self) -> Takes {
        FakeHarness.takes()
    }
    fn usage_program(&self, session: &Session) -> Option<Program> {
        self.0.then(|| harness::usage_program(self.id(), session))
    }
}

#[test]
fn review_facts_are_logged_over_the_socket_and_unread_files_leave_the_verdict_unchanged() {
    std::thread::scope(|lanes| {
        for modes in [
            &["read", "legacy"][..],
            &["no reader", "failed"],
            &["bad output", "no part"],
            &["moved"],
        ] {
            lanes.spawn(move || facts_are_logged(modes));
        }
    });
}

/// Reviews ankh#1 in each of `modes` and checks what its verdict logs.
fn facts_are_logged(modes: &[&str]) {
    for &mode in modes {
        eprintln!("case: {mode}");
        let sockets = socket_folder();
        let path = sockets.path().join("review.sock");
        let requests = socket::listen(&path, &person_file(&path)).expect("listen");
        let mut runtimes = harness::Harnesses::default();
        runtimes.add(Box::new(Reader(mode != "no reader")));
        let fake = fake_runner().prints(
            "agent-usage",
            r#"{"opened":["watch:src/rota.rs","watch:tests/rota.rs","watch:src/rota.rs"]}"#,
        );
        let calls = fake.calls();
        let (mut host, starts) = host_running(
            world(),
            runtimes,
            CONFIG,
            None,
            Box::new(FakeTracker {
                issues: vec![tracked("city/ankh", "1", 1)],
                ..FakeTracker::default()
            }),
            runner::Runners::default(),
            fake.clone(),
        );
        host.advance(0).expect("sync");
        if mode != "legacy" {
            code_review_only(&mut host, 2);
        }
        plan_one_check(&mut host, &starts);
        let issue = IssueId::new("ankh", "1");
        let size = vec![ChangeSize {
            repo: issue.project.clone(),
            added: 31,
            removed: 9,
            files: 2,
        }];
        host.handle(
            100,
            Event::PullRequestReady {
                issue: issue.clone(),
                pull: Some("57".into()),
                pulls: Default::default(),
                replies: Vec::new(),
                tests: Some(ReadyTests {
                    paths: Default::default(),
                    preparation: Vec::new(),
                    size: size.clone(),
                    changes: Vec::new(),
                    base: "a".repeat(40),
                    head: "b".repeat(40),
                }),
            },
        )
        .expect("ready");
        host.advance(200).expect("CI and reviewer");
        host.advance(201).expect("reader programs");
        let reviewer = host
            .world()
            .running(&issue, Role::Reviewer)
            .expect("reviewer")
            .id
            .clone();
        let started = host
            .world()
            .activity
            .started_ms(&reviewer)
            .expect("start time");
        assert_eq!(
            host.world().issues[&issue]
                .tests
                .as_ref()
                .expect("report")
                .started_ms,
            Some(started)
        );
        let reloaded = restarted(&host);
        assert_eq!(
            reloaded.issues[&issue].tests,
            host.world().issues[&issue].tests
        );
        if mode == "failed" {
            let _ = fake
                .clone()
                .exec_fails(runner::RunnerError::Other("missing transcript".into()));
        }
        if mode == "bad output" {
            let _ = fake.clone().prints("agent-usage", "not JSON");
        }
        if mode == "no part" {
            host = Host::new(reloaded, Vec::new());
        }
        if mode == "moved" {
            host = host.defer();
        }
        calls.lock().expect("calls").clear();
        let by = Some(reviewer.0.as_str());
        let request = from(
            &starts,
            by,
            Command::Review {
                issue: issue.clone(),
                verdict: Verdict::Block {
                    points: vec!["the bell rings twice".into()],
                },
                failed: vec![1],
                open: Vec::new(),
            },
        );
        let client =
            std::thread::spawn(move || socket::send(&path, &request).expect("socket reply"));
        let pending = requests
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("request");
        let now = started + 72_000;
        let answered = socket::answer_or_defer(&mut host, now, &pending.request, &pending.peer)
            .expect("answer");
        let reply = if mode == "moved" {
            let socket::Answered::Waiting { ticket, then } = answered else {
                panic!("reader must wait");
            };
            let mut jobs = host.flush(now).expect("flush").jobs;
            assert!(!jobs.is_empty());
            host.handle(
                now,
                Event::PullHead {
                    issue: issue.clone(),
                    repo: issue.project.clone(),
                    number: "57".into(),
                    head: "c".repeat(40),
                },
            )
            .expect("pushed head");
            let answers = host.settle(now, jobs.remove(0).run()).expect("settle");
            let (_, result) = answers
                .into_iter()
                .find(|(t, _)| *t == ticket)
                .expect("ticket");
            then(&mut host, now, result).expect("reply").wait()
        } else {
            answered.wait()
        };
        pending.answer(reply);
        let reply = client.join().expect("client");
        if mode == "moved" {
            assert!(matches!(reply, Reply::Refused { .. }));
            assert!(host.world().issues[&issue].reviews.is_empty());
            assert_eq!(
                calls
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|c| matches!(c, runner::fake::Call::Exec { .. }))
                    .count(),
                1
            );
            continue;
        }
        assert!(matches!(reply, Reply::Done { .. }), "{mode}: {reply:?}");
        let events: Vec<_> = host
            .logged()
            .iter()
            .filter_map(|(_, e)| match e {
                Event::ReviewFinished {
                    size,
                    opened,
                    took_ms,
                    ..
                } if mode == "legacy" => Some((size, opened, took_ms)),
                Event::SeatReviewRecorded {
                    report: Some(report),
                    ..
                } if mode != "legacy" => Some((&report.size, &report.opened, &report.took_ms)),
                _ => None,
            })
            .collect();
        let [(recorded_size, opened, took_ms)] = events.as_slice() else {
            panic!("one verdict: {events:?}");
        };
        assert_eq!(recorded_size.as_ref(), Some(&size), "{mode}");
        let expected = (matches!(mode, "read" | "legacy"))
            .then(|| vec!["watch:src/rota.rs".into(), "watch:tests/rota.rs".into()]);
        assert_eq!(**opened, expected, "{mode}");
        assert_eq!(**took_ms, Some(72_000), "{mode}");
        assert_eq!(
            host.world().issues[&issue].stage,
            Stage::Fixing { round: 1 },
            "{mode}"
        );
        assert_eq!(host.world().issues[&issue].reviews[0].opened, expected);
        assert_eq!(
            host.world().issues[&issue].reviews[0].reviewer,
            Some(reviewer.clone())
        );
        let calls = calls.lock().expect("calls");
        let programs: Vec<_> = calls
            .iter()
            .filter_map(|c| match c {
                runner::fake::Call::Exec { program, .. } => Some(program),
                _ => None,
            })
            .collect();
        let runs = usize::from(matches!(mode, "read" | "legacy" | "failed" | "bad output"));
        assert_eq!(programs.len(), runs, "{mode}: {programs:?}");
        if let Some(program) = programs.first() {
            assert!(program.argv.ends_with(&[
                "--opened".into(),
                "--since".into(),
                started.to_string()
            ]));
        }
    }
}
