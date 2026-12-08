//! Eval cases: the split, the canaries, the versions, a new merge, the build
//! slot and who may read them.

use super::*;
use crate::claims::Claims;
use crate::command::Command;
use crate::event::Event;
use crate::ids::{AgentId, FolderId, GroupId, IssueId};
use crate::model::{IssueStep, StepKind};
use crate::sender::{Peer, Sender};
use crate::settings::Value;
use crate::tests_changed::{RunOutcome, TestRun};

const MAC: &str = "mac";

fn ankh() -> ProjectId {
    ProjectId::new("ankh")
}

/// The keys of ankh whose case is in the holdout, from the fixed hash.
const HOLDOUT: [&str; 7] = ["6", "8", "11", "14", "23", "29", "37"];

/// The keys of ankh whose case is in the working set.
const WORKING: [&str; 7] = ["1", "2", "3", "4", "5", "7", "9"];

/// Project ankh with a work folder on the Mac, its `case_test` set, and its
/// cases asked for.
fn world() -> World {
    let mut w = World::default();
    for e in [
        Event::ProjectAdded {
            project: ankh(),
            tracker: "fake".into(),
            name: "ankh-morpork/watch".into(),
            code_host: None,
            repo: None,
        },
        Event::FolderAdded {
            folder: FolderId::new("w1"),
            project: ankh(),
            machine: MachineId::new(MAC),
            path: "/srv/ankh/w1".into(),
            kind: Default::default(),
        },
        Event::SettingSet {
            scope: Scope::Project(ankh()),
            role: None,
            key: CASE_TEST.into(),
            value: Value::Text("sh tests/check.sh".into()),
            by: "person".into(),
        },
        Event::CasesAsked { project: ankh() },
    ] {
        w.apply(&e);
    }
    w
}

fn listed(keys: &[&str]) -> Event {
    Event::CasesListed {
        project: ankh(),
        at_ms: 1_000,
        listed: keys
            .iter()
            .enumerate()
            .map(|(n, k)| Listed {
                key: k.to_string(),
                pulls: vec![format!("{}", 100 + n)],
                merged_ms: 10 + n as u64,
            })
            .collect(),
    }
}

fn found(key: &str) -> Event {
    Event::CaseFound {
        project: ankh(),
        key: key.into(),
        found: Found {
            pull: format!("1{key}"),
            pull_ref: format!("refs/pull/1{key}/head"),
            head: format!("head-{key}"),
            merge: format!("merge-{key}"),
            base: format!("base-{key}"),
            tests: vec!["tests/check.sh".into()],
            merged_ms: 0,
        },
    }
}

fn run(base: RunOutcome, head: RunOutcome) -> BugRun {
    BugRun {
        command: "sh tests/check.sh".into(),
        base: "b".into(),
        head: "h".into(),
        at_base: TestRun {
            outcome: base,
            tail: "the base said so".into(),
        },
        at_head: TestRun {
            outcome: head,
            tail: "the head said so".into(),
        },
    }
}

fn ran(key: &str, base: RunOutcome, head: RunOutcome) -> Event {
    Event::CaseRan {
        project: ankh(),
        key: key.into(),
        run: run(base, head),
    }
}

fn text(key: &str) -> Event {
    Event::CaseText {
        project: ankh(),
        key: key.into(),
        from: Ok(TextFrom::Merge),
    }
}

