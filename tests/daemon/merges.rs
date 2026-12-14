//! A person holds an issue's workflow, reads why its merge waits, and starts it by name.

use super::*;
use runner::fake::{Call, Calls};
use std::cell::RefCell;
use temet_work::socket::{self, Reply, Transport};
use temet_work_core::{Event, Verdict};

struct Direct<'a>(RefCell<&'a mut Host>);

impl Transport for Direct<'_> {
    fn describe(&self) -> (String, Option<String>) {
        ("local:watch".into(), None)
    }
    fn send(&self, request: &Request) -> Result<Reply, String> {
        socket::answer(&mut self.0.borrow_mut(), 9, request, &Peer::Person)
    }
}

/// What the daemon answers a person who runs `temet-work ARGS`.
pub(super) fn by_person(host: &mut Host, args: &str) -> Reply {
    let args: Vec<String> = args.split_whitespace().map(String::from).collect();
    let mut request = temet_work::cli::request(&args, None, |_| unreachable!()).unwrap();
    request.person = Some(PERSON.into());
    socket::send_request(&Direct(RefCell::new(host)), &request).unwrap()
}

pub(super) fn refusal(reply: Reply) -> String {
    match reply {
        Reply::Refused { why, .. } => why,
        other => panic!("not refused: {other:?}"),
    }
}

/// What the issue's detail says of `stage`: its refusal, and the waits of the issue.
pub(super) fn detail(
    host: &mut Host,
    issue: &IssueId,
    stage: &str,
) -> (Option<String>, Vec<String>) {
    let request = Request::new(None, Command::View);
    let Reply::View { view } = socket::answer(host, 9, &request, &Peer::Person).unwrap() else {
        panic!("no view")
    };
    let row = view
        .issues
        .into_iter()
        .find(|i| i.id == issue.to_string())
        .unwrap();
    let on = row.stages.iter().find(|s| s.stage == stage).unwrap();
    assert_eq!(on.can_start, on.start_refusal.is_none());
    let waits = row.waits.into_iter().map(|w| w.words).collect();
    (on.start_refusal.clone(), waits)
}

/// How many merge checks `calls` ran.
pub(super) fn merge_checks(calls: &Calls) -> usize {
    let ran = |c: &&Call| matches!(c, Call::Exec { program, .. } if program.argv.get(2).is_some_and(|s| s.contains("begin_command merge-check")));
    calls.lock().unwrap().iter().filter(ran).count()
}

pub(super) fn checked(exit: u8) -> String {
    format!("@@merge-check-main c0\nthe bell rings\n@@merge-check-exit {exit}\n")
}

/// How many starts of a named stage `host` accepted.
pub(super) fn accepted(host: &Host) -> usize {
    let events = kept(host);
    let starts = |e: &&Event| matches!(e, Event::StageStartRequested { .. });
    events.iter().filter(starts).count()
}

const STAGES: &str = r#"
[[stage]]
name = "plan"
[[stage]]
name = "implement"
checkout = "worktree"
[[stage]]
name = "review"
reviewers = ["vimes"]
[[stage]]
name = "land"
merge = true
check = "make bell"
[[stage]]
name = "ring"
run = "make ring"
"#;

