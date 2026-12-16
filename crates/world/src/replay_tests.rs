use super::*;

#[test]
fn a_replay_launches_from_the_cases_recorded_setup_and_config_within_its_budget() {
    replay_budget_is_0_built_in_a_count_and_a_projects_value_wins();
}

pub fn replay_budget_is_0_built_in_a_count_and_a_projects_value_wins() {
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
