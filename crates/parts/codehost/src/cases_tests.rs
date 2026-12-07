//! Eval cases: listing a project's merged issues and reading a case's merged
//! pull request, against the fake code host. A case read whole from a copy is
//! in tests/reads.rs.

use super::*;
use temet_work_core::cases::{Listed, Refusal};
use temet_work_core::host::carry_out_here;

const REPO: &str = "ankh-morpork/watch";

fn watch() -> ProjectId {
    ProjectId::new("watch")
}

/// A world with project watch, ankh-morpork/watch on the fake code host.
fn world() -> World {
    let mut w = World::default();
    w.apply(&Event::ProjectAdded {
        project: watch(),
        tracker: "fake".into(),
        name: REPO.into(),
        code_host: None,
        repo: None,
    });
    w
}

/// The part with a fake code host whose answers the test sets through the
/// shared maps it gives back.
fn part() -> (CodeHosts, Closers, MergedPulls, ClosersAsked) {
    let host = FakeCodeHost::default();
    let (closers, merged, asked) = (
        Arc::clone(&host.closers),
        Arc::clone(&host.merged_pulls),
        Arc::clone(&host.closers_asked),
    );
    let mut part = CodeHosts::default();
    part.add(Box::new(host));
    (part, closers, merged, asked)
}

fn closer(issue: &str, pull: &str, merged_ms: u64) -> Closer {
    Closer {
        issue: issue.into(),
        pull: pull.into(),
        merged_ms,
    }
}

fn list(since_ms: Option<u64>) -> Effect {
    Effect::ListCases {
        project: watch(),
        since_ms,
    }
}

fn listed(at_ms: u64, listed: Vec<Listed>) -> Outcome {
    Outcome::Done {
        events: vec![Event::CasesListed {
            project: watch(),
            at_ms,
            listed,
        }],
        effects: Vec::new(),
    }
}

fn find(key: &str, pull: Option<&str>) -> Effect {
    Effect::FindCase {
        project: watch(),
        key: key.into(),
        pull: pull.map(str::to_string),
    }
}

fn refused(key: &str, refusal: Refusal) -> Outcome {
    Outcome::Done {
        events: vec![Event::CaseRefused {
            project: watch(),
            key: key.into(),
            refusal,
        }],
        effects: Vec::new(),
    }
}

/// The refusal of the one case event `outcome` reports.
fn refusal_of(outcome: Outcome) -> Refusal {
    match outcome {
        Outcome::Done { events, .. } => match &events[..] {
            [Event::CaseRefused { refusal, .. }] => refusal.clone(),
            other => panic!("not one refusal: {other:?}"),
        },
        other => panic!("not done: {other:?}"),
    }
}

#[test]
fn a_listing_gives_each_issue_once_with_its_merged_pulls_and_when_the_last_merged() {
    let w = world();
    let (mut part, closers, _, asked) = part();
    closers.lock().expect("closers").insert(
        REPO.into(),
        Ok(vec![
            closer("12", "58", 300),
            closer("13", "60", 200),
            closer("12", "57", 100),
            closer("12", "58", 300),
        ]),
    );
    assert_eq!(
        carry_out_here(&mut part, &list(Some(5)), &w, 1_000),
        listed(
            1_000,
            vec![
                Listed {
                    key: "12".into(),
                    pulls: vec!["57".into(), "58".into()],
                    merged_ms: 300,
                },
                Listed {
                    key: "13".into(),
                    pulls: vec!["60".into()],
                    merged_ms: 200,
                },
            ],
        )
    );
    assert_eq!(*asked.lock().expect("asked"), [(REPO.to_string(), Some(5))]);
}

#[test]
fn a_code_host_that_cannot_say_lists_no_issue() {
    let w = world();
    let (mut part, ..) = part();
    assert_eq!(
        carry_out_here(&mut part, &list(None), &w, 1_000),
        listed(1_000, Vec::new())
    );
}

