use super::*;
use crate::command::Command;
use crate::eval::{CaseResult, DAY_MS};
use crate::ids::{MilestoneId, ProjectId};
use crate::settings::Value;

pub(crate) const RUN: u64 = 1_000;
pub(crate) const NOW: u64 = 40 * DAY_MS;

pub(crate) fn watch() -> GroupId {
    GroupId::new("watch")
}

pub(crate) fn ankh(key: &str) -> IssueId {
    IssueId::new("ankh", key)
}

pub(crate) fn group() -> Event {
    Event::GroupCreated {
        group: watch(),
        name: "Night watch".into(),
        projects: vec![ProjectId::new("ankh")],
        areas: Vec::new(),
        milestones: vec![MilestoneId::new("First")],
        refining_at_once: 1,
        model: None,
        queue_low: None,
        investigate_every: None,
        does: Some(vec![Step::Analyse]),
        agents: Default::default(),
    }
}

pub(crate) fn setting(key: &str, value: u64) -> Event {
    Event::SettingSet {
        scope: Scope::Global,
        role: None,
        key: key.into(),
        value: Value::Number(value),
        by: "person".into(),
    }
}

pub(crate) fn score(day: u64, milli: i64) -> Event {
    Event::ScoreRecorded {
        score_group: "review:v1:deep".into(),
        stage: Step::Review,
        higher_is_worse: true,
        at_ms: day * DAY_MS + 1,
        milli,
    }
}

/// 30 days of scores that alternate between 2.0 and 3.0 rounds, then a last week
/// at `week` thousandths: its interval is 1.52 to 3.48 rounds.
pub(crate) fn scores(week: i64) -> Vec<Event> {
    let mut out = Vec::new();
    for day in 3..=32 {
        out.push(score(day, 2000));
        out.push(score(day, 3000));
    }
    for day in 33..=39 {
        out.push(score(day, week));
    }
    out
}

pub(crate) fn case(id: &str, issue: &str, set: CaseSet) -> Event {
    Event::CaseFiled {
        case: CaseId::new(id),
        issue: ankh(issue),
        set,
    }
}

pub(crate) fn corpus() -> Event {
    Event::CorpusRead {
        score_group: "review:v1:deep".into(),
        paths: vec![
            "AGENTS.md".into(),
            ".claude/rules/a.md".into(),
            ".claude/rules/b.md".into(),
        ],
    }
}

/// A world with project ankh, the analyst group watch, scores whose last week is
/// at `week`, a corpus record, two working cases and one holdout case, and an
/// analysis that ran yesterday, so only a fall starts another.
pub(crate) fn world(week: i64, budget: u64) -> World {
    let mut events = vec![
        Event::ProjectAdded {
            project: ProjectId::new("ankh"),
            tracker: "fake".into(),
            name: "city/ankh".into(),
            code_host: None,
            repo: None,
        },
        group(),
        setting("analyst_budget", budget),
        corpus(),
        case("w1", "1", CaseSet::Working),
        case("w2", "2", CaseSet::Working),
        case("h1", "3", CaseSet::Holdout),
    ];
    events.extend(scores(week));
    let mut w = World::replay(&events).0;
    w.apply(&Event::AnalysisStarted {
        group: watch(),
        agent: AgentId::new("analyst-0"),
        trigger: Trigger::Weekly,
        score_group: "review:v1:deep".into(),
        at_ms: NOW - DAY_MS,
    });
    w.apply(&Event::AnalysisEnded {
        group: watch(),
        at_ms: NOW - DAY_MS + 1,
        reason: EndReason::Done,
    });
    w
}

pub(crate) fn start_agent(w: &mut World, agent: &AgentId) {
    w.apply(&Event::AgentStarted {
        agent: agent.clone(),
        group: watch(),
        role: Role::Analyst,
        issue: None,
        machine: MachineId::new("morpork"),
        folder: None,
        secret_digest: None,
        runtime: None,
        model: None,
        session_id: None,
    });
}

