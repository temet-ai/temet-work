//! A person's run of a milestone: a paused or stopped one starts nothing new, a run to a stage
//! stops there, a hold wins, the kept order is followed, and a time set for an action takes
//! effect once.

pub(crate) use crate::fixture::world_milestone::{run_of, wrefiner};

pub use temet_work_command::fixture::world_milestone::{
    WATCH, city, hog, person, pid, ran, wi, wsync,
};

use super::*;
use crate::milestone_run::{Action, RunState};
use crate::view::StageWord;

#[path = "world_waits_tests.rs"]
mod waits;

fn wstarted(agent: &str, role: Role, key: &str) -> Event {
    Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: AgentId::new(agent),
        group: GroupId::new("watch"),
        role,
        issue: Some(wi(key)),
        machine: MachineId::new("morpork"),
        folder: None,
        fresh: None,
        secret_digest: None,
        runtime: None,
        model: None,
        session_id: None,
    }
}

fn wchecks(key: &str) -> Event {
    Event::ChecksFinished {
        issue: wi(key),
        passed: true,
        failing: vec![],
        on_main: Vec::new(),
    }
}

#[test]
fn a_named_milestone_run_admits_only_the_stages_it_reaches() {
    let id = issue("12");
    let project = id.project.clone();
    let milestone = MilestoneId::new("2");
    let command = |name: Option<&str>| Command::RunMilestone {
        guard: crate::version::Guard::FORCE,
        project: project.clone(),
        milestone: milestone.clone(),
        until: name.map(str::to_owned),
        at_ms: None,
    };
    let (mut w, _) = World::replay(&[
        Event::ProjectAdded {
            project: project.clone(),
            tracker: "fake".into(),
            name: WATCH.into(),
            code_host: None,
            repo: None,
        },
        Event::IssueFlowsEnabled,
        group(&["2", "4"], 3),
        folder("f1"),
        Event::Held,
        sync("12", "2", 1, &[]),
        review_flow(&id, true, None, 1),
        sync("13", "2", 2, &[]),
        crate::flow::tests::saved(
            &issue("13"),
            serde_json::json!([
                {"name":"plan"},{"name":"implement","checkout":"worktree"},{"name":"merge","merge":true}
            ]),
            1,
        ),
        sync("14", "3", 3, &[]),
        crate::flow::tests::saved(
            &issue("14"),
            serde_json::json!([{"name":"elsewhere"},{"name":"implement","checkout":"worktree"},{"name":"merge","merge":true}]),
            1,
        ),
    ]);
    let machine = MachineId::new("morpork");
    w.slots.insert(
        machine.clone(),
        crate::machine::Limits {
            sessions: Some(1),
            ..Default::default()
        },
    );
    assert!(person(&w, &command(Some("parallel"))).is_ok());
    let bad = person(&w, &command(Some("plan-reveiw"))).unwrap_err();
    assert!(
        bad.contains("parallel") && bad.contains("plan-review") && !bad.contains("elsewhere"),
        "{bad}"
    );
    assert!(person(&w, &command(Some("elsewhere"))).is_err());
    let stop = person(&w, &command(Some("plan-review"))).unwrap();
    let release = person(&w, &command(None)).unwrap();
    let records = w.workflows.clone();
    assert!(w.apply(&stop[0]).is_empty());
    w.apply(&Event::Resumed);
    assert_eq!(w.issues[&issue("14")].stage, Stage::New);
    let vote = |w: &World, verdict| review_vote(&id, w, "plan-review", verdict);
    w.apply(&planned("12"));
    w.apply(&vote(
        &w,
        Verdict::Block {
            points: vec!["Check the lamps".into()],
        },
    ));
    assert_eq!(w.issues[&id].stage, Stage::Refining);
    w.apply(&planned("12"));
    let effects = w.apply(&vote(&w, Verdict::Approve));
    assert!(
        !effects
            .iter()
            .any(|e| matches!(e, Effect::StartAgent { .. } | Effect::Prepare { .. }))
    );
    assert!(
        w.issues[&id]
            .flow
            .as_ref()
            .unwrap()
            .completed
            .contains("plan-review")
    );
    assert_eq!(w.issues[&id].active_reviews().count(), 0);
    assert!(w.issues[&id].folder.is_none() && w.folders.values().all(|f| f.holder.is_none()));
    assert_eq!(w.slots_in_use(&machine), 0);
    assert!(w.requests.is_empty());
    assert!(crate::text::issue_stage(&w, &w.issues[&id]).contains("2 runs only to plan-review"));
    assert_eq!(w.apply(&planned("13")), [author("13", "f1")]);
    let other = issue("13");
    w.apply(&Event::PullRequestReady {
        issue: other.clone(),
        pull: Some("57".into()),
        pulls: Default::default(),
        replies: vec![],
        tests: None,
    });
    w.apply(&Event::ChecksFinished {
        issue: other.clone(),
        passed: true,
        failing: vec![],
        on_main: vec![],
    });
    assert_eq!(w.issues[&other].stage, Stage::Merging);
    w.apply(&Event::Merged {
        issue: other.clone(),
        snapshot: None,
        repo: None,
        commit: None,
    });
    assert_eq!(w.issues[&other].stage, Stage::Done);
    let reassigned = sync("12", "4", 1, &[]);
    let mut moved = w.clone();
    assert!(
        matches!(moved.apply(&reassigned).as_slice(), [Effect::StartAgent { role:Role::Reviewer,issue,.. }] if issue == &id)
    );
    assert_eq!(moved.issues[&id].active_review().unwrap().stage, "parallel");
    assert!(moved.apply(&reassigned).is_empty());
    assert_eq!(moved.workflows, records);
    let mut split = w.clone();
    split.apply(&group(&["2"], 3));
    let mut guild = group(&["4"], 1);
    let destination = GroupId::new("guild");
    if let Event::GroupCreated { group, name, .. } = &mut guild {
        *group = destination.clone();
        *name = "Thieves' Guild".into();
    }
    split.apply(&guild);
    assert_eq!(split.issues[&id].group, Some(GroupId::new("watch")));
    assert!(matches!(
        split.apply(&reassigned).as_slice(),
        [Effect::StartAgent { role: Role::Reviewer, issue, group, .. }]
            if issue == &id && group == &destination
    ));
    assert_eq!(split.issues[&id].group.as_ref(), Some(&destination));
    assert_eq!(split.issues[&id].active_review().unwrap().stage, "parallel");
    assert!(split.apply(&reassigned).is_empty());
    assert_eq!(split.workflows, records);
    let mut held = w.clone();
    held.apply(&Event::Held);
    assert!(held.apply(&reassigned).is_empty());
    assert!(held.issues[&id].selection.deferred.is_some());
    assert!(matches!(
        held.apply(&Event::Resumed).as_slice(),
        [Effect::StartAgent {
            role: Role::Reviewer,
            ..
        }]
    ));
    let mut outside = w.clone();
    assert!(outside.apply(&sync("12", "3", 1, &[])).is_empty());
    assert!(outside.issues[&id].selection.deferred.is_some());
    let mut independent = w.clone();
    independent.apply(&review_flow(&id, true, Some("plan-review"), 2));
    let saved = independent.workflows.clone();
    let mut moved_with_stop = independent.clone();
    assert!(independent.apply(&release[0]).is_empty());
    assert!(moved_with_stop.apply(&reassigned).is_empty());
    assert_eq!(moved_with_stop.workflows, saved);
    assert!(moved_with_stop.issues[&id].selection.deferred.is_some());
    assert!(independent.issues[&id].selection.deferred.is_some());
    assert_eq!(independent.workflows, saved);
    assert!(independent.issues[&id].folder.is_none());
    assert!(matches!(
        w.apply(&release[0]).as_slice(),
        [Effect::StartAgent {
            role: Role::Reviewer,
            ..
        }]
    ));
    let finish = review_vote(&id, &w, "parallel", Verdict::Approve);
    assert_eq!(w.apply(&finish), [author("12", "f1")]);
    assert_eq!(w.workflows, records);
    let (mut manual, _) = World::replay(&stopped_after_plan());
    manual.apply(&Event::MilestoneRunSet {
        project: project.clone(),
        milestone: MilestoneId::new("m1"),
        action: Action::Run,
        until: None,
        until_stage: Some("plan-review".into()),
    });
    assert!(
        person(&manual, &named(&manual, &id, "implement"))
            .unwrap_err()
            .contains("milestone blocks")
    );
    assert!(manual.issues[&id].selection.start.is_none());
    let mut partial = merging_two();
    merged(&mut partial, "ui");
    partial.issues.get_mut(&gld()).unwrap().milestone = Some(milestone.clone());
    partial.apply(&Event::MilestoneRunSet {
        project: gld().project,
        milestone,
        action: Action::Run,
        until: None,
        until_stage: Some("plan".into()),
    });
    assert!(
        partial
            .missing()
            .start
            .contains(&Effect::Merge { issue: gld() })
    );
    assert!(merged(&mut partial, "api").contains(&Effect::Close { issue: gld() }));
}

