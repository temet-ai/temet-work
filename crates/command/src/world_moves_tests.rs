//! Moving through an effective flow and replaying previous moves.

pub(crate) use crate::fixture::world_moves::{
    Logged, agent, approved, arbitration, assert_loaded, author_of, block, ci_passed, done, ended,
    fixing, gld, group, guild_half_merged, in_review, merging, move_to, named, pid, plan, plan_of,
    pull_ready, ready, refiner_of, refining, started, starts_on, stop, synced, twelve, watch,
    watch_project, working,
};

use super::*;
use crate::command::Command;
use crate::event::{Event, Verdict};
use crate::ids::FolderId;
use crate::model::{CheckState, Role, Stage};
use crate::settings::{Scope, Value};
use crate::view::StageWord;

fn release(folder: &str) -> Effect {
    Effect::ReleaseFolder {
        folder: FolderId::new(folder),
    }
}

/// What a move of watch#12 back to new must leave: no group, plan, folder,
/// agent or change; each of `running` stopped and each of `held` released; and
/// a fresh refiner once watch#13's plan frees the refining slot.
fn moves_back_to_new(case: &str, mut l: Logged, running: &[&str], held: &[&str]) {
    let effects = l.person(&move_to(twelve(), StageWord::New));
    let i = &l.w.issues[&twelve()];
    assert_eq!(
        (i.stage, &i.group, &i.plan),
        (Stage::New, &None, &None),
        "{case}"
    );
    let stops: Vec<&Effect> = effects
        .iter()
        .filter(|e| matches!(e, Effect::StopAgent { .. }))
        .collect();
    assert_eq!(stops.len(), running.len(), "{case}: {effects:?}");
    for a in running {
        assert!(effects.contains(&stop(a)), "{case}, {a}: {effects:?}");
    }
    for f in held {
        assert!(effects.contains(&release(f)), "{case}, {f}: {effects:?}");
    }
    assert!(
        l.w.folders
            .values()
            .all(|f| f.holder.as_ref() != Some(&twelve())),
        "{case}"
    );
    assert_eq!((&i.folder, i.other_folders.len()), (&None, 0), "{case}");
    assert!(
        i.pulls.is_empty() && i.branches.is_empty() && i.closed.is_empty(),
        "{case}"
    );
    assert!(i.fix.is_empty(), "{case}");
    assert_eq!(
        (i.round, i.review_ok, i.checks_ok, i.review_waived, i.told),
        (0, false, None, false, false),
        "{case}"
    );
    assert!(!starts_on(&effects, &twelve()), "{case}: {effects:?}");
    let effects = l.apply(plan_of(watch("13")));
    assert!(
        effects.contains(&refiner_of(twelve())),
        "{case}: {effects:?}"
    );
    assert_eq!(l.w.issues[&twelve()].stage, Stage::Refining, "{case}");
    let fresh =
        l.w.launch(&group(), Role::Refiner, &twelve(), None)
            .expect("a refiner's launch")
            .agent;
    assert!(!running.contains(&fresh.0.as_str()), "{case}: {fresh}");
    assert!(l.w.running(&twelve(), Role::Refiner).is_none(), "{case}");
    l.replayed();
}

#[test]
fn every_stage_with_a_plan_moves_back_to_new_and_refining_waits_for_a_slot() {
    let mut l = refining();
    let effects = l.person(&move_to(twelve(), StageWord::New));
    assert!(effects.contains(&refiner_of(watch("13"))), "{effects:?}");
    assert!(effects.contains(&stop("refiner-1")), "{effects:?}");
    assert!(!starts_on(&effects, &twelve()), "{effects:?}");
    assert_eq!(l.w.issues[&twelve()].stage, Stage::New);
    let effects = l.apply(plan_of(watch("13")));
    assert!(effects.contains(&refiner_of(twelve())), "{effects:?}");
    l.replayed();
    let cases: [(&str, Logged, &[&str], &[&str]); 5] = [
        ("ready", ready(), &[], &[]),
        ("working", working(&["w1"]), &["author-1"], &["w1"]),
        (
            "in review",
            in_review(),
            &["author-1", "reviewer-1"],
            &["w1"],
        ),
        ("fixing", fixing(), &["author-1", "reviewer-1"], &["w1"]),
        (
            "with the arbiter",
            arbitration(),
            &["author-1", "reviewer-1", "arbiter-1"],
            &["w1"],
        ),
    ];
    for (case, l, running, held) in cases {
        moves_back_to_new(case, l, running, held);
    }
}