/// A world with a fall, in which the daemon has started the analysis and its
/// analyst runs.
pub(crate) fn analysing() -> (World, AgentId) {
    let mut w = world(4500, 100);
    let events = w.analysis_events(NOW, true);
    let [Event::AnalysisStarted { agent, .. }] = events.as_slice() else {
        panic!("one analysis: {events:?}");
    };
    let agent = agent.clone();
    w.apply(&events[0]);
    start_agent(&mut w, &agent);
    (w, agent)
}

pub(crate) fn rewrite(path: &str) -> PieceChange {
    PieceChange::Rewrite {
        path: path.into(),
        text: "new".into(),
    }
}

pub(crate) fn offer(changes: Vec<PieceChange>, fix: &[&str], brk: &[&str]) -> Offer {
    Offer {
        stage: Step::Review,
        pattern: "reviewers repeat a point the plan already settled".into(),
        kind: OfferKind::Pieces { changes },
        expects_fix: fix.iter().map(|c| CaseId::new(*c)).collect(),
        expects_break: brk.iter().map(|c| CaseId::new(*c)).collect(),
    }
}

/// Offers `offer` as the analyst and applies it, returning its id.
pub(crate) fn offered(w: &mut World, analyst: &AgentId, offer: &Offer) -> VariantId {
    let event = w.offer_variant(Some(analyst), offer).expect("accepted");
    let Event::VariantOffered { id, .. } = &event else {
        panic!("{event:?}");
    };
    let id = *id;
    w.apply_at(NOW, &event);
    id
}

pub(crate) fn outcome(low: i64, high: i64, control: u64, variant: u64, canary: bool) -> Outcome {
    Outcome {
        diff_milli: (low + high) / 2,
        low_milli: low,
        high_milli: high,
        control_cents: control,
        variant_cents: variant,
        canary_passed: canary,
    }
}

/// A win: the interval of the difference is wholly below zero (fewer rounds).
pub(crate) fn win() -> Outcome {
    outcome(-900, -100, 100, 90, false)
}

/// One round of the daemon's clock: the events the variants are due, applied,
/// and the effects they asked for.
pub(crate) fn step(w: &mut World) -> (Vec<Event>, Vec<Effect>) {
    let events = w.variant_events(NOW, RUN);
    let mut effects = Vec::new();
    for e in &events {
        effects.extend(w.apply_at(NOW, e));
    }
    (events, effects)
}

pub(crate) fn report_working(w: &mut World, id: VariantId, outcome: Outcome) {
    w.apply(&Event::VariantReplayed {
        id,
        outcome,
        cases: vec![CaseResult {
            case: CaseId::new("w1"),
            control_milli: 3000,
            variant_milli: 2000,
        }],
    });
}

pub(crate) fn replays(effects: &[Effect], set: CaseSet) -> usize {
    effects
        .iter()
        .filter(|e| matches!(e, Effect::Replay { set: s, .. } if *s == set))
        .count()
}

pub(crate) fn kinds(events: &[Event]) -> Vec<&'static str> {
    events.iter().map(Event::kind).collect()
}

#[test]
pub(crate) fn a_variant_that_names_no_expected_cases_is_refused() {
    let (mut w, analyst) = analysing();
    let none = offer(vec![rewrite("AGENTS.md")], &[], &[]);
    let why = w.offer_variant(Some(&analyst), &none).unwrap_err();
    assert!(why.contains("expects to fix or to break"), "{why}");
    assert!(w.variants.is_empty(), "a refusal logs nothing");

    let holdout = offer(vec![rewrite("AGENTS.md")], &["h1"], &[]);
    let why = w.offer_variant(Some(&analyst), &holdout).unwrap_err();
    assert!(why.contains("not a case of the working set"), "{why}");

    // A person is no analyst.
    let some = offer(vec![rewrite("AGENTS.md")], &["w1"], &["w2"]);
    assert!(w.offer_variant(None, &some).is_err());

    let id = offered(&mut w, &analyst, &some);
    let (events, effects) = step(&mut w);
    assert_eq!(kinds(&events), ["VariantReplayStarted"]);
    assert_eq!(replays(&effects, CaseSet::Working), 1);
    assert_eq!(w.variants[&id].state, VariantState::Working);
    let (events, effects) = step(&mut w);
    assert!(events.is_empty() && effects.is_empty(), "{events:?}");

    // One change at a time: this analysis offered its variant.
    assert!(w.offer_variant(Some(&analyst), &some).is_err());
    assert!(w.stage_in_flight(Step::Review));
}