/// A step of ankh's issue `key`, started from `base` with its text kept
/// under `text_key`.
fn step(key: &str, base: &str, text_key: &str) -> IssueStep {
    IssueStep {
        brief: None,
        spans: Vec::new(),
        runtime: None,
        model: None,
        effort: None,
        session: None,
        base: Some(base.into()),
        issue_text: Some(text_key.into()),
        corpus: None,
        feedback: None,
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
fn each_case_is_on_the_side_its_fixed_hash_gives_every_time() {
    for k in HOLDOUT {
        assert_eq!(side(&ankh(), k), Side::Holdout, "ankh#{k}");
    }
    for k in WORKING {
        assert_eq!(side(&ankh(), k), Side::Working, "ankh#{k}");
    }
    for n in 0..200 {
        let k = n.to_string();
        assert_eq!(side(&ankh(), &k), side(&ankh(), &k));
    }
    let holdout = (0..1000)
        .filter(|n| side(&ankh(), &n.to_string()) == Side::Holdout)
        .count();
    assert!((150..=250).contains(&holdout), "{holdout} of 1000");
}

#[test]
fn the_judge_keeps_only_a_test_that_fails_at_the_base_and_passes_at_the_head() {
    use RunOutcome::{Failed, NotRun, Passed};
    assert_eq!(judge(&run(Failed, Passed)), Ok(()));
    assert_eq!(judge(&run(Passed, Passed)), Err(Refusal::PassesAtBase));
    assert_eq!(
        judge(&run(Failed, Failed)),
        Err(Refusal::FailsAtHead {
            tail: "the head said so".into()
        })
    );
    let not_run = judge(&run(NotRun, NotRun)).unwrap_err();
    assert!(!not_run.is_final(), "{not_run:?}");
    let mut cut = run(Failed, NotRun);
    cut.at_head.tail = "Compiling ankh\n  SIGTERM (1/2) watch::rota\n\nit ran over its limit of 600 s and was ended\n".into();
    assert_eq!(
        judge(&cut).unwrap_err().reason(),
        "not run: at the head: it ran over its limit of 600 s and was ended"
    );
    assert!(!judge(&run(Failed, NotRun)).unwrap_err().is_final());
    assert_eq!(Refusal::PassesAtBase.reason(), "passes at the base commit");
}

#[test]
fn each_side_holds_five_canaries_of_its_own_kept_cases_whose_test_cannot_pass() {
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
}

#[test]
fn a_side_with_fewer_kept_cases_has_as_many_canaries_as_kept_cases() {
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
fn a_change_with_no_test_file_or_no_command_is_refused_with_its_reason() {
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
        issue: IssueId::new("ankh", "40"),
        title: "Mend the clacks".into(),
        milestone: None,
        depends_on: Vec::new(),
        order: 1,
        closed: false,
    });
    assert!(
        !w.missing()
            .start
            .iter()
            .any(|e| matches!(e, Effect::ListCases { .. }))
    );
    w.apply(&Event::IssueSynced {
        issue: IssueId::new("ankh", "40"),
        title: "Mend the clacks".into(),
        milestone: None,
        depends_on: Vec::new(),
        order: 1,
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
fn a_case_takes_a_free_slot_only_when_no_issue_waits_for_one_and_its_run_frees_it() {
    let mut w = world();
    w.apply(&Event::MachineSet {
        machine: MachineId::new(MAC),
        slots: Some(1),
    });
    w.apply(&listed(&["1"]));
    w.apply(&found("1"));
    assert_eq!(case(&w, "1").slot, Some(MachineId::new(MAC)));
    assert_eq!(w.slots_in_use(&MachineId::new(MAC)), 1);
    assert!(!w.slot_spare(&MachineId::new(MAC)));
    assert!(w.slot_free(&MachineId::new(MAC)));
    assert!(w.missing().start.contains(&Effect::RunCase {
        project: ankh(),
        key: "1".into(),
    }));
    w.apply(&ran("1", RunOutcome::Failed, RunOutcome::Passed));
    assert_eq!(case(&w, "1").slot, None);
    assert!(w.slot_spare(&MachineId::new(MAC)));
}

#[test]
fn an_issue_that_wants_the_slot_a_case_holds_gets_it_at_once() {
    let mut w = world();
    let mac = MachineId::new(MAC);
    w.apply(&Event::MachineSet {
        machine: mac.clone(),
        slots: Some(1),
    });
    let fifty = IssueId::new("ankh", "50");
    w.apply(&Event::IssueSynced {
        issue: fifty.clone(),
        title: "Wind the clock".into(),
        milestone: None,
        depends_on: Vec::new(),
        order: 1,
        closed: false,
    });
    w.apply(&listed(&["1"]));
    w.apply(&found("1"));
    assert_eq!(case(&w, "1").slot, Some(mac.clone()));
    if let Some(i) = w.issues.get_mut(&fifty) {
        i.stage = crate::model::Stage::Working;
        i.folder = Some(FolderId::new("w1"));
    }
    w.apply(&Event::MachineSet {
        machine: mac.clone(),
        slots: Some(1),
    });
    assert_eq!(w.slot_holders.get(&fifty), Some(&mac));
    assert_eq!(w.slot_short(&w.issues[&fifty]), None);
    assert_eq!(case(&w, "1").slot, Some(mac.clone()));
    assert_eq!(w.slots_in_use(&mac), 2);
    w.apply(&ran("1", RunOutcome::Failed, RunOutcome::Passed));
    assert_eq!(w.slots_in_use(&mac), 1);
}

#[test]
fn a_case_waits_while_an_issue_holds_or_wants_the_slot() {
    let mut w = world();
    w.apply(&Event::MachineSet {
        machine: MachineId::new(MAC),
        slots: Some(1),
    });
    let fifty = IssueId::new("ankh", "50");
    w.apply(&Event::IssueSynced {
        issue: fifty.clone(),
        title: "Wind the clock".into(),
        milestone: None,
        depends_on: Vec::new(),
        order: 1,
        closed: false,
    });
    if let Some(i) = w.issues.get_mut(&fifty) {
        i.stage = crate::model::Stage::Working;
        i.folder = Some(FolderId::new("w1"));
    }
    w.apply(&listed(&["1"]));
    assert_eq!(w.slot_holders.get(&fifty), Some(&MachineId::new(MAC)));
    w.apply(&found("1"));
    assert_eq!(case(&w, "1").slot, None);
    assert!(
        !w.missing()
            .start
            .iter()
            .any(|e| matches!(e, Effect::RunCase { .. }))
    );
    if let Some(i) = w.issues.get_mut(&fifty) {
        i.stage = crate::model::Stage::Done;
        i.folder = None;
    }
    w.apply(&Event::Held);
    assert_eq!(case(&w, "1").slot, Some(MachineId::new(MAC)));
    assert!(
        !w.missing()
            .start
            .iter()
            .any(|e| matches!(e, Effect::RunCase { .. }))
    );
    assert!(
        w.missing()
            .start
            .iter()
            .any(|e| matches!(e, Effect::ReadCaseText { .. }))
    );
}

#[test]
fn a_case_that_cannot_be_judged_is_tried_again_and_not_refused_for_good() {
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
fn case_effects_are_carried_out_only_under_the_projects_claim() {
    let mut w = world();
    let effects = [
        Effect::ListCases {
            project: ankh(),
            since_ms: None,
        },
        Effect::FindCase {
            project: ankh(),
            key: "1".into(),
            pull: None,
        },
        Effect::ReadCaseText {
            project: ankh(),
            key: "1".into(),
            at_ms: 0,
        },
        Effect::RunCase {
            project: ankh(),
            key: "1".into(),
        },
    ];
    w.claims = Some(Claims {
        daemon: "uberwald".into(),
        others: [(crate::Stream::Project(ankh()), "lancre".to_string())].into(),
        ..Claims::default()
    });
    for e in &effects {
        assert!(!w.acts_on(e), "{e:?}");
    }
    w.claims = Some(Claims {
        daemon: "uberwald".into(),
        projects: [ankh()].into(),
        ..Claims::default()
    });
    for e in &effects {
        assert!(w.acts_on(e), "{e:?}");
    }
}

#[test]
fn no_case_event_reaches_a_watch_client() {
    let w = world();
    for e in [
        Event::CasesAsked { project: ankh() },
        listed(&["1"]),
        found("1"),
        text("1"),
        ran("1", RunOutcome::Failed, RunOutcome::Passed),
        Event::CaseRefused {
            project: ankh(),
            key: "1".into(),
            refusal: Refusal::TooLarge,
        },
    ] {
        assert_eq!(crate::reply::news(&e), None, "{e:?}");
        assert_eq!(w.stream(&e), crate::Stream::Project(ankh()));
    }
}

#[test]
fn only_a_person_may_read_or_build_cases() {
    let mut w = world();
    w.apply(&Event::AgentStarted {
        effort: None,
        brief: None,
        base: None,
        issue_text: None,
        agent: AgentId::new("author-1"),
        group: GroupId::new("watch"),
        role: crate::model::Role::Author,
        issue: Some(IssueId::new("ankh", "1")),
        machine: MachineId::new(MAC),
        folder: None,
        secret_digest: Some(crate::sender::Digest("a".repeat(64))),
        runtime: None,
        model: None,
        session_id: None,
    });
    let reads = [
        Command::Cases {
            project: ankh(),
            holdout: false,
            case: None,
            json: true,
        },
        Command::Cases {
            project: ankh(),
            holdout: true,
            case: Some("1".into()),
            json: false,
        },
        Command::BuildCases { project: ankh() },
    ];
    let agent = Sender {
        by: Some(AgentId::new("author-1")),
        proof: Some(crate::sender::Digest("a".repeat(64))),
        peer: Peer::NONE,
    };
    let secret_only = Sender {
        by: None,
        proof: Some(crate::sender::Digest("a".repeat(64))),
        peer: Peer::Person,
    };
    let nobody = Sender {
        by: None,
        proof: None,
        peer: Peer::NONE,
    };
    let person = Sender {
        by: None,
        proof: None,
        peer: Peer::Person,
    };
    for c in &reads {
        assert!(w.admit(&agent, c).is_err(), "{c:?}");
        assert!(w.admit(&secret_only, c).is_err(), "{c:?}");
        assert!(w.admit(&nobody, c).is_err(), "{c:?}");
        assert_eq!(w.admit(&person, c), Ok(()), "{c:?}");
    }
    assert_eq!(
        w.check(None, &Command::BuildCases { project: ankh() }),
        Ok(Some(Event::CasesAsked { project: ankh() }))
    );
    assert!(
        w.check(
            None,
            &Command::BuildCases {
                project: ProjectId::new("quirm")
            }
        )
        .is_err()
    );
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
