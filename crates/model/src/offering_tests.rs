use super::*;
use crate::event::Event;

#[test]
fn a_change_is_replayed_from_its_variant_file_and_recorded_brief_and_its_report_becomes_the_event()
{
    a_replays_report_becomes_the_offerings_event_on_its_stages_first_measure();
}

pub fn a_replays_report_becomes_the_offerings_event_on_its_stages_first_measure() {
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
