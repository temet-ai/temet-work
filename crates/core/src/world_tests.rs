use super::*;
use crate::command::Command;
use crate::command::Commands as _;
use crate::event::{Event, Verdict};
use crate::ids::{AgentId, FolderId, GroupId, IssueId, MachineId, MilestoneId, ProjectId};
use crate::model::{Plan, Role, Stage};
pub(crate) use temet_work_command::fixture::world::{
    CLOSED_57, apply_all, block_12, closed_57, failed_rust_12, named, observed, prepared_watch,
    pull_57_ready, ready_12, review_submission, stopped_after_plan, watch_12_ci_running_57,
    watch_12_merging_57,
};
pub(crate) use temet_work_world::fixture::world::{
    approve_12, arbitrating, author, ended, folder, gld, group, in_review, issue, merged,
    merging_two, on_watch_12, overturned, passed_12, pid, plan_two, planned, refiner, ruling,
    stage, started, starts_an_arbiter, stop, sync, two_repos_planned, waited_on, watch_12,
    watch_12_working, working_on_one,
};
pub(crate) use temet_work_world::run_world_cases;

pub(super) fn flow_with_loop_words(project: ProjectId, author: &str) -> Event {
    let flow = format!(
        r#"
        [[stage]]
        name = "ready"
        [[stage]]
        name = "{author}"
        checkout = "worktree"
        [[stage]]
        name = "check"
        reviewers = ["watch"]
        [[stage]]
        name = "in_review"
        merge = "squash"
    "#
    );
    Event::SettingSet {
        scope: Scope::Project(project),
        role: None,
        key: crate::flow::FLOW_SETTING.into(),
        value: Value::Text(flow),
        by: "person".into(),
    }
}

fn plans_match_open_peers_and_wait_for_the_current_revision() {
    use crate::plans::{Entry, Published};
    let mut w = World::replay(&[
        group(&["m1"], 4),
        sync("12", "m1", 12, &[]),
        sync("7", "m1", 7, &[]),
        sync("3", "m1", 3, &[]),
    ])
    .0;
    let plan = |key: &str, repo: &str| Event::PlanWritten {
        issue: issue(key),
        plan: Plan {
            functions: vec!["light_lamp".into(), "light_lamp".into(), "trim_wick".into()],
            repos: vec![ProjectId::new(repo)],
            ..Default::default()
        },
    };
    let compared = |key: &str, revision| Event::PlanCompared {
        issue: issue(key),
        revision,
    };
    for (key, repo) in [("12", "ankh"), ("7", "ankh"), ("3", "klatch")] {
        let effects = w.apply(&plan(key, repo));
        assert_eq!(
            effects,
            [Effect::ComparePlan {
                issue: issue(key),
                revision: 1
            }],
            "{key}"
        );
    }
    assert_eq!(
        crate::view::issue_view(&w, &w.issues[&issue("12")]).waits[0].words,
        "plans are being compared"
    );
    let mut w = World::from_loaded(w.objects(), Default::default());
    assert!(w.apply(&compared("12", 0)).is_empty());
    assert_eq!(
        w.missing()
            .start
            .iter()
            .filter(|e| matches!(e, Effect::ComparePlan { .. }))
            .count(),
        3
    );
    w.apply(&compared("3", 1));
    w.apply(&compared("7", 1));
    let writes = w.apply(&compared("12", 1));
    assert_eq!(
        writes
            .iter()
            .filter(|e| matches!(e, Effect::PublishPlan { .. }))
            .count(),
        2
    );
    assert!(w.apply(&compared("12", 1)).is_empty());
    assert_eq!(
        crate::text::functions(&w, None, &issue("12")),
        "light_lamp  ankh#7\ntrim_wick  ankh#7"
    );
    for (id, peer) in [("7", "12"), ("12", "7")] {
        let add = w.plan_delta(&issue(id)).add;
        assert_eq!(add, [Entry::Related(issue(peer))].into());
        w.apply(&Event::PlanPublished {
            issue: issue(id),
            result: Published {
                created: add,
                ..Default::default()
            },
        });
        assert!(w.issues[&issue(id)].blockers().next().is_none());
    }
    let mut close = sync("7", "m1", 7, &[]);
    if let Event::IssueSynced { closed, .. } = &mut close {
        *closed = true;
    }
    w.apply(&close);
    assert_eq!(
        w.plan_delta(&issue("12")).remove,
        [Entry::Related(issue("7"))].into()
    );
    assert_eq!(
        crate::text::functions(&w, None, &issue("12")),
        "light_lamp\ntrim_wick"
    );
}

#[test]
fn plan_comparison_and_review_wait_cases() {
    run_world_cases!(
        plans_match_open_peers_and_wait_for_the_current_revision,
        a_workflow_stop_leaves_the_worktree_and_slot_free_through_plan_review,
    );
}

#[test]
fn review_round_and_ruling_cases() {
    run_world_cases!(
        a_closed_or_replaced_pull_request_ends_a_persons_review_waiver_and_its_stopped_reviewer_uses_no_start,
    );
}

#[test]
fn pull_request_close_and_recovery_cases() {
    run_world_cases!(
        a_pull_request_a_person_closed_is_dropped_and_the_next_author_is_asked_for_another,
        a_pull_request_closed_in_review_or_with_the_arbiter_goes_back_to_its_author_and_while_fixing_keeps_the_stage,
    );
}