#[test]
pub(crate) fn a_variant_that_loses_on_the_working_set_never_reaches_the_holdout() {
    let losses = [
        ("an interval that spans zero", outcome(-300, 200, 100, 90, false)),
        ("a cost over the ratio", outcome(-900, -100, 100, 120, false)),
        ("a canary that passed", outcome(-900, -100, 100, 90, true)),
        ("a worse score", outcome(100, 900, 100, 90, false)),
    ];
    for (name, lost) in losses {
        let (mut w, analyst) = analysing();
        let id = offered(&mut w, &analyst, &offer(vec![rewrite("AGENTS.md")], &["w1"], &[]));
        step(&mut w);
        report_working(&mut w, id, lost);
        let (events, effects) = step(&mut w);
        assert_eq!(kinds(&events), ["VariantJudged"], "{name}");
        assert!(matches!(
            &events[0],
            Event::VariantJudged { gate: VariantGate::Working, went_on: false, .. }
        ));
        assert_eq!(replays(&effects, CaseSet::Holdout), 0, "{name}");
        assert_eq!(w.variants[&id].state, VariantState::Lost(VariantGate::Working));
        let (events, _) = step(&mut w);
        assert!(events.is_empty(), "{name}: {events:?}");
    }
}

#[test]
pub(crate) fn a_variant_that_wins_the_working_set_but_not_the_holdout_never_reaches_live_work() {
    let (mut w, analyst) = analysing();
    let id = offered(&mut w, &analyst, &offer(vec![rewrite("AGENTS.md")], &["w1"], &[]));
    step(&mut w);
    report_working(&mut w, id, win());
    let (events, effects) = step(&mut w);
    assert_eq!(kinds(&events), ["VariantJudged", "VariantReplayStarted"]);
    assert_eq!(replays(&effects, CaseSet::Holdout), 1, "exactly one holdout replay");
    assert_eq!(w.variants[&id].state, VariantState::Holdout);
    let (events, _) = step(&mut w);
    assert!(events.is_empty(), "the holdout starts once: {events:?}");

    w.apply(&Event::VariantHoldoutReplayed {
        id,
        outcome: outcome(-200, 300, 100, 90, false),
    });
    let (events, effects) = step(&mut w);
    assert_eq!(kinds(&events), ["VariantJudged"]);
    assert!(matches!(
        &events[0],
        Event::VariantJudged { gate: VariantGate::Holdout, went_on: false, .. }
    ));
    assert!(!effects.iter().any(|e| matches!(e, Effect::Experiment { .. })));
    assert_eq!(w.variants[&id].state, VariantState::Lost(VariantGate::Holdout));
    assert_eq!(w.variants[&id].live_ms, None);
    assert_eq!(w.variants[&id].steps.len(), 3, "offer, working, holdout are each logged");
}

/// The events and effects, and the replays' sets, a variant gives from its offer to
/// its experiment, given the same reports.
pub(crate) fn journey(change: PieceChange) -> (Vec<&'static str>, Vec<String>) {
    let (mut w, analyst) = analysing();
    let id = offered(&mut w, &analyst, &offer(vec![change], &["w1"], &[]));
    let mut seen = Vec::new();
    let mut sets = Vec::new();
    let mut round = |w: &mut World| {
        let (events, effects) = step(w);
        seen.extend(kinds(&events));
        for e in &effects {
            match e {
                Effect::Replay { set, .. } => sets.push(format!("replay {}", set.name())),
                Effect::Experiment { .. } => sets.push("experiment".into()),
                _ => {}
            }
        }
    };
    round(&mut w);
    report_working(&mut w, id, win());
    round(&mut w);
    w.apply(&Event::VariantHoldoutReplayed { id, outcome: win() });
    round(&mut w);
    assert_eq!(w.variants[&id].state, VariantState::Live);
    (seen, sets)
}

