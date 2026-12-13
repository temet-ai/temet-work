//! A person's refine (`temet-work refine`): the issue's title, the person's
//! checks kept apart from the plan, and a send that hands the issue to a
//! refiner at once, at each stage it may be sent from.

use super::*;
use crate::model::{AgentState, Check};

fn refine(title: Option<&str>, checks: Option<&[(&str, &str)]>, send: bool) -> Command {
    Command::Refine {
        issue: issue("1"),
        title: title.map(Into::into),
        checks: checks.map(|list| list.iter().map(|(d, p)| Check::new(*d, *p)).collect()),
        send,
    }
}

/// Runs a person's `command` and applies what it becomes, returning the effects.
fn run(w: &mut World, command: &Command) -> Vec<Effect> {
    let events = w.events(None, command).expect("accepted");
    events.iter().flat_map(|e| w.apply(e)).collect()
}

/// The reply the daemon gives a person's `command`, after applying it.
fn replied(w: &mut World, command: &Command) -> String {
    let before = w.clone();
    run(w, command);
    crate::text::refined(&before, w, &issue("1"))
}

fn refused(w: &World, command: &Command) -> String {
    w.events(None, command).expect_err("refused")
}

fn dusk() -> Vec<Check> {
    vec![Check::new("the gate shuts at dusk", "the dusk test")]
}

fn plan_with(done_when: &str) -> Event {
    Event::PlanWritten {
        issue: issue("1"),
        plan: Plan {
            checks: vec![Check {
                state: Some(crate::model::CheckState::Waiting),
                ..Check::new(done_when, "a test")
            }],
            ..Plan::default()
        },
    }
}

fn stop(agent: &str) -> Effect {
    Effect::StopAgent {
        agent: AgentId::new(agent),
    }
}

fn release(folder: &str) -> Effect {
    Effect::ReleaseFolder {
        folder: FolderId::new(folder),
    }
}

/// The task of the refiner a send starts on issue 1, which must be `agent`,
/// after it is recorded as started.
fn start_refiner(w: &mut World, agent: &str) -> String {
    let launch = w
        .launch(&GroupId::new("watch"), Role::Refiner, &issue("1"), None)
        .expect("launch");
    assert_eq!(launch.agent, AgentId::new(agent));
    w.apply(&started(agent, Role::Refiner, "1"));
    launch.brief.task
}

/// A world where issue 1 is new, and its group refines one issue at a time and
/// already refines issue 2.
fn new_with_the_slot_taken() -> World {
    let mut w = World::default();
    for event in [
        group(&["m1"], 1),
        folder("f1"),
        sync("2", "m1", 1, &[]),
        sync("1", "m1", 2, &[]),
    ] {
        w.apply(&event);
    }
    assert_eq!(stage(&w, "2"), Stage::Refining);
    assert_eq!(stage(&w, "1"), Stage::New, "the slot is taken");
    w
}

#[test]
fn an_issue_from_outside_stays_new_until_a_person_sends_it_to_a_refiner() {
    let mut outside = sync("1", "m1", 1, &[]);
    if let Event::IssueSynced { from_outside, .. } = &mut outside {
        *from_outside = true;
    }
    let (mut w, effects) =
        World::replay(&[outside.clone(), sync("2", "m1", 2, &[]), group(&[], 2)]);
    assert_eq!(effects, [refiner("2")]);
    assert_eq!(stage(&w, "2"), Stage::Refining);
    assert_eq!(stage(&w, "1"), Stage::New);
    assert_eq!(w.issues[&issue("1")].group, None);

    let mut changed = w.clone();
    assert_eq!(changed.apply(&sync("1", "m1", 1, &[])), [refiner("1")]);

    assert_eq!(run(&mut w, &refine(None, None, true)), [refiner("1")]);
    assert_eq!(stage(&w, "1"), Stage::Refining);
    assert_eq!(w.issues[&issue("1")].group, Some(GroupId::new("watch")));
    assert_eq!(w.waits(&w.issues[&issue("1")]), None);
    assert!(w.apply(&outside).is_empty());
    assert_eq!(stage(&w, "1"), Stage::Refining);
}