#[test]
fn repository_and_folder_lifecycle_cases() {
    run_world_cases!(
        old_single_pull_events_read_as_the_first_repositorys_and_the_text_lists_each_pull_request,
    );
}

/// Ends `agent` on watch#12 and returns the task of the author started in its
/// place, `next`.
fn next_author_12(w: &mut World, agent: &str, next: &str) -> String {
    w.apply(&ended(agent));
    crate::handover::answer_empty(w);
    let start = Effect::StartAgent {
        group: GroupId::new("watch"),
        role: Role::Author,
        issue: watch_12(),
        folder: Some(FolderId::new("w1")),
    };
    assert_eq!(w.missing().start, vec![start]);
    let launch = w
        .launch(
            &GroupId::new("watch"),
            Role::Author,
            &watch_12(),
            Some(&FolderId::new("w1")),
        )
        .expect("launch");
    assert_eq!(launch.agent, AgentId::new(next));
    w.apply(&on_watch_12(started(next, Role::Author, "12")));
    launch.brief.task
}

fn a_pull_request_a_person_closed_is_dropped_and_the_next_author_is_asked_for_another() {
    let mut w = watch_12_merging_57();
    w.apply(&closed_57());
    let i = &w.issues[&watch_12()];
    assert_eq!(i.stage, Stage::Fixing { round: 1 });
    assert_eq!(
        i.fix,
        [
            "pull request 57 was closed without merging: reopen it if its branch still exists, or \
          open a new one"
        ]
    );
    assert!(i.pulls.is_empty(), "57 is dropped: {:?}", i.pulls);

    let task = next_author_12(&mut w, "author-1", "author-2");
    for line in [
        "- watch (ankh-morpork/watch): pull request 57, branch watch-12-night-shift (closed \
         without merging)\n",
        "Pull request 57 was closed without merging: reopen it if its branch still exists, or \
         open a new pull request. If its branch still exists, a new one can start from it: git \
         fetch, then git switch watch-12-night-shift.\n",
        "- pull request 57 was closed without merging: reopen it if its branch still exists, or \
         open a new one\n",
    ] {
        assert!(task.contains(line), "missing {line:?} in:\n{task}");
    }
    for not in [
        "Push your fixes to that pull request's branch",
        "Do not open another pull request",
    ] {
        assert!(!task.contains(not), "{not:?} in:\n{task}");
    }
    assert!(
        crate::brief::before_stop(&task)
            .ends_with("temet-work ready watch#12 <pull request number>"),
        "{task}"
    );

    assert!(
        ready_12(&w, "author-2", None)
            .is_err_and(|e| e.contains("say which pull request: temet-work ready watch#12")),
    );
    let ready = ready_12(&w, "author-2", Some("58")).expect("ready 58");
    apply_all(&mut w, &ready);
    let i = &w.issues[&watch_12()];
    assert_eq!(i.stage, Stage::InReview { round: 1 });
    assert_eq!(i.pulls, [(pid("watch"), "58".to_string())].into());
    assert!(i.closed.is_empty() && i.branches.is_empty(), "{i:?}");
    let view = crate::view::View::new(&w, &BTreeMap::new());
    let pulls: Vec<&str> = view.issues[0]
        .pulls
        .iter()
        .map(|p| p.number.as_str())
        .collect();
    assert_eq!(pulls, ["58"]);

    let effects = approve_12(&mut w, 1);
    assert!(
        effects.contains(&Effect::Merge { issue: watch_12() }),
        "{effects:?}"
    );
    assert_eq!(w.issues[&watch_12()].stage, Stage::Merging);

    w.apply(&Event::PullBranch {
        from_fork: false,
        issue: watch_12(),
        repo: pid("watch"),
        number: "58".into(),
        branch: "watch-12-rota".into(),
    });
    w.apply(&Event::MergeRefused {
        issue: watch_12(),
        reason: "pull request 58 is not mergeable: the base branch moved".into(),
    });
    let task = next_author_12(&mut w, "author-2", "author-3");
    assert!(
        task.contains(
            "- watch (ankh-morpork/watch): pull request 58, branch watch-12-rota\n\
             Check out its branch first: git fetch, then git switch watch-12-rota. Push your fixes \
             to that pull request's branch. Do not open another pull request.\n"
        ),
        "{task}"
    );
    assert!(!task.contains("57"), "{task}");
    assert!(
        crate::brief::before_stop(&task).ends_with("run: temet-work ready watch#12"),
        "{task}"
    );

    let mut w = watch_12_merging_57();
    let effects = w.apply(&closed_57());
    let fixes: Vec<&Vec<String>> = effects
        .iter()
        .filter_map(|e| match e {
            Effect::RequestFix { issue, points } if *issue == watch_12() => Some(points),
            _ => None,
        })
        .collect();
    let [points] = fixes.as_slice() else {
        panic!("{effects:?}");
    };
    let i = &w.issues[&watch_12()];
    let told = crate::brief::fixes(i, &w.repos_of(i), points);
    assert_eq!(
        told,
        "temet-work: Fix these, from the review or the checks:\n\
         - pull request 57 was closed without merging: reopen it if its branch still exists, or \
         open a new one\n\
         Then push and run: temet-work ready watch#12 <pull request number>"
    );
    let mut w = watch_12_merging_57();
    let before = w.issues[&watch_12()].clone();
    w.apply(&Event::PullClosed {
        issue: watch_12(),
        repo: pid("watch"),
        number: "56".into(),
    });
    assert_eq!(w.issues[&watch_12()], before);
}