#[test]
fn a_failed_listing_is_not_asked_for_again_for_a_minute() {
    let w = world();
    let (mut part, closers, _, asked) = part();
    closers.lock().expect("closers").insert(
        REPO.into(),
        Err(CodeHostError::Other("rate limited".into())),
    );
    assert!(matches!(
        carry_out_here(&mut part, &list(None), &w, 1_000),
        Outcome::Failed(why) if why.contains("rate limited")
    ));
    assert_eq!(
        carry_out_here(&mut part, &list(None), &w, 60_999),
        Outcome::done()
    );
    assert_eq!(asked.lock().expect("asked").len(), 1, "not asked again");
    closers
        .lock()
        .expect("closers")
        .insert(REPO.into(), Ok(Vec::new()));
    assert_eq!(
        carry_out_here(&mut part, &list(None), &w, 61_000),
        listed(61_000, Vec::new())
    );
    assert_eq!(asked.lock().expect("asked").len(), 2);
}

#[test]
fn a_listing_or_a_case_already_being_read_starts_no_second_one() {
    let w = world();
    let (mut part, closers, merged, _) = part();
    closers
        .lock()
        .expect("closers")
        .insert(REPO.into(), Ok(Vec::new()));
    merged.lock().expect("merged").insert(
        (REPO.into(), "57".into()),
        Err(CodeHostError::Other("down".into())),
    );
    let first = part.carry_out(&list(None), &w, 0);
    assert!(matches!(first, Outcome::Later { .. }));
    assert_eq!(part.carry_out(&list(None), &w, 0), Outcome::done());
    let case = find("12", Some("57"));
    let found = part.carry_out(&case, &w, 0);
    assert!(matches!(found, Outcome::Later { .. }));
    assert_eq!(part.carry_out(&case, &w, 0), Outcome::done());
    for outcome in [first, found] {
        let Outcome::Later { work, .. } = outcome else {
            unreachable!("later")
        };
        part.settled(work.wait(), &w, 0);
    }
    assert!(matches!(
        part.carry_out(&list(None), &w, 0),
        Outcome::Later { .. }
    ));
    assert!(matches!(
        part.carry_out(&case, &w, 0),
        Outcome::Later { .. }
    ));
}

#[test]
fn a_case_with_no_merged_pull_or_a_code_host_that_cannot_say_is_refused() {
    let w = world();
    let (mut part, ..) = part();
    assert_eq!(
        carry_out_here(&mut part, &find("12", None), &w, 0),
        refused("12", Refusal::NoMergedPull)
    );
    assert_eq!(
        carry_out_here(&mut part, &find("12", Some("57")), &w, 0),
        refused(
            "12",
            Refusal::NotOffered {
                what: NOT_OFFERED.into()
            }
        )
    );
}

#[test]
fn a_pull_request_that_cannot_be_read_or_cloned_is_unreadable_for_now() {
    let w = world();
    let (mut part, closers, merged, _) = part();
    closers
        .lock()
        .expect("closers")
        .insert(REPO.into(), Ok(Vec::new()));
    merged.lock().expect("merged").insert(
        (REPO.into(), "57".into()),
        Err(CodeHostError::Other(
            "pull request 57 has not merged".into(),
        )),
    );
    assert!(matches!(
        refusal_of(carry_out_here(&mut part, &find("12", Some("57")), &w, 0)),
        Refusal::Unreadable { why } if why.contains("has not merged")
    ));
    merged.lock().expect("merged").insert(
        (REPO.into(), "57".into()),
        Ok(MergedPull {
            head: "b".repeat(40),
            merge: "a".repeat(40),
            merged_ms: 1,
        }),
    );
    assert!(matches!(
        refusal_of(carry_out_here(&mut part, &find("12", Some("57")), &w, 0)),
        Refusal::Unreadable { why } if why.contains("no address to clone")
    ));
}