/// What a move of watch#12 back to ready must leave: its plan and group, each
/// check waiting, round 0 and no change; each of `running` stopped, folder w1
/// released, and a fresh author placed there once author-1 has ended.
fn moves_back_to_ready(case: &str, mut l: Logged, running: &[&str]) {
    let effects = l.person(&move_to(twelve(), StageWord::Ready));
    let i = &l.w.issues[&twelve()];
    assert_eq!(
        (i.stage, &i.group),
        (Stage::Ready, &Some(group())),
        "{case}"
    );
    let checks = &i.plan.as_ref().expect("the plan is kept").checks;
    assert_eq!(checks.len(), 1, "{case}");
    assert!(
        checks.iter().all(|c| c.state == Some(CheckState::Waiting)),
        "{case}"
    );
    for a in running {
        assert!(effects.contains(&stop(a)), "{case}, {a}: {effects:?}");
    }
    assert!(effects.contains(&release("w1")), "{case}: {effects:?}");
    assert_eq!(l.w.folders[&FolderId::new("w1")].holder, None, "{case}");
    assert_eq!(i.folder, None, "{case}");
    assert!(
        i.pulls.is_empty() && i.branches.is_empty() && i.closed.is_empty(),
        "{case}"
    );
    assert!(i.fix.is_empty(), "{case}");
    assert_eq!(
        (i.round, i.review_ok, i.checks_ok, i.review_waived),
        (0, false, None, false),
        "{case}"
    );
    assert!(!starts_on(&effects, &twelve()), "{case}: {effects:?}");
    assert!(l.w.missing().start.contains(&stop("author-1")), "{case}");
    let effects = l.apply(ended("author-1"));
    assert!(
        effects.contains(&author_of(twelve(), "w1")),
        "{case}: {effects:?}"
    );
    assert!(!l.w.agents[&agent("author-1")].ended_waited_on, "{case}");
    let fresh =
        l.w.launch(
            &group(),
            Role::Author,
            &twelve(),
            Some(&FolderId::new("w1")),
        )
        .expect("an author's launch")
        .agent;
    assert!(!running.contains(&fresh.0.as_str()), "{case}: {fresh}");
    l.replayed();
}

#[test]
fn every_stage_with_an_author_moves_back_to_ready_and_a_new_author_starts_once_the_old_one_has_ended()
 {
    let cases: [(&str, Logged, &[&str]); 4] = [
        ("working", working(&["w1"]), &["author-1"]),
        ("in review", in_review(), &["author-1", "reviewer-1"]),
        ("fixing", fixing(), &["author-1", "reviewer-1"]),
        (
            "with the arbiter",
            arbitration(),
            &["author-1", "reviewer-1", "arbiter-1"],
        ),
    ];
    for (case, l, running) in cases {
        moves_back_to_ready(case, l, running);
    }
    let mut l = working(&["w1"]);
    let effects = l.person(&move_to(twelve(), StageWord::Ready));
    assert!(!starts_on(&effects, &twelve()), "{effects:?}");
    assert!(!starts_on(&l.apply(synced(watch("14"), 9)), &twelve()));
    assert!(!starts_on(&l.w.missing().start, &twelve()));
    assert_eq!(l.w.issues[&twelve()].stage, Stage::Ready);
    assert_eq!(l.apply(ended("author-1")), [author_of(twelve(), "w1")]);
}

