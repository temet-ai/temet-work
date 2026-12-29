//! Below its `disk_free_min` a machine goes on only with issues that have a worktree there, and
//! below its `disk_free_stop` it starts nothing. Problems lists it until it is back above both.
//! A machine with no limit, or not read yet, is never held.

pub(crate) use crate::fixture::world_disk::{free, limit};

use std::collections::BTreeMap;

use super::*;
use crate::disk::{Limits, PASSES};
use crate::fixture::world_slots as at;
use crate::model::AgentState;

const GB: u64 = crate::disk::GB;

fn holder(w: &World, folder: &str) -> Option<IssueId> {
    w.folders[&FolderId::new(folder)].holder.clone()
}

fn review(round: u8) -> Effect {
    Effect::StartReview {
        issue: issue("1"),
        round,
    }
}

#[test]
fn a_machine_below_its_limit_starts_no_refiner_and_lists_the_problem_until_it_is_back_above() {
    let mut w = World::default();
    limit(&mut w, LOCAL, 20);
    free(&mut w, LOCAL, 5 * GB);
    w.apply(&group(&["m1"], 1));
    assert_eq!(
        w.apply(&sync("1", "m1", 1, &[])),
        vec![],
        "no refiner starts"
    );
    assert_eq!(stage(&w, "1"), Stage::Refining);
    assert_eq!(w.missing(), Missing::default());
    assert_eq!(
        w.disk_problems(0),
        BTreeMap::from([(
            "disk on local".to_string(),
            "5.0 GB free on the disk of its work folders, below its disk_free_min of 20 GB; \
             nothing starts there but a low_disk schedule; waiting: ankh#1"
                .to_string()
        )])
    );

    let mut w = World::default();
    limit(&mut w, LOCAL, 20);
    free(&mut w, LOCAL, 5 * GB);
    w.apply(&group(&["m1"], 1));
    w.apply(&sync("1", "m1", 1, &[]));
    assert_eq!(w.missing().start, vec![]);
    free(&mut w, LOCAL, 30 * GB);
    assert_eq!(w.missing().start, vec![refiner("1")]);
    assert!(w.disk_problems(0).is_empty());
}

#[test]
fn a_short_machine_starts_no_author_reviewer_arbiter_or_investigation_but_running_agents_still_hear()
 {
    let mut w = World::default();
    limit(&mut w, "morpork", 20);
    w.apply(&group(&["m1"], 1));
    w.apply(&folder("f1"));
    assert_eq!(w.apply(&sync("1", "m1", 1, &[])), vec![refiner("1")]);
    w.apply(&started("refiner-1", Role::Refiner, "1"));
    free(&mut w, "morpork", 19 * GB);
    assert_eq!(
        w.apply(&planned("1")),
        vec![Effect::StopAgent {
            agent: AgentId::new("refiner-1")
        }]
    );
    assert_eq!(stage(&w, "1"), Stage::Working);
    assert_eq!(holder(&w, "f1"), Some(issue("1")), "placed as ever");
    w.apply(&ended("refiner-1"));
    assert_eq!(w.missing().start, vec![]);
    assert!(w.waits_for_disk(&Effect::Prepare {
        issue: issue("1"),
        folder: FolderId::new("f1"),
    }));
    free(&mut w, "morpork", 21 * GB);
    assert_eq!(w.missing().start, vec![author("1", "f1")]);

    let mut w = working_on_one();
    w.apply(&started("author-1", Role::Author, "1"));
    limit(&mut w, LOCAL, 20);
    free(&mut w, LOCAL, GB);
    let ready = Event::PullRequestReady {
        issue: issue("1"),
        pull: Some("57".into()),
        pulls: Default::default(),
        replies: Vec::new(),
        tests: None,
    };
    assert_eq!(w.apply(&ready), vec![], "no reviewer starts");
    assert_eq!(stage(&w, "1"), Stage::InReview { round: 1 });
    assert_eq!(w.missing().start, vec![]);
    assert!(w.waits_for_disk(&Effect::StartAgent {
        group: GroupId::new("watch"),
        role: Role::Arbiter,
        issue: issue("1"),
        folder: None,
    }));
    w.apply(&started("reviewer-1", Role::Reviewer, "1"));
    assert!(!w.waits_for_disk(&review(1)));

    let mut w = in_review();
    w.apply(&Event::Told {
        issue: issue("1"),
        upto: 0,
    });
    limit(&mut w, "morpork", 20);
    free(&mut w, "morpork", 0);
    let block = verdict(
        1,
        Verdict::Block {
            points: vec!["the clock tower test stops at midnight".into()],
        },
    );
    let out = w.apply(&block);
    assert!(
        out.iter()
            .any(|e| matches!(e, Effect::RequestFix { issue: i, .. } if i == &issue("1"))),
        "{out:?}"
    );

    let mut w = World::default();
    w.apply(&group(&["m1"], 1));
    limit(&mut w, LOCAL, 20);
    free(&mut w, LOCAL, GB);
    assert_eq!(w.investigation_events(0, true), vec![]);
    assert!(w.waits_for_disk(&Effect::Investigate {
        group: GroupId::new("watch"),
    }));
    free(&mut w, LOCAL, 25 * GB);
    assert!(matches!(
        w.investigation_events(0, true).as_slice(),
        [Event::InvestigationStarted { .. }]
    ));
}

