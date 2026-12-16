//! Eval cases: the split, the canaries, the versions, a new merge, the build
//! slot and who may read them.

pub(crate) use crate::fixture::cases::{MAC, found, listed, ran, text, world};

pub use temet_work_model::fixture::cases::ankh;
pub(crate) use temet_work_model::fixture::cases::{HOLDOUT, WORKING};

use super::*;
use crate::event::Event;
use crate::ids::IssueId;
use crate::model::{IssueStep, StepKind};
use crate::tests_changed::RunOutcome;

/// A step of ankh's issue `key`, started from `base` with its text kept
/// under `text_key`.
fn step(key: &str, base: &str, text_key: &str) -> IssueStep {
    IssueStep {
        brief: None,
        runtime: None,
        model: None,
        effort: None,
        session: None,
        base: Some(base.into()),
        issue_text: Some(text_key.into()),
        corpus: None,
        feedback: None,
        by_loop: None,
        outcome_sent: None,
        agent: None,
        base_given: false,
        issue: IssueId::new("ankh", key),
        step: 1,
        stage: "plan".into(),
        seat: None,
        kind: StepKind::Session,
        machine: MachineId::new(MAC),
        started_ms: 1,
        ended_ms: Some(2),
        until_ms: None,
        result: None,
        version: 1,
        again: false,
        was: None,
        body: Default::default(),
    }
}

/// Finishes `key` as kept for implement.
fn keep(w: &mut World, key: &str) {
    w.apply(&found(key));
    w.apply(&text(key));
    w.apply(&ran(key, RunOutcome::Failed, RunOutcome::Passed));
}

fn case<'a>(w: &'a World, key: &str) -> &'a Case {
    w.cases.get(&(ankh(), key.to_string())).expect("the case")
}

#[test]
fn each_side_holds_up_to_five_canaries_of_its_own_kept_cases_whose_test_cannot_pass() {
    let mut w = world();
    let keys: Vec<&str> = HOLDOUT.iter().chain(WORKING.iter()).copied().collect();
    w.apply(&listed(&keys));
    for k in &keys {
        w.steps.insert(
            (IssueId::new("ankh", *k), 1),
            step(k, "start", &format!("sha256:{k}")),
        );
    }
    for k in &keys {
        keep(&mut w, k);
    }
    for s in [Side::Working, Side::Holdout] {
        let canaries: Vec<&Case> = w
            .cases_of(&ankh())
            .filter(|c| c.is_canary() && c.side == s)
            .collect();
        assert_eq!(canaries.len(), CANARIES_PER_SIDE, "{s:?}");
        for c in canaries {
            let source = case(&w, c.canary_of.as_deref().expect("its source"));
            assert_eq!(source.side, s);
            assert_eq!(c.command.as_deref(), Some(CANARY_COMMAND));
            assert_eq!(c.base, source.base);
            assert!(c.base.is_some());
            assert_eq!(c.text_key, source.text_key);
            assert!(c.text_key.is_some());
            assert!(c.kept() && c.finished());
        }
    }

    let mut w = world();
    let keys = ["1", "2", "3", "6"];
    w.apply(&listed(&keys));
    for k in keys {
        keep(&mut w, k);
    }
    let canaries = |s| {
        w.cases_of(&ankh())
            .filter(|c| c.is_canary() && c.side == s)
            .count()
    };
    assert_eq!(canaries(Side::Working), 3);
    assert_eq!(canaries(Side::Holdout), 1);
    let rows: Vec<CaseRow> = w
        .cases_of(&ankh())
        .map(|c| CaseRow {
            case: c.clone(),
            has_diff: true,
            has_text: true,
            review: false,
        })
        .collect();
    let list = list_text(&ankh(), &rows, false);
    assert!(
        list.contains("working: 3 cases, 3 kept, canaries: 3 of 5"),
        "{list}"
    );
    assert!(
        list.contains("holdout: 1 cases, 1 kept, canaries: 1 of 5"),
        "{list}"
    );
    assert!(
        !list.contains("6 [holdout]"),
        "holdout listed without --holdout: {list}"
    );
    assert!(list_text(&ankh(), &rows, true).contains("6 [holdout]"));
}

#[test]
fn a_finished_case_keeps_its_version_and_a_set_is_the_cases_at_or_below_one() {
    let mut w = world();
    w.apply(&listed(&["1", "2", "3"]));
    keep(&mut w, "1");
    let first = case(&w, "1").version.expect("a version");
    assert_eq!(w.case_version(&ankh()), first + 1);
    let set = |w: &World, v: u64| -> Vec<String> {
        w.cases_of(&ankh())
            .filter(|c| c.version.is_some_and(|x| x <= v))
            .map(|c| c.key.clone())
            .collect()
    };
    let before = set(&w, first + 1);
    keep(&mut w, "2");
    w.apply(&found("3"));
    w.apply(&text("3"));
    w.apply(&ran("3", RunOutcome::Passed, RunOutcome::Passed));
    assert_eq!(case(&w, "1").version, Some(first));
    w.apply(&ran("1", RunOutcome::Passed, RunOutcome::Passed));
    assert!(case(&w, "1").kept());
    assert_eq!(set(&w, first + 1), before);
    assert!(case(&w, "3").version > case(&w, "2").version);
    assert_eq!(
        case(&w, "3").implement,
        Some(Implement::Refused(Refusal::PassesAtBase))
    );
}