/// watch#12 in review round 1 with pull request 57, on branch
/// watch-12-night-shift, its CI passed and its reviewer-1 running, told of the
/// round.
fn watch_12_reviewing_57() -> World {
    let mut w = watch_12_ci_running_57();
    w.apply(&passed_12());
    w.apply(&on_watch_12(started("reviewer-1", Role::Reviewer, "12")));
    let i = &w.issues[&watch_12()];
    assert_eq!(i.stage, Stage::InReview { round: 1 });
    assert!(i.told);
    w
}

/// Pull request 57, with its branch, as the closed one on record.
fn closed_57_on_record() -> BTreeMap<ProjectId, crate::model::ClosedPull> {
    [(
        pid("watch"),
        crate::model::ClosedPull {
            number: "57".into(),
            branch: Some("watch-12-night-shift".into()),
        },
    )]
    .into()
}

fn fix_12(points: &[&str]) -> Effect {
    Effect::RequestFix {
        issue: watch_12(),
        points: points.iter().map(ToString::to_string).collect(),
    }
}

/// The task of a `role` started on watch#12 now, and the text of `temet-work
/// issue watch#12`, which the task sends the agent to. With one pull request the
/// brief lists it with its number.
fn reader_of_12(w: &World, role: Role) -> (String, String) {
    let task = w
        .launch(&GroupId::new("watch"), role, &watch_12(), None)
        .expect("launch")
        .brief
        .task;
    let text = crate::text::issue(w, &watch_12(), &Err("not read here".into())).expect("text");
    (task, text)
}

/// Whether a reader started now is sent to 58 and never hears of 57.
fn sent_to_58(w: &World, role: Role) {
    let (task, text) = reader_of_12(w, role);
    assert!(task.contains("temet-work issue watch#12"), "{task}");
    assert!(!task.contains("57"), "{task}");
    assert!(text.contains("Pull request: watch #58\n"), "{text}");
    assert!(!text.contains("57"), "{text}");
}

fn a_pull_request_closed_in_review_or_with_the_arbiter_goes_back_to_its_author_and_while_fixing_keeps_the_stage()
 {
    let mut w = watch_12_reviewing_57();
    let before = w.issues[&watch_12()].clone();
    let other = Event::PullClosed {
        issue: watch_12(),
        repo: pid("watch"),
        number: "56".into(),
    };
    assert_eq!(w.apply(&other), vec![]);
    assert_eq!(w.issues[&watch_12()], before);

    let effects = w.apply(&closed_57());
    assert_eq!(effects, vec![stop("reviewer-1"), fix_12(&[CLOSED_57])]);
    let i = &w.issues[&watch_12()];
    assert_eq!(i.stage, Stage::Fixing { round: 1 });
    assert_eq!(i.round, 1);
    assert!(i.fix_keeps_round, "no review round is used up");
    assert_eq!(i.fix, [CLOSED_57]);
    assert!(i.pulls.is_empty() && i.branches.is_empty(), "{i:?}");
    assert_eq!(i.closed, closed_57_on_record());

    let mut w = watch_12_reviewing_57();
    for round in 1..=3 {
        w.apply(&block_12(round));
        if round < 3 {
            let ready = ready_12(&w, "author-1", None).expect("ready");
            apply_all(&mut w, &ready);
        }
    }
    assert_eq!(w.issues[&watch_12()].stage, Stage::Arbitration { round: 3 });
    w.apply(&on_watch_12(started("arbiter-1", Role::Arbiter, "12")));

    let effects = w.apply(&closed_57());
    assert_eq!(
        effects,
        vec![stop("reviewer-1"), stop("arbiter-1"), fix_12(&[CLOSED_57])]
    );
    let i = &w.issues[&watch_12()];
    assert_eq!(i.stage, Stage::Fixing { round: 3 }, "the round is kept");
    assert_eq!(i.fix, [CLOSED_57]);
    assert!(i.pulls.is_empty());
    assert_eq!(i.closed, closed_57_on_record());

    w.apply(&ended("reviewer-1"));
    w.apply(&ended("arbiter-1"));
    let ready = ready_12(&w, "author-1", Some("58")).expect("ready 58");
    apply_all(&mut w, &ready);
    assert_eq!(w.issues[&watch_12()].stage, Stage::InReview { round: 3 });
    let effects = w.apply(&block_12(3));
    assert!(starts_an_arbiter(&effects), "{effects:?}");
    sent_to_58(&w, Role::Arbiter);

    for (back, keeps) in [(failed_rust_12(), true), (block_12(1), false)] {
        let mut w = watch_12_reviewing_57();
        w.apply(&back);
        w.apply(&Event::Told {
            issue: watch_12(),
            upto: 0,
        });
        let had = w.issues[&watch_12()].fix.clone();
        assert_eq!(w.issues[&watch_12()].fix_keeps_round, keeps);

        let effects = w.apply(&closed_57());
        let mut points: Vec<&str> = had.iter().map(String::as_str).collect();
        points.push(CLOSED_57);
        assert_eq!(effects, vec![stop("reviewer-1"), fix_12(&points)]);
        let i = &w.issues[&watch_12()];
        assert_eq!(i.stage, Stage::Fixing { round: 1 });
        assert_eq!(i.round, 1);
        assert_eq!(i.fix_keeps_round, keeps);
        assert_eq!(i.fix, points);
        assert!(!i.told, "the author hears every point again");
        assert!(i.pulls.is_empty());
        assert_eq!(i.closed, closed_57_on_record());
    }
}

