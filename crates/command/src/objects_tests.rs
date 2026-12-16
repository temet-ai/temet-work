//! The objects a batch reports: exactly those whose value changed, and a world
//! started from the objects is the world their events replay to.

pub(crate) use crate::fixture::world_moves_objects::{cased, timed};

use super::*;

#[test]
fn the_cases_log_and_an_agents_start_keep_what_they_record() {
    the_cases_log_holds_a_canary_a_try_and_a_held_slot();
    a_loop_agents_start_records_its_effort();
}

fn the_cases_log_holds_a_canary_a_try_and_a_held_slot() {
    let (w, _) = World::default().replay_at(timed(&cased()));
    let cases: Vec<_> = w.cases.values().collect();
    assert!(cases.iter().any(|c| c.canary_of.is_some()), "{cases:?}");
    assert!(
        cases.iter().any(|c| c.key == "2" && c.tried.is_some()),
        "{cases:?}"
    );
    let effect = crate::Effect::RunCase {
        project: crate::ids::ProjectId::new("watch"),
        key: "3".into(),
    };
    let slot = w.slot_for(&effect).unwrap();
    assert!(
        cases.iter().any(|c| c.key == "3" && c.slot.is_none()),
        "{cases:?}"
    );
    assert_eq!(w.holders(&slot.machine, true), [effect.describe()]);
    let loaded = World::from_loaded(w.objects(), BTreeMap::new());
    assert_eq!(loaded.holders(&slot.machine, true), [effect.describe()]);
}

fn a_loop_agents_start_records_its_effort() {
    let mut w = World::replay(&in_review().log).0;
    w.apply(&Event::AgentStarted {
        agent: agent("arbiter-3"),
        group: crate::ids::GroupId::new("watch"),
        role: crate::model::Role::Arbiter,
        issue: Some(twelve()),
        machine: crate::ids::MachineId::new(crate::world::LOCAL),
        folder: None,
        fresh: None,
        secret_digest: None,
        runtime: Some("night".into()),
        model: Some("deep".into()),
        session_id: Some("vimes-1".into()),
        effort: Some("high".into()),
        brief: Some("sha256:abc".into()),
        base: Some("c0ffee".into()),
        issue_text: Some("sha256:def".into()),
    });
    let a = &w.agents[&agent("arbiter-3")];
    assert_eq!(a.effort.as_deref(), Some("high"));
    assert_eq!(a.runtime.as_deref(), Some("night"));
    assert_eq!(a.model.as_deref(), Some("deep"));
    assert_eq!(a.session_id.as_deref(), Some("vimes-1"));
    assert_eq!(a.base.as_deref(), Some("c0ffee"));
    let loaded = World::from_loaded(w.objects(), w.catalog.clone());
    assert_eq!(loaded.agents[&agent("arbiter-3")], *a);
}
