//! Moving through an effective flow and replaying previous moves.

pub(crate) use temet_work_command::fixture::world_moves::{
    Logged, approved, ci_passed, gld, guild_in_review, named, plan_of, pull_ready, refiner_of,
    stop, watch_project,
};
pub use temet_work_command::fixture::world_moves::{
    arbitration, assert_loaded, done, ended, fixing, group, guild_half_merged, in_review, merging,
    move_to, ready, refining, started, synced, twelve, working,
};

use crate::command::Commands as _;

use super::*;
use crate::event::Event;
use crate::ids::IssueId;
use crate::model::{Role, Stage};
use crate::view::{StageWord, View};

#[test]
fn world_moves_tests_the_view_lists_exactly_the_moves_the_command_takes() {
    let mut renamed = working(&["w1"]);
    renamed.apply(super::tests::flow_with_loop_words(
        twelve().project,
        "flow:ready",
    ));
    let mut renamed_review = in_review();
    renamed_review.apply(super::tests::flow_with_loop_words(
        twelve().project,
        "flow:ready",
    ));
    let mut custom = watch_project(&[]);
    custom.apply_all([
        Event::IssueFlowsEnabled,
        Event::Held,
        synced(twelve(), 1),
        crate::flow::tests::saved(
            &twelve(),
            serde_json::json!([
                {"name":"design"}, {"name":"build","checkout":"worktree"},
                {"name":"inspect","reviewers":["angua"]}, {"name":"land","merge":true}
            ]),
            1,
        ),
    ]);
    let author = vec!["plan", "plan-review", "review", "merge"];
    let review = vec!["plan", "plan-review", "implement", "merge"];
    let candidates = [
        "plan",
        "plan-review",
        "implement",
        "review",
        "merge",
        "design",
        "build",
        "inspect",
        "land",
        "flow:ready",
        "flow:flow:ready",
        "flow:in_review",
        "check",
        "in_review",
        "merging",
        "working",
        "flow:plan",
        "unknown",
        "new",
        "ready",
    ];
    for (l, wanted, aliases) in [
        (
            refining(),
            vec!["plan-review", "implement", "review", "merge"],
            true,
        ),
        (ready(), author.clone(), false),
        (working(&["w1"]), author.clone(), true),
        (fixing(), author, true),
        (in_review(), review.clone(), true),
        (arbitration(), review, true),
        (
            merging(),
            vec!["plan", "plan-review", "implement", "review"],
            true,
        ),
        (done(), vec![], false),
        (renamed, vec!["flow:ready", "check", "flow:in_review"], true),
        (
            renamed_review,
            vec!["flow:ready", "flow:flow:ready", "flow:in_review"],
            true,
        ),
        (custom, vec!["build", "inspect", "land"], false),
    ] {
        let w = &l.w;
        let i = &w.issues[&twelve()];
        assert_eq!(w.moves_of(i), wanted, "{:?}", i.stage);
        let view = View::new(w, &Default::default());
        let shown = view.issues.iter().find(|v| v.id == "watch#12");
        if i.stage != Stage::Done {
            let shown = shown.expect("open watch#12");
            assert_eq!(shown.moves, wanted, "{:?}", i.stage);
            let lanes: Vec<_> = wanted
                .iter()
                .filter_map(|&name| {
                    let lane = match name {
                        "plan" | "flow:ready" => StageWord::New,
                        "implement" | "build" | "flow:flow:ready" => StageWord::Ready,
                        "merge" | "land" | "flow:in_review" => StageWord::Merging,
                        "review" | "plan-review"
                            if wanted.contains(&"plan-review") && wanted.contains(&"review") =>
                        {
                            return None;
                        }
                        "review" | "plan-review" | "check" | "inspect" => StageWord::InReview,
                        _ => panic!("{name}"),
                    };
                    Some((lane, name))
                })
                .collect();
            assert_eq!(shown.board_moves().collect::<Vec<_>>(), lanes, "{wanted:?}");
        }
        for name in candidates {
            let accepted = match name {
                "new" => aliases || i.stage == Stage::Ready,
                "ready" => aliases || i.stage == Stage::New,
                _ => wanted.contains(&name),
            };
            let result = w.events(None, &named(name));
            assert_eq!(
                crate::moves::may_move(w, i, name).is_ok(),
                accepted,
                "{name} for {wanted:?}"
            );
            assert_eq!(
                result.is_ok(),
                accepted,
                "{name} for {wanted:?}: {result:?}"
            );
            if accepted && !matches!(name, "new" | "ready") {
                assert!(
                    matches!(&result.unwrap()[..],[Event::StageMoved{change,..}] if change.target == name.strip_prefix("flow:").unwrap_or(name))
                );
            }
        }
    }
    assert!(
        guild_half_merged()
            .w
            .moves_of(&guild_half_merged().w.issues[&gld()])
            .is_empty()
    );
}

