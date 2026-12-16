//! A person's refine (`temet-work refine`): the issue's title, the person's
//! checks kept apart from the plan, and a send that hands the issue to a
//! refiner at once, at each stage it may be sent from.

pub(crate) use temet_work_command::fixture::world_refine::{
    plan_with, refine, refused, run, start_refiner, stop,
};

use super::*;
use crate::model::AgentState;

/// The reply the daemon gives a person's `command`, after applying it.
fn replied(w: &mut World, command: &Command) -> String {
    let before = w.clone();
    run(w, command);
    crate::text::refined(&before, w, &issue("1"))
}

fn release(folder: &str) -> Effect {
    Effect::ReleaseFolder {
        folder: FolderId::new(folder),
    }
}

/// Issue 1 in folder f1 with author-1, its pull request 57 ready and reviewer-1
/// started, then taken on to `to`: in review, being fixed after a block, or
/// with arbiter-1 after three blocks.
fn reviewed_to(to: Stage) -> World {
    let mut w = working_on_one();
    w.apply(&plan_with("the gate shuts"));
    w.apply(&started("author-1", Role::Author, "1"));
    let ready = |w: &mut World, pull: Option<&str>| {
        let command = Command::Ready {
            issue: issue("1"),
            pull: pull.map(Into::into),
            pulls: Default::default(),
            replies: Vec::new(),
        };
        let events = w
            .events(Some(&AgentId::new("author-1")), &command)
            .expect("ready");
        apply_all(w, &events);
    };
    let block = |w: &mut World, round: u8| {
        w.apply(&Event::ReviewFinished {
            size: None,
            opened: None,
            took_ms: None,
            issue: issue("1"),
            round,
            verdict: Verdict::Block {
                points: vec![format!("round {round} wants a lamp")],
            },
            failed: Some(vec![]),
            open: Some(vec![]),
        });
    };
    ready(&mut w, Some("57"));
    w.apply(&started("reviewer-1", Role::Reviewer, "1"));
    match to {
        Stage::InReview { .. } => {}
        Stage::Fixing { .. } => block(&mut w, 1),
        _ => {
            for round in 1..=3 {
                block(&mut w, round);
                if round < 3 {
                    w.apply(&Event::PullRequestReady {
                        issue: issue("1"),
                        pull: None,
                        pulls: Default::default(),
                        replies: vec!["a lamp is added".into()],
                        tests: None,
                    });
                }
            }
            w.apply(&started("arbiter-1", Role::Arbiter, "1"));
        }
    }
    assert_eq!(stage(&w, "1"), to);
    w
}

/// Sends issue 1 back from `w`, where author-1 holds f1 and pull request 57 is
/// open, and checks what a send does at any stage an author works in.
fn sent_back(mut w: World, running: &[&str]) {
    let reply = replied(
        &mut w,
        &refine(None, Some(&[("the lamp is lit", "")]), true),
    );
    let i = &w.issues[&issue("1")];
    assert_eq!(i.stage, Stage::Refining);
    assert!(i.pulls.is_empty(), "the pull request is dropped");
    assert!(i.reviews.is_empty() && i.round == 0, "and the rounds");
    assert!(i.fix.is_empty() && !i.review_ok && i.checks_ok.is_none() && !i.review_waived);
    assert_eq!(i.folder, None, "its folder is taken from it");
    assert_eq!(w.folders[&FolderId::new("f1")].holder, None);
    let names: Vec<String> = running.iter().map(ToString::to_string).collect();
    assert_eq!(
        reply,
        format!(
            "ankh#1: it has 1 person's check; it is refining, and a refiner starts with a new \
             brief; {} stopped; pull request ankh #57 is left open on the code host and dropped \
             from the record; close it there if no longer wanted",
            match names.as_slice() {
                [one] => format!("{one} is"),
                [rest @ .., last] => format!("{} and {last} are", rest.join(", ")),
                [] => unreachable!(),
            }
        )
    );
    for agent in running {
        assert!(
            !w.waiting_on(&w.agents[&AgentId::new(*agent)]),
            "{agent} waited on"
        );
    }
    let refiner_task = start_refiner(&mut w, "refiner-1");
    assert!(
        refiner_task.contains("- the lamp is lit\n"),
        "{refiner_task}"
    );
    w.apply(&plan_with("the lamp is lit"));
    assert_eq!(stage(&w, "1"), Stage::Ready, "f1 waits for author-1 to end");
    for agent in running.iter().filter(|a| **a != "author-1") {
        w.apply(&ended(agent));
    }
    assert_eq!(stage(&w, "1"), Stage::Ready);
    let effects = w.apply(&ended("author-1"));
    assert_eq!(
        effects,
        vec![author("1", "f1")],
        "a new author once author-1 has ended"
    );
    for agent in running {
        let a = &w.agents[&AgentId::new(*agent)];
        assert!(
            a.state == AgentState::Ended && !a.ended_waited_on,
            "{agent} counted"
        );
    }
    w.apply(&started("author-2", Role::Author, "1"));
    let command = Command::Ready {
        issue: issue("1"),
        pull: Some("58".into()),
        pulls: Default::default(),
        replies: Vec::new(),
    };
    let events = w
        .events(Some(&AgentId::new("author-2")), &command)
        .expect("ready");
    apply_all(&mut w, &events);
    assert_eq!(stage(&w, "1"), Stage::InReview { round: 1 });
}