#[test]
fn a_persons_refine_is_one_clean_event_kept_apart_from_the_plan_and_refused_when_empty_or_from_an_agent()
 {
    let mut w = new_with_the_slot_taken();
    let command = refine(
        Some("The gate shuts at dusk"),
        Some(&[("the gate shuts at dusk", "the dusk test")]),
        true,
    );
    let events = w.events(None, &command).expect("accepted");
    assert_eq!(
        events,
        vec![Event::Refined {
            issue: issue("1"),
            title: Some("The gate shuts at dusk".into()),
            checks: Some(dusk()),
            send: true,
        }]
    );
    let mut log = vec![
        group(&["m1"], 1),
        folder("f1"),
        sync("2", "m1", 1, &[]),
        sync("1", "m1", 2, &[]),
    ];
    log.extend(events.iter().cloned());
    for e in &events {
        w.apply(e);
    }
    let (replayed, _) = World::replay(&log);
    assert_eq!(replayed, w);
    let i = &w.issues[&issue("1")];
    assert_eq!(i.title, "The gate shuts at dusk");
    assert_eq!(i.person_checks, dusk());

    let mut w = World::replay(&[group(&["m1"], 1), sync("1", "m1", 1, &[])]).0;
    w.apply(&started("refiner-1", Role::Refiner, "1"));
    run(
        &mut w,
        &refine(
            None,
            Some(&[("the gate shuts at dusk", "the dusk test")]),
            false,
        ),
    );
    assert_eq!(w.issues[&issue("1")].person_checks, dusk());

    w.apply(&plan_with("the gate shuts"));
    let i = &w.issues[&issue("1")];
    assert_eq!(i.person_checks, dusk());
    assert_eq!(i.plan.as_ref().map(|p| p.checks.len()), Some(1));

    run(&mut w, &refine(Some("A gate at dusk"), None, false));
    assert_eq!(w.issues[&issue("1")].person_checks, dusk());

    run(
        &mut w,
        &refine(
            None,
            Some(&[("the lamp is lit", ""), ("the bell rings", "")]),
            false,
        ),
    );
    assert_eq!(
        w.issues[&issue("1")].person_checks,
        vec![
            Check::new("the lamp is lit", ""),
            Check::new("the bell rings", "")
        ]
    );
    run(&mut w, &refine(None, Some(&[]), false));
    assert_eq!(w.issues[&issue("1")].person_checks, vec![]);
    assert_eq!(
        stage(&w, "1"),
        Stage::Ready,
        "a save without send moves nothing"
    );

    let mut w = World::replay(&[group(&["m1"], 1), sync("1", "m1", 1, &[])]).0;
    let messy = refine(
        Some("  The gate\r\n\tshuts \u{1b}at  dusk "),
        Some(&[("the gate\u{7} shuts\r\nat dusk", "the dusk\u{0} test")]),
        false,
    );
    let Ok(events) = w.events(None, &messy) else {
        panic!("refused");
    };
    assert_eq!(
        events,
        vec![Event::Refined {
            issue: issue("1"),
            title: Some("The gate shuts at dusk".into()),
            checks: Some(vec![Check::new("the gate shuts\nat dusk", "the dusk test")]),
            send: false,
        }]
    );
    for e in &events {
        w.apply(e);
    }

    assert_eq!(
        w.events(None, &refine(Some(" The gate shuts at dusk"), None, false)),
        Ok(vec![])
    );
    assert_eq!(
        w.events(
            None,
            &refine(
                Some("The gate shuts at dusk"),
                Some(&[("the lamp is lit", "")]),
                false
            )
        ),
        Ok(vec![Event::Refined {
            issue: issue("1"),
            title: None,
            checks: Some(vec![Check::new("the lamp is lit", "")]),
            send: false,
        }])
    );

    assert!(refused(&w, &refine(Some(" \n "), None, false)).contains("a title cannot be empty"));
    let why = refused(
        &w,
        &refine(None, Some(&[("ok", ""), (" \u{1b} ", "a test")]), false),
    );
    assert!(why.contains("check 2 has none"), "{why}");
    assert!(
        refused(
            &w,
            &Command::Refine {
                issue: issue("9"),
                title: Some("x".into()),
                checks: None,
                send: false,
            }
        )
        .contains("there is no issue ankh#9")
    );

    let mut w = World::replay(&[group(&["m1"], 1), sync("1", "m1", 1, &[])]).0;
    w.apply(&started("refiner-1", Role::Refiner, "1"));
    let why = w
        .events(
            Some(&AgentId::new("refiner-1")),
            &refine(Some("A gate"), None, false),
        )
        .expect_err("refused");
    assert!(
        why.starts_with("refine is a person's: refiner-1 is an agent"),
        "{why}"
    );
}