/// watch#12 back with its author in round 3 with pull request 57, on an
/// arbiter's fix ruling that a person has overturned.
fn watch_12_overturned_on_57() -> World {
    let mut w = watch_12_reviewing_57();
    for round in 1..=3 {
        w.apply(&block_12(round));
        if round < 3 {
            let ready = ready_12(&w, "author-1", None).expect("ready");
            apply_all(&mut w, &ready);
            w.apply(&passed_12());
        }
    }
    let mut sent_back = ruling(false);
    if let Event::DecisionMade { decision } = &mut sent_back {
        decision.issue = watch_12();
    }
    w.apply(&sent_back);
    w.apply(&overturned(0));
    let i = &w.issues[&watch_12()];
    assert_eq!(i.stage, Stage::Fixing { round: 3 });
    assert!(i.review_waived);
    w
}

/// That a ready naming `pull` on watch#12 asks for a review.
fn ready_asks_for_a_review(w: &mut World, pull: &str) {
    let ready = ready_12(w, "author-1", Some(pull)).expect("ready");
    apply_all(w, &ready);
    let i = &w.issues[&watch_12()];
    let Stage::InReview { round } = i.stage else {
        panic!("{i:?}");
    };
    assert!(!i.review_ok && !i.review_waived, "{i:?}");
    let effects = w.apply(&passed_12());
    let start = Effect::StartReview {
        issue: watch_12(),
        round,
    };
    assert!(effects.contains(&start), "{effects:?}");
    assert!(
        !effects.contains(&Effect::Merge { issue: watch_12() }),
        "{effects:?}"
    );
}

fn a_closed_or_replaced_pull_request_ends_a_persons_review_waiver_and_its_stopped_reviewer_uses_no_start()
 {
    let fixing = watch_12_overturned_on_57();
    let mut in_review = fixing.clone();
    let ready = ready_12(&in_review, "author-1", None).expect("ready");
    apply_all(&mut in_review, &ready);
    assert_eq!(
        in_review.issues[&watch_12()].stage,
        Stage::InReview { round: 4 }
    );
    let mut merging = in_review.clone();
    merging.apply(&Event::ChecksFinished {
        issue: watch_12(),
        passed: true,
        failing: vec![],
        on_main: Vec::new(),
    });
    assert_eq!(merging.issues[&watch_12()].stage, Stage::Merging);

    for mut held in [fixing, in_review, merging] {
        held.apply(&Event::PullClosed {
            issue: watch_12(),
            repo: pid("watch"),
            number: "56".into(),
        });
        assert!(held.issues[&watch_12()].review_waived);

        held.apply(&closed_57());
        let i = &held.issues[&watch_12()];
        assert!(!i.review_ok && !i.review_waived, "{i:?}");
        for pull in ["58", "57"] {
            ready_asks_for_a_review(&mut held.clone(), pull);
        }
    }

    ready_asks_for_a_review(&mut watch_12_overturned_on_57(), "58");

    for pull in [Some("57"), None] {
        let mut w = watch_12_overturned_on_57();
        let ready = ready_12(&w, "author-1", pull).expect("ready");
        assert_eq!(apply_all(&mut w, &ready), vec![], "{pull:?}");
        assert!(w.issues[&watch_12()].review_waived, "{pull:?}");
        let effects = w.apply(&Event::ChecksFinished {
            issue: watch_12(),
            passed: true,
            failing: vec![],
            on_main: Vec::new(),
        });
        assert_eq!(
            effects,
            vec![Effect::Merge { issue: watch_12() }],
            "{pull:?}"
        );
    }

    let one_start = |w: &mut World| {
        w.apply(&Event::SettingSet {
            scope: crate::settings::Scope::Global,
            role: Some(Role::Reviewer),
            key: "starts".into(),
            value: crate::settings::Value::Number(1),
            by: "person".into(),
        });
    };
    let mut w = watch_12_reviewing_57();
    one_start(&mut w);
    w.apply(&ended("reviewer-1"));
    assert_eq!(w.missing().start, vec![]);
    assert_eq!(w.missing().given_up.len(), 1);

    let in_review = |_: &mut World| {};
    let with_the_arbiter = |w: &mut World| {
        for round in 1..=3 {
            w.apply(&block_12(round));
            if round < 3 {
                let ready = ready_12(w, "author-1", None).expect("ready");
                apply_all(w, &ready);
                w.apply(&passed_12());
            }
        }
        assert_eq!(w.issues[&watch_12()].stage, Stage::Arbitration { round: 3 });
    };
    let fixing = |w: &mut World| {
        w.apply(&block_12(1));
        let ready = ready_12(w, "author-1", None).expect("ready");
        apply_all(w, &ready);
        w.apply(&failed_rust_12());
        assert_eq!(w.issues[&watch_12()].stage, Stage::Fixing { round: 2 });
    };
    let merging = |w: &mut World| {
        approve_12(w, 1);
        assert_eq!(w.issues[&watch_12()].stage, Stage::Merging);
    };
    let stages: [&dyn Fn(&mut World); 4] = [&in_review, &with_the_arbiter, &fixing, &merging];
    for to in stages {
        let mut w = watch_12_reviewing_57();
        one_start(&mut w);
        to(&mut w);
        let (stage, round) = (w.issues[&watch_12()].stage, w.issues[&watch_12()].round);
        w.apply(&on_watch_12(started("arbiter-1", Role::Arbiter, "12")));
        let effects = w.apply(&closed_57());
        for agent in ["reviewer-1", "arbiter-1"] {
            assert!(
                effects.contains(&stop(agent)),
                "{agent} in {stage:?}: {effects:?}"
            );
        }
        w.apply(&ended("reviewer-1"));
        w.apply(&ended("arbiter-1"));

        let ready = ready_12(&w, "author-1", Some("58")).expect("ready 58");
        apply_all(&mut w, &ready);
        assert_eq!(w.issues[&watch_12()].stage, Stage::InReview { round });
        let missing = w.missing();
        assert_eq!(missing.given_up, Vec::<String>::new(), "{stage:?}");
        assert_eq!(
            missing.start,
            vec![Effect::StartReview {
                issue: watch_12(),
                round,
            }],
            "{stage:?}"
        );
        sent_to_58(&w, Role::Reviewer);
    }
}

