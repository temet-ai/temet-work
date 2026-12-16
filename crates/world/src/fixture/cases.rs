use crate::event::Event;
use crate::ids::FolderId;
use crate::ids::MachineId;
use crate::settings::Scope;
use crate::settings::Value;
use crate::tests_changed::RunOutcome;
use crate::world::World;
use temet_work_model::cases::CASE_TEST;
use temet_work_model::cases::Found;
use temet_work_model::cases::Listed;
use temet_work_model::cases::TextFrom;
use temet_work_model::fixture::cases::ankh;
use temet_work_model::fixture::cases::run;

pub const MAC: &str = "mac";

/// Project ankh with a work folder on the Mac, its `case_test` set, and its
/// cases asked for.
pub fn world() -> World {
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

pub fn listed(keys: &[&str]) -> Event {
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

pub fn found(key: &str) -> Event {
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

pub fn ran(key: &str, base: RunOutcome, head: RunOutcome) -> Event {
    Event::CaseRan {
        project: ankh(),
        key: key.into(),
        run: run(base, head),
    }
}

pub fn text(key: &str) -> Event {
    Event::CaseText {
        project: ankh(),
        key: key.into(),
        from: Ok(TextFrom::Merge),
    }
}