pub(super) fn a_persons_wait_holds_the_merge_until_its_named_start() {
    let issue = IssueId::new("ankh", "1");
    let mut trackers = tracker::Trackers::default();
    trackers.add(Box::new(FakeTracker {
        issues: vec![tracked("city/ankh", "1", 1)],
        ..FakeTracker::default()
    }));
    let runner = fake_runner();
    let calls = runner.calls();
    let code_host = FakeCodeHost {
        pulls: vec![(
            "city/ankh".into(),
            Pull {
                title: None,
                base: None,
                number: "57".into(),
                state: PullState::Open,
                checks: Some(Checks::Passed),
                conflicting: false,
                draft: false,
                from_fork: false,
                branch: "lamps".into(),
                head: "cafe".repeat(10),
                runs: None,
            },
        )],
        ..FakeCodeHost::default()
    };
    code_host.merged_pulls.lock().unwrap().insert(
        ("city/ankh".into(), "57".into()),
        Ok(codehost::MergedPull {
            head: "cafe".repeat(10),
            merge: "decaf".into(),
            merged_ms: 1,
        }),
    );
    let merged_at = code_host.merged_at.clone();
    let (mut host, starts) = common::host::host_on_trackers(
        world(),
        fake_runtimes(),
        CONFIG,
        None,
        trackers,
        runner::Runners::default(),
        runner.clone(),
        code_host,
    );
    host.advance(0).unwrap();
    host.handle(0, Event::IssueFlowsEnabled).unwrap();
    host.handle(0, Event::AfterMergeStagesEnabled).unwrap();
    host.handle(
        0,
        Event::ProjectFileRead {
            project: issue.project.clone(),
            commit: "c0ffee".into(),
            text: None,
            briefs: [(temet_work_core::flow::FILE.into(), STAGES.into())].into(),
        },
    )
    .unwrap();
    plan_one_check(&mut host, &starts);
    let by = |host: &mut Host, agent: &str, command: Command| {
        let reply =
            socket::answer(host, 1, &from(&starts, Some(agent), command), &Peer::Person).unwrap();
        assert!(!matches!(reply, Reply::Refused { .. }), "{reply:?}");
    };
    let ready = Command::Ready {
        issue: issue.clone(),
        pull: Some("57".into()),
        pulls: Default::default(),
        replies: Vec::new(),
    };
    by(&mut host, "author-1", ready);
    host.advance(1).unwrap();
    let set = by_person(&mut host, "workflow ankh#1 wait");
    assert!(
        matches!(&set, Reply::Workflow { workflows } if !workflows[0].runs),
        "{set:?}"
    );
    let (why, _) = detail(&mut host, &issue, "land");
    assert_eq!(
        why.as_deref(),
        Some("the review has not approved this merge")
    );
    assert_eq!(
        refusal(by_person(&mut host, "start ankh#1 --stage land")),
        why.unwrap()
    );
    let approve = Command::Review {
        issue: issue.clone(),
        verdict: Verdict::Approve,
        failed: Vec::new(),
        open: Vec::new(),
    };
    by(&mut host, "reviewer-1", approve);
    for now in 2..5 {
        host.advance(now).unwrap();
    }
    let (why, waits) = detail(&mut host, &issue, "land");
    assert!(why.is_none(), "{why:?}");
    assert!(
        waits.contains(&"waits for a person to start land".into()),
        "{waits:?}"
    );
    assert_eq!((merge_checks(&calls), accepted(&host)), (0, 0));
    assert!(merged_at.lock().unwrap().is_empty());

    let target = temet_work_core::version::Target::Issue {
        issue: issue.clone(),
    };
    let read = Request::new(None, Command::Version { target });
    let Reply::Version { version } = socket::answer(&mut host, 9, &read, &Peer::Person).unwrap()
    else {
        panic!("no version")
    };
    let temet_work_core::version::Version::Revision(version) = version else {
        panic!("{version:?}")
    };
    let click = format!("start ankh#1 --stage land --expect {version}");
    runner.print_next(&checked(0));
    let first = by_person(&mut host, &click);
    assert!(matches!(first, Reply::Applied { .. }), "{first:?}");
    let second = by_person(&mut host, &click);
    assert!(
        matches!(
            &second,
            Reply::Refused {
                conflict: Some(_),
                ..
            }
        ),
        "{second:?}"
    );
    for now in 10..13 {
        host.advance(now).unwrap();
    }
    assert_eq!((merge_checks(&calls), accepted(&host)), (1, 1));
    assert_eq!(*merged_at.lock().unwrap(), [Some("cafe".repeat(10))]);
    let i = &host.world().issues[&issue];
    assert_eq!(i.stage, Stage::Merging);
    assert!(!host.world().workflows[&issue].runs);
    let (why, waits) = detail(&mut host, &issue, "land");
    assert_eq!(why.as_deref(), Some("there is no unmerged pull request"));
    assert!(
        waits.contains(&"waits for a person to start ring".into()),
        "{waits:?}"
    );
    assert!(detail(&mut host, &issue, "ring").0.is_none());
    assert_eq!(&replayed(&host), host.world());
}