fn old_single_pull_events_read_as_the_first_repositorys_and_the_text_lists_each_pull_request() {
    let mut w = two_repos_planned();
    plan_two(&mut w);
    w.apply(&Event::PullRequestReady {
        issue: gld(),
        pull: Some("12".into()),
        pulls: Default::default(),
        replies: Vec::new(),
        tests: None,
    });
    assert_eq!(
        w.issues[&gld()].pulls.get(&pid("ui")).map(String::as_str),
        Some("12")
    );
    w.apply(&Event::ReviewFinished {
        size: None,
        opened: None,
        took_ms: None,
        issue: gld(),
        round: 1,
        verdict: Verdict::Approve,
        failed: None,
        open: None,
    });
    w.apply(&Event::ChecksFinished {
        issue: gld(),
        passed: true,
        failing: vec![],
        on_main: Vec::new(),
    });
    w.apply(&Event::Merged {
        snapshot: None,
        commit: None,
        issue: gld(),
        repo: None,
    });
    assert_eq!(w.issues[&gld()].stage, Stage::Done);

    let mut w = merging_two();
    merged(&mut w, "ui");
    let unread = Err("not read here".into());
    let text = crate::text::issue(&w, &gld(), &unread).expect("text");
    assert!(text.contains("Pull request: ui #12, merged"), "{text}");
    assert!(text.contains("Pull request: api #34\n"), "{text}");
    assert!(text.contains("Folders: ui-1, api-1"), "{text}");
}

#[path = "world_scope_tests.rs"]
mod scope;

#[path = "world_hold_tests.rs"]
mod hold;

#[path = "world_milestone_tests.rs"]
mod milestone;

#[path = "world_disk_tests.rs"]
mod disk;

#[path = "world_refine_tests.rs"]
mod refine;

#[path = "world_assign_tests.rs"]
mod assign;

#[path = "world_person_merge_tests.rs"]
mod person_merge;

fn review_flow(id: &IssueId, runs: bool, until: Option<&str>, at_ms: u64) -> Event {
    let Event::WorkflowSet { mut workflow } = crate::flow::tests::saved(
        id,
        serde_json::json!([
            {"name":"plan"},
            {"name":"plan-review","reviewers":["vimes"],"rounds":2,"on_revise":"plan"},
            {"name":"parallel","reviewers":["angua"],"after":"plan"},
            {"name":"implement","checkout":"worktree","after":["plan-review","parallel"]},
            {"name":"merge","merge":true}
        ]),
        at_ms,
    ) else {
        unreachable!()
    };
    workflow.runs = runs;
    workflow.until = until.map(str::to_owned);
    Event::WorkflowSet { workflow }
}

fn review_vote(id: &IssueId, world: &World, stage: &str, verdict: Verdict) -> Event {
    let review = world.issues[id].active_review().unwrap();
    assert_eq!(review.stage, stage);
    assert_eq!(world.issues[id].active_reviews().count(), 1);
    Event::SeatReviewRecorded {
        issue: id.clone(),
        stage: review.stage.clone(),
        generation: review.generation,
        round: review.round,
        seat: review.seats[0].clone(),
        agent: None,
        verdict,
        failed: vec![],
        open: vec![],
        dispute: false,
        report: None,
    }
}