#[test]
fn world_moves_tests_skips_and_rounds_survive_replay_and_reload() {
    let mut l = watch_project(&["w1"]);
    l.apply_all([
        Event::IssueFlowsEnabled,
        synced(twelve(), 1),
        started("refiner-1", Role::Refiner, twelve(), None),
    ]);
    let launch =
        l.w.launch(&group(), Role::Refiner, &twelve(), None)
            .unwrap();
    let mut pre = Logged {
        w: l.w.clone(),
        log: l.log.clone(),
    };
    assert_eq!(pre.person(&named("plan-review")), [stop("refiner-1")]);
    assert_eq!(
        pre.w.issues[&twelve()].move_wait(),
        Some("waiting for a plan")
    );
    assert_loaded(&pre);
    let effects = l.person(&named("review"));
    assert_eq!(effects, [stop("refiner-1")]);
    assert!(l.w.launch_refused(&launch).is_some());
    let event = l.log.last().unwrap();
    let encoded = serde_json::to_vec(event).unwrap();
    assert_eq!(serde_json::from_slice::<Event>(&encoded).unwrap(), *event);
    let view = View::new(&l.w, &Default::default());
    let shown = &view.issues[0];
    assert_eq!(shown.stage, "review");
    let detail = crate::text::issue(&l.w, &twelve(), &Err("offline".into())).unwrap();
    assert!(detail.contains("Skipped: plan-review, round 1"), "{detail}");
    assert!(shown.stage_text.contains("waiting for a pull request"));
    for name in ["plan", "plan-review", "implement"] {
        assert_eq!(shown.skipped[name], [1]);
        assert!(
            shown
                .stages
                .iter()
                .any(|s| s.stage == name && s.state == crate::view::StageRowState::Skipped)
        );
    }
    assert_loaded(&l);
    assert!(l.apply(ci_passed()).is_empty());
    let i = &l.w.issues[&twelve()];
    assert!(i.pulls.is_empty() && !i.review_ok && i.checks_ok.is_none());
    let mut merge = Logged {
        w: l.w.clone(),
        log: l.log.clone(),
    };
    assert!(merge.person(&named("merge")).is_empty());
    let i = &merge.w.issues[&twelve()];
    assert_eq!(i.move_wait(), Some("waiting for a pull request"));
    assert!(merge.w.merge_action(i).is_none());
    assert!(crate::moves::may_move(&merge.w, i, "plan").is_ok());
    assert_loaded(&merge);
    l.apply(ended("refiner-1"));
    assert_eq!(l.person(&named("plan")), [refiner_of(twelve())]);
    let state = || l.w.issues[&twelve()].flow.as_ref().unwrap();
    assert_eq!(state().stage_rounds["plan"], 2);
    assert_eq!(state().stage_rounds["implement"], 1);
    assert!(state().completed.is_empty());
    l.apply(plan_of(twelve()));
    let f = l.w.issues[&twelve()].flow.as_ref().unwrap();
    assert_eq!(f.stage_rounds["plan-review"], 2);
    let generation = f.review.as_ref().unwrap().generation;
    for seat in ["plan-architect", "plan-specialist"] {
        l.apply(approved("plan-review", generation, seat));
    }
    assert_eq!(
        l.w.issues[&twelve()].flow.as_ref().unwrap().stage_rounds["implement"],
        2
    );
    l.apply(pull_ready(&[("watch", "57")], &[]));
    assert_eq!(
        l.w.issues[&twelve()].flow.as_ref().unwrap().stage_rounds["review"],
        2
    );
    assert_loaded(&l);

    let mut completed = in_review();
    let previous = completed
        .w
        .steps_on(&twelve())
        .find(|s| s.stage == "implement" && !s.is_open())
        .unwrap()
        .clone();
    completed.person(&named("plan"));
    completed.person(&named("review"));
    assert_loaded(&completed);
    let replayed = completed.replayed();
    let loaded = World::from_loaded(replayed.objects(), replayed.catalog.clone());
    for w in [&replayed, &loaded] {
        assert_eq!(w.steps[&(twelve(), previous.step)], previous);
        let view = View::new(w, &Default::default());
        let shown = view.issues.iter().find(|i| i.id == "watch#12").unwrap();
        assert_eq!(shown.skipped["implement"], [2]);
        assert_eq!(shown.skipped["plan"], [2]);
        assert!(shown.stages.iter().any(|s| s.stage == "implement"
            && s.round == 2
            && s.state == crate::view::StageRowState::Skipped));
    }
}

#[test]
fn the_reply_says_the_new_stage_and_names_each_pull_request_left_open() {
    let reply = |mut l: Logged, issue: IssueId, to: StageWord| {
        let dropped = l.w.open_pulls(&issue);
        l.person(&move_to(issue.clone(), to));
        crate::text::moved(&l.w, &issue, &dropped)
    };
    assert_eq!(
        reply(working(&["w1"]), twelve(), StageWord::Ready),
        "watch#12 is at implement, round 2, waiting to start"
    );
    assert_eq!(
        reply(in_review(), twelve(), StageWord::New),
        "watch#12 is at plan, round 2, waiting to start; the move dropped its pull request 57, which is left open on the code \
         host for you to close or reuse"
    );
    assert_eq!(
        reply(guild_in_review(), gld(), StageWord::Ready),
        "guild#GLD-12 is at implement, round 2, waiting to start; the move dropped its pull requests 3 in ui and 4 in api, which \
         are left open on the code host for you to close or reuse"
    );
    let mut l = watch_project(&["w1"]);
    l.apply(synced(twelve(), 5));
    assert_eq!(
        reply(l, twelve(), StageWord::New),
        "watch#12 is at plan, round 2"
    );
}

#[path = "objects_tests.rs"]
mod objects;

#[path = "claims_tests.rs"]
mod claims;