#[test]
fn a_paused_milestone_starts_nothing_new_a_run_stops_at_its_stage_a_hold_wins_and_a_stopped_one_waits()
 {
    let mut w = city(3);
    assert_eq!(w.apply(&wsync("1", "Hogswatch", 1)), vec![wrefiner("1")]);
    w.apply(&Event::PlanWritten {
        issue: wi("1"),
        plan: crate::model::Plan::default(),
    });
    w.apply(&wstarted("author-1", Role::Author, "1"));
    w.apply(&Event::MilestoneActionSet {
        project: pid(),
        milestone: hog(),
        action: Action::Stop,
        until: None,
        until_stage: None,
        at_ms: 9_000,
    });
    assert!(w.apply(&ran(Action::Pause, None)).is_empty());
    assert!(waited_on(&w, "author-1"), "the agent at work goes on");
    assert_eq!(w.missing(), Missing::default());
    let run = run_of(&w);
    assert_eq!(run.state, RunState::Paused);
    assert_eq!(run.pending[&Action::Stop].at_ms, 9_000);
    assert_eq!(w.apply(&wsync("2", "Hogswatch", 2)), vec![], "no refiner");
    assert_eq!(
        crate::text::issue_stage(&w, &w.issues[&wi("2")]),
        "new, Hogswatch is paused"
    );
    assert_eq!(
        w.apply(&wsync("3", "Soul Cake", 3)),
        vec![wrefiner("3")],
        "another milestone's issue starts"
    );
    assert_eq!(w.apply(&ran(Action::Resume, None)), vec![wrefiner("2")]);
    assert_eq!(run_of(&w).state, RunState::Running);

    let mut w = city(1);
    w.apply(&wsync("1", "Hogswatch", 1));
    w.apply(&Event::PlanWritten {
        issue: wi("1"),
        plan: crate::model::Plan::default(),
    });
    w.apply(&wstarted("author-1", Role::Author, "1"));
    let run = ran(Action::Run, Some(StageWord::InReview));
    for name in ["in_review", "working", "refining", "merging"] {
        let command = Command::RunMilestone {
            guard: crate::version::Guard::FORCE,
            project: pid(),
            milestone: hog(),
            until: Some(name.into()),
            at_ms: None,
        };
        assert_eq!(
            person(&w, &command).unwrap(),
            [ran(Action::Run, StageWord::parse(name).ok())],
            "{name}"
        );
    }
    w.apply(&run);
    w.apply(&Event::PullRequestReady {
        issue: wi("1"),
        pull: Some("57".into()),
        pulls: Default::default(),
        replies: Vec::new(),
        tests: None,
    });
    w.apply(&wchecks("1"));
    assert_eq!(
        w.missing().start,
        vec![Effect::StartReview {
            issue: wi("1"),
            round: 1
        }],
        "up to review is run"
    );
    w.apply(&wstarted("reviewer-1", Role::Reviewer, "1"));
    let approved = w.apply(&Event::ReviewFinished {
        size: None,
        opened: None,
        took_ms: None,
        issue: wi("1"),
        round: 1,
        verdict: Verdict::Approve,
        failed: None,
        open: None,
    });
    assert!(
        !approved.contains(&Effect::Merge { issue: wi("1") }),
        "{approved:?}"
    );
    assert_eq!(w.issues[&wi("1")].stage, Stage::Merging);
    assert_eq!(w.missing(), Missing::default(), "it waits after review");
    assert_eq!(run_of(&w).until, Some(StageWord::InReview));
    assert_eq!(
        crate::text::issue_stage(&w, &w.issues[&wi("1")]),
        "merge, round 1, Hogswatch runs only to review"
    );
    w.apply(&ran(Action::Run, Some(StageWord::Merging)));
    assert_eq!(w.missing().start, vec![Effect::Merge { issue: wi("1") }]);

    w.apply(&flow_with_loop_words(pid(), "build"));
    let until = |name: &str, at_ms| Command::RunMilestone {
        guard: crate::version::Guard::FORCE,
        project: pid(),
        milestone: hog(),
        until: Some(name.into()),
        at_ms,
    };
    let exact = |name: &str| {
        [Event::MilestoneRunSet {
            project: pid(),
            milestone: hog(),
            action: Action::Run,
            until: None,
            until_stage: Some(name.into()),
        }]
    };
    assert_eq!(person(&w, &until("check", None)).unwrap(), exact("check"));
    assert_eq!(
        person(&w, &until("done", None)).unwrap_err(),
        "a run goes up to build, check, flow:in_review, flow:ready, in_review, merging, refining, working, not done"
    );
    for at_ms in [None, Some(5_000)] {
        let mut w = w.clone();
        let events = person(&w, &until("in_review", at_ms)).unwrap();
        assert_eq!(events.len(), 1, "{at_ms:?}");
        w.apply(&events[0]);
        if let Some(at) = at_ms {
            let pending = &run_of(&w).pending[&Action::Run];
            assert_eq!(pending.until, Some(StageWord::InReview));
            let due = w.milestone_actions_due(at);
            assert_eq!(due.len(), 1);
            w.apply_at(at, &due[0]);
        }
        assert_eq!(run_of(&w).until, Some(StageWord::InReview), "{at_ms:?}");
        assert_eq!(w.missing(), Missing::default(), "{at_ms:?}");
        let merge = person(&w, &until("flow:in_review", None)).unwrap();
        assert_eq!(merge, exact("in_review"));
        w.apply(&merge[0]);
        assert_eq!(w.missing().start, [Effect::Merge { issue: wi("1") }]);
    }

    let mut w = city(1);
    w.apply(&ran(Action::Run, None));
    w.apply(&Event::Held);
    assert_eq!(
        w.apply(&wsync("1", "Hogswatch", 1)),
        vec![],
        "a held daemon starts nothing in a running milestone"
    );
    assert_eq!(w.apply(&Event::Resumed), vec![wrefiner("1")]);

    let mut w = city(1);
    w.apply(&ran(Action::Stop, None));
    assert_eq!(w.apply(&wsync("1", "Hogswatch", 1)), vec![], "it waits");
    assert_eq!(run_of(&w).state, RunState::Stopped);
    assert_eq!(w.apply(&ran(Action::Run, None)), vec![wrefiner("1")]);
}