#[test]
fn a_change_with_no_test_file_or_command_is_refused_and_one_that_cannot_be_judged_is_tried_again() {
    let mut w = world();
    w.apply(&listed(&["1", "2"]));
    let mut none = found("1");
    if let Event::CaseFound { found, .. } = &mut none {
        found.tests.clear();
    }
    w.apply(&none);
    w.apply(&text("1"));
    assert_eq!(
        case(&w, "1").implement,
        Some(Implement::Refused(Refusal::NoTestFile))
    );
    assert!(case(&w, "1").finished());
    w.apply(&Event::SettingUnset {
        scope: Scope::Project(ankh()),
        role: None,
        key: CASE_TEST.into(),
        by: "person".into(),
    });
    w.apply(&found("2"));
    w.apply(&text("2"));
    assert_eq!(
        case(&w, "2").implement,
        Some(Implement::Refused(Refusal::NoTestCommand))
    );
    assert!(case(&w, "2").standing().contains("no case_test setting"));

    let mut w = world();
    w.apply(&listed(&["1", "2"]));
    w.apply(&found("1"));
    w.apply(&text("1"));
    w.apply(&ran("1", RunOutcome::NotRun, RunOutcome::NotRun));
    let c = case(&w, "1");
    assert!(!c.finished());
    assert_eq!(c.implement, None);
    assert_eq!(c.tries_in(1), 1);
    assert!(
        c.standing().starts_with("not finished: not run"),
        "{}",
        c.standing()
    );
    assert_eq!(w.current_case(&ankh()).map(|c| c.key.as_str()), Some("2"));
    w.apply(&Event::CaseRefused {
        project: ankh(),
        key: "2".into(),
        refusal: Refusal::NoMergedPull,
    });
    assert_eq!(w.current_case(&ankh()).map(|c| c.key.as_str()), Some("1"));
    w.apply(&ran("1", RunOutcome::NotRun, RunOutcome::NotRun));
    assert_eq!(w.current_case(&ankh()), None, "two tries in a pass");
    w.apply(&Event::CasesAsked { project: ankh() });
    w.apply(&listed(&[]));
    assert_eq!(w.current_case(&ankh()).map(|c| c.key.as_str()), Some("1"));
    w.apply(&ran("1", RunOutcome::Failed, RunOutcome::Passed));
    assert!(case(&w, "1").finished() && case(&w, "1").kept());
}

#[test]
fn an_issue_reaching_done_lists_the_project_again_for_its_case() {
    let mut w = world();
    w.apply(&listed(&[]));
    assert!(
        !w.missing()
            .start
            .iter()
            .any(|e| matches!(e, Effect::ListCases { .. }))
    );
    w.apply(&Event::IssueSynced {
        labels: None,
        issue: IssueId::new("ankh", "40"),
        title: "Mend the clacks".into(),
        milestone: None,
        depends_on: Vec::new(),
        order: 1,
        from_outside: false,
        closed: false,
    });
    assert!(
        !w.missing()
            .start
            .iter()
            .any(|e| matches!(e, Effect::ListCases { .. }))
    );
    w.apply(&Event::IssueSynced {
        labels: None,
        issue: IssueId::new("ankh", "40"),
        title: "Mend the clacks".into(),
        milestone: None,
        depends_on: Vec::new(),
        order: 1,
        from_outside: false,
        closed: true,
    });
    assert!(
        w.missing().start.contains(&Effect::ListCases {
            project: ankh(),
            since_ms: Some(1_000),
        }),
        "{:?}",
        w.missing().start
    );
    w.apply(&listed(&["40"]));
    assert_eq!(case(&w, "40").state, CaseState::Listed);
    assert!(w.missing().start.contains(&Effect::FindCase {
        project: ankh(),
        key: "40".into(),
        pull: Some("100".into()),
    }));
}

#[test]
fn cases_use_command_slots_and_leave_sessions_free() {
    let mut w = world();
    let machine = MachineId::new(MAC);
    w.apply(&Event::MachineSet {
        machine: machine.clone(),
        limits: crate::machine::Limits {
            commands: Some(1),
            sessions: Some(1),
            ..Default::default()
        },
    });
    w.apply(&listed(&["1"]));
    w.apply(&found("1"));
    let effect = Effect::RunCase {
        project: ankh(),
        key: "1".into(),
    };
    assert!(w.missing().start.contains(&effect));
    let slot = w.slot_for(&effect).unwrap();
    assert!(slot.command);
    assert_eq!(slot.machine, machine);
    w.active_slots.insert(slot.clone());
    assert!(w.slot_free(&machine));
    assert!(!w.missing().start.contains(&effect));
    w.active_slots.clear();
    assert!(w.missing().start.contains(&effect));
    w.apply(&Event::Held);
    assert!(!w.missing().start.contains(&effect));
    assert!(
        w.missing()
            .start
            .iter()
            .any(|e| matches!(e, Effect::ReadCaseText { .. }))
    );
    w.apply(&ran("1", RunOutcome::Failed, RunOutcome::Passed));
    assert_eq!(case(&w, "1").slot, None);
}

#[test]
fn a_case_prints_whole_with_its_plan_points_and_rulings() {
    let mut w = world();
    w.apply(&listed(&["1"]));
    keep(&mut w, "1");
    let whole = CaseWhole {
        case: case(&w, "1").clone(),
        diff: Some("+vimes_counts\n".into()),
        text: Some("The watch counts the bells.".into()),
        plan: Some(crate::model::Plan::default()),
        rounds: Vec::new(),
        rulings: Vec::new(),
        notes: Vec::new(),
    };
    let t = case_text(&whole);
    for want in [
        "kept for implement",
        "base: base-1",
        "head: head-1",
        "tests: tests/check.sh",
        "+vimes_counts",
        "The watch counts the bells.",
        "text from: merge",
    ] {
        assert!(t.contains(want), "{want} in {t}");
    }
}
