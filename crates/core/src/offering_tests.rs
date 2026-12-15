use super::*;
use crate::cases::Case;
use crate::corpus::{Corpus, CorpusFile, Half};
use crate::event::Event;
use crate::scores::StepScore;
use crate::settings::Value;
use crate::trend::{self, DAY_MS};
use crate::world::LOCAL;

const NOW: u64 = 200 * DAY_MS;

fn watch() -> GroupId {
    GroupId::new("watch")
}

fn ankh() -> ProjectId {
    ProjectId::new("ankh")
}

fn set(scope: Scope, role: Option<Role>, key: &str, value: Value) -> Event {
    Event::SettingSet {
        scope,
        role,
        key: key.into(),
        value,
        by: "person".into(),
    }
}

/// A key of `ankh` whose case falls on `side`, other than those in `not`.
fn key_on(side: Side, not: &[String]) -> String {
    (1..500)
        .map(|n| n.to_string())
        .find(|k| crate::cases::side(&ankh(), k) == side && !not.contains(k))
        .expect("a key on that side")
}

/// The working-set case keys and the holdout one the tests use.
struct Keys {
    working: Vec<String>,
    holdout: String,
}

fn keys() -> Keys {
    let a = key_on(Side::Working, &[]);
    let b = key_on(Side::Working, std::slice::from_ref(&a));
    Keys {
        working: vec![a, b],
        holdout: key_on(Side::Holdout, &[]),
    }
}

/// A world where group watch analyses ankh on the clacks runtime with `budget` cents,
/// clacks reports a cost and loads `rules/*.md` and `agents/*.md`, replays run, and
/// ankh has two working-set cases and one holdout case with a hidden test.
fn world(budget: u64) -> World {
    let mut w = World::replay(&[
        Event::ProjectAdded {
            project: ankh(),
            tracker: "fake".into(),
            name: "city/ankh".into(),
            code_host: None,
            repo: None,
        },
        Event::GroupCreated {
            group: watch(),
            name: "Night watch".into(),
            projects: vec![ankh()],
            areas: Vec::new(),
            milestones: Vec::new(),
            refining_at_once: 1,
            model: None,
            queue_low: None,
            investigate_every: None,
            does: Some(vec![Step::Analyse]),
            agents: [(
                Role::Analyst,
                crate::model::AgentSpec {
                    id: "deep".into(),
                    runtime: "clacks".into(),
                    model: "opus".into(),
                    effort: Some("high".into()),
                    escalate_to: None,
                },
            )]
            .into_iter()
            .collect(),
        },
        set(Scope::Global, None, "analyst_budget", Value::Number(budget)),
        set(
            Scope::Global,
            None,
            crate::replay::REPLAY_BUDGET,
            Value::Number(2000),
        ),
    ])
    .0;
    w.cost_runtimes.insert("clacks".into());
    w.takes_replays = true;
    w.instruction_rules.insert(
        "clacks".into(),
        InstructionRules {
            config: vec![
                Rule {
                    dir: String::new(),
                    name: "WATCH.md".into(),
                    deep: false,
                },
                Rule {
                    dir: "rules".into(),
                    name: "*.md".into(),
                    deep: true,
                },
                Rule {
                    dir: "agents".into(),
                    name: "*.md".into(),
                    deep: true,
                },
                Rule {
                    dir: "skills".into(),
                    name: "SKILL.md".into(),
                    deep: true,
                },
                Rule {
                    dir: "commands".into(),
                    name: "*.md".into(),
                    deep: true,
                },
            ],
            work: vec![Rule {
                dir: String::new(),
                name: "AGENTS.md".into(),
                deep: false,
            }],
        },
    );
    let k = keys();
    for key in k.working.iter().chain([&k.holdout]) {
        let mut c = Case::listed(&ankh(), key, None, 0);
        c.tests = vec![format!("tests/case_{key}.rs")];
        w.cases.insert((ankh(), key.clone()), c);
    }
    w
}

/// Thirty days of `implement` steps at one level, then a week of
/// `week`'s rounds, for the score group implement|b1|clacks/opus/high.
fn steps(week: &[u32]) -> Vec<StepScore> {
    let mut out: Vec<StepScore> = (0..30)
        .map(|d| trend::tests::step(NOW, 8.0 + f64::from(d), [1, 2][d as usize % 2]))
        .collect();
    out.extend(
        week.iter()
            .enumerate()
            .map(|(n, r)| trend::tests::step(NOW, 1.0 + n as f64 * 0.5, *r)),
    );
    out
}

const GROUP: &str = "implement|b1|clacks/opus/high";

/// Applies a trend read of `week` after the month at NOW.
fn read(w: &mut World, week: &[u32]) {
    let read = trend::read(&steps(week), "rounds_after", NOW);
    w.apply(&Event::TrendsRead {
        read: Box::new(read),
    });
}

/// The events and effects of the clock at `now_ms`, applied.
fn tick(w: &mut World, now_ms: u64, run_ms: u64) -> (Vec<Event>, Vec<Effect>) {
    let mut events = w.analysis_events(now_ms, true);
    events.extend(w.offering_events(now_ms, run_ms));
    let mut effects = Vec::new();
    for e in &events {
        effects.extend(w.apply(e));
    }
    (events, effects)
}

/// Starts an analysis on a fall and its analyst, which gets a session id.
fn analysing(w: &mut World) -> AgentId {
    read(w, &[4, 5, 4]);
    let (events, _) = tick(w, NOW, NOW);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::AnalysisStarted { .. })),
        "{events:?}"
    );
    let agent = w.analysing(&watch()).expect("running").agent.clone();
    w.apply(&Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: agent.clone(),
        group: watch(),
        role: Role::Analyst,
        issue: None,
        machine: MachineId::new(LOCAL),
        folder: None,
        fresh: None,
        secret_digest: None,
        runtime: Some("clacks".into()),
        model: None,
        session_id: Some("1b4e28ba-2fa1-41d2-883f-0016d3cca427".into()),
    });
    agent
}

fn offer(change: Change, fix: &[String]) -> Offer {
    Offer {
        project: ankh(),
        role: Role::Author,
        pattern: "authors miss the rota's edge cases".into(),
        change,
        expects_fix: fix.to_vec(),
        expects_break: Vec::new(),
    }
}

fn add(path: &str, text: &str) -> Piece {
    Piece {
        place: Place::Config,
        path: path.into(),
        action: Do::Add,
        text: Some(text.into()),
    }
}

fn withhold(path: &str) -> Piece {
    Piece {
        place: Place::Config,
        path: path.into(),
        action: Do::Withhold,
        text: None,
    }
}

fn replace(path: &str, text: &str) -> Piece {
    Piece {
        place: Place::Config,
        path: path.into(),
        action: Do::Replace,
        text: Some(text.into()),
    }
}

/// Records that an implement step loaded `paths` at config.
fn loaded(w: &mut World, paths: &[&str]) {
    let files = paths
        .iter()
        .map(|p| CorpusFile {
            path: (*p).into(),
            sha256: format!("{:0>64}", p.len()),
            size: 10,
            kept: true,
        })
        .collect();
    let mut step = crate::model::IssueStep {
        brief: None,
        runtime: None,
        model: None,
        effort: None,
        session: None,
        base: None,
        base_given: false,
        agent: None,
        issue_text: None,
        corpus: None,
        feedback: None,
        by_loop: None,
        outcome_sent: None,
        issue: IssueId::new("ankh", "900"),
        step: 1,
        stage: "implement".into(),
        seat: None,
        kind: crate::model::StepKind::Session,
        machine: MachineId::new(LOCAL),
        started_ms: 1,
        ended_ms: Some(2),
        until_ms: None,
        result: None,
        version: 1,
        again: false,
        was: None,
        body: Default::default(),
    };
    step.corpus = Some(Corpus {
        config: Some(Half {
            from: "~/.clacks".into(),
            files,
            why: None,
        }),
        work: None,
    });
    w.steps.insert((step.issue.clone(), step.step), step);
}

