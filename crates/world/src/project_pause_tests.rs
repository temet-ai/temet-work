//! A project whose automatic work a person paused: nothing starts on its issues but a stage a
//! person starts, the other projects go on, and it goes on where it was once started.

use super::*;
use crate::flow::Kind;
use crate::view::WaitKind;

fn ankh() -> ProjectId {
    ProjectId::new("ankh")
}

fn paused() -> Event {
    Event::ProjectPaused { project: ankh() }
}

fn started_again() -> Event {
    Event::ProjectStarted { project: ankh() }
}

/// What starts now that the last event is applied, with what is still missing.
fn after(w: &mut World, event: &Event) -> Vec<Effect> {
    let mut starts = w.apply(event);
    for effect in w.missing().start {
        if !starts.contains(&effect) {
            starts.push(effect);
        }
    }
    starts.retain(|e| !matches!(e, Effect::ReadIssueBranches { .. }));
    starts
}

#[test]
fn a_paused_project_starts_nothing_while_another_goes_on_and_goes_on_once_started() {
    let mut w = World::default();
    let Event::GroupCreated {
        group: id,
        name,
        areas,
        milestones,
        model,
        queue_low,
        investigate_every,
        does,
        agents,
        ..
    } = group(&["m1"], 2)
    else {
        unreachable!()
    };
    w.apply(&Event::GroupCreated {
        group: id,
        name,
        projects: vec![ankh(), ProjectId::new("quirm")],
        areas,
        milestones,
        refining_at_once: 2,
        model,
        queue_low,
        investigate_every,
        does,
        agents,
    });
    w.apply(&folder("f1"));
    w.apply_at(7, &paused());
    assert_eq!(w.project_pauses, [(ankh(), 7)].into());
    assert_eq!(after(&mut w, &sync("1", "m1", 1, &[])), vec![], "not taken");
    assert_eq!(stage(&w, "1"), Stage::New);
    let id = issue("1");
    let waits = w.wait_reasons(&w.issues[&id], &w.issue_flow(&id));
    let kinds: Vec<WaitKind> = waits.iter().map(|wait| wait.kind).collect();
    assert_eq!(kinds, [WaitKind::ProjectPaused], "and it says why");

    let other = IssueId::new("quirm", "1");
    let Event::IssueSynced { title, order, .. } = sync("1", "m1", 1, &[]) else {
        unreachable!()
    };
    let refines = after(
        &mut w,
        &Event::IssueSynced {
            labels: None,
            issue: other.clone(),
            title,
            milestone: Some(MilestoneId::new("m1")),
            depends_on: Vec::new(),
            order,
            from_outside: false,
            closed: false,
        },
    );
    assert!(
        matches!(&refines[..], [Effect::StartAgent { issue, .. }] if *issue == other),
        "{refines:?}"
    );

    assert!(after(&mut w, &started_again()).contains(&refiner("1")));
    w.apply(&started("refiner-1", Role::Refiner, "1"));
    after(&mut w, &paused());
    let plan = after(&mut w, &planned("1"));
    assert!(
        !plan.contains(&author("1", "f1")),
        "the refiner finishes and no author starts: {plan:?}"
    );
    assert!(after(&mut w, &started_again()).contains(&author("1", "f1")));

    for (what, mut w, event, next) in [
        (
            "a review",
            {
                let mut w = working_on_one();
                w.apply(&started("author-1", Role::Author, "1"));
                w.apply(&paused());
                w.apply(&pull_ready());
                w
            },
            checks(true),
            Effect::StartReview {
                issue: issue("1"),
                round: 1,
            },
        ),
        (
            "a merge",
            {
                let mut w = in_review();
                w.apply(&paused());
                w
            },
            verdict(1, Verdict::Approve),
            Effect::Merge { issue: issue("1") },
        ),
    ] {
        let effects = after(&mut w, &event);
        assert!(!effects.contains(&next), "{what}: {effects:?}");
        let effects = after(&mut w, &started_again());
        assert!(effects.contains(&next), "{what}: {effects:?}");
    }
}

#[test]
fn a_person_starts_one_stage_of_a_paused_project_and_the_next_one_waits() {
    let mut w = World::default();
    w.apply(&group(&["m1"], 1));
    w.apply(&folder("f1"));
    w.apply(&paused());
    w.apply(&sync("1", "m1", 1, &[]));
    let id = issue("1");
    let flow = w.issue_flow(&id);
    let plan = flow.stages.iter().find(|s| s.kind == Kind::Session);
    let request = w
        .stage_start(&w.issues[&id], &flow, plan.expect("a plan stage"))
        .expect("a person may start it");
    let effects = after(&mut w, &Event::StageStartRequested { issue: id, request });
    assert_eq!(effects, vec![refiner("1")]);
    w.apply(&started("refiner-1", Role::Refiner, "1"));
    assert!(waited_on(&w, "refiner-1"), "it finishes its stage");
    let effects = after(&mut w, &planned("1"));
    assert!(!effects.contains(&author("1", "f1")), "{effects:?}");
}

#[test]
fn an_issue_with_a_pull_request_merged_finishes_in_a_paused_project() {
    let mut w = merging_two();
    let project = gld().project;
    w.apply(&Event::ProjectPaused { project });
    assert_eq!(w.missing().start, vec![], "nothing merged: it waits");
    merged(&mut w, "ui");
    assert_eq!(w.missing().start, vec![Effect::Merge { issue: gld() }]);
    assert!(merged(&mut w, "api").contains(&Effect::Close { issue: gld() }));
}