#[test]
pub(crate) fn a_variant_that_removes_a_piece_goes_through_the_same_gates_as_one_that_adds_a_piece() {
    let add = journey(PieceChange::Add {
        path: ".claude/rules/new.md".into(),
        text: "text".into(),
    });
    let remove = journey(PieceChange::Remove {
        path: ".claude/rules/a.md".into(),
    });
    let merge = journey(PieceChange::Merge {
        from: vec![".claude/rules/a.md".into(), ".claude/rules/b.md".into()],
        into: "AGENTS.md".into(),
        text: "merged".into(),
    });
    assert_eq!(
        add.0,
        [
            "VariantReplayStarted",
            "VariantJudged",
            "VariantReplayStarted",
            "VariantJudged"
        ]
    );
    assert_eq!(add.1, ["replay working", "replay holdout", "experiment"]);
    assert_eq!(add, remove);
    assert_eq!(add, merge);
}

#[test]
pub(crate) fn a_variant_that_names_a_scorers_source_file_is_refused() {
    let (w, analyst) = analysing();
    let refused = [
        PieceChange::Add {
            path: "scorers/review_rounds.py".into(),
            text: "x".into(),
        },
        PieceChange::Rewrite {
            path: ".temet-work/scorers/main.md".into(),
            text: "x".into(),
        },
        PieceChange::Add {
            path: ".temet-work/hidden/w1.md".into(),
            text: "x".into(),
        },
        PieceChange::Rewrite {
            path: "cases/holdout/h1.md".into(),
            text: "x".into(),
        },
        PieceChange::Rewrite {
            path: "crates/core/src/world.rs".into(),
            text: "x".into(),
        },
        PieceChange::Remove {
            path: ".claude/rules/never-loaded.md".into(),
        },
        PieceChange::Add {
            path: "notes.txt".into(),
            text: "x".into(),
        },
    ];
    for change in refused {
        let path = change.paths()[0].to_string();
        let why = w
            .offer_variant(Some(&analyst), &offer(vec![change], &["w1"], &[]))
            .unwrap_err();
        assert!(why.contains(&path), "{path}: {why}");
    }
    assert!(w.variants.is_empty());
    let ok = offer(vec![rewrite("AGENTS.md")], &["w1"], &[]);
    assert!(w.offer_variant(Some(&analyst), &ok).is_ok());
    let removal = offer(
        vec![PieceChange::Remove {
            path: ".claude/rules/b.md".into(),
        }],
        &[],
        &["w2"],
    );
    assert!(w.offer_variant(Some(&analyst), &removal).is_ok());
}

#[test]
pub(crate) fn a_fall_below_the_interval_starts_the_analyst_and_one_inside_it_does_not() {
    let w = world(2600, 100);
    assert!(!w.trends["review:v1:deep"].fallen);
    assert!(w.analysis_events(NOW, true).is_empty(), "inside the interval");

    let mut w = world(4500, 100);
    assert!(w.trends["review:v1:deep"].fallen);
    let events = w.analysis_events(NOW, true);
    assert_eq!(kinds(&events), ["AnalysisStarted"]);
    assert!(matches!(
        &events[0],
        Event::AnalysisStarted { trigger: Trigger::Fell, .. }
    ));
    let effects = w.apply(&events[0]);
    assert!(matches!(effects.as_slice(), [Effect::Analyse { .. }]));
    assert!(w.analysis_events(NOW, true).is_empty(), "one running at a time");

    // Once it ends, the same fall starts nothing more.
    w.apply(&Event::AnalysisEnded {
        group: watch(),
        at_ms: NOW + 1,
        reason: EndReason::Done,
    });
    assert!(w.analysis_events(NOW + 2, true).is_empty());

    // A group that recovers and falls again starts another.
    w.apply(&score(40, 2000));
    for day in 40..=46 {
        for _ in 0..4 {
            w.apply(&score(day, 2000));
        }
    }
    assert!(!w.trends["review:v1:deep"].fallen);
    assert_eq!(
        kinds(&w.analysis_events(46 * DAY_MS + 5, false)),
        ["ScoreRecovered"]
    );
}