fn a_workflow_stop_leaves_the_worktree_and_slot_free_through_plan_review() {
    start_one_fix();
    start_at_stop();
    start_waiting_plan();
    use crate::view::{StopState, View, WaitKind};
    let id = issue("12");
    let change = |runs, until: Option<&str>, at_ms| review_flow(&id, runs, until, at_ms);
    let mut log = vec![
        Event::ProjectAdded {
            project: id.project.clone(),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: None,
            repo: None,
        },
        Event::IssueFlowsEnabled,
        group(&["m1"], 2),
        folder("f1"),
        Event::Held,
        sync("12", "m1", 1, &[]),
        change(true, Some("plan-review"), 1),
        Event::Resumed,
    ];
    let (mut w, _) = World::replay(&log);
    let machine = MachineId::new("morpork");
    w.slots.insert(
        machine.clone(),
        crate::machine::Limits {
            sessions: Some(1),
            ..Default::default()
        },
    );
    let state = |world: &World| {
        let view = View::new(world, &Default::default());
        let followed = crate::follow::Snapshot::of(&view, 1);
        assert_eq!(followed.view(), view);
        view.issues
            .into_iter()
            .find(|row| row.id == id.to_string())
            .unwrap()
    };
    assert_eq!(state(&w).workflow_stop_state, StopState::Going);
    assert_eq!(
        serde_json::to_value(state(&w)).unwrap()["workflow_stop_state"],
        "going"
    );
    let plan = Event::PlanWritten {
        issue: id.clone(),
        plan: Plan {
            functions: vec!["light_lamp".into()],
            ..Default::default()
        },
    };
    let first = w.apply(&plan);
    log.push(plan);
    assert_eq!(
        first,
        [Effect::ComparePlan {
            issue: id.clone(),
            revision: 1
        }]
    );
    assert!(
        crate::view::issue_view(&w, &w.issues[&id])
            .waits
            .iter()
            .any(|wait| wait.words == "plans are being compared")
    );
    assert_eq!(
        w.missing().start,
        [Effect::ComparePlan {
            issue: id.clone(),
            revision: 1
        }]
    );
    let compared = Event::PlanCompared {
        issue: id.clone(),
        revision: 1,
    };
    let first = w.apply(&compared);
    log.push(compared);
    assert_eq!(
        first
            .iter()
            .filter(|e| matches!(
                e,
                Effect::StartAgent {
                    role: Role::Reviewer,
                    ..
                }
            ))
            .count(),
        1
    );
    let mut parallel = w.clone();
    let changed = change(true, None, 2);
    assert!(matches!(
        parallel.apply(&changed).as_slice(),
        [Effect::StartAgent {
            role: Role::Reviewer,
            ..
        }]
    ));
    assert_eq!(parallel.issues[&id].active_reviews().count(), 2);
    assert!(parallel.apply(&changed).is_empty());
    parallel.apply(&change(true, Some("parallel"), 3));
    assert_eq!(
        parallel.next_unstarted_seat(&id, &[]).unwrap().0,
        "parallel"
    );
    assert!(matches!(
        parallel.missing().start.as_slice(),
        [Effect::StartAgent {
            role: Role::Reviewer,
            ..
        }]
    ));
    assert_eq!(state(&parallel).workflow_stop_state, StopState::Past);
    assert_eq!(
        serde_json::to_value(state(&parallel)).unwrap()["workflow_stop_state"],
        "past"
    );
    let mut client = w.clone();
    let step = crate::steps::start_step(
        &client,
        None,
        &crate::steps::tests::start(&id, "implement", "quirm", false),
    )
    .unwrap();
    client.apply(&Event::StepStarted { step });
    assert_eq!(state(&client).workflow_stop_state, StopState::Past);
    assert!(!client.issue_flow(&id).control.allows("merge"));
    let vote = |world: &World, stage: &str, verdict| review_vote(&id, world, stage, verdict);
    let block = vote(
        &w,
        "plan-review",
        Verdict::Block {
            points: vec!["Include the second lamp".into()],
        },
    );
    let mut manual = w.clone();
    manual.apply(&change(false, Some("plan-review"), 2));
    let effects = manual.apply(&block);
    assert!(
        !effects
            .iter()
            .any(|e| matches!(e, Effect::StartAgent { .. } | Effect::RequestFix { .. }))
    );
    assert!(manual.missing().start.is_empty());
    assert!(state(&manual).waits.iter().any(|w| w.words == "paused"));
    let mut manual = World::from_loaded(manual.objects(), Default::default());
    assert_eq!(
        manual.apply(&change(true, Some("plan-review"), 3)),
        [refiner("12")]
    );
    assert_eq!(manual.issues[&id].stage, Stage::Refining);
    w.apply(&block);
    log.push(block);
    assert_eq!(w.issues[&id].stage, Stage::Refining);
    assert_eq!(state(&w).workflow_stop_state, StopState::Going);
    w.apply(&planned("12"));
    log.push(planned("12"));
    let approve = vote(&w, "plan-review", Verdict::Approve);
    let effects = w.apply(&approve);
    assert!(w.events(None, &named(&w, &id, "implement")).is_err());
    log.push(approve);
    assert!(
        !effects
            .iter()
            .any(|e| matches!(e, Effect::Prepare { .. } | Effect::StartAgent { .. }))
    );
    for world in [
        &w,
        &World::replay(&log).0,
        &World::from_loaded(w.objects(), Default::default()),
    ] {
        let row = state(world);
        let wire = serde_json::to_value(&row).unwrap();
        assert_eq!(wire["workflow_stop"], "plan-review");
        assert_eq!(wire["workflow_stop_state"], "at");
        assert!(
            wire["waits"]
                .as_array()
                .unwrap()
                .iter()
                .any(|w| w["kind"] == "workflow_stop" && w["words"] == "stopped at plan-review")
        );
        assert_eq!(row.workflow_stop.as_deref(), Some("plan-review"));
        assert_eq!(row.workflow_stop_state, StopState::At);
        assert!(
            row.waits
                .iter()
                .any(|w| w.kind == WaitKind::WorkflowStop && w.words == "stopped at plan-review"),
            "{:?}",
            row.waits
        );
        assert!(row.waits.iter().all(|w| w.kind != WaitKind::Slot));
        assert!(world.issues[&id].folder.is_none());
        assert!(
            world
                .folders
                .values()
                .all(|f| f.holder.as_ref() != Some(&id))
        );
        assert_eq!(world.slots_in_use(&machine), 0);
        assert!(world.author_room(&machine));
        assert!(
            world.missing().start.is_empty(),
            "{:?}",
            world.missing().start
        );
    }
    let mut free = w.clone();
    free.apply(&change(true, None, 2));
    let approval = vote(&free, "parallel", Verdict::Approve);
    let finish = free.apply(&approval);
    assert_eq!(finish, [author("12", "f1")]);
    assert_eq!(state(&free).workflow_stop_state, StopState::None);
    assert!(free.apply(&change(true, None, 2)).is_empty());
    w.apply(&crate::flow::tests::saved(
        &issue("13"),
        serde_json::json!([
            {"name":"plan"},{"name":"implement","checkout":"worktree"},{"name":"merge","merge":true}
        ]),
        1,
    ));
    w.apply(&sync("13", "m1", 2, &[]));
    assert_eq!(w.apply(&planned("13")), [author("13", "f1")]);
    assert_eq!(w.folders[&FolderId::new("f1")].holder, Some(issue("13")));
    assert_eq!(
        w.pending_authors(&machine).collect::<Vec<_>>(),
        [&issue("13")]
    );
    assert!(!w.author_room(&machine));
    for (version, name, until, expected) in [
        (2, "unresolved", Some("gone"), StopState::None),
        (3, "cleared", None, StopState::None),
        (4, "outside", Some("plan"), StopState::Past),
        (5, "at", Some("plan-review"), StopState::At),
    ] {
        w.apply(&change(false, until, version));
        let row = state(&w);
        assert_eq!(row.workflow_stop_state, expected, "{name}");
        assert_eq!(w.workflows[&id].until.as_deref(), until);
        if expected == StopState::None {
            assert!(
                row.waits.iter().any(|w| w.words == "paused"),
                "{name} {:?}",
                row.waits
            );
        } else {
            assert!(row.waits.iter().any(|w| w.kind == WaitKind::WorkflowStop));
            assert!(!row.waits.iter().any(|w| w.kind == WaitKind::WorkflowManual));
        }
    }
    let release = change(true, None, 6);
    assert_eq!(
        w.apply(&release)
            .iter()
            .filter(|e| matches!(
                e,
                Effect::StartAgent {
                    role: Role::Reviewer,
                    ..
                }
            ))
            .count(),
        1
    );
    assert_eq!(w.issues[&id].active_review().unwrap().stage, "parallel");
    assert!(w.apply(&release).is_empty());
}

