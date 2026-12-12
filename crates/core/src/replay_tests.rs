use super::*;
use crate::ids::{IssueId, MachineId};
use crate::model::StepKind;

fn run(case: &str, arm: Arm, measure: Measure, score: f64) -> Run {
    Run {
        case: case.into(),
        canary: false,
        arm,
        n: 0,
        scores: [(measure, score)].into(),
        left_out: Vec::new(),
        sessions: vec![SessionEnd {
            outcome: Outcome::Noted("done".into()),
            cost_cents: 100,
            elapsed_ms: 1_000,
        }],
    }
}

fn paired(diffs: &[f64]) -> Vec<Run> {
    diffs
        .iter()
        .enumerate()
        .flat_map(|(i, d)| {
            let case = format!("{}", i + 1);
            [
                run(&case, Arm::Variant, Measure::PointsFound, 0.5 + d),
                run(&case, Arm::Control, Measure::PointsFound, 0.5),
            ]
        })
        .collect()
}

fn report(stage: ReplayStage, runs: &[Run]) -> Report {
    Report::new("ankh", stage, 3, AskedBy::Person, 500, runs)
}

fn points(r: &Report) -> &MeasureResult {
    r.measures
        .iter()
        .find(|m| m.measure == Measure::PointsFound)
        .expect("points found")
}

#[test]
fn a_report_counts_and_scores_each_arms_runs_on_the_stages_first_measure() {
    an_interval_that_spans_zero_says_no_difference();
    a_report_gives_each_cases_mean_on_the_stages_first_measure_in_each_arm();
    a_lower_is_better_measure_reads_a_rise_as_worse();
    a_canary_pair_adds_nothing_to_a_measures_n();
    stopped_runs_are_counted_apart_and_not_scored();
    failed_and_timed_out_sessions_are_counted_per_arm();
}

fn an_interval_that_spans_zero_says_no_difference() {
    let r = report(ReplayStage::Review, &paired(&[0.2, -0.1, 0.1, -0.2]));
    assert_eq!(points(&r).finding, Finding::NoDifference);
    assert_eq!(points(&r).n, 4);
    assert!(r.text().contains("no difference"), "{}", r.text());

    let r = report(ReplayStage::Review, &paired(&[0.3, 0.4, 0.35, 0.3]));
    assert_eq!(points(&r).finding, Finding::Better);
    assert!(!r.text().contains(
        "points found: variant 0.84, control 0.50, difference +0.34 over 4 cases: no difference"
    ));

    let r = report(ReplayStage::Review, &paired(&[0.3]));
    assert_eq!(
        points(&r).finding,
        Finding::NoDifference,
        "one pair spans zero"
    );
    assert_eq!(points(&r).interval, None);
}

fn a_report_gives_each_cases_mean_on_the_stages_first_measure_in_each_arm() {
    let mut runs = paired(&[0.2, 0.4]);
    runs.push(run("1", Arm::Variant, Measure::PointsFound, 0.9));
    runs.push(run("3", Arm::Control, Measure::PointsFound, 0.1));
    let r = report(ReplayStage::Review, &runs);
    let case = |key: &str| r.cases.iter().find(|c| c.case == key).expect("a case");
    assert_eq!(case("1").variant, Some(0.8));
    assert_eq!(case("1").control, Some(0.5));
    assert_eq!(case("2").variant, Some(0.9));
    assert_eq!(case("3").variant, None);
    assert_eq!(case("3").control, Some(0.1));
    assert_eq!(r.cases.len(), 3);
}

fn a_lower_is_better_measure_reads_a_rise_as_worse() {
    let diffs = [0.3, 0.4, 0.35, 0.3];
    assert_eq!(finding(Measure::BlocksMerged, &diffs), Finding::Worse);
    assert_eq!(finding(Measure::PointsFound, &diffs), Finding::Better);
}