#[test]
fn the_machines_read_are_those_with_listed_folders_and_a_replay_without_disk_builds_the_same_world()
{
    let mut w = World {
        worktrees: Some("/srv/state/worktrees".into()),
        readers: Some("/srv/state/readers".into()),
        ..World::default()
    };
    w.apply(&folder("f1"));
    w.apply(&folder("f2"));
    w.apply(&Event::FolderRemoved {
        folder: FolderId::new("f2"),
    });
    assert_eq!(
        w.disk_machines(),
        vec![MachineId::new(LOCAL), MachineId::new("morpork")]
    );
    assert_eq!(
        w.disk_paths(&MachineId::new("morpork")),
        vec!["/srv/ankh/f1", "/srv/state/worktrees", "/srv/state/readers"]
    );
    assert_eq!(
        w.disk_paths(&MachineId::new(LOCAL)),
        vec!["/srv/state/worktrees", "/srv/state/readers"]
    );

    let mut w = World::default();
    limit(&mut w, LOCAL, 20);
    limit(&mut w, "morpork", 20);
    free(&mut w, LOCAL, GB);
    free(&mut w, "morpork", GB);
    let events = [
        group(&["m1"], 2),
        folder("f1"),
        folder("f2"),
        sync("1", "m1", 1, &[]),
        sync("2", "m1", 2, &[]),
        planned("1"),
        planned("2"),
    ];
    for e in &events {
        w.apply(e);
    }
    let (replayed, _) = World::replay(&events);
    assert_eq!(w.issues, replayed.issues);
    assert_eq!(w.folders, replayed.folders);
    assert_eq!(w.agents, replayed.agents);
}

const STAGES: &str = "[[stage]]\nname='plan'\n\
    [[stage]]\nname='implement'\ncheckout='worktree'\n\
    [[stage]]\nname='review'\nreviewers=['angua']\n\
    [[stage]]\nname='merge'\nmerge=true\ncheck='make bell'\n";

/// The world after `events`, in a repository with a merge check on this machine, whose
/// `disk_free_min` is 50 GB.
fn city(events: &[Event]) -> World {
    let mut w = World::default();
    let project = ProjectId::new("ankh");
    w.apply(&Event::ProjectAdded {
        project: project.clone(),
        tracker: "fake".into(),
        name: "ankh-morpork/watch".into(),
        code_host: None,
        repo: None,
    });
    w.apply(&Event::ProjectFileRead {
        project,
        commit: "c0ffee".into(),
        text: None,
        briefs: [(temet_work_model::flow::FILE.to_string(), STAGES.to_string())].into(),
    });
    w.apply(&at::group());
    at::apply_all(&mut w, events);
    limit(&mut w, LOCAL, 50);
    w
}

fn prepared(key: &str, folder: &str) -> Event {
    Event::FolderPrepared {
        folder: FolderId::new(folder),
        issue: issue(key),
        commit: None,
    }
}

/// Issue 1 in its worktree `f1` on this machine, with its author there.
fn built() -> Vec<Event> {
    vec![
        at::tree("f1", LOCAL),
        at::sync("1", 1),
        at::planned("1"),
        prepared("1", "f1"),
        at::started("author-1", Role::Author, "1", LOCAL),
    ]
}

/// [`built`] with its pull request ready, and `rounds` rounds sent back.
fn sent_back(rounds: u8) -> Vec<Event> {
    let mut events = built();
    events.push(at::ready("1"));
    for round in 1..=rounds {
        events.extend([block(round), at::ready("1")]);
    }
    events
}

fn starts(role: Role) -> impl Fn(&Effect) -> bool {
    move |e| match e {
        Effect::StartReview { .. } => role == Role::Reviewer,
        Effect::StartAgent { role: r, .. } => *r == role,
        _ => false,
    }
}

/// `w` as the daemon loads it after a restart, with its disks and pull requests read again.
fn restarted(w: &World) -> World {
    let mut again = World::from_loaded(w.objects(), BTreeMap::new());
    again.disk_limits.clone_from(&w.disk_limits);
    again.disk_free.clone_from(&w.disk_free);
    again.handovers.clone_from(&w.handovers);
    again
}

