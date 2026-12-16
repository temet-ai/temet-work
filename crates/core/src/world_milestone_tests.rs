//! A person's run of a milestone: a paused or stopped one starts nothing new, a run to a stage
//! stops there, a hold wins, the kept order is followed, and a time set for an action takes
//! effect once.

pub(crate) use temet_work_view::fixture::world_milestone::{run_of, wrefiner};

pub(crate) use temet_work_command::fixture::world_milestone::{
    WATCH, city, command_of, hog, person, pid, ran, wi, wsync,
};

use super::*;
use crate::milestone_run::{Action, RunState};
use crate::records::Record;

#[test]
fn issues_start_in_the_kept_order_and_a_time_set_for_an_action_takes_effect_once_until_cancelled() {
    numbered_order_selects_the_first_ready_issue_without_moving_a_dependency();
    let mut w = city(3);
    w.apply(&ran(Action::Pause, None));
    for (key, order) in [("1", 1), ("2", 2), ("3", 3)] {
        w.apply(&wsync(key, "Hogswatch", order));
    }
    let record = |version: u64, body: serde_json::Value| Event::RecordSet {
        record: Record {
            project: pid(),
            kind: "order".into(),
            key: "issues/Hogswatch".into(),
            version,
            at_ms: 0,
            body: Some(body),
        },
    };
    w.apply(&record(1, serde_json::json!([3, 1, 2])));
    assert_eq!(
        w.apply(&ran(Action::Resume, None)),
        vec![wrefiner("3"), wrefiner("1"), wrefiner("2")],
        "the kept order, not the tracker's"
    );

    let mut w = city(1);
    w.apply(&wsync("1", "Hogswatch", 1));
    assert_eq!(w.milestone_due_ms(0), None, "nothing is pending");
    let set = |action: Action, at_ms: u64| Event::MilestoneActionSet {
        project: pid(),
        milestone: hog(),
        action,
        until: None,
        until_stage: None,
        at_ms,
    };
    w.apply(&set(Action::Pause, 5_000));
    w.apply(&set(Action::Stop, 7_000));
    assert_eq!(w.milestone_due_ms(1_000), Some(5_000));
    let read = run_of(&w).revision;
    let target = crate::version::Target::Milestone {
        project: pid(),
        milestone: hog(),
    };
    assert_eq!(
        crate::version::version(&w, None, &target),
        Ok(crate::version::Version::Revision(read))
    );
    assert!(w.milestone_actions_due(4_999).is_empty());
    let due = w.milestone_actions_due(5_000);
    assert_eq!(due.len(), 1);
    w.apply_at(5_000, &due[0]);
    let mut stale = command_of(Action::Run, None);
    stale
        .set_guard(crate::version::Guard {
            expect: Some(crate::version::Version::Revision(read)),
            force: false,
        })
        .unwrap();
    assert_eq!(
        w.versioned_events(None, &stale).unwrap_err().current,
        Some(crate::version::Version::Revision(read + 1))
    );
    let loaded = World::from_loaded(w.objects(), Default::default());
    assert_eq!(
        crate::version::version(&loaded, None, &target),
        crate::version::version(&w, None, &target)
    );

    assert_eq!(run_of(&w).state, RunState::Paused);
    assert_eq!(run_of(&w).since_ms, Some(5_000));
    assert!(w.milestone_actions_due(6_999).is_empty(), "once");
    assert_eq!(w.milestone_due_ms(5_000), Some(7_000));
    let cancel = Command::CancelMilestoneAt {
        guard: crate::version::Guard::FORCE,
        project: pid(),
        milestone: hog(),
        action: Action::Stop,
    };
    let events = person(&w, &cancel).expect("a time is set");
    for event in &events {
        w.apply(event);
    }
    assert!(w.milestone_actions_due(u64::MAX).is_empty());
    assert_eq!(w.milestone_due_ms(0), None);
    assert_eq!(run_of(&w).state, RunState::Paused);
}

fn numbered_order_selects_the_first_ready_issue_without_moving_a_dependency() {
    use crate::records::{Order, Position};
    for depends in [false, true] {
        let mut w = city(if depends { 1 } else { 2 });
        w.projects.get_mut(&pid()).unwrap().name = WATCH.into();
        w.apply(&ran(Action::Pause, None));
        w.apply(&wsync("9", "Hogswatch", 1));
        let mut second = wsync("12", "Hogswatch", 2);
        if depends && let Event::IssueSynced { depends_on, .. } = &mut second {
            depends_on.push(wi("9"));
        }
        w.apply(&second);
        let cmd = crate::Command::Order {
            project: pid(),
            edit: Order {
                milestone: 2,
                issue: Some(12),
                position: Position::Before(9),
                members: vec![9, 12],
            },
            expect: Some(0),
        };
        let event = crate::records::record_event(&w, None, &cmd).unwrap();
        assert!(w.apply(&event).is_empty());
        assert_eq!(
            w.order_bodies[&(pid(), "issues/2".into())].1,
            serde_json::json!([12, 9])
        );
        let milestones = crate::Command::Order {
            project: pid(),
            edit: Order {
                milestone: 9,
                issue: None,
                position: Position::Before(12),
                members: vec![12, 9],
            },
            expect: Some(0),
        };
        w.apply(&crate::records::record_event(&w, None, &milestones).unwrap());
        assert_eq!(w.kept_place(&w.issues[&wi("12")]), 0);
        assert_eq!(
            w.apply(&ran(Action::Resume, None)),
            if depends {
                vec![wrefiner("9")]
            } else {
                vec![wrefiner("12"), wrefiner("9")]
            }
        );
    }
    let mut w = city(1);
    w.projects.get_mut(&pid()).unwrap().name = WATCH.into();
    w.apply(&Event::Held);
    w.apply(&wsync("9", "Soul Cake", 1));
    w.apply(&wsync("12", "Hogswatch", 2));
    let saved = crate::Command::Order {
        project: pid(),
        edit: Order {
            milestone: 9,
            issue: None,
            position: Position::Before(12),
            members: vec![12, 9],
        },
        expect: Some(0),
    };
    w.apply(&crate::records::record_event(&w, None, &saved).unwrap());
    assert_eq!(w.kept_place(&w.issues[&wi("9")]), usize::MAX);
    assert_eq!(w.apply(&Event::Resumed), vec![wrefiner("12")]);
}

