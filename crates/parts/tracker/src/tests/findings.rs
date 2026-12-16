//! The comment and the close of an issue that closes with its finding, counted.

use super::*;
use temet_work_world::finding::{Change, Closing, Comment};
use temet_work_world::model::Plan;

const FINDING: &str = "The clock is right.";
const EVERY: u64 = 100;

fn two() -> IssueId {
    IssueId::new("ankh", "2")
}

fn part_on(shared: &Shared) -> Trackers {
    let mut part = Trackers::default().every(EVERY);
    part.add(Box::new(shared.clone()));
    part
}

/// Issue 2 with its finding admitted, and the part that closes it.
fn admitted() -> (World, Trackers, Shared) {
    let mut w = configured();
    let shared = Shared(Arc::new(std::sync::Mutex::new(fake())));
    let mut part = part_on(&shared);
    let events = due_here(&mut part, &w, 0).events;
    apply(&mut w, &events);
    let i = w.issues.get_mut(&two()).unwrap();
    i.stage = Stage::Merging;
    i.review_ok = true;
    i.plan = Some(Plan {
        change: Some(Change::Nothing),
        finding: Some(FINDING.into()),
        ..Default::default()
    });
    i.selection.closing = Some(Closing::default());
    (w, part, shared)
}

/// Carries the close out and what it leads to, as the host does.
fn round(part: &mut Trackers, w: &mut World, now: u64) {
    let mut due = vec![Effect::CloseFinding { issue: two() }];
    while let Some(effect) = due.pop() {
        let mut outcome = part.carry_out(&effect, w, now);
        loop {
            let (events, work) = match outcome {
                Outcome::Later { events, work } => (events, Some(work)),
                Outcome::Done { events, effects } => {
                    due.extend(effects);
                    (events, None)
                }
                other => panic!("{other:?}"),
            };
            for e in &events {
                due.extend(
                    w.apply(e)
                        .into_iter()
                        .filter(|e| matches!(e, Effect::CloseFinding { .. })),
                );
            }
            let Some(work) = work else { break };
            outcome = part.settled(work.wait(), w, now);
        }
    }
}

fn written(shared: &Shared) -> (usize, usize) {
    let fake = shared.fake();
    (fake.comments.len(), fake.closes.len())
}

fn closing(w: &World) -> &Closing {
    w.issues[&two()].selection.closing.as_ref().unwrap()
}

#[test]
fn a_finding_is_posted_once_before_the_close_and_each_retries_on_its_own() {
    let (mut w, mut part, shared) = admitted();
    round(&mut part, &mut w, 1);
    assert_eq!(
        shared.fake().comments,
        [("ankh/morpork".into(), "2".into(), FINDING.into())]
    );
    assert_eq!(written(&shared), (1, 1));
    assert_eq!(w.issues[&two()].stage, Stage::Done);
    round(&mut part, &mut w, 2);
    assert_eq!(written(&shared), (1, 1), "a done issue gets no write");

    let (mut w, mut part, shared) = admitted();
    shared.fake().refuse_comment = Some(TrackerError::Denied("signed out".into()));
    round(&mut part, &mut w, 1);
    assert_eq!(written(&shared), (0, 0), "no close before the comment");
    assert_eq!(closing(&w).comment, Comment::Due);
    assert!(w.finding_problems()["finding of ankh#2"].contains("signed out"));
    assert_eq!(part.findings_due(&w, 1), Some(1 + EVERY));
    shared.fake().refuse_comment = None;
    shared.fake().refuse_close = Some("locked".into());
    round(&mut part, &mut w, EVERY);
    assert_eq!(written(&shared), (0, 0), "before the retry is due");
    round(&mut part, &mut w, 1 + EVERY);
    assert_eq!(written(&shared), (1, 1));
    assert_eq!(closing(&w).comment, Comment::Posted);
    assert!(w.finding_problems()["finding of ankh#2"].contains("locked"));

    let mut w = World::from_loaded(w.objects(), w.catalog.clone());
    let mut part = part_on(&shared);
    round(&mut part, &mut w, 2 * EVERY);
    assert_eq!(
        written(&shared),
        (1, 1),
        "the retry time outlives a restart"
    );
    round(&mut part, &mut w, 1 + 2 * EVERY);
    assert_eq!(written(&shared), (1, 2));
    shared.fake().refuse_close = None;
    round(&mut part, &mut w, 1 + 3 * EVERY);
    assert_eq!(written(&shared), (1, 3));
    assert_eq!(w.issues[&two()].stage, Stage::Done);
    assert!(w.finding_problems().is_empty());
}

#[test]
fn a_finding_whose_answer_was_lost_is_not_posted_again() {
    let (mut w, mut part, shared) = admitted();
    shared.fake().refuse_comment = Some(TrackerError::Other("timed out".into()));
    round(&mut part, &mut w, 1);
    shared.fake().refuse_comment = None;
    for now in [2, 1 + EVERY, 10 * EVERY] {
        round(&mut part, &mut w, now);
    }
    assert_eq!(written(&shared), (1, 0));
    assert_eq!(closing(&w).comment, Comment::Unsure);
    assert_eq!(part.findings_due(&w, 1), None);
    assert!(w.finding_problems()["finding of ankh#2"].contains("timed out"));

    let (mut w, mut part, shared) = admitted();
    let close = Effect::CloseFinding { issue: two() };
    let Outcome::Later { events, work } = part.carry_out(&close, &w, 1) else {
        panic!("not sent");
    };
    apply(&mut w, &events);
    assert_eq!(closing(&w).comment, Comment::Sent);
    assert_eq!(part.carry_out(&close, &w, 1), Outcome::done(), "it runs");
    let mut after = World::from_loaded(w.objects(), w.catalog.clone());
    let mut other = part_on(&shared);
    round(&mut other, &mut after, 2);
    assert_eq!(closing(&after).comment, Comment::Unsure);
    assert_eq!(written(&shared), (0, 0), "another daemon does not post it");
    assert!(!after.finding_problems().is_empty());

    let answer = part.settled(work.wait(), &w, 3);
    let Outcome::Done { events, .. } = answer else {
        panic!("{answer:?}");
    };
    apply(&mut after, &events);
    assert_eq!(closing(&after).comment, Comment::Posted, "a late answer");
    round(&mut other, &mut after, 4);
    assert_eq!(written(&shared), (1, 1));
    assert_eq!(after.issues[&two()].stage, Stage::Done);

    let (mut w, mut part, shared) = admitted();
    let events = due_here(&mut part, &w, EVERY).events;
    apply(&mut w, &events);
    shared.fake().issues[1].1.closed = true;
    let events = due_here(&mut part, &w, 2 * EVERY).events;
    apply(&mut w, &events);
    assert_eq!(w.issues[&two()].stage, Stage::Done, "a person closed it");
    assert!(!w.issues[&two()].closed_by_loop);
    assert_eq!(written(&shared), (0, 0));
}