fn start_at_stop() {
    let id = issue("12");
    let (mut w, _) = World::replay(&stopped_after_plan());
    let stop = |w: &World| w.stop_state(&w.issues[&id], &w.issue_flow(&id));
    assert_eq!(stop(&w), crate::view::StopState::At);
    let saved = w.workflows[&id].clone();
    assert!(w.issues[&id].folder.is_none());
    let click = named(&w, &id, "implement");
    let events = w.events(None, &click).unwrap();
    assert_eq!(events.len(), 1);
    let prep = w.apply(&events[0]);
    assert_eq!(
        prep,
        [Effect::Prepare {
            folder: FolderId::new("f1"),
            issue: id.clone()
        }]
    );
    assert_eq!(w.start_machine(&prep[0]), Some(MachineId::new("morpork")));
    assert!(w.events(None, &click).is_err());
    assert!(w.events(None, &named(&w, &id, "implement")).is_err());
    for cancellation in [
        Event::Moved {
            issue: id.clone(),
            stage: Stage::New,
        },
        {
            let mut close = sync("12", "m1", 1, &[]);
            if let Event::IssueSynced { closed, .. } = &mut close {
                *closed = true;
            }
            close
        },
    ] {
        let mut gone = w.clone();
        gone.apply(&cancellation);
        assert!(gone.issues[&id].selection.start.is_none());
        assert!(!gone.apply(&prepared_watch()).contains(&author("12", "f1")));
    }
    let launch = w.apply(&prepared_watch());
    assert_eq!(launch, [author("12", "f1")]);
    assert_eq!(w.start_machine(&launch[0]), Some(MachineId::new("morpork")));
    w.apply(&started("carrot", Role::Author, "12"));
    assert_eq!(stop(&w), crate::view::StopState::Past);
    assert!(w.issues[&id].selection.start.is_none());
    let mut quit = w.clone();
    quit.apply(&ended("carrot"));
    assert!(!quit.missing().start.contains(&author("12", "f1")));
    let again = named(&quit, &id, "implement");
    let request = quit.events(None, &again).unwrap();
    assert_eq!(quit.apply(&request[0]), [author("12", "f1")]);
    assert!(
        quit.versioned_events(None, &again)
            .unwrap_err()
            .current
            .is_some()
    );
    let mut later = quit.clone();
    later.issues.get_mut(&id).unwrap().round += 1;
    assert!(!later.apply(&prepared_watch()).contains(&author("12", "f1")));
    assert!(later.issues[&id].selection.start.is_none());
    let ready = Event::PullRequestReady {
        issue: id.clone(),
        pull: Some("57".into()),
        pulls: Default::default(),
        replies: vec![],
        tests: None,
    };
    for e in w.apply(&ready).into_iter().chain(w.missing().start) {
        assert!(!matches!(
            e,
            Effect::StartReview { .. } | Effect::StartAgent { .. }
        ));
    }
    assert_eq!(w.workflows[&id], saved);
    assert!(!w.issue_flow(&id).control.allows("review"));
}