#[test]
fn world_moves_tests_refusals_leave_every_execution_unchanged() {
    let mut issued = merging();
    let attempt = crate::model::MergeAttempt {
        execution: 0,
        serial: 7,
        repo: pid("watch"),
        number: "57".into(),
        head: "cafe".into(),
    };
    issued.apply(Event::MergeIssued {
        issue: twelve(),
        attempt: attempt.clone(),
    });
    let mut stale = attempt;
    stale.serial += 1;
    issued.apply(Event::MergeSettled {
        issue: twelve(),
        attempt: stale,
    });
    let mut wrong = named("merge");
    if let Command::Move { guard, .. } = &mut wrong {
        guard.force = false;
        guard.expect = Some(crate::version::Version::Revision(999));
    }
    for (l, command, why) in [
        (working(&["w1"]), named("implement"), "already"),
        (refining(), named("plan"), "already"),
        (in_review(), named("review"), "already"),
        (merging(), named("merge"), "already"),
        (ready(), named("ready"), "already"),
        (working(&["w1"]), named("unknown"), "no stage"),
        (working(&["w1"]), wrong, "changed"),
        (done(), named("plan"), "is done"),
        (issued, named("plan"), "merge in flight"),
        (
            guild_half_merged(),
            move_to(gld(), StageWord::New),
            "cannot undo a merge",
        ),
    ] {
        let before = l.w.clone();
        let refused = l.refused(None, &command);
        assert!(refused.contains(why), "{command:?}: {refused}");
        assert_eq!(before, l.w);
        l.replayed();
    }
}

#[test]
fn an_unknown_issue_is_refused_and_an_agent_may_not_move_an_issue() {
    let l = working(&["w1"]);
    assert_eq!(
        l.refused(None, &move_to(watch("99"), StageWord::New)),
        "there is no issue watch#99"
    );
    let why = l.refused(Some("author-1"), &move_to(twelve(), StageWord::Ready));
    assert!(
        why.starts_with("move is a person's: author-1 is an agent"),
        "{why}"
    );
}

#[test]
fn world_moves_tests_a_return_keeps_the_other_review_and_its_results() {
    let mut l = watch_project(&["w1"]);
    l.apply_all([
        Event::IssueFlowsEnabled,
        Event::Held,
        synced(twelve(), 1),
        crate::flow::tests::saved(
            &twelve(),
            serde_json::json!([
                {"name":"plan"}, {"name":"build","checkout":"worktree"},
                {"name":"inspect","after":["build"],"reviewers":["angua"]},
                {"name":"read","after":["build"],"reviewers":["carrot"]},
                {"name":"land","after":["inspect","read"],"merge":true}
            ]),
            1,
        ),
        Event::Resumed,
        plan_of(twelve()),
        pull_ready(&[("watch", "57")], &[]),
        ci_passed(),
        started("reviewer-1", Role::Reviewer, twelve(), None),
        started("reviewer-2", Role::Reviewer, twelve(), None),
    ]);
    let i = &l.w.issues[&twelve()];
    let other = i.review_for(Some("read")).unwrap().clone();
    let generation = i.review_for(Some("inspect")).unwrap().generation;
    let vote = approved("inspect", generation, "angua");
    l.apply(vote.clone());
    let history = l.w.issues[&twelve()].reviews.clone();
    let effects = l.person(&named("inspect"));
    assert!(!effects.contains(&stop("reviewer-2")) && !effects.contains(&release("w1")));
    assert!(!l.w.before_move(&l.w.agents[&agent("reviewer-2")]));
    assert!(l.apply(vote).is_empty());
    let i = &l.w.issues[&twelve()];
    assert_eq!(i.pulls[&pid("watch")], "57");
    assert_eq!(i.review_for(Some("read")), Some(&other));
    assert_eq!(i.reviews, history);
    assert_eq!(i.flow.as_ref().unwrap().stage_rounds["inspect"], 2);
    assert_loaded(&l);
}

