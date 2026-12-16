//! A person's run of a milestone: a paused or stopped one starts nothing new, a run to a stage
//! stops there, a hold wins, the kept order is followed, and a time set for an action takes
//! effect once.

use super::*;
use crate::milestone_run::{Action, RunState};
use crate::records::Record;
use crate::view::StageWord;

#[path = "world_waits_tests.rs"]
mod waits;

const WATCH: &str = "ankh-morpork/watch";

fn pid() -> ProjectId {
    ProjectId::new(WATCH)
}

fn hog() -> MilestoneId {
    MilestoneId::new("Hogswatch")
}

fn wi(key: &str) -> IssueId {
    IssueId::new(WATCH, key)
}

fn wsync(key: &str, milestone: &str, order: u64) -> Event {
    Event::IssueSynced {
        labels: None,
        issue: wi(key),
        title: format!("issue {key}"),
        milestone: Some(MilestoneId::new(milestone)),
        depends_on: vec![],
        order,
        from_outside: false,
        closed: false,
    }
}

fn wrefiner(key: &str) -> Effect {
    Effect::StartAgent {
        group: GroupId::new("watch"),
        role: Role::Refiner,
        issue: wi(key),
        folder: None,
    }
}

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

/// The night watch taking Hogswatch and Soul Cake of `ankh-morpork/watch`, refining `at_once`
/// issues at a time, with two folders.
fn city(at_once: usize) -> World {
    let (w, _) = World::replay(&[
        Event::ProjectAdded {
            project: pid(),
            tracker: "fake".into(),
            name: "watch".into(),
            code_host: None,
            repo: None,
        },
        Event::GroupCreated {
            group: GroupId::new("watch"),
            name: "Night watch".into(),
            projects: vec![pid()],
            areas: Vec::new(),
            milestones: vec![hog(), MilestoneId::new("Soul Cake")],
            refining_at_once: at_once,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: None,
            agents: Default::default(),
        },
        Event::FolderAdded {
            folder: FolderId::new("w1"),
            project: pid(),
            machine: MachineId::new("morpork"),
            path: "/srv/watch/w1".into(),
            kind: Default::default(),
        },
    ]);
    w
}

fn ran(action: Action, until: Option<StageWord>) -> Event {
    Event::MilestoneRunSet {
        project: pid(),
        milestone: hog(),
        action,
        until,
        until_stage: None,
    }
}

fn run_of(w: &World) -> crate::milestone_run::MilestoneRun {
    crate::view::View::new(w, &BTreeMap::new())
        .milestones
        .into_iter()
        .find(|m| m.id == hog())
        .map(|m| m.run)
        .expect("Hogswatch is listed")
}

fn person(w: &World, command: &Command) -> Result<Vec<Event>, String> {
    w.events(None, command)
}

fn command_of(action: Action, at_ms: Option<u64>) -> Command {
    let (project, milestone) = (pid(), hog());
    match action {
        Action::Run => Command::RunMilestone {
            guard: crate::version::Guard::FORCE,
            project,
            milestone,
            until: None,
            at_ms,
        },
        Action::Resume => Command::ResumeMilestone {
            guard: crate::version::Guard::FORCE,
            project,
            milestone,
            at_ms,
        },
        Action::Pause => Command::PauseMilestone {
            guard: crate::version::Guard::FORCE,
            project,
            milestone,
            at_ms,
        },
        Action::Stop => Command::StopMilestone {
            guard: crate::version::Guard::FORCE,
            project,
            milestone,
            at_ms,
        },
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

#[test]
fn a_milestone_command_is_a_persons_and_refused_where_it_changes_nothing() {
    let mut w = city(1);
    w.apply(&wsync("1", "Hogswatch", 1));
    w.apply(&ran(Action::Pause, None));
    let agent = AgentId::new("author-1");
    let at = |action| command_of(action, Some(1));
    let mut unknown_project = command_of(Action::Pause, None);
    if let Command::PauseMilestone { project, .. } = &mut unknown_project {
        *project = ProjectId::new("sto-lat/watch");
    }
    let mut unknown_milestone = command_of(Action::Pause, None);
    if let Command::PauseMilestone { milestone, .. } = &mut unknown_milestone {
        *milestone = MilestoneId::new("Soul Cake Tuesday");
    }
    let until_done = Command::RunMilestone {
        guard: crate::version::Guard::FORCE,
        project: pid(),
        milestone: hog(),
        until: Some("done".into()),
        at_ms: None,
    };
    let none_set = Command::CancelMilestoneAt {
        guard: crate::version::Guard::FORCE,
        project: pid(),
        milestone: hog(),
        action: Action::Stop,
    };
    let cases: [(Option<&AgentId>, Command, Option<&str>); 8] = [
        (
            Some(&agent),
            command_of(Action::Run, None),
            Some("is a person's"),
        ),
        (None, unknown_project, Some("there is no project")),
        (None, unknown_milestone, Some("has no milestone")),
        (
            None,
            command_of(Action::Pause, None),
            Some("already paused"),
        ),
        (None, until_done, Some("a run goes up to")),
        (None, none_set, Some("has no time set")),
        (None, command_of(Action::Stop, None), None),
        (None, command_of(Action::Resume, None), None),
    ];
    for (by, command, says) in cases {
        let got = w.events(by, &command);
        match says {
            None => assert!(got.is_ok(), "{command:?}: {got:?}"),
            Some(says) => {
                let why = got.expect_err(&format!("{command:?}"));
                assert!(why.contains(says), "{command:?}: {why}");
            }
        }
    }
    assert!(
        person(&w, &at(Action::Pause)).is_ok(),
        "a time may be set on a paused one"
    );
    w.apply(&ran(Action::Run, None));
    assert!(
        person(&w, &command_of(Action::Resume, None))
            .expect_err("not paused")
            .contains("is not paused")
    );
    w.apply(&ran(Action::Stop, None));
    assert!(
        person(&w, &command_of(Action::Stop, None))
            .expect_err("stopped")
            .contains("already stopped")
    );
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