fn start_waiting_plan() {
    for plan in ["plan", "survey"] {
        let id = issue("12");
        let stages = if plan == "plan" {
            serde_json::Value::Null
        } else {
            serde_json::json!([
                {"name":plan},{"name":"plan-review","reviewers":["vimes"],"on_revise":plan},
                {"name":"implement","checkout":"worktree"},{"name":"merge","merge":true}
            ])
        };
        let mut log = vec![Event::IssueFlowsEnabled, group(&["m1"], 2), Event::Held];
        for key in ["12", "13"] {
            let Event::WorkflowSet { mut workflow } =
                crate::flow::tests::saved(&issue(key), stages.clone(), 1)
            else {
                unreachable!()
            };
            workflow.runs = false;
            log.extend([sync(key, "m1", 1, &[]), Event::WorkflowSet { workflow }]);
        }
        log.push(Event::Resumed);
        let (mut w, actions) = World::replay(&log);
        assert!(actions.is_empty() && w.missing().start.is_empty(), "{plan}");
        let mut full = w.clone();
        full.groups
            .get_mut(&GroupId::new("watch"))
            .unwrap()
            .refining_at_once = 0;
        assert!(
            full.events(None, &named(&full, &id, plan))
                .unwrap_err()
                .contains("refiner slot")
        );
        let request = w.events(None, &named(&w, &id, plan)).unwrap();
        assert_eq!(w.apply(&request[0]), [refiner("12")], "{plan}");
        assert_eq!(w.issues[&id].selection.get(plan).unwrap().round, 1);
        assert_eq!(w.issues[&issue("13")].stage, Stage::New);
        w.apply(&started("carrot", Role::Refiner, "12"));
        assert!(
            !w.apply(&planned("12"))
                .iter()
                .any(|e| matches!(e, Effect::StartAgent { .. }))
        );
        assert!(!w.workflows[&id].runs);
        assert!(w.issues[&id].selection.deferred.is_some(), "{plan}");
        assert!(
            !w.missing()
                .start
                .iter()
                .any(|e| matches!(e, Effect::StartAgent { .. }))
        );
    }
}

pub(crate) fn waiting_fix(in_review: bool) -> World {
    let mut w = pull_57_ready();
    let id = issue("1");
    if in_review {
        w.issues
            .get_mut(&id)
            .unwrap()
            .revised_from
            .insert(id.project.clone(), "beef".into());
    }
    let Event::WorkflowSet { mut workflow } =
        crate::flow::tests::saved(&id, serde_json::Value::Null, 1)
    else {
        unreachable!()
    };
    workflow.runs = false;
    w.apply(&Event::WorkflowSet { workflow });
    assert!(
        !w.apply(&failure("lamps"))
            .iter()
            .any(|e| matches!(e, Effect::RequestFix { .. }))
    );
    w
}

pub(crate) fn failure(check: &str) -> Event {
    Event::ChecksFinished {
        issue: issue("1"),
        passed: false,
        failing: vec![check.into()],
        on_main: vec![],
    }
}

fn start_one_fix() {
    let id = issue("1");
    let mut w = waiting_fix(true);
    let click = |w: &World| {
        w.events(None, &named(w, &id, "implement"))
            .unwrap()
            .remove(0)
    };
    let first = click(&w);
    assert!(matches!(
        w.apply(&first).as_slice(),
        [Effect::RequestFix { .. }]
    ));
    assert!(w.issues[&id].fixing_in_review());
    let old = Event::Told {
        issue: id.clone(),
        upto: w.applied,
    };
    let before = named(&w, &id, "implement");
    assert!(w.events(None, &before).is_err());
    assert!(
        !w.apply(&failure("bells"))
            .iter()
            .any(|e| matches!(e, Effect::RequestFix { .. }))
    );
    assert!(w.issues[&id].selection.start.is_none());
    assert!(
        w.versioned_events(None, &before)
            .unwrap_err()
            .current
            .is_some()
    );
    assert!(
        !w.missing()
            .start
            .iter()
            .any(|e| matches!(e, Effect::RequestFix { .. }))
    );
    let next = click(&w);
    assert!(
        matches!(w.apply(&next).as_slice(),[Effect::RequestFix{points,..}] if points[0].contains("bells"))
    );
    w.apply(&old);
    assert!(!w.issues[&id].told && w.issues[&id].selection.start.is_some());
    w.apply(&Event::Told {
        issue: id.clone(),
        upto: w.applied,
    });
    assert!(w.issues[&id].told && w.issues[&id].selection.start.is_none());
    assert!(w.events(None, &named(&w, &id, "implement")).is_err());
    let w = World::from_loaded(w.objects(), Default::default());
    assert!(
        !w.missing()
            .start
            .iter()
            .any(|e| matches!(e, Effect::RequestFix { .. }))
    );
}

pub(crate) fn seat_ack(w: &World, id: &IssueId, name: &str, seat: Option<&str>) -> [Event; 2] {
    let r = w.issues[id].review_request().unwrap();
    [
        started(name, r.role.unwrap(), &id.key),
        Event::AgentStage {
            location: None,
            agent: AgentId::new(name),
            stage: r.stage.clone(),
            execution: r.execution,
            seat: seat.map(str::to_owned),
        },
    ]
}