#[test]
fn a_send_before_work_starts_a_refiner_with_the_checks_and_plan_stops_a_running_one_and_counts_starts_again()
 {
    let mut w = new_with_the_slot_taken();
    let effects = run(
        &mut w,
        &refine(
            None,
            Some(&[("the gate shuts at dusk", "the dusk test")]),
            true,
        ),
    );
    assert_eq!(effects, vec![refiner("1")]);
    assert_eq!(stage(&w, "1"), Stage::Refining);
    assert_eq!(w.issues[&issue("1")].group, Some(GroupId::new("watch")));
    assert_eq!(
        stage(&w, "2"),
        Stage::Refining,
        "the other keeps its refiner"
    );
    let task = start_refiner(&mut w, "refiner-1");
    assert!(
        task.contains(
            "The person's checks, each a point your plan must hold:\n\
             - the gate shuts at dusk (shown by: the dusk test)\n"
        ),
        "{task}"
    );
    assert!(!task.contains("It was refined before"), "{task}");

    let mut w = new_with_the_slot_taken();
    w.apply(&sync("3", "m9", 3, &[]));
    let why = refused(
        &w,
        &Command::Refine {
            issue: issue("3"),
            title: None,
            checks: None,
            send: true,
        },
    );
    assert!(why.starts_with("no group's scope covers ankh#3"), "{why}");

    w.apply(&Event::Held);
    let why = refused(&w, &refine(Some("A gate"), None, true));
    assert!(why.contains("while the daemon is held"), "{why}");
    assert!(
        why.contains("temet-work resume") && why.contains("save without send"),
        "{why}"
    );
    run(&mut w, &refine(Some("A gate"), None, false));
    assert_eq!(w.issues[&issue("1")].title, "A gate");
    assert_eq!(stage(&w, "1"), Stage::New);

    let mut w = World::replay(&[group(&["m1"], 1), sync("1", "m1", 1, &[])]).0;
    w.apply(&started("refiner-1", Role::Refiner, "1"));
    w.apply(&plan_with("the gate shuts"));
    w.apply(&ended("refiner-1"));
    assert_eq!(stage(&w, "1"), Stage::Ready, "no folder, so no author");
    let effects = run(
        &mut w,
        &refine(None, Some(&[("the lamp is lit at dusk", "")]), true),
    );
    assert_eq!(effects, vec![refiner("1")]);
    let i = &w.issues[&issue("1")];
    assert_eq!(i.stage, Stage::Refining);
    assert_eq!(
        i.plan.as_ref().map(|p| p.checks[0].done_when.as_str()),
        Some("the gate shuts"),
        "the old plan stays until the new one replaces it"
    );
    let task = start_refiner(&mut w, "refiner-2");
    assert!(
        task.contains(
            "It was refined before. The plan yours replaces had these checks:\n\
             - the gate shuts (shown by: a test)\n"
        ),
        "{task}"
    );
    assert!(
        task.contains(
            "The person's checks, each a point your plan must hold:\n- the lamp is lit at dusk\n"
        ),
        "{task}"
    );
    w.apply(&plan_with("the lamp is lit"));
    let i = &w.issues[&issue("1")];
    assert_eq!(i.stage, Stage::Ready);
    assert_eq!(
        i.plan.as_ref().map(|p| p.checks[0].done_when.as_str()),
        Some("the lamp is lit")
    );
    assert_eq!(
        i.person_checks,
        vec![Check::new("the lamp is lit at dusk", "")]
    );

    let mut w = World::replay(&[group(&["m1"], 1), sync("1", "m1", 1, &[])]).0;
    w.apply(&started("refiner-1", Role::Refiner, "1"));
    let effects = run(
        &mut w,
        &refine(None, Some(&[("the lamp is lit", "")]), true),
    );
    assert_eq!(effects, vec![stop("refiner-1"), refiner("1")]);
    let task = start_refiner(&mut w, "refiner-2");
    assert!(task.contains("- the lamp is lit\n"), "{task}");

    let plan = Command::Plan {
        issue: issue("1"),
        plan: Plan {
            checks: vec![Check::new("the gate shuts", "a test")],
            ..Plan::default()
        },
    };
    let why = w
        .events(Some(&AgentId::new("refiner-1")), &plan)
        .expect_err("refused");
    assert!(
        why.contains("a person sent ankh#1 to a refiner after refiner-1 started"),
        "{why}"
    );
    let old = &w.agents[&AgentId::new("refiner-1")];
    assert!(!w.waiting_on(old), "not reminded");
    assert_eq!(
        w.missing(),
        Missing {
            start: vec![stop("refiner-1")],
            ..Missing::default()
        }
    );

    w.apply(&ended("refiner-1"));
    assert!(!w.agents[&AgentId::new("refiner-1")].ended_waited_on);
    assert_eq!(w.missing(), Missing::default());
    assert!(w.events(Some(&AgentId::new("refiner-2")), &plan).is_ok());

    let mut w = World::replay(&[group(&["m1"], 1), sync("1", "m1", 1, &[])]).0;
    for n in 1..=3 {
        let agent = format!("refiner-{n}");
        w.apply(&started(&agent, Role::Refiner, "1"));
        w.apply(&ended(&agent));
    }
    assert_eq!(w.missing().start, vec![], "three refiners ended: given up");
    assert_eq!(run(&mut w, &refine(None, None, true)), vec![refiner("1")]);
    w.apply(&started("refiner-4", Role::Refiner, "1"));
    w.apply(&ended("refiner-4"));
    assert_eq!(
        w.missing().start,
        vec![refiner("1")],
        "one end since the send"
    );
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

/// Group `id` over ankh's milestone m1, doing only `does`, refining one issue
/// at a time.
fn doing(id: &str, does: &[Step]) -> Event {
    Event::GroupCreated {
        group: GroupId::new(id),
        name: format!("The {id}"),
        projects: vec![ProjectId::new("ankh")],
        areas: Vec::new(),
        milestones: vec![MilestoneId::new("m1")],
        refining_at_once: 1,
        model: None,
        queue_low: None,
        investigate_every: None,
        does: Some(does.to_vec()),
        agents: Default::default(),
    }
}

/// A group that authors, reviews and arbitrates, and refines nothing.
const BUILD: &[Step] = &[Step::Author, Step::Review, Step::Arbitrate];

/// Issue 1, planned by the group `planning`, then held by the build group
/// `watch`: author-1 works in f1, pull request 57 is ready and reviewer-1 is
/// started.
fn held_by_a_build_group() -> World {
    let (mut w, _) = World::replay(&[
        doing("planning", &[Step::Refine]),
        doing("watch", BUILD),
        folder("f1"),
        sync("1", "m1", 1, &[]),
    ]);
    assert_eq!(w.issues[&issue("1")].group, Some(GroupId::new("planning")));
    assert_eq!(w.apply(&plan_with("the gate shuts")), [author("1", "f1")]);
    w.apply(&started("author-1", Role::Author, "1"));
    let ready = Command::Ready {
        issue: issue("1"),
        pull: Some("57".into()),
        pulls: Default::default(),
        replies: Vec::new(),
    };
    let events = w
        .events(Some(&AgentId::new("author-1")), &ready)
        .expect("ready");
    apply_all(&mut w, &events);
    w.apply(&started("reviewer-1", Role::Reviewer, "1"));
    let i = &w.issues[&issue("1")];
    assert_eq!(
        (i.stage, i.group.clone()),
        (Stage::InReview { round: 1 }, Some(GroupId::new("watch")))
    );
    w
}

#[test]
fn a_send_goes_to_the_group_that_refines_its_issue_or_is_refused_with_its_waiting_line() {
    let mut w = held_by_a_build_group();
    let effects = run(&mut w, &refine(None, None, true));
    assert!(
        effects.contains(&Effect::StartAgent {
            group: GroupId::new("planning"),
            role: Role::Refiner,
            issue: issue("1"),
            folder: None,
        }),
        "{effects:?}"
    );
    let i = &w.issues[&issue("1")];
    assert_eq!(
        (i.stage, i.group.clone()),
        (Stage::Refining, Some(GroupId::new("planning")))
    );
    apply_all(&mut w, &[ended("author-1"), ended("reviewer-1")]);
    assert_eq!(w.apply(&plan_with("the lamp is lit")), [author("1", "f1")]);
    assert_eq!(w.issues[&issue("1")].group, Some(GroupId::new("watch")));

    let mut w = held_by_a_build_group();
    w.apply(&Event::GroupRemoved {
        group: GroupId::new("planning"),
    });
    assert!(!w.groups.contains_key(&GroupId::new("planning")));
    let why = refused(&w, &refine(Some("A gate"), None, true));
    assert_eq!(
        why,
        "ankh#1 is not sent to a refiner: no group refines ankh's m1 issues, so none would plan it"
    );
    let mut refining = w.issues[&issue("1")].clone();
    refining.stage = Stage::Refining;
    assert!(
        why.contains(&w.waits(&refining).expect("it would wait")),
        "{why}"
    );
    let before = w.clone();
    let effects = w.apply(&Event::Refined {
        issue: issue("1"),
        title: None,
        checks: None,
        send: true,
    });
    assert_eq!(effects, []);
    assert_eq!(w.issues, before.issues);
    run(&mut w, &refine(Some("A gate"), None, false));
    assert_eq!(w.issues[&issue("1")].title, "A gate");

    let mut w = World::replay(&[
        doing("assay", &[Step::Investigate]),
        doing("watch", &[Step::Refine]),
        sync("2", "m1", 1, &[]),
        sync("1", "m1", 2, &[]),
    ])
    .0;
    assert_eq!(stage(&w, "1"), Stage::New);
    assert_eq!(run(&mut w, &refine(None, None, true)), [refiner("1")]);
    assert_eq!(w.issues[&issue("1")].group, Some(GroupId::new("watch")));

    let mut w = World::replay(&[
        doing("assay", &[Step::Investigate]),
        doing("watch", BUILD),
        sync("1", "m1", 1, &[]),
    ])
    .0;
    assert_eq!(
        refused(&w, &refine(None, None, true)),
        "ankh#1 is not sent to a refiner: no group refines ankh's m1 issues, so none would plan it"
    );
    assert_eq!(
        w.apply(&Event::Refined {
            issue: issue("1"),
            title: None,
            checks: None,
            send: true,
        }),
        []
    );
    let i = &w.issues[&issue("1")];
    assert_eq!((i.stage, i.group.clone()), (Stage::New, None));
}