#[test]
fn a_move_keeps_decisions_and_settings_is_logged_replays_alike_and_starts_nothing_while_held() {
    decisions_and_settings_stay_after_a_move();
    the_move_is_in_the_log_and_a_replay_gives_the_same_world();
    a_move_is_taken_while_held_and_starts_nothing_until_resumed();
}

#[test]
fn an_agent_started_before_a_move_is_refused_and_stopped_again_and_uses_no_start() {
    an_old_refiner_whose_stop_fails_is_asked_again_while_a_fresh_one_refines();
    an_old_agent_that_ends_after_the_move_uses_no_start();
    an_old_author_is_refused_and_stopped_again_while_a_new_one_works_in_another_folder();
    an_old_reviewer_hears_no_round_and_an_old_arbiter_no_dispute();
}

fn decisions_and_settings_stay_after_a_move() {
    let mut l = working(&["w1"]);
    l.run(
        "author-1",
        &Command::Choose {
            issue: twelve(),
            question: "Which field carries the tower?".into(),
            options: vec!["a header".into(), "the body".into()],
            took: "a header".into(),
            why: "the clacks read headers".into(),
            cost: Some("low".into()),
        },
    );
    l.apply(Event::SettingSet {
        scope: Scope::Task(twelve()),
        role: None,
        key: "starts".into(),
        value: Value::Number(5),
        by: "person".into(),
    });
    let decisions = l.w.decisions.clone();
    l.person(&move_to(twelve(), StageWord::New));
    let i = &l.w.issues[&twelve()];
    assert_eq!(i.stage, Stage::New);
    assert!(i.fix.is_empty(), "its fix points go: {:?}", i.fix);
    assert_eq!(l.w.decisions, decisions);
    assert_eq!(l.w.setting_number(&twelve(), None, "starts"), 5);
    l.replayed();
}

fn an_old_refiner_whose_stop_fails_is_asked_again_while_a_fresh_one_refines() {
    let mut l = watch_project(&["w1"]);
    l.apply(synced(twelve(), 5));
    l.apply(started("refiner-1", Role::Refiner, twelve(), None));
    let effects = l.person(&move_to(twelve(), StageWord::New));
    assert!(effects.contains(&stop("refiner-1")), "{effects:?}");
    assert!(effects.contains(&refiner_of(twelve())), "{effects:?}");
    assert_eq!(l.w.issues[&twelve()].stage, Stage::Refining);
    let missing = l.w.missing();
    assert!(missing.start.contains(&stop("refiner-1")), "{missing:?}");
    assert!(missing.start.contains(&refiner_of(twelve())), "{missing:?}");
    l.apply(started("refiner-2", Role::Refiner, twelve(), None));
    assert_eq!(l.w.missing().start, [stop("refiner-1")]);
    assert_eq!(l.replayed().missing().start, [stop("refiner-1")]);
    assert_eq!(
        l.w.running(&twelve(), Role::Refiner).map(|a| a.id.clone()),
        Some(agent("refiner-2"))
    );
    let old = &l.w.agents[&agent("refiner-1")];
    assert!(!l.w.waiting_on(old), "it is not reminded");
    assert!(l.w.waiting_on(&l.w.agents[&agent("refiner-2")]));
    let planned = Command::Plan {
        issue: twelve(),
        plan: plan(),
    };
    let why = l.refused(Some("refiner-1"), &planned);
    assert!(
        why.contains("a person moved watch#12 to plan after refiner-1 started")
            && why.contains("refiner-2 is working on it now"),
        "{why}"
    );
    let chose = Command::Choose {
        issue: twelve(),
        question: "Which tower?".into(),
        options: vec!["Hub".into(), "Genua".into()],
        took: "Hub".into(),
        why: "it is nearer".into(),
        cost: Some("low".into()),
    };
    let why = l.refused(Some("refiner-1"), &chose);
    assert!(why.contains("a person moved watch#12 to plan"), "{why}");
    let set = Command::Set {
        guard: crate::version::Guard::FORCE,
        target: crate::settings::Target::Issue(twelve()),
        role: None,
        key: "model".into(),
        value: "opus".into(),
    };
    let why = l.refused(Some("refiner-1"), &set);
    assert!(why.contains("a person moved watch#12 to plan"), "{why}");
    l.run(
        "refiner-2",
        &Command::Note {
            issue: twelve(),
            id: "0193a1b2-7c3d-4e4f-8a5b-000000000123".into(),
            kind: "result".into(),
            text: "Name the tower in the header".into(),
            replaces: None,
            step: None,
        },
    );
    l.run("refiner-2", &planned);
    let review = l.w.issues[&twelve()].active_review().unwrap();
    assert_eq!(review.stage, "plan-review");
    let generation = review.generation;
    for seat in ["plan-architect", "plan-specialist"] {
        l.apply(approved("plan-review", generation, seat));
    }
    assert_eq!(l.w.issues[&twelve()].stage, Stage::Working);
}