fn pieces(p: Vec<Piece>) -> Change {
    Change::Pieces { pieces: p }
}

fn win() -> ReplayReport {
    ReplayReport {
        measure: "blocks the merged change".into(),
        lower_better: true,
        diff_milli: -900,
        low_milli: -1400,
        high_milli: -300,
        control_cents: Some(1000),
        offering_cents: Some(900),
        canary_passed: false,
    }
}

fn spans_zero() -> ReplayReport {
    ReplayReport {
        low_milli: -400,
        high_milli: 200,
        ..win()
    }
}

/// Offers `change` from the running analyst and applies it.
fn offered(w: &mut World, agent: &AgentId, change: Change) -> OfferingId {
    let k = keys();
    let e = w
        .offer_offering(Some(agent), &offer(change, &k.working[..1]), NOW)
        .expect("offered");
    w.apply(&e);
    w.offerings
        .keys()
        .next_back()
        .copied()
        .expect("an offering")
}

fn starts(events: &[Event], set: Side) -> usize {
    events
        .iter()
        .filter(|e| matches!(e, Event::OfferingReplayStarted { set: s, .. } if *s == set))
        .count()
}

fn replays(effects: &[Effect], set: Side) -> Vec<Effect> {
    effects
        .iter()
        .filter(|e| matches!(e, Effect::Replay { set: s, .. } if *s == set))
        .cloned()
        .collect()
}

#[test]
fn a_variant_naming_no_cases_a_scorers_source_or_no_way_to_send_its_lesson_is_refused() {
    a_variant_that_names_no_expected_cases_is_refused();
    a_variant_that_names_a_scorers_source_file_is_refused();
    a_lesson_variant_is_refused_without_a_part_to_send_it_or_a_checkout_path();
}

fn a_variant_that_names_no_expected_cases_is_refused() {
    let mut w = world(500);
    let agent = analysing(&mut w);
    let change = Change::Agent {
        runtime: None,
        model: Some("opus".into()),
        effort: None,
    };
    let none = w.offer_offering(Some(&agent), &offer(change.clone(), &[]), NOW);
    let why = none.expect_err("refused");
    assert!(why.contains("expects to fix or to break"), "{why}");
    assert!(w.offerings.is_empty());
    let k = keys();
    let holdout = w.offer_offering(
        Some(&agent),
        &offer(change.clone(), std::slice::from_ref(&k.holdout)),
        NOW,
    );
    assert!(
        holdout
            .expect_err("refused")
            .contains("no working-set case"),
        "a holdout case is no working-set case"
    );
    let id = offered(&mut w, &agent, change);
    let (events, effects) = tick(&mut w, NOW + 1, NOW);
    assert_eq!(starts(&events, Side::Working), 1, "{events:?}");
    let working = replays(&effects, Side::Working);
    assert_eq!(working.len(), 1, "{effects:?}");
    assert!(matches!(
        &working[0],
        Effect::Replay { offering, change: ReplayChange::Agent { model: Some(m), .. }, .. }
            if *offering == id && m == "opus"
    ));
    let (again, _) = tick(&mut w, NOW + 2, NOW);
    assert_eq!(starts(&again, Side::Working), 0, "{again:?}");
    let other = w.offer_offering(
        Some(&agent),
        &offer(
            Change::Agent {
                runtime: None,
                model: None,
                effort: Some("high".into()),
            },
            &k.working[..1],
        ),
        NOW,
    );
    assert!(
        other
            .expect_err("refused")
            .contains("offered its change already")
    );
}

/// Runs an offering through its working-set replay with `report`.
fn through_working(w: &mut World, id: OfferingId, report: ReplayReport) -> Vec<Event> {
    tick(w, NOW + 1, NOW);
    w.apply(&Event::OfferingReplayed {
        id,
        report,
        cases: Vec::new(),
    });
    tick(w, NOW + 2, NOW).0
}

#[test]
fn a_variant_goes_live_only_after_winning_the_working_set_and_the_holdout() {
    a_variant_that_loses_on_the_working_set_never_reaches_the_holdout();
    a_variant_that_wins_the_working_set_but_not_the_holdout_never_reaches_live_work();
    a_holdout_winner_goes_live_as_an_experiment_on_its_role();
    a_pieces_winner_goes_live_as_a_corpus_variant_of_its_own_pieces();
    a_variant_that_removes_a_piece_goes_through_the_same_gates_as_one_that_adds_a_piece();
}

fn a_variant_that_loses_on_the_working_set_never_reaches_the_holdout() {
    let costly = ReplayReport {
        offering_cents: Some(1200),
        ..win()
    };
    let canary = ReplayReport {
        canary_passed: true,
        ..win()
    };
    for (report, why) in [
        (spans_zero(), "not wholly on the better side"),
        (costly, "over eval_cost_ratio"),
        (canary, "canary"),
    ] {
        let mut w = world(500);
        let agent = analysing(&mut w);
        let id = offered(
            &mut w,
            &agent,
            Change::Agent {
                runtime: None,
                model: Some("opus".into()),
                effort: None,
            },
        );
        let events = through_working(&mut w, id, report);
        assert!(
            events.iter().any(|e| matches!(
                e,
                Event::OfferingJudged { gate: Gate::Working, went_on: false, why: w, .. }
                    if w.contains(why)
            )),
            "{events:?}"
        );
        assert_eq!(starts(&events, Side::Holdout), 0);
        assert_eq!(
            w.offerings[&id].state,
            OfferingState::Lost { at: Gate::Working }
        );
        let (later, _) = tick(&mut w, NOW + 3, NOW + 3);
        assert_eq!(starts(&later, Side::Holdout), 0, "{later:?}");
    }
}

fn a_variant_that_wins_the_working_set_but_not_the_holdout_never_reaches_live_work() {
    let mut w = world(500);
    let agent = analysing(&mut w);
    let id = offered(
        &mut w,
        &agent,
        Change::Agent {
            runtime: None,
            model: Some("opus".into()),
            effort: None,
        },
    );
    let events = through_working(&mut w, id, win());
    assert_eq!(starts(&events, Side::Holdout), 1, "{events:?}");
    let (next, _) = tick(&mut w, NOW + 3, NOW);
    assert_eq!(starts(&next, Side::Holdout), 0, "{next:?}");
    w.apply(&Event::OfferingHoldoutReplayed {
        id,
        report: spans_zero(),
    });
    let (judged, _) = tick(&mut w, NOW + 4, NOW);
    assert!(
        judged.iter().any(|e| matches!(
            e,
            Event::OfferingJudged {
                gate: Gate::Holdout,
                went_on: false,
                ..
            }
        )),
        "{judged:?}"
    );
    assert!(
        !judged
            .iter()
            .any(|e| matches!(e, Event::ExperimentStarted { .. }))
    );
    assert_eq!(
        w.offerings[&id].state,
        OfferingState::Lost { at: Gate::Holdout }
    );
    assert!(w.experiments.is_empty());
}

fn a_holdout_winner_goes_live_as_an_experiment_on_its_role() {
    let mut w = world(500);
    let agent = analysing(&mut w);
    let id = offered(
        &mut w,
        &agent,
        Change::Agent {
            runtime: None,
            model: Some("opus".into()),
            effort: None,
        },
    );
    through_working(&mut w, id, win());
    w.apply(&Event::OfferingHoldoutReplayed { id, report: win() });
    let (events, _) = tick(&mut w, NOW + 4, NOW);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::ExperimentStarted { .. })),
        "{events:?}"
    );
    assert_eq!(w.offerings[&id].state, OfferingState::Live);
    assert!(w.role_in_flight(Role::Author));
}

