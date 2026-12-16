use super::*;
use crate::command::Commands as _;
use crate::effect::Effect;
use crate::event::Event;
pub(crate) use crate::fixture::flow::PARALLEL;
use crate::ids::{AgentId, GroupId, MachineId};
pub(crate) use temet_work_world::fixture::flow::start_seat;
pub use temet_work_world::fixture::flow::{
    REVIEW, format_file, saved, six, stage_agents, sync, two_seats, watch,
};

#[test]
fn stage_agents_use_valid_stage_values_below_issue_choices_and_escalation() {
    use crate::settings::{Scope, Value};
    for (case, role, model, effort) in [
        ("reviewer", Role::Reviewer, Some("opus"), Some("high")),
        ("arbiter", Role::Arbiter, Some("opus"), Some("high")),
        ("refiner", Role::Refiner, Some("opus"), Some("high")),
        ("author", Role::Author, Some("opus"), Some("high")),
        ("absent", Role::Reviewer, Some("sonnet"), Some("low")),
        ("other stage", Role::Author, Some("sonnet"), Some("low")),
        ("person", Role::Reviewer, Some("haiku"), Some("medium")),
        ("plan", Role::Author, Some("haiku"), Some("medium")),
        ("ladder effort", Role::Author, Some("opus"), Some("max")),
        ("ladder agent", Role::Author, Some("sonnet"), Some("max")),
        (
            "person above ladder",
            Role::Author,
            Some("haiku"),
            Some("medium"),
        ),
        ("bad model", Role::Reviewer, Some("sonnet"), Some("high")),
        ("bad effort", Role::Reviewer, Some("opus"), Some("low")),
        ("both bad", Role::Reviewer, Some("sonnet"), Some("low")),
        ("other runtime", Role::Reviewer, None, None),
        (
            "unrestricted runtime",
            Role::Reviewer,
            Some("opus"),
            Some("high"),
        ),
    ] {
        let values = match case {
            "absent" => "",
            "bad model" => "model = 'unknown'\neffort = 'high'\n",
            "bad effort" => "model = 'opus'\neffort = 'unknown'\n",
            "both bad" => "model = 'unknown'\neffort = 'unknown'\n",
            _ => "model = 'opus'\neffort = 'high'\n",
        };
        let text = if case == "other stage" {
            REVIEW.replace("reviewers =", &format!("{values}reviewers ="))
        } else {
            REVIEW.replace("[[stage]]", &format!("[[stage]]\n{values}"))
        };
        let mut w = watch(Some(&[(FILE.into(), text)]));
        stage_agents(&mut w);
        w.apply(&sync());
        if case == "plan" {
            let refiner = AgentId::new("refiner-1");
            w.apply(&Event::AgentStarted {
                agent: refiner.clone(),
                group: GroupId::new("watch"),
                role: Role::Refiner,
                issue: Some(six()),
                machine: MachineId::new("morpork"),
                folder: None,
                fresh: None,
                secret_digest: None,
                runtime: None,
                model: None,
                effort: None,
                session_id: None,
                brief: None,
                base: None,
                issue_text: None,
            });
            let plan = crate::command::Command::Plan {
                issue: six(),
                plan: crate::model::Plan {
                    checks: vec![crate::model::Check {
                        done_when: "the clock strikes thirteen".into(),
                        proven_by: "listening at midnight".into(),
                        state: None,
                    }],
                    settings: [
                        ("model".into(), Value::Text("haiku".into())),
                        ("effort".into(), Value::Text("medium".into())),
                    ]
                    .into(),
                    ..Default::default()
                },
            };
            for event in w.events(Some(&refiner), &plan).expect("plan accepted") {
                w.apply(&event);
            }
        }
        if case.starts_with("ladder") || case == "person above ladder" {
            let mut agent = w.groups[&GroupId::new("watch")].agents[&role].clone();
            agent.effort = Some("max".into());
            w.issues
                .get_mut(&six())
                .unwrap()
                .escalations
                .push(crate::model::Escalation {
                    round: 2,
                    at: 1,
                    reason: "review block".into(),
                    effort: Some("max".into()),
                    agent: (case != "ladder effort").then_some(agent),
                });
        }
        if case.starts_with("person") {
            for (key, value) in [("model.hex", "haiku"), ("effort", "medium")] {
                w.apply(&Event::SettingSet {
                    scope: Scope::Task(six()),
                    role: Some(role),
                    key: key.into(),
                    value: Value::Text(value.into()),
                    by: "person".into(),
                });
            }
        }
        if case == "other runtime" {
            w.apply(&Event::SettingSet {
                scope: Scope::Task(six()),
                role: Some(role),
                key: "runtime".into(),
                value: Value::Text("octavo".into()),
                by: "person".into(),
            });
        }
        if case == "unrestricted runtime" {
            w.catalog.get_mut("runtime").unwrap().takes.clear();
        }
        let launch = w
            .launch(&GroupId::new("watch"), role, &six(), None)
            .expect(case);
        assert_eq!(
            (
                launch.brief.model.as_deref(),
                launch.brief.effort.as_deref()
            ),
            (model, effort),
            "{case}"
        );
        assert_eq!(
            launch.brief.runtime.as_deref(),
            Some(if case == "other runtime" {
                "octavo"
            } else {
                "hex"
            }),
            "{case}"
        );
    }
    reviewer_settings_override_the_stage_below_a_persons_choice();
}

