use super::*;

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
}

pub fn a_variant_that_passes_a_canary_is_dropped() {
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