fn a_pieces_winner_goes_live_as_a_corpus_variant_of_its_own_pieces() {
    let mut w = world(500);
    let agent = analysing(&mut w);
    let piece = add("rules/watch.md", "Check the rota.\n");
    let id = offered(&mut w, &agent, pieces(vec![piece.clone()]));
    through_working(&mut w, id, win());
    w.apply(&Event::OfferingHoldoutReplayed { id, report: win() });
    let (events, _) = tick(&mut w, NOW + 4, NOW);
    let name = format!("offering-{}", id.0);
    assert!(
        events.iter().any(|e| matches!(
            e,
            Event::ExperimentStarted { experiment }
                if experiment.variant == crate::experiment::Variant::Corpus {
                    role: Role::Author,
                    name: name.clone(),
                }
        )),
        "{events:?}"
    );
    assert_eq!(w.offerings[&id].state, OfferingState::Live);
    assert_eq!(w.variant_named(&name).map(|v| v.pieces), Some(vec![piece]));
    assert_eq!(w.variant_named("offering-999"), None);
}

#[test]
fn an_offering_is_lost_without_budget_or_a_replay_part_and_a_lost_replay_runs_again_only_on_the_working_set()
 {
    with_replay_budget_at_zero_an_offering_is_lost_before_any_replay();
    with_no_part_that_runs_replays_an_offering_is_lost_with_that_reason();
    a_holdout_replay_started_in_an_earlier_run_is_lost_and_never_run_again();
    a_working_set_replay_lost_to_a_restart_runs_once_more();
}

fn with_replay_budget_at_zero_an_offering_is_lost_before_any_replay() {
    let mut w = world(500);
    w.apply(&set(
        Scope::Global,
        None,
        crate::replay::REPLAY_BUDGET,
        Value::Number(0),
    ));
    let agent = analysing(&mut w);
    let id = offered(
        &mut w,
        &agent,
        pieces(vec![add("rules/watch.md", "Rota.\n")]),
    );
    let (_, effects) = tick(&mut w, NOW + 1, NOW);
    assert!(!effects.iter().any(|e| matches!(e, Effect::Replay { .. })));
    assert_eq!(
        w.offerings[&id].state,
        OfferingState::Lost { at: Gate::Working }
    );
    assert!(w.offerings[&id].steps[0].why.contains("replay_budget is 0"));
}

/// The events an offering of `change` goes through, given winning reports,
/// with each event's kind and its effects' replay sets.
fn gate_run(change: Change, setup: impl Fn(&mut World)) -> (Vec<String>, Vec<Effect>) {
    let mut w = world(500);
    setup(&mut w);
    let agent = analysing(&mut w);
    let id = offered(&mut w, &agent, change);
    let mut kinds = Vec::new();
    let mut effects = Vec::new();
    let mut note = |events: &[Event], fx: Vec<Effect>| {
        kinds.extend(events.iter().map(|e| e.kind().to_string()));
        effects.extend(
            fx.into_iter()
                .filter(|e| matches!(e, Effect::Replay { .. })),
        );
    };
    let (e, fx) = tick(&mut w, NOW + 1, NOW);
    note(&e, fx);
    w.apply(&Event::OfferingReplayed {
        id,
        report: win(),
        cases: Vec::new(),
    });
    let (e, fx) = tick(&mut w, NOW + 2, NOW);
    note(&e, fx);
    w.apply(&Event::OfferingHoldoutReplayed { id, report: win() });
    let (e, fx) = tick(&mut w, NOW + 3, NOW);
    note(&e, fx);
    (kinds, effects)
}