fn an_old_author_is_refused_and_stopped_again_while_a_new_one_works_in_another_folder() {
    let mut l = working(&["w1", "w2"]);
    let effects = l.person(&move_to(twelve(), StageWord::Ready));
    assert!(effects.contains(&stop("author-1")), "{effects:?}");
    assert!(effects.contains(&release("w1")), "{effects:?}");
    assert!(effects.contains(&author_of(twelve(), "w2")), "{effects:?}");
    l.apply(started("author-2", Role::Author, twelve(), Some("w2")));
    assert_eq!(l.w.folders[&FolderId::new("w1")].holder, None);
    let ready = Command::Ready {
        issue: twelve(),
        pull: Some("58".into()),
        pulls: Default::default(),
        replies: vec![],
    };
    let why = l.refused(Some("author-1"), &ready);
    assert!(
        why.contains("a person moved watch#12 to implement after author-1 started")
            && why.contains("author-2 is working on it now"),
        "{why}"
    );
    for w in [&l.w, &l.replayed()] {
        let start = w.missing().start;
        assert!(start.contains(&stop("author-1")), "{start:?}");
        assert!(!starts_on(&start, &twelve()), "{start:?}");
        assert_eq!(
            w.running(&twelve(), Role::Author).map(|a| a.id.clone()),
            Some(agent("author-2"))
        );
    }
    l.run("author-2", &ready);
    assert_eq!(l.w.issues[&twelve()].stage, Stage::InReview { round: 1 });
}

fn an_old_reviewer_hears_no_round_and_an_old_arbiter_no_dispute() {
    let mut l = arbitration();
    l.person(&move_to(twelve(), StageWord::Ready));
    l.apply(ended("author-1"));
    l.apply(started("author-2", Role::Author, twelve(), Some("w1")));
    l.apply(pull_ready(&[("watch", "61")], &[]));
    let effects = l.apply(ci_passed());
    assert!(effects.contains(&Effect::StartReview {
        issue: twelve(),
        round: 1
    }));
    assert!(l.w.running(&twelve(), Role::Reviewer).is_none());
    let review = Command::Review {
        issue: twelve(),
        verdict: Verdict::Approve,
        failed: vec![],
        open: vec![],
    };
    let why = l.refused(Some("reviewer-1"), &review);
    assert!(
        why.contains("a person moved watch#12 to implement"),
        "{why}"
    );
    l.apply(started("reviewer-2", Role::Reviewer, twelve(), None));
    let rev = l.w.issues[&twelve()].active_review().unwrap().clone();
    let effects = l.apply_all(rev.seats.iter().map(|seat| Event::SeatReviewRecorded {
        issue: twelve(),
        stage: rev.stage.clone(),
        generation: rev.generation,
        round: rev.round,
        seat: seat.clone(),
        agent: Some(agent("reviewer-2")),
        verdict: block("no tower"),
        failed: vec![1],
        open: vec![],
        dispute: true,
        report: None,
    }));
    let arbiter = Effect::StartAgent {
        group: group(),
        role: Role::Arbiter,
        issue: twelve(),
        folder: None,
    };
    assert!(effects.contains(&arbiter), "{effects:?}");
    let rule = Command::Rule {
        issue: twelve(),
        approve: true,
        reason: "good enough".into(),
        question: None,
    };
    let why = l.refused(Some("arbiter-1"), &rule);
    assert!(
        why.contains("a person moved watch#12 to implement"),
        "{why}"
    );
    let start = l.w.missing().start;
    for old in ["reviewer-1", "arbiter-1"] {
        assert!(start.contains(&stop(old)), "{old}: {start:?}");
    }
}

