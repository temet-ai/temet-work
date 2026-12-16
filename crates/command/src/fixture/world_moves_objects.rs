use crate::fixture::world_moves::in_review;
use temet_work_model::event::Event;
use temet_work_world::world::World;

/// An issue in review beside project watch's eval cases: one kept with its canary, one
/// not run once, and one found whose run holds a command slot.
pub fn cased() -> Vec<Event> {
    use crate::cases::{Found, Listed, TextFrom};
    use crate::tests_changed::{BugRun, RunOutcome, TestRun};
    let watch = crate::ids::ProjectId::new("watch");
    let found = |key: &str| Event::CaseFound {
        project: watch.clone(),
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
    };
    let ran = |key: &str, base: RunOutcome, head: RunOutcome| Event::CaseRan {
        project: watch.clone(),
        key: key.into(),
        run: BugRun {
            command: "sh tests/check.sh".into(),
            base: format!("base-{key}"),
            head: format!("head-{key}"),
            at_base: TestRun {
                outcome: base,
                tail: "the base said so".into(),
            },
            at_head: TestRun {
                outcome: head,
                tail: "the head said so".into(),
            },
        },
    };
    let text = |key: &str| Event::CaseText {
        project: watch.clone(),
        key: key.into(),
        from: Ok(TextFrom::Merge),
    };
    let mut log = in_review().log;
    log.extend([
        Event::SettingSet {
            scope: crate::settings::Scope::Project(watch.clone()),
            role: None,
            key: crate::cases::CASE_TEST.into(),
            value: crate::settings::Value::Text("sh tests/check.sh".into()),
            by: "person".into(),
        },
        Event::CasesAsked {
            project: watch.clone(),
        },
        Event::CasesListed {
            project: watch.clone(),
            at_ms: 1_000,
            listed: ["1", "2", "3"]
                .iter()
                .enumerate()
                .map(|(n, k)| Listed {
                    key: (*k).to_string(),
                    pulls: vec![format!("1{k}")],
                    merged_ms: 10 + n as u64,
                })
                .collect(),
        },
        found("1"),
        text("1"),
        ran("1", RunOutcome::Failed, RunOutcome::Passed),
        found("2"),
        text("2"),
        ran("2", RunOutcome::NotRun, RunOutcome::NotRun),
        found("3"),
    ]);
    let (w, _) = World::replay(&log);
    let effect = crate::Effect::RunCase {
        project: watch,
        key: "3".into(),
    };
    let slot = w.slot_for(&effect).unwrap();
    log.push(Event::SlotRequested {
        slot: slot.clone(),
        ticket: 1,
    });
    log.push(Event::SlotGranted {
        slot,
        ticket: Some(1),
    });
    log
}

/// Each event of `log` with a time a second after the one before.
pub fn timed(log: &[Event]) -> Vec<(u64, &Event)> {
    (1..)
        .map(|n| 1_700_000_000_000 + n * 1_000)
        .zip(log)
        .collect()
}