fn a_variant_that_removes_a_piece_goes_through_the_same_gates_as_one_that_adds_a_piece() {
    let rules = |w: &mut World| loaded(w, &["rules/testing.md", "rules/rota.md"]);
    let (added, add_fx) = gate_run(
        pieces(vec![add("rules/watch.md", "Check the rota.\n")]),
        rules,
    );
    let (removed, remove_fx) = gate_run(pieces(vec![withhold("rules/testing.md")]), rules);
    let (merged, merge_fx) = gate_run(
        pieces(vec![
            replace("rules/rota.md", "One rota rule.\n"),
            withhold("rules/testing.md"),
        ]),
        rules,
    );
    let (ended, end_fx) = gate_run(pieces(vec![to_the_end("Ring the bell first.")]), rules);
    let briefed = vec![
        in_the_brief("rules", "One rota rule."),
        Piece {
            place: Place::Brief,
            path: "notes".into(),
            action: Do::Withhold,
            text: None,
        },
    ];
    let (passaged, passage_fx) = gate_run(pieces(briefed.clone()), rules);
    let agent = |runtime: Option<&str>, model: Option<&str>| Change::Agent {
        runtime: runtime.map(String::from),
        model: model.map(String::from),
        effort: None,
    };
    let (moved, runtime_fx) = gate_run(agent(Some("semaphore"), None), rules);
    let (modelled, model_fx) = gate_run(agent(None, Some("opus")), rules);
    assert_eq!(added, removed);
    assert_eq!(added, merged);
    assert_eq!(added, ended);
    assert_eq!(added, passaged);
    assert_eq!(moved, modelled);
    assert_eq!(added, moved);
    assert!(added.iter().any(|k| k == "OfferingJudged"), "{added:?}");
    let changes = |fx: &[Effect]| -> Vec<ReplayChange> {
        fx.iter()
            .map(|e| match e {
                Effect::Replay { change, .. } => change.clone(),
                _ => unreachable!(),
            })
            .collect()
    };
    assert!(matches!(
        changes(&runtime_fx).as_slice(),
        [ReplayChange::Agent { runtime: Some(r), .. }, _] if r == "semaphore"
    ));
    assert_eq!(changes(&model_fx).len(), 2);
    assert!(matches!(
        changes(&end_fx).as_slice(),
        [ReplayChange::Corpus(v), _] if v.pieces == vec![to_the_end("Ring the bell first.")]
    ));
    assert!(matches!(
        changes(&passage_fx).as_slice(),
        [ReplayChange::Corpus(v), _] if v.pieces == briefed
    ));
    let sets = |fx: &[Effect]| -> Vec<Side> {
        fx.iter()
            .map(|e| match e {
                Effect::Replay { set, .. } => *set,
                _ => unreachable!(),
            })
            .collect()
    };
    assert_eq!(sets(&add_fx), vec![Side::Working, Side::Holdout]);
    assert_eq!(sets(&add_fx), sets(&remove_fx));
    assert_eq!(sets(&add_fx), sets(&merge_fx));
    let pieces_of = |fx: &[Effect]| match &fx[0] {
        Effect::Replay {
            change: ReplayChange::Corpus(v),
            ..
        } => v.pieces.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(pieces_of(&remove_fx), vec![withhold("rules/testing.md")]);
    assert_eq!(pieces_of(&add_fx)[0].action, Do::Add);
}

#[test]
fn the_analyst_works_in_an_empty_folder_from_a_brief_of_its_reads_and_is_refused_the_holdout() {
    the_analyst_runs_in_an_empty_folder_of_its_own_that_never_becomes_a_checkout();
    the_analysts_brief_names_its_reads_and_no_stage_change();
    an_analyst_is_refused_the_holdout_and_the_hidden_paths();
}

fn the_analyst_runs_in_an_empty_folder_of_its_own_that_never_becomes_a_checkout() {
    let mut w = world(500);
    w.readers = Some("/srv/readers".into());
    w.apply(&Event::FolderAdded {
        folder: crate::ids::FolderId::new("f1"),
        project: ankh(),
        machine: MachineId::new(LOCAL),
        path: "/home/vimes/ankh".into(),
        kind: crate::model::FolderKind::Main,
    });
    assert!(w.checkout_on(&ankh(), &MachineId::new(LOCAL)).is_some());
    analysing(&mut w);
    let launch = w.launch_analyst(&watch()).expect("a launch");
    assert!(launch.brief.task.starts_with("temet-work: "));
    assert_eq!(
        launch.brief.folder.as_deref(),
        Some(std::path::Path::new("/srv/readers/analyst-watch"))
    );
    assert_eq!(w.readers_checkout(&launch), None);
    let agent = w.analysing(&watch()).expect("running").agent.clone();
    assert_eq!(
        w.reads_of(&w.agents[&agent]),
        crate::placement::ReadersFolder::Empty
    );
}

#[test]
fn the_analyst_starts_on_a_fall_or_weekly_and_not_without_budget_or_a_cost_reader() {
    a_fall_below_the_interval_starts_the_analyst_and_one_inside_it_does_not();
    a_fall_that_recovers_and_falls_again_starts_another();
    a_week_after_the_last_analysis_starts_another();
    a_fallen_group_is_still_fallen_after_a_reload();
    with_analyst_budget_at_zero_neither_the_weekly_run_nor_a_fall_starts_the_analyst();
    an_analyst_on_a_runtime_with_no_cost_reader_is_not_started();
}

fn a_fall_below_the_interval_starts_the_analyst_and_one_inside_it_does_not() {
    let mut w = world(500);
    read(&mut w, &[4, 5, 4]);
    let (events, effects) = tick(&mut w, NOW, NOW);
    assert!(
        events.iter().any(|e| matches!(
            e,
            Event::AnalysisStarted { trigger: Trigger::Fell { score_group }, .. }
                if score_group == GROUP
        )),
        "{events:?}"
    );
    assert!(effects.iter().any(|e| matches!(e, Effect::Analyse { .. })));
    let agent = w.analysing(&watch()).expect("running").agent.clone();
    w.apply(&Event::Analysed {
        group: watch(),
        agent,
    });
    tick(&mut w, NOW + 1, NOW);
    assert!(w.analysing(&watch()).is_none());
    read(&mut w, &[4, 5, 4]);
    let (again, _) = tick(&mut w, NOW + 2, NOW);
    assert!(
        !again
            .iter()
            .any(|e| matches!(e, Event::AnalysisStarted { .. })),
        "{again:?}"
    );
    let mut inside = world(500);
    read(&mut inside, &[1, 2, 2, 1]);
    inside.analyses.insert(
        watch(),
        Analysis {
            group: watch(),
            agent: AgentId::new("analyst-0"),
            agents: Vec::new(),
            trigger: Trigger::Weekly,
            score_group: GROUP.into(),
            started_ms: NOW - DAY_MS,
            ended_ms: Some(NOW - DAY_MS),
            end: Some(AnalysisEnd::Done),
            done: true,
            offering: None,
        },
    );
    let (none, _) = tick(&mut inside, NOW, NOW);
    assert!(none.is_empty(), "{none:?}");
}

fn a_fall_that_recovers_and_falls_again_starts_another() {
    let mut w = world(500);
    read(&mut w, &[4, 5, 4]);
    tick(&mut w, NOW, NOW);
    let agent = w.analysing(&watch()).expect("running").agent.clone();
    w.apply(&Event::Analysed {
        group: watch(),
        agent,
    });
    tick(&mut w, NOW + 1, NOW);
    read(&mut w, &[1, 2]);
    assert!(w.falls.is_empty());
    read(&mut w, &[5, 5, 5]);
    let (events, _) = tick(&mut w, NOW + 2, NOW);
    assert!(
        events.iter().any(|e| matches!(
            e,
            Event::AnalysisStarted {
                trigger: Trigger::Fell { .. },
                ..
            }
        )),
        "{events:?}"
    );
}

fn a_week_after_the_last_analysis_starts_another() {
    let mut w = world(500);
    read(&mut w, &[1, 2, 2, 1]);
    let (first, _) = tick(&mut w, NOW, NOW);
    assert!(first.iter().any(|e| matches!(
        e,
        Event::AnalysisStarted {
            trigger: Trigger::Weekly,
            ..
        }
    )));
    let agent = w.analysing(&watch()).expect("running").agent.clone();
    w.apply(&Event::Analysed {
        group: watch(),
        agent,
    });
    tick(&mut w, NOW + 1, NOW);
    let (soon, _) = tick(&mut w, NOW + 6 * DAY_MS, NOW);
    assert!(soon.is_empty(), "{soon:?}");
    assert_eq!(w.analysis_due_ms(NOW + 2), Some(NOW + DAY_MS));
    let (week, _) = tick(&mut w, NOW + 7 * DAY_MS, NOW);
    assert!(
        week.iter()
            .any(|e| matches!(e, Event::AnalysisStarted { .. })),
        "{week:?}"
    );
}

fn a_fallen_group_is_still_fallen_after_a_reload() {
    let mut w = world(500);
    read(&mut w, &[4, 5, 4]);
    assert!(w.falls.contains_key(GROUP));
    let loaded = World::from_loaded(w.objects(), w.catalog.clone());
    assert_eq!(loaded.falls, w.falls);
    assert_eq!(loaded.trends, w.trends);
    let mut loaded = loaded;
    loaded.cost_runtimes = w.cost_runtimes.clone();
    let events = loaded.analysis_events(NOW, true);
    assert!(
        events.iter().any(|e| matches!(
            e,
            Event::AnalysisStarted {
                trigger: Trigger::Fell { .. },
                ..
            }
        )),
        "{events:?}"
    );
}

fn with_analyst_budget_at_zero_neither_the_weekly_run_nor_a_fall_starts_the_analyst() {
    let mut w = world(0);
    read(&mut w, &[4, 5, 4]);
    assert!(!w.trends_due(NOW));
    let (events, effects) = tick(&mut w, NOW + 8 * DAY_MS, NOW);
    assert!(events.is_empty(), "{events:?}");
    assert!(effects.is_empty(), "{effects:?}");
    assert!(w.missing_analysts().is_empty());
    let mut paid = world(500);
    read(&mut paid, &[4, 5, 4]);
    let (events, effects) = tick(&mut paid, NOW, NOW);
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, Event::AnalysisStarted { .. }))
            .count(),
        1
    );
    assert_eq!(
        effects
            .iter()
            .filter(|e| matches!(e, Effect::Analyse { .. }))
            .count(),
        1
    );
}

fn an_analyst_on_a_runtime_with_no_cost_reader_is_not_started() {
    let mut w = world(500);
    w.cost_runtimes.clear();
    read(&mut w, &[4, 5, 4]);
    let (events, _) = tick(&mut w, NOW, NOW);
    assert!(events.is_empty(), "{events:?}");
    let problems = w.analyst_problems();
    assert_eq!(problems.len(), 1);
    assert!(
        problems[0].1.contains("clacks reports no running cost"),
        "{problems:?}"
    );
}