#[test]
pub(crate) fn a_fallen_group_is_still_fallen_after_a_reload() {
    let w = world(4500, 100);
    let before = w.trends["review:v1:deep"].clone();
    assert!(before.fallen);
    let loaded = w.objects();
    let again = World::from_loaded(loaded, Default::default());
    assert_eq!(again.trends["review:v1:deep"], before, "same interval, nothing replayed");
    let events = again.analysis_events(NOW, true);
    assert_eq!(kinds(&events), ["AnalysisStarted"]);
}

#[test]
pub(crate) fn with_analyst_budget_at_zero_neither_the_weekly_run_nor_a_fall_starts_the_analyst() {
    // A fall, and a week since the last analysis.
    let mut w = world(4500, 0);
    assert_eq!(w.analyst_budget(), 0, "0 is the default");
    let later = NOW + 8 * DAY_MS;
    assert!(w.analysis_events(later, true).is_empty());
    assert_eq!(w.analysis_due_ms(NOW), None);
    // The weekly run alone.
    let mut quiet = world(2600, 0);
    assert!(quiet.analysis_events(later, true).is_empty());
    assert!(quiet.missing_analysts().is_empty());
    // Above 0 both start.
    w.apply(&setting("analyst_budget", 50));
    let events = w.analysis_events(later, true);
    assert!(matches!(
        events.as_slice(),
        [Event::AnalysisStarted { trigger: Trigger::Fell, .. }]
    ));
    quiet.apply(&setting("analyst_budget", 50));
    let events = quiet.analysis_events(later, true);
    assert!(matches!(
        events.as_slice(),
        [Event::AnalysisStarted { trigger: Trigger::Weekly, .. }]
    ));
    // A week has not passed yet.
    assert!(quiet.analysis_events(NOW + DAY_MS, true).is_empty());
    assert_eq!(quiet.analysis_due_ms(NOW), Some(NOW - DAY_MS + 7 * DAY_MS));
}

#[test]
pub(crate) fn an_analyst_over_budget_ends_its_analysis_with_the_reason_budget() {
    let (mut w, analyst) = analysing();
    assert!(w.analysis_events(NOW, true).is_empty());
    w.apply(&Event::AnalysisCosted {
        group: watch(),
        cents: 100,
    });
    let events = w.analysis_events(NOW, false);
    assert!(matches!(
        events.as_slice(),
        [Event::AnalysisEnded { reason: EndReason::Budget, .. }]
    ));
    let effects = w.apply(&events[0]);
    assert!(matches!(effects.as_slice(), [Effect::StopAgent { agent }] if *agent == analyst));
}

#[test]
pub(crate) fn the_analysts_brief_names_no_stage_change_and_refuses_the_holdout() {
    let (w, _) = analysing();
    let launch = w.launch_analyst(&watch()).expect("a launch");
    let task = launch.brief.task;
    assert!(task.contains("do not propose changes to a workflow's stages"), "{task}");
    assert!(task.contains("holdout"), "{task}");
    assert!(task.contains("temet-work variant offer"), "{task}");
    assert_eq!(launch.brief.role, Role::Analyst);
}