#[test]
fn a_send_during_work_stops_its_agents_and_drops_its_pull_request_until_a_merge_has_begun() {
    let mut w = working_on_one();
    w.apply(&started("author-1", Role::Author, "1"));
    w.issues
        .get_mut(&issue("1"))
        .expect("issue")
        .pulls
        .insert(ProjectId::new("ankh"), "57".into());
    let effects = w
        .events(None, &refine(None, None, true))
        .expect("accepted")
        .iter()
        .flat_map(|e| w.clone().apply(e))
        .collect::<Vec<_>>();
    assert_eq!(effects, vec![stop("author-1"), release("f1"), refiner("1")]);
    sent_back(w, &["author-1"]);

    sent_back(
        reviewed_to(Stage::InReview { round: 1 }),
        &["author-1", "reviewer-1"],
    );

    let w = reviewed_to(Stage::Fixing { round: 1 });
    assert_eq!(w.issues[&issue("1")].reviews.len(), 1);
    sent_back(w, &["author-1", "reviewer-1"]);

    let w = reviewed_to(Stage::Arbitration { round: 3 });
    assert_eq!(w.issues[&issue("1")].reviews.len(), 3);
    sent_back(w, &["arbiter-1", "author-1", "reviewer-1"]);

    let mut w = reviewed_to(Stage::InReview { round: 1 });
    w.apply(&Event::ReviewFinished {
        size: None,
        opened: None,
        took_ms: None,
        issue: issue("1"),
        round: 1,
        verdict: Verdict::Approve,
        failed: Some(vec![]),
        open: Some(vec![]),
    });
    w.apply(&Event::ChecksFinished {
        issue: issue("1"),
        passed: true,
        failing: vec![],
        on_main: Vec::new(),
    });
    let next = [Event::Merged {
        snapshot: None,
        commit: None,
        issue: issue("1"),
        repo: None,
    }];
    for (n, why_word) in ["merging", "done"].iter().enumerate() {
        let why = refused(&w, &refine(Some("A gate"), None, true));
        if *why_word == "done" {
            assert!(
                why.contains("a done issue is worked again by reopening it"),
                "{why}"
            );
        } else {
            assert!(
                why.contains(why_word) && why.ends_with("a merge is not undone"),
                "{why}"
            );
        }
        let mut saved = w.clone();
        let title = format!("A gate {n}");
        run(
            &mut saved,
            &refine(Some(&title), Some(&[("the lamp is lit", "")]), false),
        );
        assert_eq!(
            saved.issues[&issue("1")].title,
            title,
            "saved at {why_word}"
        );
        assert_eq!(saved.issues[&issue("1")].stage, w.issues[&issue("1")].stage);
        if let Some(event) = next.get(n) {
            w.apply(event);
        }
    }

    let mut fixing = reviewed_to(Stage::Fixing { round: 1 });
    fixing
        .issues
        .get_mut(&issue("1"))
        .expect("issue")
        .merged
        .insert(ProjectId::new("ankh"));
    let why = refused(&fixing, &refine(None, None, true));
    assert!(why.contains("has its pull request in ankh merged"), "{why}");
}