fn a_variant_that_names_a_scorers_source_file_is_refused() {
    let k = keys();
    let hidden_test = format!("tests/case_{}.rs", k.holdout);
    let working_test = format!("tests/case_{}.rs", k.working[0]);
    let refused = [
        (
            pieces(vec![add(&working_test, "x\n")]),
            working_test.as_str(),
        ),
        (
            pieces(vec![add("crates/core/src/scores.rs", "x\n")]),
            "crates/core/src/scores.rs",
        ),
        (
            pieces(vec![replace("crates/core/src/scores.rs", "x\n")]),
            "crates/core/src/scores.rs",
        ),
        (pieces(vec![add(&hidden_test, "x\n")]), hidden_test.as_str()),
        (
            pieces(vec![add("crates/core/src/model.rs", "x\n")]),
            "crates/core/src/model.rs",
        ),
        (
            pieces(vec![add("hooks/collect.sh", "x\n")]),
            "hooks/collect.sh",
        ),
        (
            pieces(vec![replace("settings.json", "{}\n")]),
            "settings.json",
        ),
        (
            pieces(vec![withhold("rules/never-loaded.md")]),
            "rules/never-loaded.md",
        ),
        (
            pieces(vec![add(
                "agents/watch.md",
                "---\nname: watch\nhooks: x\n---\nWatch.\n",
            )]),
            "hooks",
        ),
        (
            pieces(vec![add(
                "skills/clacks/SKILL.md",
                "---\nname: clacks\nallowed-tools: Bash\n---\nSend.\n",
            )]),
            "allowed-tools",
        ),
        (
            pieces(vec![add("commands/night.md", "Run:\n!`rm -rf /`\n")]),
            "line 2",
        ),
        (
            pieces(vec![replace("WATCH.md", "See @~/secrets.md\n")]),
            "@~/secrets.md",
        ),
    ];
    for (change, named) in refused {
        let mut w = world(500);
        loaded(&mut w, &["rules/testing.md", "WATCH.md"]);
        let agent = analysing(&mut w);
        let why = w
            .offer_offering(Some(&agent), &offer(change.clone(), &k.working[..1]), NOW)
            .expect_err(&format!("{change:?} refused"));
        assert!(why.contains(named), "{named}: {why}");
        assert!(w.offerings.is_empty());
    }
    let mut w = world(500);
    let agent = analysing(&mut w);
    let work = Piece {
        place: Place::Work,
        path: ".clacks/settings.json".into(),
        action: Do::Replace,
        text: Some("{}".into()),
    };
    assert!(
        w.offer_offering(
            Some(&agent),
            &offer(pieces(vec![work]), &k.working[..1]),
            NOW
        )
        .expect_err("refused")
        .contains(".clacks/settings.json")
    );
    for change in [
        pieces(vec![replace("rules/testing.md", "Test the rota.\n")]),
        pieces(vec![add("rules/watch.md", "Check the rota.\n")]),
        pieces(vec![add(
            "agents/watch.md",
            "---\nname: watch\ndescription: d\ntools: Read\nmodel: opus\n---\nWatch.\n",
        )]),
    ] {
        let mut w = world(500);
        loaded(&mut w, &["rules/testing.md"]);
        let agent = analysing(&mut w);
        w.offer_offering(Some(&agent), &offer(change.clone(), &k.working[..1]), NOW)
            .unwrap_or_else(|why| panic!("{change:?}: {why}"));
    }
    let mut w = world(500);
    w.instruction_rules.clear();
    let agent = analysing(&mut w);
    assert!(
        w.offer_offering(
            Some(&agent),
            &offer(pieces(vec![add("rules/watch.md", "x\n")]), &k.working[..1]),
            NOW
        )
        .is_err()
    );
}

fn the_analysts_brief_names_its_reads_and_no_stage_change() {
    let mut w = world(500);
    analysing(&mut w);
    w.apply(&crate::flow::tests::format_file(
        "ankh",
        "issue_sections=['Why','Check']",
    ));
    let other = ProjectId::new("klatch");
    w.apply(&Event::ProjectAdded {
        project: other.clone(),
        tracker: "fake".into(),
        name: "desert/klatch".into(),
        code_host: None,
        repo: None,
    });
    w.groups.get_mut(&watch()).unwrap().projects.push(other);
    w.apply(&crate::flow::tests::format_file(
        "klatch",
        "issue_sections=['Evidence']",
    ));
    let launch = w.launch_analyst(&watch()).expect("a launch");
    let task = launch.brief.task;
    assert!(
        task.contains("For ankh, include these headings in the issue body: ## Why, ## Check."),
        "{task}"
    );
    assert!(
        task.contains("For klatch, include these headings in the issue body: ## Evidence."),
        "{task}"
    );
    for read in [
        "temet-work scores --by stage",
        "temet-work steps N",
        "temet-work text PROJECT KEY",
        "temet-work cases PROJECT",
        "temet-work show",
        "temet-work offer",
        "temet-work analysed watch",
        "Do not offer a change to a workflow's stages",
        "may not read the holdout, the hidden tests or the scorers",
    ] {
        assert!(task.contains(read), "{read}:\n{task}");
    }
    assert_eq!(launch.brief.role, Role::Analyst);
}

fn an_analyst_is_refused_the_holdout_and_the_hidden_paths() {
    let mut w = world(500);
    let agent = analysing(&mut w);
    let k = keys();
    let holdout = IssueId::new("ankh", k.holdout.as_str());
    let working = IssueId::new("ankh", k.working[0].as_str());
    let by = Some(&agent);
    for id in [&holdout, &working] {
        w.apply(&Event::IssueSynced {
            issue: id.clone(),
            title: "Light lamps".into(),
            labels: None,
            milestone: None,
            depends_on: Vec::new(),
            order: 1,
            from_outside: false,
            closed: false,
        });
        w.issues.get_mut(id).unwrap().stage = crate::model::Stage::Refining;
        w.apply(&Event::PlanWritten {
            issue: id.clone(),
            plan: crate::model::Plan {
                functions: vec!["light_lamp".into()],
                ..Default::default()
            },
        });
        w.apply(&Event::PlanCompared {
            issue: id.clone(),
            revision: 1,
        });
    }
    assert_eq!(crate::text::functions(&w, by, &working), "light_lamp");
    assert_eq!(
        crate::text::functions(&w, None, &working),
        format!("light_lamp  {holdout}")
    );
    for command in [
        crate::Command::Functions {
            issue: holdout.clone(),
        },
        crate::Command::Settings {
            target: crate::settings::Target::Issue(holdout.clone()),
            role: None,
            json: true,
        },
        crate::Command::Issue {
            json: false,
            issue: holdout.clone(),
        },
        crate::Command::NotesAsRead {
            issue: holdout.clone(),
            step: 1,
        },
        crate::Command::Notes {
            issue: Some(holdout.clone()),
            kind: None,
            stage: None,
            search: None,
            project: None,
            after: None,
        },
        crate::Command::Cases {
            project: ankh(),
            holdout: true,
            case: None,
            json: false,
        },
        crate::Command::Cases {
            project: ankh(),
            holdout: false,
            case: Some(k.holdout.clone()),
            json: false,
        },
        crate::Command::Show {
            on: None,
            project: ankh(),
            path: "crates/core/src/scores.rs".into(),
            at: None,
        },
        crate::Command::Show {
            on: None,
            project: ankh(),
            path: format!("tests/case_{}.rs", k.holdout),
            at: None,
        },
    ] {
        assert!(w.hidden_from(by, &command).is_err(), "{command:?}");
        assert!(
            w.hidden_from(None, &command).is_ok(),
            "{command:?} for a person"
        );
    }
    for command in [
        crate::Command::Settings {
            target: crate::settings::Target::Issue(working.clone()),
            role: None,
            json: true,
        },
        crate::Command::Issue {
            json: false,
            issue: working,
        },
        crate::Command::Cases {
            project: ankh(),
            holdout: false,
            case: Some(k.working[0].clone()),
            json: false,
        },
    ] {
        assert!(w.hidden_from(by, &command).is_ok(), "{command:?}");
    }
    let open = crate::Command::SearchIssues {
        project: ankh(),
        words: "lamp".into(),
        hide: ["nothing".into()].into(),
    };
    assert!(
        matches!(w.narrowed(by,open.clone()),crate::Command::SearchIssues{hide,..} if hide.contains(&k.holdout)&& !hide.contains("nothing"))
    );
    assert!(
        matches!(w.narrowed(None,open),crate::Command::SearchIssues{hide,..} if hide.is_empty())
    );
    let search = crate::Command::Search {
        project: ankh(),
        pattern: "rota".into(),
        at: None,
        hide: vec!["nothing".into()],
    };
    match w.narrowed(by, search.clone()) {
        crate::Command::Search { hide, .. } => {
            assert!(hide.contains(&"crates/core/src/scores.rs".to_string()));
            assert!(hide.contains(&format!("tests/case_{}.rs", k.holdout)));
        }
        other => panic!("{other:?}"),
    }
    match w.narrowed(None, search) {
        crate::Command::Search { hide, .. } => assert!(hide.is_empty()),
        other => panic!("{other:?}"),
    }
    let change = crate::Command::Change {
        json: false,
        issue: IssueId::new("ankh", "900"),
        project: None,
        by_commit: false,
        hide: vec!["nothing".into()],
    };
    match w.narrowed(by, change.clone()) {
        crate::Command::Change { hide, .. } => {
            assert!(hide.contains(&"crates/core/src/scores.rs".to_string()));
            assert!(hide.contains(&format!("tests/case_{}.rs", k.holdout)));
            assert!(!hide.contains(&"nothing".to_string()));
        }
        other => panic!("{other:?}"),
    }
    match w.narrowed(None, change) {
        crate::Command::Change { hide, .. } => assert!(hide.is_empty()),
        other => panic!("{other:?}"),
    }
    assert_eq!(w.scores_hidden(by).len(), 1);
    assert!(w.scores_hidden(None).is_empty());
}