fn canary_runs(canary: bool) -> Vec<Run> {
    let mut runs = vec![
        run("1", Arm::Variant, Measure::HiddenTests, 1.0),
        run("1", Arm::Control, Measure::HiddenTests, 0.0),
        run("2", Arm::Variant, Measure::HiddenTests, 1.0),
        run("2", Arm::Control, Measure::HiddenTests, 1.0),
        run("canary-1", Arm::Variant, Measure::HiddenTests, 1.0),
        run("canary-1", Arm::Control, Measure::HiddenTests, 0.0),
    ];
    for r in &mut runs[4..] {
        r.canary = canary;
    }
    runs
}

#[test]
fn runs_alternate_within_their_budget_and_limit_and_a_variant_passing_a_canary_is_dropped() {
    a_variant_that_passes_a_canary_is_dropped();
    the_arms_alternate_and_canaries_run_in_implement_only();
    a_budget_starts_a_run_only_while_one_as_dear_fits();
    limit_is_the_smaller_of_the_setting_and_the_flag();
}

fn a_variant_that_passes_a_canary_is_dropped() {
    let r = report(ReplayStage::Implement, &canary_runs(true));
    assert_eq!(r.dropped.as_deref(), Some("canary-1"));
    assert!(r.measures.is_empty());
    assert!(
        r.text()
            .contains("passed canary canary-1: its results are dropped"),
        "{}",
        r.text()
    );

    let r = report(ReplayStage::Implement, &canary_runs(false));
    assert_eq!(r.dropped, None);
    let hidden = &r.measures[0];
    assert_eq!(hidden.measure, Measure::HiddenTests);
    assert_eq!(hidden.n, 3);
}

fn a_canary_pair_adds_nothing_to_a_measures_n() {
    let mut runs = canary_runs(true);
    runs[4].scores.insert(Measure::HiddenTests, 0.0);
    let r = report(ReplayStage::Implement, &runs);
    assert_eq!(r.dropped, None);
    assert_eq!(r.measures[0].n, 2);
    assert_eq!(r.variant.runs, 3, "the canary's runs still cost");
}

fn stopped_runs_are_counted_apart_and_not_scored() {
    let mut runs = paired(&[0.1, 0.2]);
    runs[0].sessions[0].outcome = Outcome::Stopped;
    let r = report(ReplayStage::Review, &runs);
    assert_eq!(points(&r).n, 1);
    assert_eq!(r.variant.stopped, 1);
}

fn failed_and_timed_out_sessions_are_counted_per_arm() {
    let mut runs = paired(&[0.1, 0.2]);
    runs[0].sessions[0].outcome = Outcome::TimedOut;
    runs[1].sessions[0].outcome = Outcome::Failed("the session ended with no result".into());
    let r = report(ReplayStage::Review, &runs);
    assert_eq!((r.variant.timed_out, r.variant.failed), (1, 0));
    assert_eq!((r.control.timed_out, r.control.failed), (0, 1));
}

fn limit_is_the_smaller_of_the_setting_and_the_flag() {
    assert_eq!(limit("ankh", 500, 300), Ok(300));
    assert_eq!(limit("ankh", 200, 300), Ok(200));
    let refused = limit("ankh", 0, 300).expect_err("refused at 0");
    assert!(refused.contains("replay_budget is 0 for ankh"), "{refused}");
}

#[test]
fn asked_by_is_parsed_and_named_in_the_report() {
    asked_by_parses_gate_and_person_and_refuses_the_rest();
    a_report_names_who_asked_in_text_and_json();
}

fn asked_by_parses_gate_and_person_and_refuses_the_rest() {
    assert_eq!(AskedBy::parse("person"), Ok(AskedBy::Person));
    assert_eq!(
        AskedBy::parse("gate:gate-1"),
        Ok(AskedBy::Gate("gate-1".into()))
    );
    for bad in [
        "gate:",
        "gate:a b",
        "vimes",
        "gate:x/y",
        &format!("gate:{}", "a".repeat(101)),
    ] {
        assert!(AskedBy::parse(bad).is_err(), "{bad}");
    }
}