#[test]
fn milestone_schedule_waits_for_empty_then_runs_to_named_stage() {
    use crate::schedule::tests::own::{Desk, moves};
    const SOURCE: &str = "[[schedule]]\nname='hand-over'\nevery='hour'\n\
        milestone={run='Night Watch 2*',until='plan-review',when_empty='Night Watch 1*'}";
    const HOUR: u64 = 3_600_000;
    let (one, two) = (
        MilestoneId::new("Night Watch 1"),
        MilestoneId::new("Night Watch 2"),
    );
    let id = issue("12");
    let project = id.project.clone();
    let listed = |milestone: &MilestoneId, number| Event::MilestoneSynced {
        project: project.clone(),
        milestone: milestone.clone(),
        due: None,
        number: Some(number),
        open: true,
    };
    let (w, _) = World::replay(&[
        Event::ProjectAdded {
            project: project.clone(),
            tracker: "fake".into(),
            name: WATCH.into(),
            code_host: None,
            repo: None,
        },
        Event::IssueFlowsEnabled,
        listed(&one, 1),
        listed(&two, 2),
        Event::MilestoneRunSet {
            project: project.clone(),
            milestone: two.clone(),
            action: Action::Pause,
            until: None,
            until_stage: None,
        },
        group(&[&one.0, &two.0], 3),
        folder("f1"),
        sync("12", &two.0, 1, &[]),
        review_flow(&id, true, None, 1),
        Event::ProjectFileRead {
            project: project.clone(),
            commit: "abc123def4567890".into(),
            text: None,
            briefs: [(crate::flow::FILE.into(), SOURCE.into())].into(),
        },
    ]);
    let mut plain = w.clone();
    let desk = Desk::default();
    let count = |n| desk.look(|b| b.counts = Some([(one.clone(), n), (two.clone(), 1)].into()));
    count(2);
    let mut h = crate::Host::new(w, vec![Box::new(desk.clone())]);
    let pass = |h: &mut crate::Host, at| {
        let batch = h.flush(at).unwrap().batch;
        let events = batch.events.into_iter().map(|(_, e)| e);
        let waits = h.problems().iter().find(|(k, _)| k.ends_with("waiting"));
        (
            events.collect::<Vec<_>>(),
            waits.map(|(_, why)| why.clone()).unwrap_or_default(),
        )
    };
    let busy = "waits, as Night Watch 1 has 2 open issues";
    for (at, left, changes, why, reads) in [
        (
            0,
            2,
            8,
            "waits for the tracker to be read, to see that Night Watch 1* is empty",
            0,
        ),
        (1, 2, 1, busy, 1),
        (2, 2, 0, busy, 1),
    ] {
        count(left);
        let (events, waits) = pass(&mut h, at);
        assert!(moves(&events).is_empty(), "{at}");
        assert_eq!(waits, why, "{at}");
        assert!(events.len() <= changes, "{at} {events:#?}");
        assert_eq!(desk.look(|b| b.reads), reads, "{at}");
    }
    count(2);
    for hour in 1..40 {
        let (events, waits) = pass(&mut h, hour * HOUR);
        assert!(
            moves(&events).is_empty() && events.len() <= 2,
            "{events:#?}"
        );
        assert_eq!(
            (waits.as_str(), desk.look(|b| b.reads)),
            (busy, 1),
            "{hour}"
        );
    }
    let waiting = &h.world().schedule_queues[&project].entries["hand-over"].waiting;
    assert_eq!(waiting.as_ref().unwrap().causes.len(), 32);
    count(0);
    desk.look(|b| b.sync = true);
    let (events, waits) = pass(&mut h, 40 * HOUR - 1);
    assert_eq!(moves(&events), [["Night Watch 2"]], "{waits}");
    assert_eq!((waits.as_str(), desk.look(|b| b.reads)), ("", 2));
    let run = &h.world().milestone_runs[&(project.clone(), two.clone())];
    assert_eq!(run.state, RunState::Running);
    assert_eq!(run.until_stage.as_deref(), Some("plan-review"));
    assert!(moves(&pass(&mut h, 40 * HOUR).0).is_empty());

    let change = events
        .into_iter()
        .find(|e| !moves(std::slice::from_ref(e)).is_empty())
        .unwrap();
    assert!(plain.missing().start.is_empty(), "paused");
    plain.apply(&change);
    let missing = plain.missing().start;
    assert!(
        matches!(missing.as_slice(), [Effect::StartAgent { role: Role::Refiner, issue, .. }] if issue == &id),
        "{missing:?}"
    );
    plain.apply(&planned("12"));
    let vote = review_vote(&id, &plain, "plan-review", Verdict::Approve);
    let after = plain.apply(&vote);
    assert!(
        after.is_empty() && plain.missing().start.is_empty(),
        "{after:?}"
    );
    assert!(plain.issues[&id].folder.is_none());
}