fn reviewer_settings_override_the_stage_below_a_persons_choice() {
    use crate::settings::{Scope, Value};
    let mut w = two_seats(
        "reviewers = ['plan-architect', {agent='plan-specialist',program='hex',model='haiku',effort='medium'}]\nreviewer_models = { plan-specialist='sonnet' }\nprogram='octavo'\nmodel='octavo-small'",
    );
    let group = GroupId::new("watch");
    let launch = |w: &World, name| {
        w.launch_for(
            &group,
            Role::Reviewer,
            &six(),
            None,
            Some("plan-review"),
            Some(name),
            0,
        )
        .unwrap()
        .brief
    };
    let first = launch(&w, "plan-architect");
    assert_eq!(first.runtime.as_deref(), Some("octavo"));
    assert_eq!(first.model.as_deref(), Some("octavo-small"));
    let second = launch(&w, "plan-specialist");
    assert_eq!(second.runtime.as_deref(), Some("hex"));
    assert_eq!(second.model.as_deref(), Some("haiku"));
    assert_eq!(second.effort.as_deref(), Some("medium"));
    for (name, runtime) in [("copper", "octavo"), ("brass", "hex")] {
        w.apply(&Event::AccountSet {
            account: name.into(),
            runtime: runtime.into(),
            machine: w.reader_place(&w.issues[&six()], Role::Reviewer).0,
            folder: format!("/home/vimes/{name}"),
        });
        w.apply(&Event::SettingSet {
            scope: Scope::Task(six()),
            role: Some(Role::Reviewer),
            key: format!("account.{runtime}"),
            value: Value::Text(name.into()),
            by: "person".into(),
        });
    }
    let effect = Effect::StartAgent {
        group: group.clone(),
        role: Role::Reviewer,
        issue: six(),
        folder: None,
    };
    for (runtime, name) in [("octavo", "copper"), ("hex", "brass")] {
        let l = w.launch(&group, Role::Reviewer, &six(), None).unwrap();
        let account = w.account_of_start(&effect).unwrap();
        assert_eq!(account.runtime, runtime);
        assert_eq!(account.name.as_deref(), Some(name));
        assert_eq!(l.account.as_ref().unwrap().name, name);
        start_seat(&mut w, l, None);
    }
    for (key, value) in [
        ("model.hex", "opus"),
        ("effort", "high"),
        ("runtime", "hex"),
    ] {
        w.apply(&Event::SettingSet {
            scope: Scope::Task(six()),
            role: Some(Role::Reviewer),
            key: key.into(),
            value: Value::Text(value.into()),
            by: "person".into(),
        });
    }
    for name in ["plan-architect", "plan-specialist"] {
        let b = launch(&w, name);
        assert_eq!(b.runtime.as_deref(), Some("hex"));
        assert_eq!(b.model.as_deref(), Some("opus"));
        assert_eq!(b.effort.as_deref(), Some("high"));
    }

    let mut w = two_seats(
        "reviewers = ['plan-architect', {agent='plan-specialist',program='hex'}]\nprogram='octavo'\nmodel='opus'",
    );
    w.catalog
        .get_mut("runtime")
        .unwrap()
        .takes
        .get_mut("octavo")
        .unwrap()
        .models
        .push("opus".into());
    assert_eq!(launch(&w, "plan-architect").model.as_deref(), Some("opus"));
    assert_eq!(
        launch(&w, "plan-specialist").model.as_deref(),
        Some("sonnet")
    );
}