fn a_report_names_who_asked_in_text_and_json() {
    let r = Report::new(
        "ankh",
        ReplayStage::Plan,
        1,
        AskedBy::Gate("gate-1".into()),
        300,
        &[],
    );
    assert!(r.text().contains("gate record gate-1"), "{}", r.text());
    let json = serde_json::to_string(&r).expect("json");
    assert!(json.contains(r#""asked_by":{"gate":"gate-1"}"#), "{json}");
    let back: Report = serde_json::from_str(&json).expect("a report");
    assert_eq!(back, r);
    let refused = Report::refused("ankh", ReplayStage::Plan, AskedBy::Person, "why".into());
    assert!(refused.text().contains("No run started: why"));
}

fn the_arms_alternate_and_canaries_run_in_implement_only() {
    let cases = [
        CaseRef {
            key: "1".into(),
            canary: false,
        },
        CaseRef {
            key: "canary-1".into(),
            canary: true,
        },
    ];
    let order: Vec<(String, Arm, u32)> = schedule(ReplayStage::Implement, &cases, 2)
        .into_iter()
        .map(|p| (p.case, p.arm, p.n))
        .collect();
    assert_eq!(
        order[..4],
        [
            ("1".to_string(), Arm::Variant, 0),
            ("1".to_string(), Arm::Control, 0),
            ("1".to_string(), Arm::Variant, 1),
            ("1".to_string(), Arm::Control, 1),
        ]
    );
    assert_eq!(order.len(), 8);
    assert_eq!(schedule(ReplayStage::Plan, &cases, 1).len(), 2);
}

fn a_budget_starts_a_run_only_while_one_as_dear_fits() {
    let mut b = Budget::new(250);
    assert!(b.may_start());
    b.add(100);
    assert!(b.may_start());
    b.add(100);
    assert!(!b.may_start(), "200 + 100 > 250");
    let b = Budget::new(150);
    assert!(!b.reached(80));
    assert!(b.reached(160));
    assert!(!Budget::new(0).may_start());
}

#[test]
fn review_points_verdicts_and_rounds_are_read_for_scoring() {
    points_are_matched_by_path_and_near_line_or_by_item();
    a_verdict_line_reads_pass_or_revise();
    rounds_pair_each_reviewed_step_with_the_reviews_after_it();
}

fn points_are_matched_by_path_and_near_line_or_by_item() {
    let recorded = Point::parse_all(
        "1. src/socket.rs:120 refuses nothing.\n2. `steps::World::start_step` drops the base.\n3. docs/commands.md is stale.",
    );
    assert_eq!(recorded.len(), 3, "{recorded:?}");
    let found = Point::parse_all("1. (src/socket.rs:128) has no admit\n2. crates/x/lib.rs:1");
    assert_eq!(points_found(&found, &recorded), Some(1.0 / 3.0));
    let far = Point::parse_all("src/socket.rs:140");
    assert_eq!(points_found(&far, &recorded), Some(0.0));
    assert_eq!(points_found(&found, &[]), None);
    assert_eq!(
        Point::parse_all("see https://example.com/a.html"),
        Vec::new()
    );
}

fn a_verdict_line_reads_pass_or_revise() {
    assert_eq!(verdict("points\n\nVerdict: PASS\n"), Some(true));
    assert_eq!(verdict("**Verdict: REVISE**"), Some(false));
    assert_eq!(verdict("no verdict"), None);
}

fn read(path: &str) -> Result<String, String> {
    Ok(format!("text of {path}"))
}

#[test]
fn a_variant_makes_one_kind_of_change_to_every_sessions_brief_and_scorers_go_with_plans() {
    a_variant_makes_one_kind_of_change();
    a_runtime_runs_every_session_and_an_end_piece_goes_before_stop();
    a_withhold_and_a_replace_go_into_the_spans_of_each_sessions_recorded_brief();
    a_variant_applies_to_every_session_and_only_pieces_come_back();
    a_scorer_goes_with_a_plan_replay_only();
}

fn a_variant_makes_one_kind_of_change() {
    let stage = ReplayStage::Implement;
    assert_eq!(
        Variant::parse(r#"brief = "b.md""#, stage, &read),
        Ok(Variant::Brief("b.md".into()))
    );
    let pieces = Variant::parse(
        "[[piece]]\nin = \"config\"\npath = \"rules/watch.md\"\ndo = \"add\"\nfrom = \"w.md\"\n",
        stage,
        &read,
    )
    .expect("pieces");
    let Variant::Pieces(p) = &pieces else {
        panic!("{pieces:?}")
    };
    assert_eq!(p[0].text.as_deref(), Some("text of w.md"));
    for (text, why) in [
        ("brief = \"b.md\"\nmodel = \"hex\"", "exactly one kind"),
        ("", "exactly one kind"),
        ("colour = \"red\"", "unknown field"),
        ("reviewers = [\"a\"]", "has one session"),
        (
            "[[piece]]\nin = \"brief\"\npath = \"stop\"\ndo = \"withhold\"\n",
            "a person's way to halt an agent",
        ),
        (
            "[[piece]]\nin = \"brief\"\npath = \"end\"\ndo = \"withhold\"\n",
            "can only be added to",
        ),
    ] {
        let err = Variant::parse(text, stage, &read).expect_err(text);
        assert!(err.contains(why), "{text}: {err}");
    }
    let err = Variant::parse("agent = \"a\"", ReplayStage::Review, &read).expect_err("agent");
    assert!(err.contains("has reviewers"), "{err}");
}

fn a_runtime_runs_every_session_and_an_end_piece_goes_before_stop() {
    let stage = ReplayStage::Review;
    let control = Setup {
        sessions: vec![
            Session {
                brief: format!("review it\n\n{}", crate::brief::STOP),
                ..session(Some("a"))
            },
            session(Some("b")),
        ],
    };
    let runtime = Variant::parse("runtime = \"beta\"", stage, &read).expect("a runtime");
    let (moved, pieces) = runtime.apply(&control, None).expect("applied");
    assert!(pieces.is_empty());
    assert!(moved.sessions.iter().all(|s| s.runtime == "beta"));
    assert!(moved.sessions.iter().all(|s| s.model == "sonnet"));
    let end = Variant::parse(
        "[[piece]]\nin = \"brief\"\npath = \"end\"\ndo = \"add\"\ntext = \"Ring the bell.\"\n\
         [[piece]]\nin = \"config\"\npath = \"rules/watch.md\"\ndo = \"add\"\ntext = \"x\"\n",
        stage,
        &read,
    )
    .expect("pieces");
    let (ended, pieces) = end.apply(&control, None).expect("applied");
    assert_eq!(
        ended.sessions[0].brief,
        format!("review it\n\nRing the bell.\n\n{}", crate::brief::STOP)
    );
    assert_eq!(ended.sessions[1].brief, "review it\n\nRing the bell.\n\n");
    assert_eq!(pieces.len(), 1);
    assert_eq!(pieces[0].path, "rules/watch.md");
    let err = Variant::parse("runtime = \"no way\"", stage, &read).expect_err("a bad name");
    assert!(err.contains("not a runtime name"), "{err}");
}

fn session(agent: Option<&str>) -> Session {
    Session {
        runtime: "alpha".into(),
        model: "sonnet".into(),
        effort: Some("high".into()),
        agent: agent.map(String::from),
        brief: "review it".into(),
        spans: Vec::new(),
    }
}

fn a_withhold_and_a_replace_go_into_the_spans_of_each_sessions_recorded_brief() {
    let span = |passage: &str, start: usize, end: usize| crate::variants::Span {
        passage: passage.into(),
        start,
        end,
    };
    let (head, notes, own) = ("Review it.\n", "Record notes.\n\n", "Keep the rota.\n\n");
    let stop = format!("\n\n{}", crate::brief::STOP);
    let rules = "\n\nRule one.\n";
    let brief = format!("{head}{notes}{own}{stop}{rules}");
    let (n, o) = (
        head.len() + notes.len(),
        head.len() + notes.len() + own.len(),
    );
    let recorded = Session {
        spans: vec![
            span("notes", head.len(), n),
            span("project:rota", n, o),
            span("end", o, o),
            span("rules", brief.len() - rules.len(), brief.len()),
        ],
        brief: brief.clone(),
        ..session(Some("a"))
    };
    let control = Setup {
        sessions: vec![recorded, session(Some("b"))],
    };
    let v = Variant::parse(
        "[[piece]]\nin = \"brief\"\npath = \"notes\"\ndo = \"withhold\"\n\
         [[piece]]\nin = \"brief\"\npath = \"rules\"\ndo = \"replace\"\ntext = \"One rule.\"\n\
         [[piece]]\nin = \"brief\"\npath = \"end\"\ndo = \"add\"\ntext = \"Ring the bell.\"\n",
        ReplayStage::Review,
        &read,
    )
    .expect("pieces");
    let only_first = Setup {
        sessions: control.sessions[..1].to_vec(),
    };
    let (shaped, folders) = v.apply(&only_first, None).expect("applied");
    assert!(folders.is_empty());
    let s = &shaped.sessions[0];
    assert_eq!(
        s.brief,
        format!("{head}{own}Ring the bell.\n\n{stop}One rule.\n\n")
    );
    for moved in &s.spans {
        assert!(s.brief.get(moved.start..moved.end).is_some(), "{moved:?}");
    }
    let rules = s
        .spans
        .iter()
        .find(|x| x.passage == "rules")
        .expect("rules");
    assert_eq!(&s.brief[rules.start..rules.end], "One rule.\n\n");
    let why = v.apply(&control, None).expect_err("no spans on b");
    assert!(why.contains("session 2 of the control"), "{why}");
    assert!(why.contains("marks no passage notes"), "{why}");
}

fn a_variant_applies_to_every_session_and_only_pieces_come_back() {
    let control = Setup {
        sessions: vec![
            session(Some("plan-architect")),
            session(Some("plan-specialist")),
        ],
    };
    let v = Variant::parse(
        "reviewers = [\"code-reviewer\", \"plan-architect\"]\nmodel = \"opus\"",
        ReplayStage::Review,
        &read,
    )
    .expect("a variant");
    let (setup, pieces) = v.apply(&control, None).expect("applied");
    assert!(pieces.is_empty());
    assert_eq!(setup.sessions.len(), 2);
    assert_eq!(setup.sessions[0].agent.as_deref(), Some("code-reviewer"));
    assert!(setup.sessions.iter().all(|s| s.model == "opus"));
    let (setup, _) = Variant::Brief("b.md".into())
        .apply(&control, Some("new brief"))
        .expect("applied");
    assert!(setup.sessions.iter().all(|s| s.brief == "new brief"));
    let p = Variant::parse(
        "[[piece]]\nin = \"work\"\npath = \"AGENTS.md\"\ndo = \"withhold\"\n",
        ReplayStage::Review,
        &read,
    )
    .expect("pieces");
    let (setup, pieces) = p.apply(&control, None).expect("applied");
    assert_eq!(setup, control);
    assert_eq!(pieces.len(), 1);
}

fn a_scorer_goes_with_a_plan_replay_only() {
    let text = "runtime = \"alpha\"\nmodel = \"sonnet\"\nbrief = \"plan.md\"\n[scorer]\nruntime = \"alpha\"\nmodel = \"opus\"\nbrief = \"pr.md\"\nreviewers = [\"plan-architect\", \"plan-specialist\"]\n";
    let spec = ControlSpec::parse(text, ReplayStage::Plan, &read).expect("a control");
    assert_eq!(
        spec.stage.expect("a stage").sessions[0].brief,
        "text of plan.md"
    );
    assert_eq!(spec.scorer.expect("a scorer").sessions.len(), 2);
    for stage in [
        ReplayStage::PlanReview,
        ReplayStage::Review,
        ReplayStage::Implement,
    ] {
        let err = ControlSpec::parse(text, stage, &read).expect_err("refused");
        assert!(
            err.contains("[scorer] goes with a plan replay only"),
            "{err}"
        );
    }
    let err = ControlSpec::parse("model = \"opus\"", ReplayStage::Plan, &read).expect_err("half");
    assert!(err.contains("runtime, model and brief together"), "{err}");
}

fn step(n: u32, stage: &str, started: u64, ended: u64, runtime: Option<&str>) -> IssueStep {
    IssueStep {
        issue: IssueId::new("ankh", "7"),
        step: n,
        stage: stage.into(),
        seat: None,
        kind: StepKind::Session,
        machine: MachineId::new("omit"),
        started_ms: started,
        ended_ms: Some(ended),
        until_ms: None,
        result: Some(StepResult::Note(format!("note-{n}"))),
        version: 2,
        again: false,
        was: None,
        body: serde_json::Map::new(),
        brief: Some("brief-key".into()),
        runtime: runtime.map(String::from),
        model: Some("sonnet".into()),
        effort: None,
        session: None,
        base: None,
        base_given: false,
        agent: Some("plan-architect".into()),
        issue_text: None,
        corpus: None,
        feedback: None,
        by_loop: None,
        outcome_sent: None,
    }
}

fn rounds_pair_each_reviewed_step_with_the_reviews_after_it() {
    let steps = vec![
        step(1, "plan", 0, 10, Some("alpha")),
        step(2, "plan-review", 11, 20, Some("alpha")),
        step(3, "plan-review", 12, 20, Some("alpha")),
        step(4, "plan", 30, 40, Some("alpha")),
        step(5, "plan-review", 41, 50, Some("alpha")),
        step(6, "plan-review", 42, 50, Some("alpha")),
    ];
    let rounds = rounds(&steps, ReplayStage::PlanReview);
    assert_eq!(rounds.len(), 2);
    assert_eq!(rounds[0].reviewed.step, 1);
    assert_eq!(
        rounds[0].reviews.iter().map(|s| s.step).collect::<Vec<_>>(),
        [2, 3]
    );
    assert_eq!(
        rounds[1].reviews.iter().map(|s| s.step).collect::<Vec<_>>(),
        [5, 6]
    );
    let text = |_: &str| Some("the brief".to_string());
    let setup = newest_setup(&steps, &text, ReplayStage::PlanReview).expect("a setup");
    assert_eq!(setup.sessions.len(), 2);
    assert_eq!(setup.sessions[0].agent.as_deref(), Some("plan-architect"));
}

#[test]
fn a_replay_launches_from_the_cases_recorded_setup_and_config_within_its_budget() {
    newest_setup_refuses_a_step_with_no_runtime();
    a_launch_names_the_result_file_and_forbids_a_push();
    replay_budget_is_0_built_in_a_count_and_a_projects_value_wins();
    the_original_config_is_the_earliest_step_of_the_stage_on_the_cases_issue();
    recorded_files_come_first_and_a_variants_add_appends_to_their_text();
}

fn newest_setup_refuses_a_step_with_no_runtime() {
    let steps = vec![step(1, "implement", 0, 10, None)];
    let text = |_: &str| Some("the brief".to_string());
    let err = newest_setup(&steps, &text, ReplayStage::Implement).expect_err("no runtime");
    assert!(err.contains("records no runtime"), "{err}");
    let err = newest_setup(&[], &text, ReplayStage::Plan).expect_err("none");
    assert!(err.contains("no finished plan step"), "{err}");
}

fn a_launch_names_the_result_file_and_forbids_a_push() {
    let text = Launch {
        stage: ReplayStage::Review,
        title: "Sam Vimes's rota",
        issue_text: "Add the night watch.",
        plan: Some("the plan"),
        input: Some("base abc, head def"),
        brief: "Review it.",
        result_path: "/tmp/result.md",
    }
    .text();
    for want in [
        "/tmp/result.md",
        "do not push",
        "Verdict: PASS",
        "the plan",
        "base abc",
    ] {
        assert!(text.contains(want), "{want}: {text}");
    }
}

fn replay_budget_is_0_built_in_a_count_and_a_projects_value_wins() {
    use crate::event::Event;
    use crate::ids::ProjectId;
    use crate::settings::{Scope, Value};
    assert_eq!(
        crate::settings::builtin(REPLAY_BUDGET),
        Some(Value::Number(0))
    );
    assert_eq!(
        crate::settings::parse_value(REPLAY_BUDGET, "0"),
        Ok(Value::Number(0))
    );
    for bad in ["-1", "ten", "1.5"] {
        assert!(
            crate::settings::parse_value(REPLAY_BUDGET, bad).is_err(),
            "{bad}"
        );
    }
    let spec = crate::settings::spec(REPLAY_BUDGET).expect("a setting");
    assert!(matches!(spec.agents, crate::settings::Agents::MayNot(_)));
    let ankh = ProjectId::new("ankh");
    let set = |scope, n| Event::SettingSet {
        scope,
        role: None,
        key: REPLAY_BUDGET.into(),
        value: Value::Number(n),
        by: "person".into(),
    };
    let (w, _) = crate::World::replay(&[
        set(Scope::Global, 200),
        set(Scope::Project(ankh.clone()), 500),
    ]);
    let got = w
        .resolve(&Scope::Project(ankh), None, REPLAY_BUDGET)
        .expect("resolved");
    assert_eq!(got.value, Value::Number(500));
    let quirm = w.resolve(
        &Scope::Project(ProjectId::new("quirm")),
        None,
        REPLAY_BUDGET,
    );
    assert_eq!(quirm.expect("resolved").value, Value::Number(200));
}

fn half(path: &str) -> crate::corpus::Half {
    crate::corpus::Half {
        from: "~/.alpha".into(),
        files: vec![crate::corpus::CorpusFile {
            path: path.into(),
            sha256: "a".repeat(64),
            size: 10,
            kept: true,
        }],
        why: None,
    }
}

fn the_original_config_is_the_earliest_step_of_the_stage_on_the_cases_issue() {
    let mut first = step(1, "implement", 10, 20, Some("alpha"));
    first.corpus = Some(crate::corpus::Corpus {
        config: Some(half("rules/first.md")),
        work: None,
    });
    let mut later = step(2, "implement", 30, 40, Some("alpha"));
    later.corpus = Some(crate::corpus::Corpus {
        config: Some(half("rules/later.md")),
        work: None,
    });
    let mut plan = step(3, "plan", 0, 5, Some("alpha"));
    plan.corpus = later.corpus.clone();
    let steps = vec![later, plan, first];
    let got = original_config(&steps, "7", ReplayStage::Implement).expect("a half");
    assert_eq!(got.files[0].path, "rules/first.md");
    assert!(original_config(&steps, "8", ReplayStage::Implement).is_none());
    assert!(original_config(&steps, "7", ReplayStage::Review).is_none());
}

fn recorded_files_come_first_and_a_variants_add_appends_to_their_text() {
    let recorded = vec![("rules/watch.md".to_string(), "Lamps at dusk.\n".to_string())];
    let add = Piece {
        place: Place::Config,
        path: "rules/watch.md".into(),
        action: Do::Add,
        text: Some("And at dawn.".into()),
    };
    let withhold = Piece {
        place: Place::Config,
        path: "RULES.md".into(),
        action: Do::Withhold,
        text: None,
    };
    let pieces = with_recorded(&recorded, &[add, withhold.clone()]);
    assert_eq!(pieces.len(), 3);
    assert_eq!(pieces[0].action, Do::Replace);
    assert_eq!(pieces[0].text.as_deref(), Some("Lamps at dusk.\n"));
    assert_eq!(
        pieces[1].text.as_deref(),
        Some("Lamps at dusk.\n\nAnd at dawn.")
    );
    assert_eq!(pieces[2], withhold);
    assert_eq!(with_recorded(&recorded, &[]).len(), 1);
}