#[test]
pub(crate) fn missing_closes_asks_for_the_close_of_a_withdrawn_code_variants_open_issue() {
    let (mut w, analyst) = analysing();
    let code = Offer {
        stage: Step::Review,
        pattern: "a check the reviewer repeats".into(),
        kind: OfferKind::Code {
            title: "Reviewers repeat the lint".into(),
            text: "text".into(),
        },
        expects_fix: vec![CaseId::new("w1")],
        expects_break: vec![],
    };
    let event = w.offer_variant(Some(&analyst), &code).expect("accepted");
    let effects = w.apply_at(NOW, &event);
    assert!(matches!(effects.as_slice(), [Effect::File { title, .. }] if title == "Reviewers repeat the lint"));
    let id = VariantId(1);
    assert!(w.missing_closes().is_empty(), "not withdrawn, no issue filed");
    w.apply(&Event::IssueFiled {
        group: watch(),
        agent: analyst,
        issue: ankh("9"),
        title: "Reviewers repeat the lint".into(),
        milestone: None,
    });
    assert_eq!(w.variants[&id].filed, Some(ankh("9")));
    // The issue is not in the world yet.
    let overturn = w
        .overturn_variant(None, id, VariantGate::Offer, "not worth it")
        .expect("a person may");
    assert!(w.overturn_variant(Some(&AgentId::new("author-1")), id, VariantGate::Offer, "x").is_err());
    w.apply(&Event::IssueSynced {
        issue: ankh("9"),
        title: "Reviewers repeat the lint".into(),
        milestone: None,
        depends_on: vec![],
        order: 9,
        closed: false,
    });
    let effects = w.apply(&overturn);
    assert_eq!(effects, [Effect::Close { issue: ankh("9") }]);
    assert_eq!(w.missing_closes(), [Effect::Close { issue: ankh("9") }]);
    assert_eq!(w.missing_closes(), w.missing_closes(), "it repeats safely");
    w.apply(&Event::IssueSynced {
        issue: ankh("9"),
        title: "Reviewers repeat the lint".into(),
        milestone: None,
        depends_on: vec![],
        order: 9,
        closed: true,
    });
    assert!(w.missing_closes().is_empty());
}

#[test]
pub(crate) fn a_replay_started_by_an_earlier_run_is_lost_and_a_holdout_never_runs_twice() {
    let (mut w, analyst) = analysing();
    let id = offered(&mut w, &analyst, &offer(vec![rewrite("AGENTS.md")], &["w1"], &[]));
    step(&mut w);
    // Another run: the working set runs once more.
    let events = w.variant_events(NOW, RUN + 1);
    assert_eq!(kinds(&events), ["VariantReplayLost", "VariantReplayStarted"]);
    for e in &events {
        w.apply(e);
    }
    report_working(&mut w, id, win());
    step(&mut w);
    // The holdout was started under RUN; the next run loses it and judges a loss.
    let events = w.variant_events(NOW, RUN + 2);
    assert_eq!(kinds(&events), ["VariantReplayLost", "VariantJudged"]);
    for e in &events {
        w.apply(e);
    }
    assert_eq!(w.variants[&id].state, VariantState::Lost(VariantGate::Holdout));
    assert_eq!(w.variants[&id].tries(CaseSet::Holdout), 1);
    // A person overturns the loss: it goes live without a second holdout replay.
    let overturn = w
        .overturn_variant(None, id, VariantGate::Holdout, "the interruption was ours")
        .expect("accepted");
    let effects = w.apply(&overturn);
    assert!(matches!(effects.as_slice(), [Effect::Experiment { .. }]));
    assert_eq!(w.variants[&id].state, VariantState::Live);
    assert!(w.variant_events(NOW, RUN + 2).is_empty());
}

#[test]
pub(crate) fn an_analyst_reads_no_holdout_issue_and_no_holdout_case() {
    let (w, analyst) = analysing();
    assert!(w.hidden_from(Some(&analyst), &ankh("3")).is_some());
    assert!(w.hidden_from(Some(&analyst), &ankh("1")).is_none());
    assert!(w.hidden_from(None, &ankh("3")).is_none());
    assert!(w
        .cases_refusal(Some(&analyst), Some(&CaseId::new("h1")), None)
        .is_err());
    assert!(w
        .cases_refusal(Some(&analyst), None, Some(CaseSet::Holdout))
        .is_err());
    assert!(w
        .cases_refusal(Some(&analyst), Some(&CaseId::new("w1")), None)
        .is_ok());
    assert!(w
        .cases_refusal(None, Some(&CaseId::new("h1")), Some(CaseSet::Holdout))
        .is_ok());
    let by = Some(&analyst);
    let read = Command::Issue { issue: ankh("3") };
    assert!(w.check(by, &read).is_err());
    let read = Command::Notes {
        issue: Some(ankh("3")),
        kind: None,
        stage: None,
        search: None,
        project: None,
        after: None,
    };
    assert!(w.check(by, &read).is_err());
}