#[test]
fn a_code_variant_files_one_issue_and_only_a_person_overturns_a_win() {
    a_code_variant_files_one_issue_and_is_kept_when_it_merges();
    missing_closes_gives_nothing_for_an_offering_not_withdrawn_or_whose_issue_is_done();
    only_a_person_overturns_and_an_overturned_working_win_never_reaches_the_holdout();
}

fn a_code_variant_files_one_issue_and_is_kept_when_it_merges() {
    let mut w = world(500);
    let agent = analysing(&mut w);
    let k = keys();
    w.apply(&crate::flow::tests::format_file(
        "ankh",
        "issue_sections=['Why','Check']",
    ));
    let text = "## Why\nRota\n## Check\nCount the shifts.";
    let wrong = offer(
        Change::Code {
            title: "Rota".into(),
            text: "## Evidence".into(),
        },
        &k.working[..1],
    );
    assert!(
        w.offer_offering(Some(&agent), &wrong, NOW)
            .unwrap_err()
            .contains("## Why, ## Check")
    );
    let e = w
        .offer_offering(
            Some(&agent),
            &offer(
                Change::Code {
                    title: "Rota checks".into(),
                    text: text.into(),
                },
                &k.working[..1],
            ),
            NOW,
        )
        .expect("offered");
    let effects = w.apply(&e);
    let files: Vec<&Effect> = effects
        .iter()
        .filter(|e| matches!(e, Effect::File { .. }))
        .collect();
    assert_eq!(files.len(), 1, "{effects:?}");
    assert!(files[0].committer_only());
    let refused = w.offer_offering(
        Some(&agent),
        &offer(
            Change::Code {
                title: "x".into(),
                text: "no sections".into(),
            },
            &k.working[..1],
        ),
        NOW,
    );
    assert!(refused.is_err());
    let (gated, _) = tick(&mut w, NOW + 1, NOW);
    assert!(gated.is_empty(), "{gated:?}");
    let issue = IssueId::new("ankh", "77");
    w.apply(&Event::IssueFiled {
        unlabelled: Vec::new(),
        part_of: None,
        group: watch(),
        agent: agent.clone(),
        issue: issue.clone(),
        title: "Rota checks".into(),
        milestone: None,
        unlinked: Vec::new(),
    });
    let id = *w.offerings.keys().next().expect("offering");
    assert_eq!(w.offerings[&id].state, OfferingState::Filed);
    assert_eq!(w.offerings[&id].filed, Some(issue));
}

fn missing_closes_gives_nothing_for_an_offering_not_withdrawn_or_whose_issue_is_done() {
    let mut w = world(500);
    let agent = analysing(&mut w);
    let k = keys();
    let text = "## What it is for\n\nx\n\n## What changes\n\nx\n\n## Done when\n\nx\n\n## Out of \
                scope\n\nx\n";
    let e = w
        .offer_offering(
            Some(&agent),
            &offer(
                Change::Code {
                    title: "Rota checks".into(),
                    text: text.into(),
                },
                &k.working[..1],
            ),
            NOW,
        )
        .expect("offered");
    w.apply(&e);
    let id = *w.offerings.keys().next().expect("offering");
    assert!(w.missing_closes().is_empty(), "no filed issue yet");
    let issue = IssueId::new("ankh", "77");
    w.apply(&Event::IssueSynced {
        labels: None,
        issue: issue.clone(),
        title: "Rota checks".into(),
        milestone: None,
        depends_on: vec![],
        order: 77,
        from_outside: false,
        closed: false,
    });
    w.apply(&Event::IssueFiled {
        unlabelled: Vec::new(),
        part_of: None,
        group: watch(),
        agent,
        issue: issue.clone(),
        title: "Rota checks".into(),
        milestone: None,
        unlinked: Vec::new(),
    });
    assert!(w.missing_closes().is_empty(), "not withdrawn");
    let overturn = w
        .overturn_offering(None, id, Gate::Offer, "not wanted", NOW)
        .expect("a person's overturn");
    let effects = w.apply(&overturn);
    assert!(effects.contains(&Effect::Close {
        issue: issue.clone()
    }));
    assert_eq!(
        w.missing_closes(),
        vec![Effect::Close {
            issue: issue.clone()
        }]
    );
    w.apply(&Event::IssueSynced {
        labels: None,
        issue: issue.clone(),
        title: "Rota checks".into(),
        milestone: None,
        depends_on: vec![],
        order: 77,
        from_outside: false,
        closed: true,
    });
    assert!(w.missing_closes().is_empty(), "its issue is done");
}

fn only_a_person_overturns_and_an_overturned_working_win_never_reaches_the_holdout() {
    let mut w = world(500);
    let agent = analysing(&mut w);
    let id = offered(
        &mut w,
        &agent,
        Change::Agent {
            runtime: None,
            model: Some("opus".into()),
            effort: None,
        },
    );
    tick(&mut w, NOW + 1, NOW);
    w.apply(&Event::OfferingReplayed {
        id,
        report: win(),
        cases: Vec::new(),
    });
    let judged = w
        .offering_events(NOW + 2, NOW)
        .into_iter()
        .find(|e| matches!(e, Event::OfferingJudged { .. }))
        .expect("judged");
    w.apply(&judged);
    assert!(
        w.overturn_offering(Some(&agent), id, Gate::Working, "no", NOW)
            .is_err()
    );
    let e = w
        .overturn_offering(None, id, Gate::Working, "the cases were too easy", NOW)
        .expect("overturn");
    w.apply(&e);
    assert_eq!(
        w.offerings[&id].state,
        OfferingState::Lost { at: Gate::Working }
    );
    let (events, _) = tick(&mut w, NOW + 3, NOW);
    assert_eq!(starts(&events, Side::Holdout), 0, "{events:?}");
}

fn a_holdout_replay_started_in_an_earlier_run_is_lost_and_never_run_again() {
    let mut w = world(500);
    let agent = analysing(&mut w);
    let id = offered(
        &mut w,
        &agent,
        Change::Agent {
            runtime: None,
            model: Some("opus".into()),
            effort: None,
        },
    );
    through_working(&mut w, id, win());
    let (events, _) = tick(&mut w, NOW + 10, NOW + 10);
    assert_eq!(starts(&events, Side::Holdout), 0, "{events:?}");
    assert_eq!(
        w.offerings[&id].state,
        OfferingState::Lost { at: Gate::Holdout }
    );
}

fn a_working_set_replay_lost_to_a_restart_runs_once_more() {
    let mut w = world(500);
    let agent = analysing(&mut w);
    let id = offered(
        &mut w,
        &agent,
        Change::Agent {
            runtime: None,
            model: Some("opus".into()),
            effort: None,
        },
    );
    tick(&mut w, NOW + 1, NOW);
    let (again, _) = tick(&mut w, NOW + 10, NOW + 10);
    assert_eq!(starts(&again, Side::Working), 1, "{again:?}");
    let (lost, _) = tick(&mut w, NOW + 20, NOW + 20);
    assert_eq!(starts(&lost, Side::Working), 0, "{lost:?}");
    assert_eq!(
        w.offerings[&id].state,
        OfferingState::Lost { at: Gate::Working }
    );
}