fn an_old_agent_that_ends_after_the_move_uses_no_start() {
    let mut l = watch_project(&["w1"]);
    l.apply(Event::SettingSet {
        scope: Scope::Project(pid("watch")),
        role: None,
        key: "starts".into(),
        value: Value::Number(1),
        by: "person".into(),
    });
    l.apply(synced(twelve(), 5));
    l.apply(started("refiner-1", Role::Refiner, twelve(), None));
    l.person(&move_to(twelve(), StageWord::New));
    assert_eq!(l.w.issues[&twelve()].stage, Stage::Refining);
    l.apply(ended("refiner-1"));
    assert!(!l.w.agents[&agent("refiner-1")].ended_waited_on);
    let missing = l.w.missing();
    assert_eq!(missing.start, [refiner_of(twelve())]);
    assert!(missing.given_up.is_empty(), "{missing:?}");
}

fn a_move_is_taken_while_held_and_starts_nothing_until_resumed() {
    let mut l = working(&["w1", "w2"]);
    l.apply(Event::Held);
    let effects = l.person(&move_to(twelve(), StageWord::Ready));
    assert!(effects.contains(&stop("author-1")), "{effects:?}");
    assert!(effects.contains(&release("w1")), "{effects:?}");
    assert!(!starts_on(&effects, &twelve()), "{effects:?}");
    assert_eq!(l.w.issues[&twelve()].stage, Stage::Ready);
    let start = l.w.missing().start;
    assert!(start.contains(&stop("author-1")), "{start:?}");
    assert!(!starts_on(&start, &twelve()), "{start:?}");
    let effects = l.apply(Event::Resumed);
    assert!(effects.contains(&author_of(twelve(), "w2")), "{effects:?}");
}

fn the_move_is_in_the_log_and_a_replay_gives_the_same_world() {
    let mut l = in_review();
    l.person(&move_to(twelve(), StageWord::New));
    assert!(matches!(l.log.last(),Some(Event::StageMoved{change,..}) if change.target=="plan"));
    let mut legacy = in_review();
    let before = legacy.w.issues[&twelve()].clone();
    for stage in ["Deploying", "Verifying"] {
        let event = serde_json::from_value(serde_json::json!({
            "Moved": {"issue": twelve(), "stage": stage}
        }))
        .unwrap();
        assert!(legacy.apply(event).is_empty(), "{stage}");
        assert_eq!(legacy.w.issues[&twelve()], before, "{stage}");
    }
    legacy.apply(Event::Moved {
        issue: twelve(),
        stage: Stage::New,
    });
    assert!(legacy.replayed().issues[&twelve()].moved.is_some());
    let w = l.replayed();
    assert_eq!(w.issues[&twelve()].stage, Stage::New);
    assert!(w.issues[&twelve()].move_serial().is_some());
    let timed: Vec<(u64, &Event)> = (1_000..).zip(&l.log).collect();
    let (at, _) = World::default().replay_at(timed.iter().copied());
    let mut live = World::default();
    for (ms, e) in &timed {
        live.apply_at(*ms, e);
    }
    assert_eq!(at, live);
}

#[path = "objects_tests.rs"]
mod objects;

#[path = "claims_tests.rs"]
mod claims;