#[test]
fn between_the_two_disk_limits_only_issues_with_a_worktree_there_go_on() {
    type Wanted = Box<dyn Fn(&Effect) -> bool>;
    let lost = Event::AgentChanged {
        agent: AgentId::new("author-1"),
        state: AgentState::Ended,
        lost: true,
    };
    let read = Event::HandoverRead {
        issue: issue("1"),
        from: AgentId::new("author-1"),
        repos: vec![],
        unread: None,
    };
    let mut approved = sent_back(0);
    approved.push(verdict(1, Verdict::Approve));
    let mut fixing = sent_back(0);
    fixing.extend([block(1), lost]);
    let cases: [(&str, Vec<Event>, Event, Wanted, bool); 8] = [
        (
            "its reviewer",
            built(),
            at::ready("1"),
            Box::new(starts(Role::Reviewer)),
            true,
        ),
        (
            "its arbiter",
            sent_back(2),
            block(3),
            Box::new(starts(Role::Arbiter)),
            true,
        ),
        (
            "its author's next round, after its session was lost",
            fixing,
            read,
            Box::new(starts(Role::Author)),
            true,
        ),
        (
            "its merge check",
            approved,
            checks(true),
            Box::new(|e| matches!(e, Effect::RunMergeCheck { .. })),
            true,
        ),
        (
            "a refiner",
            vec![],
            at::sync("1", 1),
            Box::new(starts(Role::Refiner)),
            false,
        ),
        (
            "the worktree of a planned issue",
            vec![at::tree("f1", LOCAL), at::sync("1", 1)],
            at::planned("1"),
            Box::new(|e| matches!(e, Effect::Prepare { .. })),
            false,
        ),
        (
            "a first author in a prepared worktree",
            built()[..3].to_vec(),
            prepared("1", "f1"),
            Box::new(starts(Role::Author)),
            false,
        ),
        (
            "a first author in a clone",
            vec![at::folder("f1", LOCAL), at::sync("1", 1)],
            at::planned("1"),
            Box::new(starts(Role::Author)),
            false,
        ),
    ];
    for (what, events, last, wanted, goes_on) in cases {
        for (free_gb, stop, expected) in [
            (60, None, true),
            (40, None, goes_on),
            (15, None, false),
            (15, Some(10), goes_on),
        ] {
            let mut w = city(&events);
            w.disk_limits
                .insert(MachineId::new(LOCAL), Limits::new(50, stop));
            free(&mut w, LOCAL, free_gb * GB);
            let case = format!("{what} at {free_gb} GB, stop {stop:?}");
            let mut out = w.apply(&last);
            out.extend(w.missing().start);
            assert_eq!(out.iter().any(&wanted), expected, "{case}: {out:?}");
            let out = restarted(&w).missing().start;
            assert_eq!(out.iter().any(&wanted), expected, "{case}, restarted");
            free(&mut w, LOCAL, 60 * GB);
            let out = w.missing().start;
            assert!(out.iter().any(&wanted), "{case}, then room: {out:?}");
            if goes_on && !what.contains("author") {
                let folder = w.folders.get_mut(&FolderId::new("f1")).unwrap();
                folder.machine = MachineId::new("morpork");
                assert!(w.missing().start.iter().any(&wanted), "{case}, elsewhere");
                free(&mut w, LOCAL, 40 * GB);
                let out = w.missing().start;
                assert!(!out.iter().any(&wanted), "{case}, elsewhere: {out:?}");
            }
        }
    }
}