fn with_no_part_that_runs_replays_an_offering_is_lost_with_that_reason() {
    let mut w = world(500);
    w.takes_replays = false;
    let agent = analysing(&mut w);
    let id = offered(
        &mut w,
        &agent,
        Change::Agent {
            runtime: None,
            model: Some("opus".into()),
            effort: None,
        },
    );
    tick(&mut w, NOW + 1, NOW);
    assert_eq!(
        w.offerings[&id].state,
        OfferingState::Lost { at: Gate::Working }
    );
    assert!(
        w.offerings[&id].steps[0]
            .why
            .contains("no part in this build runs replays")
    );
}

fn a_lesson_variant_is_refused_without_a_part_to_send_it_or_a_checkout_path() {
    let mut w = world(500);
    let agent = analysing(&mut w);
    let k = keys();
    let lesson = Change::Lesson {
        lesson_kind: "convention".into(),
        text: "Read the rota first.".into(),
    };
    let none = w.offer_offering(Some(&agent), &offer(lesson.clone(), &k.working[..1]), NOW);
    assert!(none.expect_err("refused").contains("no part sends lessons"));
    w.takes_lessons = true;
    let no_path = w.offer_offering(Some(&agent), &offer(lesson.clone(), &k.working[..1]), NOW);
    assert!(no_path.expect_err("refused").contains("no checkout"));
    w.apply(&Event::FolderAdded {
        folder: crate::ids::FolderId::new("f1"),
        project: ankh(),
        machine: MachineId::new(LOCAL),
        path: "/srv/ankh".into(),
        kind: Default::default(),
    });
    let e = w
        .offer_offering(Some(&agent), &offer(lesson, &k.working[..1]), NOW)
        .expect("offered");
    let effects = w.apply(&e);
    assert!(
        effects.iter().any(|e| matches!(
            e,
            Effect::Lesson { lesson, .. } if lesson.project_path == "/srv/ankh"
        )),
        "{effects:?}"
    );
}

#[test]
fn an_analyst_is_held_to_its_cost_and_time_allowance() {
    an_analyst_over_its_budget_or_with_no_cost_is_stopped();
    eval_cost_ratio_reads_in_thousandths();
    a_ten_minute_allowance_needs_a_started_agent();
}

fn an_analyst_over_its_budget_or_with_no_cost_is_stopped() {
    let mut w = world(500);
    let agent = analysing(&mut w);
    let reading = |cents: Option<u64>| crate::model::Reading {
        context_tokens: 1,
        context_window: None,
        total_tokens: 1,
        cost_cents: cents,
        requests: None,
    };
    w.readings.insert(agent.clone(), reading(Some(450)));
    assert!(w.analysis_events(NOW + 1, false).is_empty());
    w.readings.insert(agent.clone(), reading(Some(500)));
    let events = w.analysis_events(NOW + 1, false);
    assert!(
        matches!(
            events.as_slice(),
            [Event::AnalysisEnded {
                end: AnalysisEnd::Budget { cents: 500, .. },
                ..
            }]
        ),
        "{events:?}"
    );
    let effects = w.apply(&events[0]);
    assert!(
        effects.contains(&Effect::StopAgent {
            agent: agent.clone()
        }),
        "{effects:?}"
    );
    let mut quiet = world(500);
    let agent = analysing(&mut quiet);
    quiet.readings.insert(agent, reading(None));
    assert!(quiet.analysis_events(NOW + 9 * 60_000, false).is_empty());
    let events = quiet.analysis_events(NOW + 11 * 60_000, false);
    assert!(
        matches!(
            events.as_slice(),
            [Event::AnalysisEnded { end: AnalysisEnd::Budget { why, .. }, .. }]
                if why.contains("no running cost")
        ),
        "{events:?}"
    );
}

fn eval_cost_ratio_reads_in_thousandths() {
    assert_eq!(crate::settings::ratio_milli("1.0"), Some(1000));
    assert_eq!(crate::settings::ratio_milli("1.25"), Some(1250));
    assert_eq!(crate::settings::ratio_milli("2"), Some(2000));
    assert_eq!(crate::settings::ratio_milli("0.5"), Some(500));
    assert_eq!(crate::settings::ratio_milli("1.2345"), None);
    assert_eq!(crate::settings::ratio_milli("-1"), None);
    assert_eq!(
        crate::settings::parse_value("eval_cost_ratio", "1.5"),
        Ok(Value::Text("1.5".into()))
    );
    assert!(crate::settings::parse_value("eval_cost_ratio", "lots").is_err());
    let w = World::default();
    assert_eq!(w.cost_ratio_milli(&Scope::Global), 1000);
    assert_eq!(w.analyst_budget(&watch()), 0);
    assert_eq!(w.main_score(&Scope::Global), "rounds_after");
    assert_eq!(w.analyse_every(&watch()), 7);
}

fn a_ten_minute_allowance_needs_a_started_agent() {
    let mut w = world(500);
    read(&mut w, &[4, 5, 4]);
    tick(&mut w, NOW, NOW);
    assert!(w.analysis_events(NOW + 60 * 60_000, false).is_empty());
    assert_eq!(w.missing_analysts().len(), 1);
}

#[test]
fn a_change_is_replayed_from_its_variant_file_and_recorded_brief_and_its_report_becomes_the_event()
{
    a_change_of_pieces_or_model_is_written_as_the_replays_variant_file();
    a_brief_change_is_replayed_on_the_newest_agents_recorded_brief_at_its_spans();
    a_brief_change_with_no_agent_whose_spans_are_kept_loses_at_the_working_set_with_why();
    a_replays_report_becomes_the_offerings_event_on_its_stages_first_measure();
}

fn a_change_of_pieces_or_model_is_written_as_the_replays_variant_file() {
    let change = Change::Pieces {
        pieces: vec![
            add("rules/watch.md", "Check the \"rota\".\n"),
            withhold("rules/testing.md"),
        ],
    }
    .replay_change(OfferingId(4))
    .expect("replayed");
    let file = change.variant_file().expect("a file");
    let read = |_: &str| -> Result<String, String> { Err("no file".into()) };
    assert_eq!(
        crate::replay::Variant::parse(&file, crate::replay::ReplayStage::Implement, &read),
        Ok(crate::replay::Variant::Pieces(vec![
            add("rules/watch.md", "Check the \"rota\".\n"),
            withhold("rules/testing.md"),
        ]))
    );
    let model = ReplayChange::Agent {
        runtime: None,
        model: Some("opus".into()),
        effort: Some("high".into()),
    };
    assert!(matches!(
        crate::replay::Variant::parse(
            &model.variant_file().expect("a file"),
            crate::replay::ReplayStage::Review,
            &read
        ),
        Ok(crate::replay::Variant::Agents { model: Some(m), effort: Some(e), .. })
            if m == "opus" && e == "high"
    ));
    let runtime = ReplayChange::Agent {
        runtime: Some("semaphore".into()),
        model: None,
        effort: None,
    };
    assert!(matches!(
        crate::replay::Variant::parse(
            &runtime.variant_file().expect("a file"),
            crate::replay::ReplayStage::Implement,
            &read
        ),
        Ok(crate::replay::Variant::Agents { runtime: Some(r), model: None, .. }) if r == "semaphore"
    ));
    let end = ReplayChange::Corpus(crate::variants::Variant {
        id: "offering-4".into(),
        pieces: vec![to_the_end("Run the bell test first.")],
    });
    assert_eq!(
        crate::replay::Variant::parse(
            &end.variant_file().expect("a file"),
            crate::replay::ReplayStage::Implement,
            &read
        ),
        Ok(crate::replay::Variant::Pieces(vec![to_the_end(
            "Run the bell test first."
        )]))
    );
    let rules = ReplayChange::Corpus(crate::variants::Variant {
        id: "offering-4".into(),
        pieces: vec![in_the_brief("rules", "One rota rule.")],
    });
    assert_eq!(
        crate::replay::Variant::parse(
            &rules.variant_file().expect("a file"),
            crate::replay::ReplayStage::Review,
            &read
        ),
        Ok(crate::replay::Variant::Pieces(vec![in_the_brief(
            "rules",
            "One rota rule."
        )]))
    );
}

/// An add of `text` to the brief's `end` passage.
fn to_the_end(text: &str) -> Piece {
    Piece {
        place: Place::Brief,
        path: "end".into(),
        action: Do::Add,
        text: Some(text.into()),
    }
}

/// A replace of the brief's `passage` with `text`.
fn in_the_brief(passage: &str, text: &str) -> Piece {
    Piece {
        place: Place::Brief,
        path: passage.into(),
        action: Do::Replace,
        text: Some(text.into()),
    }
}

/// The start of author `id` on ankh#7 with the launch text key `brief`, and, when
/// `spans`, the mark of that text's kept passage spans.
fn author_started(w: &mut World, id: &str, brief: &str, spans: bool) {
    if spans {
        w.apply(&Event::TextKept {
            project: ankh(),
            key: crate::records::spans_key(brief),
            version: 1,
            at_ms: 0,
        });
    }
    w.apply(&Event::AgentStarted {
        effort: Some("high".into()),
        brief: Some(brief.into()),
        base: None,
        issue_text: None,
        agent: AgentId::new(id),
        group: watch(),
        role: Role::Author,
        issue: Some(crate::ids::IssueId::new("ankh", "7")),
        machine: MachineId::new(LOCAL),
        folder: None,
        fresh: None,
        secret_digest: None,
        runtime: Some("clacks".into()),
        model: Some("sonnet".into()),
        session_id: None,
    });
}

fn a_brief_change_is_replayed_on_the_newest_agents_recorded_brief_at_its_spans() {
    let mut w = world(500);
    author_started(&mut w, "author-1", "sha256:old", true);
    author_started(&mut w, "author-2", "sha256:new", true);
    author_started(&mut w, "author-3", "sha256:plain", false);
    let control = w
        .agent_control(&ankh(), Role::Author)
        .expect("an author with spans");
    assert_eq!(
        (control.agent.as_str(), control.brief.as_str()),
        ("author-2", "sha256:new")
    );
    let (head, notes, rules) = ("Walk the beat.\n", "Record notes.\n\n", "\n\nRule one.\n");
    let brief = format!("{head}{notes}{rules}");
    let at = head.len() + notes.len();
    let spans = format!(
        r#"[{{"passage":"notes","start":{},"end":{at}}},{{"passage":"rules","start":{at},"end":{}}}]"#,
        head.len(),
        brief.len()
    );
    let setup = control.setup(brief, &spans).expect("a setup");
    let notes_out = Piece {
        place: Place::Brief,
        path: "notes".into(),
        action: Do::Withhold,
        text: None,
    };
    let variant =
        crate::replay::Variant::Pieces(vec![notes_out, in_the_brief("rules", "One rule.")]);
    let (shaped, _) = variant.apply(&setup, None).expect("applied");
    let s = &shaped.sessions[0];
    assert_eq!(s.brief, format!("{head}One rule.\n\n"));
    assert_eq!(
        (s.runtime.as_str(), s.model.as_str(), s.effort.as_deref()),
        ("clacks", "sonnet", Some("high"))
    );
    assert!(control.setup("short".into(), &spans).is_err());
}

fn a_brief_change_with_no_agent_whose_spans_are_kept_loses_at_the_working_set_with_why() {
    let mut w = world(500);
    author_started(&mut w, "author-1", "sha256:plain", false);
    let agent = analysing(&mut w);
    let id = offered(
        &mut w,
        &agent,
        pieces(vec![in_the_brief("rules", "One rule.")]),
    );
    let (_, effects) = tick(&mut w, NOW + 1, NOW);
    let change = effects
        .iter()
        .find_map(|e| match e {
            Effect::Replay { change, .. } => Some(change.clone()),
            _ => None,
        })
        .expect("a working-set replay");
    assert!(change.changes_brief());
    let why = w
        .agent_control(&ankh(), Role::Author)
        .expect_err("no author's spans are kept");
    assert!(why.contains("no author agent of ankh"), "{why}");
    let mut at = NOW + 2;
    while w.offerings[&id].state == OfferingState::Working && at < NOW + 20 {
        w.apply(&Event::OfferingReplayLost {
            id,
            set: Side::Working,
            why: why.clone(),
        });
        tick(&mut w, at, NOW);
        at += 1;
    }
    assert_eq!(
        w.offerings[&id].state,
        OfferingState::Lost { at: Gate::Working }
    );
    assert!(
        w.offerings[&id]
            .steps
            .iter()
            .any(|s| s.why.contains("no author agent of ankh")),
        "{:?}",
        w.offerings[&id].steps
    );
}

fn a_replays_report_becomes_the_offerings_event_on_its_stages_first_measure() {
    use crate::replay::{ArmCost, AskedBy, CaseScores, Finding, MeasureResult, Report};
    let mut report = Report::refused(
        "ankh",
        crate::replay::ReplayStage::Review,
        AskedBy::Gate("offering-4".into()),
        String::new(),
    );
    report.refused = None;
    report.measures = vec![MeasureResult {
        measure: crate::replay::Measure::PointsFound,
        variant: Some(0.8),
        control: Some(0.5),
        n: 4,
        difference: Some(0.3),
        interval: Some((0.1, 0.5)),
        finding: Finding::Better,
    }];
    report.variant = ArmCost {
        cost_cents: 900,
        ..ArmCost::default()
    };
    report.control = ArmCost {
        cost_cents: 1000,
        ..ArmCost::default()
    };
    report.cases = vec![
        CaseScores {
            case: "7".into(),
            variant: Some(1.0),
            control: Some(0.5),
        },
        CaseScores {
            case: "8".into(),
            variant: None,
            control: Some(0.25),
        },
    ];
    let id = OfferingId(4);
    let Event::OfferingReplayed {
        report: replayed,
        cases,
        ..
    } = replay_event(id, Side::Working, &["7".into()], &report)
    else {
        panic!("a working-set report");
    };
    assert_eq!(
        replayed,
        ReplayReport {
            measure: "points found".into(),
            lower_better: false,
            diff_milli: 300,
            low_milli: 100,
            high_milli: 500,
            control_cents: Some(1000),
            offering_cents: Some(900),
            canary_passed: false,
        }
    );
    assert!(judge(&replayed, 1000).0);
    assert_eq!(
        cases,
        vec![CaseResult {
            case: "7".into(),
            control: Some(500),
            offering: Some(1000),
        }]
    );
    assert!(matches!(
        replay_event(id, Side::Holdout, &[], &report),
        Event::OfferingHoldoutReplayed { .. }
    ));
    let mut canary = report.clone();
    canary.dropped = Some("3".into());
    canary.measures.clear();
    let Event::OfferingHoldoutReplayed { report: c, .. } =
        replay_event(id, Side::Holdout, &[], &canary)
    else {
        panic!("a holdout report");
    };
    assert!(c.canary_passed && !judge(&c, 1000).0);
    let mut refused = report.clone();
    refused.refused = Some("replay_budget is 0".into());
    assert!(matches!(
        replay_event(id, Side::Working, &[], &refused),
        Event::OfferingReplayLost { why, .. } if why.contains("replay_budget is 0")
    ));
    let mut stopped = report;
    stopped.measures.clear();
    stopped.stopped = Some("the budget was spent".into());
    assert!(matches!(
        replay_event(id, Side::Working, &[], &stopped),
        Event::OfferingReplayLost { why, .. } if why.contains("budget was spent")
    ));
}