#[test]
fn a_launch_a_persons_start_and_a_full_machine_follow_the_same_disk_limits() {
    let group = GroupId::new("watch");
    let project = ProjectId::new("ankh");
    let mut w = city(&sent_back(0));
    w.slots.insert(
        MachineId::new(LOCAL),
        crate::machine::Limits::sessions(Some(1)),
    );
    w.agents.get_mut(&AgentId::new("author-1")).unwrap().state = AgentState::Idle;
    let mut first = city(&built()[..4]);
    for (free_gb, goes_on) in [(60, true), (40, true), (15, false)] {
        free(&mut w, LOCAL, free_gb * GB);
        free(&mut first, LOCAL, free_gb * GB);
        assert_eq!(
            w.idle_for_capacity().contains(&stop("author-1")),
            goes_on,
            "{free_gb}"
        );
        let mut roomy = w.clone();
        roomy.slots.clear();
        let allowed = |w: &World, role| {
            let folder = w.issues[&issue("1")].folder.as_ref();
            w.session_allowed(&w.launch(&group, role, &issue("1"), folder).unwrap())
        };
        assert_eq!(allowed(&roomy, Role::Reviewer), goes_on, "{free_gb}");
        assert!(!allowed(&roomy, Role::Refiner) || free_gb == 60);
        assert_eq!(allowed(&first, Role::Author), free_gb == 60, "{free_gb}");
    }

    let mut events = vec![Event::IssueFlowsEnabled];
    events.extend(built());
    let mut w = city(&events);
    events.push(at::ready("1"));
    let mut merge = city(&events);
    w.apply(&Event::ProjectPaused {
        project: project.clone(),
    });
    let observed = |w: &mut World| {
        w.apply(&Event::PullHead {
            issue: issue("1"),
            repo: project.clone(),
            number: "51".into(),
            head: "feed".into(),
        });
        w.apply(&Event::PullReadiness {
            issue: issue("1"),
            repo: project.clone(),
            observation: crate::workflow::PullReadiness {
                number: "51".into(),
                head: "feed".into(),
                draft: false,
                conflicting: false,
                checks: crate::workflow::PullChecks::Passed,
            },
            withdrawn: false,
        });
    };
    w.apply(&at::ready("1"));
    observed(&mut w);
    let started = |w: &World, kind| {
        let i = &w.issues[&issue("1")];
        let flow = w.issue_flow(&i.id);
        let stage = flow
            .stages
            .iter()
            .rfind(|s| s.kind == kind)
            .expect("the stage");
        w.stage_start(i, &flow, stage)
    };
    merge.apply(&Event::ProjectPaused {
        project: project.clone(),
    });
    observed(&mut merge);
    let review = merge.issues[&issue("1")].active_review().unwrap().clone();
    merge.apply(&Event::SeatReviewRecorded {
        issue: issue("1"),
        stage: review.stage,
        generation: review.generation,
        round: review.round,
        seat: review.seats[0].clone(),
        agent: None,
        verdict: Verdict::Approve,
        failed: vec![],
        open: vec![],
        dispute: false,
        report: None,
    });
    for (mut w, kind) in [
        (w, crate::flow::Kind::Review),
        (merge, crate::flow::Kind::Merge),
    ] {
        for (free_gb, goes_on) in [(60, true), (40, true), (15, false)] {
            free(&mut w, LOCAL, free_gb * GB);
            let start = started(&w, kind);
            assert_eq!(start.is_ok(), goes_on, "{kind:?} at {free_gb}: {start:?}");
            if let Err(why) = start {
                assert!(why.contains("low on disk space"), "{why}");
            }
        }
    }
}

#[test]
fn problems_and_waits_name_the_limit_and_the_issues_it_holds_in_one_pass() {
    let mut events = sent_back(0);
    events.extend([at::tree("f2", LOCAL), at::sync("2", 2), at::planned("2")]);
    let mut w = city(&events);
    limit(&mut w, "morpork", 50);
    free(&mut w, LOCAL, 60 * GB);
    free(&mut w, "morpork", 60 * GB);
    PASSES.set(0);
    assert!(w.disk_waits().is_empty() && w.disk_problems(0).is_empty());
    assert_eq!(PASSES.get(), 0, "no machine is short");
    let words = |w: &World, key: &str| {
        let i = &w.issues[&issue(key)];
        w.wait_reasons(i, &w.issue_flow(&i.id))
            .into_iter()
            .filter(|r| r.kind == crate::view::WaitKind::Disk)
            .map(|r| r.words)
            .collect::<Vec<_>>()
    };
    let text = |w: &World| w.disk_problems(0)["disk on local"].clone();
    free(&mut w, "morpork", 40 * GB);
    free(&mut w, LOCAL, 40 * GB);
    PASSES.set(0);
    assert_eq!(
        text(&w),
        "40.0 GB free on the disk of its work folders, below its disk_free_min of 50 GB; \
         only issues with a worktree there go on; waiting: ankh#2"
    );
    assert_eq!(PASSES.get(), 1, "two machines are short");
    assert!(words(&w, "1").is_empty());
    assert_eq!(
        words(&w, "2"),
        ["disk on local is below its disk_free_min (40.0 GB free, limit 50 GB)"]
    );
    free(&mut w, LOCAL, 15 * GB);
    assert_eq!(
        text(&w),
        "15.0 GB free on the disk of its work folders, below its disk_free_stop of 20 GB; \
         nothing starts there but a low_disk schedule; waiting: ankh#1, ankh#2"
    );
    assert_eq!(
        words(&w, "1"),
        ["disk on local is below its disk_free_stop (15.0 GB free, limit 20 GB)"]
    );
    w.apply(&at::started("reviewer-1", Role::Reviewer, "1", LOCAL));
    assert!(words(&w, "1").is_empty(), "its reviewer runs");
    w.apply(&verdict(1, Verdict::Approve));
    w.apply(&checks(true));
    assert_eq!(words(&w, "1").len(), 1, "its merge check waits");
    let twelve: Vec<u8> = (1..=12).collect();
    assert_eq!(
        crate::disk::waiting(&twelve),
        "; waiting: 1, 2, 3, 4, 5, 6, 7, 8, 9, 10 and 2 more"
    );
}
